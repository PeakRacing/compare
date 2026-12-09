//! Hand off desktop launches before the secondary process initializes GPUI.

use std::{
    ffi::c_void,
    io::{self, Error, ErrorKind},
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::null_mut,
    time::Duration,
};

use async_channel::{Receiver, Sender};
use ccmp_config::LaunchSpec;
use futures_lite::future::race;
use tokio::{
    io::AsyncReadExt,
    net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions},
    runtime::Builder,
    time::{Instant, sleep, timeout},
};
use windows_sys::Win32::{
    Foundation::{
        ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER,
        ERROR_NO_DATA, ERROR_PIPE_BUSY, ERROR_PIPE_NOT_CONNECTED, HANDLE, LocalFree,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SDDL_REVISION_1,
        },
        GetTokenInformation, PSID, SECURITY_ATTRIBUTES, TOKEN_APPCONTAINER_INFORMATION,
        TOKEN_GROUPS, TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
        TokenAppContainerSid, TokenIntegrityLevel, TokenLogonSid,
    },
    Storage::FileSystem::SECURITY_IDENTIFICATION,
    System::{
        Pipes::{GetNamedPipeClientProcessId, GetNamedPipeServerProcessId},
        Threading::{
            GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    },
    UI::WindowsAndMessaging::AllowSetForegroundWindow,
};

use crate::launch_ipc::{
    CONNECT_TIMEOUT, HANDOFF_TIMEOUT, QUEUE_CAPACITY, invalid, receive, send, validate,
};

pub(crate) enum Instance {
    Primary(Receiver<LaunchSpec>),
    Forwarded,
}

impl Instance {
    pub(crate) fn start(launch: &LaunchSpec) -> io::Result<Self> {
        Self::start_named("app", launch)
    }

    pub(super) fn start_named(namespace: &str, launch: &LaunchSpec) -> io::Result<Self> {
        // GetCurrentProcess is a borrowed pseudo-handle.
        let identity = Identity::of_process(unsafe { GetCurrentProcess() })?;
        let name = identity.pipe_name(namespace);
        let security = PipeSecurity::new(&identity)?;
        let runtime = Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()?;
        let endpoint = runtime.block_on(async {
            let deadline = Instant::now() + CONNECT_TIMEOUT;
            loop {
                match security.listen(&name, true) {
                    Ok(server) => return Ok(Some(server)),
                    Err(error)
                        if os_error(&error, ERROR_ACCESS_DENIED)
                            || os_error(&error, ERROR_PIPE_BUSY) => {}
                    Err(error) => return Err(error),
                }
                validate(launch)?;
                match open_client(&name) {
                    Ok(mut client) => {
                        let pid = checked_peer(
                            client.as_raw_handle(),
                            &identity,
                            GetNamedPipeServerProcessId,
                        )?;
                        // Windows may deny foreground permission depending on who launched this process.
                        unsafe {
                            AllowSetForegroundWindow(pid);
                        }
                        timeout(HANDOFF_TIMEOUT, send(&mut client, launch)).await??;
                        return Ok(None);
                    }
                    Err(error)
                        if (os_error(&error, ERROR_PIPE_BUSY)
                            || os_error(&error, ERROR_FILE_NOT_FOUND)
                            || pipe_closed(&error))
                            && Instant::now() < deadline =>
                    {
                        // The primary may be serving another launch or shutting down.
                        sleep(Duration::from_millis(15)).await;
                    }
                    Err(error) => return Err(error),
                }
            }
        })?;
        let Some(server) = endpoint else {
            return Ok(Self::Forwarded);
        };
        let (sender, inbox) = async_channel::bounded(QUEUE_CAPACITY);
        std::thread::Builder::new()
            .name("ccmp-launch".into())
            .spawn(move || {
                runtime.block_on(listen(server, sender, identity, name));
            })?;
        Ok(Self::Primary(inbox))
    }
}

fn os_error(error: &Error, code: u32) -> bool {
    error.raw_os_error() == Some(code as i32)
}

fn pipe_closed(error: &Error) -> bool {
    [ERROR_PIPE_NOT_CONNECTED, ERROR_NO_DATA, ERROR_BROKEN_PIPE]
        .into_iter()
        .any(|code| os_error(error, code))
}

fn open_client(name: &str) -> io::Result<NamedPipeClient> {
    // Do not allow a server to impersonate this client.
    ClientOptions::new()
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(name)
}

async fn listen(
    mut server: NamedPipeServer,
    sender: Sender<LaunchSpec>,
    identity: Identity,
    name: String,
) {
    let Ok(security) = PipeSecurity::new(&identity) else {
        return;
    };
    loop {
        let connected = race(async { Some(server.connect().await) }, async {
            sender.closed().await;
            None
        })
        .await;
        let Some(connected) = connected else {
            break;
        };
        // Start a fresh pipe instance before dropping the old handle. This
        // keeps the name claimed and leaves no previous client's I/O state.
        let next = loop {
            match security.listen(&name, false) {
                Ok(next) => break next,
                Err(_) => {
                    if race(
                        async {
                            sleep(Duration::from_millis(50)).await;
                            false
                        },
                        async {
                            sender.closed().await;
                            true
                        },
                    )
                    .await
                    {
                        return;
                    }
                }
            }
        };
        if connected.is_ok()
            && checked_peer(
                server.as_raw_handle(),
                &identity,
                GetNamedPipeClientProcessId,
            )
            .is_ok()
        {
            let _ = race(
                async {
                    let _ =
                        timeout(HANDOFF_TIMEOUT, receive_and_drain_ack(&mut server, &sender)).await;
                },
                async {
                    sender.closed().await;
                },
            )
            .await;
        }
        server = next;
    }
}

async fn receive_and_drain_ack(
    server: &mut NamedPipeServer,
    sender: &Sender<LaunchSpec>,
) -> io::Result<()> {
    receive(server, sender).await?;
    // DisconnectNamedPipe discards unread data. Wait for the client to read the
    // acknowledgement and close; the caller bounds this wait even for a broken peer.
    let mut trailing = [0];
    let _ = server.read(&mut trailing).await;
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Identity {
    logon: String,
    integrity: String,
    package: Option<String>,
}

impl Identity {
    fn pipe_name(&self, namespace: &str) -> String {
        let mut name = format!(
            r"\\.\pipe\CodeComparison.Native.{namespace}.{}.{}",
            self.logon, self.integrity
        );
        if let Some(package) = &self.package {
            name.push('.');
            name.push_str(package);
        }
        name
    }

    fn of_process(process: HANDLE) -> io::Result<Self> {
        let mut token = null_mut();
        // OpenProcessToken owns the returned real handle on success.
        if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
            return Err(Error::last_os_error());
        }
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let logon = token_sid(
            &token,
            TokenLogonSid,
            |buffer| {
                // The buffer is aligned and the caller checked its size.
                let groups = unsafe { &*buffer.cast::<TOKEN_GROUPS>() };
                (groups.GroupCount == 1).then_some(groups.Groups[0].Sid)
            },
            size_of::<TOKEN_GROUPS>(),
        )?
        .ok_or_else(|| invalid("missing logon SID"))?;
        let integrity = token_sid(
            &token,
            TokenIntegrityLevel,
            |buffer| {
                let label = unsafe { &*buffer.cast::<TOKEN_MANDATORY_LABEL>() };
                Some(label.Label.Sid)
            },
            size_of::<TOKEN_MANDATORY_LABEL>(),
        )?
        .ok_or_else(|| invalid("missing integrity SID"))?;
        let package = token_sid(
            &token,
            TokenAppContainerSid,
            |buffer| {
                let package = unsafe { &*buffer.cast::<TOKEN_APPCONTAINER_INFORMATION>() };
                Some(package.TokenAppContainer)
            },
            size_of::<TOKEN_APPCONTAINER_INFORMATION>(),
        )?;
        Ok(Self {
            logon,
            integrity,
            package,
        })
    }
}

fn token_sid(
    token: &OwnedHandle,
    class: TOKEN_INFORMATION_CLASS,
    sid: impl FnOnce(*const usize) -> Option<PSID>,
    min: usize,
) -> io::Result<Option<String>> {
    let mut len = 0;
    // Query the required length, then use pointer-aligned storage for Win32 structs.
    if unsafe { GetTokenInformation(token.as_raw_handle(), class, null_mut(), 0, &mut len) } == 0 {
        let error = Error::last_os_error();
        if !os_error(&error, ERROR_INSUFFICIENT_BUFFER) {
            return Err(error);
        }
    }
    if (len as usize) < min {
        return Err(invalid("Windows did not return a token SID"));
    }
    let mut buffer = vec![0usize; (len as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            buffer.as_mut_ptr().cast(),
            len,
            &mut len,
        )
    } == 0
    {
        return Err(Error::last_os_error());
    }
    if (len as usize) < min {
        return Err(invalid("incomplete token information"));
    }
    let Some(value) = sid(buffer.as_ptr()).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    let mut text = null_mut();
    if unsafe { ConvertSidToStringSidW(value, &mut text) } == 0 {
        return Err(Error::last_os_error());
    }
    let allocation = LocalAllocation(text.cast());
    // ConvertSidToStringSidW returns a terminated UTF-16 string owned by LocalFree.
    let end = (0..).find(|&i| unsafe { *text.add(i) == 0 }).unwrap();
    let value = String::from_utf16(unsafe { std::slice::from_raw_parts(text, end) })
        .map_err(|_| invalid("invalid Windows SID"));
    drop(allocation);
    value.map(Some)
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        unsafe {
            LocalFree(self.0);
        }
    }
}

struct PipeSecurity(LocalAllocation);

impl PipeSecurity {
    fn new(identity: &Identity) -> io::Result<Self> {
        // Use this logon SID in place of the default pipe ACL. AppContainer
        // clients must also pass the access check for their exact package SID.
        let mut sddl = format!("D:P(A;;GRGW;;;{})", identity.logon);
        if let Some(package) = &identity.package {
            sddl.push_str(&format!("(A;;GRGW;;;{package})"));
        }
        let sddl = sddl.encode_utf16().chain([0]).collect::<Vec<_>>();
        let mut descriptor = null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err(Error::last_os_error());
        }
        Ok(Self(LocalAllocation(descriptor)))
    }

    fn listen(&self, name: &str, first: bool) -> io::Result<NamedPipeServer> {
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.0.0,
            bInheritHandle: 0,
        };
        // CreateNamedPipe copies the descriptor during this call. Only the
        // elected process can start with the first-instance flag; it retains a
        // handle for this name while replacing client connections.
        unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .max_instances(2)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(
                    name,
                    (&mut attributes as *mut SECURITY_ATTRIBUTES).cast(),
                )
        }
    }
}

fn checked_peer(
    pipe: HANDLE,
    identity: &Identity,
    get_pid: unsafe extern "system" fn(HANDLE, *mut u32) -> i32,
) -> io::Result<u32> {
    let mut pid = 0;
    if unsafe { get_pid(pipe, &mut pid) } == 0 {
        return Err(Error::last_os_error());
    }
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(Error::last_os_error());
    }
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    // Require both directions to match the current logon, integrity level and container.
    if Identity::of_process(process.as_raw_handle())? != *identity {
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "the launch peer is from another Windows logon, integrity level, or app container",
        ));
    }
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use std::{
        os::windows::process::CommandExt,
        path::Path,
        process::Command,
        sync::{
            Arc, Barrier,
            atomic::{AtomicUsize, Ordering},
        },
    };

    use ccmp_config::build_launch_spec;
    use tokio::io::AsyncWriteExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    use super::*;
    use crate::launch_ipc::{MAX_PACKET, REFUSED, VERSION};

    const CHILD_PIPE: &str = "CCMP_TEST_CHILD_PIPE";
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn namespace() -> String {
        format!(
            "test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )
    }

    #[test]
    fn forward_from_child() {
        let Ok(namespace) = std::env::var(CHILD_PIPE) else {
            return;
        };
        let cwd = std::env::current_dir().unwrap();
        // A UNC working directory has no drive-relative spelling.
        let drive = match cwd.components().next() {
            Some(std::path::Component::Prefix(prefix)) => match prefix.kind() {
                std::path::Prefix::Disk(d) | std::path::Prefix::VerbatimDisk(d) => {
                    format!("{}:", char::from(d).to_ascii_lowercase())
                }
                _ => String::new(),
            },
            _ => String::new(),
        };
        let mut spec = build_launch_spec([
            "--auto-merge".into(),
            "-L本地|🧪".into(),
            format!("{drive}左.txt"),
            "结果.txt".into(),
            "右.txt".into(),
            format!("-o{drive}输出.txt"),
            "--comparison-file".into(),
            format!("{drive}保存.meldcmp"),
        ]);
        spec.resolve_relative_to(&cwd);
        assert!(matches!(
            Instance::start_named(&namespace, &spec).unwrap(),
            Instance::Forwarded
        ));
    }

    #[test]
    fn real_secondary_process_preserves_paths_labels_and_output() {
        let tmp = tempfile::tempdir().unwrap();
        let namespace = namespace();
        let Instance::Primary(inbox) =
            Instance::start_named(&namespace, &LaunchSpec::default()).unwrap()
        else {
            panic!("expected primary");
        };
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "instance::tests::forward_from_child",
                "--nocapture",
            ])
            .env(CHILD_PIPE, &namespace)
            .current_dir(tmp.path())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{} {}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        let launch = inbox.try_recv().unwrap();
        assert_eq!(
            launch.comparison_file.as_deref().map(Path::new),
            Some(tmp.path().join("保存.meldcmp").as_path())
        );
        let [group] = launch.comparisons.as_slice() else {
            panic!("merge launch missing");
        };
        let expected = ["左.txt", "结果.txt", "右.txt"].map(|name| tmp.path().join(name));
        assert!(
            group
                .paths
                .iter()
                .map(Path::new)
                .eq(expected.iter().map(|path| path.as_path()))
        );
        assert_eq!(group.labels, ["本地|🧪"]);
        assert_eq!(
            group.output.as_deref().map(Path::new),
            Some(tmp.path().join("输出.txt").as_path())
        );
        assert!(group.auto_merge);
        assert!(inbox.try_recv().is_err());
        assert!(!tmp.path().join("输出.txt").exists());
    }

    #[test]
    fn concurrent_startup_selects_one_primary_and_queues_each_secondary() {
        const COUNT: usize = 8;
        let namespace = namespace();
        let barrier = Arc::new(Barrier::new(COUNT));
        let workers: Vec<_> = (0..COUNT)
            .map(|index| {
                let barrier = barrier.clone();
                let namespace = namespace.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    let result = Instance::start_named(
                        &namespace,
                        &LaunchSpec {
                            blank: true,
                            ..Default::default()
                        },
                    );
                    (index, result.unwrap())
                })
            })
            .collect();
        let mut primary = None;
        let mut forwarded = 0;
        for worker in workers {
            match worker.join().unwrap().1 {
                Instance::Primary(inbox) => assert!(primary.replace(inbox).is_none()),
                Instance::Forwarded => forwarded += 1,
            }
        }
        assert_eq!(forwarded, COUNT - 1);
        let inbox = primary.unwrap();
        assert_eq!(inbox.len(), forwarded);
        assert!((0..forwarded).all(|_| inbox.try_recv().unwrap().blank));
    }

    #[test]
    fn oversized_packet_and_relative_paths_do_not_reach_the_window() {
        let namespace = namespace();
        let Instance::Primary(inbox) =
            Instance::start_named(&namespace, &LaunchSpec::default()).unwrap()
        else {
            panic!("expected primary");
        };
        let identity = Identity::of_process(unsafe { GetCurrentProcess() }).unwrap();
        let name = identity.pipe_name(&namespace);
        Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                timeout(HANDOFF_TIMEOUT, async {
                    let mut client = open_client(&name).unwrap();
                    client.write_all(&VERSION).await.unwrap();
                    client.write_u32_le(MAX_PACKET as u32 + 1).await.unwrap();
                    assert_eq!(client.read_u8().await.unwrap(), REFUSED);
                })
                .await
                .unwrap();
            });
        let spec = build_launch_spec(["relative.txt", "other.txt"].map(str::to_owned));
        assert_eq!(
            Instance::start_named(&namespace, &spec)
                .err()
                .unwrap()
                .kind(),
            ErrorKind::InvalidData
        );
        assert!(inbox.is_empty());
        assert!(matches!(
            Instance::start_named(
                &namespace,
                &LaunchSpec {
                    blank: true,
                    ..Default::default()
                }
            )
            .unwrap(),
            Instance::Forwarded
        ));
        assert!(inbox.try_recv().unwrap().blank);
    }
}
