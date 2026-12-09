//! Single instance for desktop Linux and macOS, without a display server or
//! a session bus. Only the owner of the runtime directory can claim it.

use std::{
    fs::{self, DirBuilder, File, Metadata, OpenOptions, Permissions},
    io::{self, Error, ErrorKind},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use async_channel::{Receiver, Sender};
use ccmp_config::LaunchSpec;
use futures_lite::future::race;
use tokio::{
    net::{UnixListener, UnixStream},
    runtime::Builder,
    time::{Instant, sleep, timeout, timeout_at},
};

use crate::launch_ipc::{
    CONNECT_TIMEOUT, HANDOFF_TIMEOUT, QUEUE_CAPACITY, receive, send, try_claim, validate,
};

// Darwin has the shorter sockaddr_un path buffer. Leave space for its NUL.
const SOCKET_PATH_LIMIT: usize = 103;
const SOCKET_NAME: &str = "launch.sock";
const LOCK_NAME: &str = "launch.lock";
const RETRY: Duration = Duration::from_millis(15);

pub(crate) enum Instance {
    Primary(Receiver<LaunchSpec>),
    Forwarded,
}

impl Instance {
    pub(crate) fn start(launch: &LaunchSpec) -> io::Result<Self> {
        // Reading our effective uid does not inspect or alter another process.
        let uid = unsafe { libc::geteuid() };
        let endpoint = Endpoint::new(runtime_dir(uid)?, uid)?;
        Self::start_at(&endpoint, launch)
    }

    fn start_at(endpoint: &Endpoint, launch: &LaunchSpec) -> io::Result<Self> {
        let lock = endpoint.open_lock()?;
        let runtime = Builder::new_current_thread()
            .enable_io()
            .enable_time()
            .build()?;
        let socket = endpoint.dir.join(SOCKET_NAME);
        let uid = endpoint.uid;
        let listener = runtime.block_on(async {
            let deadline = Instant::now() + CONNECT_TIMEOUT;
            loop {
                if try_claim(&lock)? {
                    // A crashed process can leave a socket, but its file
                    // lock will already have been released by the kernel.
                    remove_socket(&socket, uid)?;
                    return UnixListener::bind(&socket).map(Some);
                }

                validate(launch)?;
                match timeout_at(deadline, UnixStream::connect(&socket)).await? {
                    Ok(mut peer) => {
                        check_peer(&peer, uid)?;
                        // A timeout after send might mean the request was
                        // accepted. Never resend it or open a second window.
                        timeout(HANDOFF_TIMEOUT, send(&mut peer, launch)).await??;
                        return Ok(None);
                    }
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::NotFound
                                | ErrorKind::ConnectionRefused
                                | ErrorKind::WouldBlock
                        ) && Instant::now() < deadline =>
                    {
                        // The lock winner can still be binding the socket.
                        sleep(RETRY).await;
                    }
                    Err(error) => return Err(error),
                }
            }
        })?;
        let Some(listener) = listener else {
            return Ok(Self::Forwarded);
        };
        let claim = SocketClaim {
            _lock: lock,
            socket,
            uid,
        };
        fs::set_permissions(&claim.socket, Permissions::from_mode(0o600))?;
        let (sender, inbox) = async_channel::bounded(QUEUE_CAPACITY);
        std::thread::Builder::new()
            .name("ccmp-launch".into())
            .spawn(move || {
                runtime.block_on(listen(listener, sender, uid));
                drop(claim);
            })?;
        Ok(Self::Primary(inbox))
    }
}

fn denied(reason: &'static str) -> Error {
    Error::new(ErrorKind::PermissionDenied, reason)
}

fn private_dir(path: &Path, uid: u32) -> bool {
    path.is_absolute()
        && fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir() && owned_private(&meta, uid))
}

fn owned_private(meta: &Metadata, uid: u32) -> bool {
    meta.uid() == uid && meta.mode() & 0o077 == 0
}

fn runtime_dir(uid: u32) -> io::Result<PathBuf> {
    let name = format!("ccmp-native-{uid}");
    let suitable = |base: &Path| {
        private_dir(base, uid)
            && base
                .join(&name)
                .join(SOCKET_NAME)
                .as_os_str()
                .as_bytes()
                .len()
                <= SOCKET_PATH_LIMIT
    };

    #[cfg(target_os = "linux")]
    {
        // Prefer the normal per-user location even if a terminal drops
        // XDG_RUNTIME_DIR. Non-systemd desktops can provide their own.
        let standard = PathBuf::from(format!("/run/user/{uid}"));
        if suitable(&standard) {
            return Ok(standard.join(name));
        }
        if let Some(custom) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
            && suitable(&custom)
        {
            return Ok(custom.join(name));
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(temp) = mac_user_temp_dir()
        && suitable(&temp)
    {
        return Ok(temp.join(name));
    }

    // A root-owned sticky directory keeps other users from replacing our
    // private directory. Never trust a user-controlled TMPDIR override.
    let shared = fs::canonicalize("/tmp")?;
    let metadata = fs::symlink_metadata(&shared)?;
    if !metadata.is_dir()
        || metadata.uid() != 0
        || (metadata.mode() & 0o022 != 0 && metadata.mode() & 0o1000 == 0)
    {
        return Err(denied("no safe runtime directory for desktop launch"));
    }
    Ok(shared.join(name))
}

#[cfg(target_os = "macos")]
fn mac_user_temp_dir() -> Option<PathBuf> {
    use std::{ffi::OsStr, os::raw::c_char};

    let mut path = [0u8; 1024];
    // confstr writes at most path.len() bytes and returns the required
    // length including NUL, even if the buffer was too small.
    let len = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_TEMP_DIR,
            path.as_mut_ptr().cast::<c_char>(),
            path.len(),
        )
    };
    if len < 2 || len > path.len() || path[len - 1] != 0 {
        return None;
    }
    Some(PathBuf::from(OsStr::from_bytes(&path[..len - 1])))
}

struct Endpoint {
    dir: PathBuf,
    uid: u32,
}

impl Endpoint {
    fn new(dir: PathBuf, uid: u32) -> io::Result<Self> {
        if !dir.is_absolute()
            || dir.join(SOCKET_NAME).as_os_str().as_bytes().len() > SOCKET_PATH_LIMIT
        {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "invalid launch socket path",
            ));
        }
        match DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        if !private_dir(&dir, uid) {
            return Err(denied("launch runtime directory is not private"));
        }
        Ok(Self { dir, uid })
    }

    fn open_lock(&self) -> io::Result<File> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(self.dir.join(LOCK_NAME))?;
        let metadata = lock.metadata()?;
        if !metadata.is_file() || !owned_private(&metadata, self.uid) || metadata.nlink() != 1 {
            return Err(denied("invalid desktop launch lock file"));
        }
        // Keep the inode in place even when the app exits: unlinking the
        // lock could let two processes lock two different inodes.
        Ok(lock)
    }
}

fn remove_socket(path: &Path, uid: u32) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() && meta.uid() == uid => fs::remove_file(path),
        Ok(_) => Err(denied(
            "refusing to replace an unrelated launch socket path",
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

struct SocketClaim {
    _lock: File,
    socket: PathBuf,
    uid: u32,
}

impl Drop for SocketClaim {
    fn drop(&mut self) {
        // The lock remains held while the socket path is removed.
        let _ = remove_socket(&self.socket, self.uid);
    }
}

fn check_peer(peer: &UnixStream, uid: u32) -> io::Result<()> {
    if peer.peer_cred()?.uid() != uid {
        return Err(denied("the launch peer belongs to another user"));
    }
    Ok(())
}

async fn listen(listener: UnixListener, sender: Sender<LaunchSpec>, uid: u32) {
    loop {
        let connected = race(async { Some(listener.accept().await) }, async {
            sender.closed().await;
            None
        })
        .await;
        let mut peer = match connected {
            Some(Ok((peer, _))) => peer,
            Some(Err(_)) => {
                sleep(RETRY).await;
                continue;
            }
            None => return,
        };
        if check_peer(&peer, uid).is_ok() {
            race(
                async {
                    let _ = timeout(HANDOFF_TIMEOUT, receive(&mut peer, &sender)).await;
                },
                async { sender.closed().await },
            )
            .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        process::Command,
        sync::{Arc, Barrier},
    };

    use ccmp_config::build_launch_spec;

    use super::*;

    const CHILD_DIR: &str = "CCMP_TEST_UNIX_LAUNCH_DIR";

    fn fixture() -> (tempfile::TempDir, Endpoint) {
        // Keep the path short even when the host has a long TMPDIR.
        let temp = tempfile::tempdir_in("/tmp").unwrap();
        let endpoint = Endpoint::new(temp.path().join("ipc"), unsafe { libc::geteuid() }).unwrap();
        (temp, endpoint)
    }

    #[test]
    fn forwards_from_child() {
        let Some(dir) = std::env::var_os(CHILD_DIR) else {
            return;
        };
        let endpoint = Endpoint::new(PathBuf::from(dir), unsafe { libc::geteuid() }).unwrap();
        let mut launch = build_launch_spec(
            [
                "--auto-merge",
                "-L",
                "本地 🧪",
                "甲.txt",
                "结果.txt",
                "乙.txt",
                "-o",
                "输出.txt",
            ]
            .map(str::to_owned),
        );
        launch.resolve_relative_to(&std::env::current_dir().unwrap());
        assert!(matches!(
            Instance::start_at(&endpoint, &launch).unwrap(),
            Instance::Forwarded
        ));
    }

    #[test]
    fn unix_socket_recovers_after_crash_and_delivers_a_real_child_launch() {
        let (temp, endpoint) = fixture();
        let socket = endpoint.dir.join(SOCKET_NAME);
        let stale = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        drop(stale);
        assert!(socket.exists());

        let Instance::Primary(inbox) =
            Instance::start_at(&endpoint, &LaunchSpec::default()).unwrap()
        else {
            panic!("expected primary to reclaim stale socket");
        };
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "instance::tests::forwards_from_child"])
            .current_dir(temp.path())
            .env(CHILD_DIR, &endpoint.dir)
            .status()
            .unwrap();
        assert!(status.success());
        let launch = inbox.try_recv().unwrap();
        let [merge] = launch.comparisons.as_slice() else {
            panic!("expected one merge comparison");
        };
        let resolved = temp.path().canonicalize().unwrap();
        let expected = ["甲.txt", "结果.txt", "乙.txt"].map(|name| resolved.join(name));
        assert!(
            merge
                .paths
                .iter()
                .map(Path::new)
                .eq(expected.each_ref().map(PathBuf::as_path))
        );
        assert_eq!(merge.labels, ["本地 🧪"]);
        assert!(merge.auto_merge);
        assert_eq!(
            merge.output.as_deref().map(Path::new),
            Some(resolved.join("输出.txt").as_path())
        );
        assert!(!resolved.join("输出.txt").exists());
        assert!(inbox.is_empty());

        drop(inbox);
        let deadline = std::time::Instant::now() + HANDOFF_TIMEOUT;
        while socket.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(RETRY);
        }
        assert!(!socket.exists());
        assert!(endpoint.dir.join(LOCK_NAME).is_file());
        assert!(matches!(
            Instance::start_at(&endpoint, &LaunchSpec::default()).unwrap(),
            Instance::Primary(_)
        ));
    }

    #[test]
    fn simultaneous_starts_elect_one_owner_without_losing_requests() {
        let (_temp, endpoint) = fixture();
        let endpoint = Arc::new(endpoint);
        const COUNT: usize = 8;
        let barrier = Arc::new(Barrier::new(COUNT));
        let workers: Vec<_> = (0..COUNT)
            .map(|_| {
                let barrier = barrier.clone();
                let endpoint = endpoint.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    Instance::start_at(
                        &endpoint,
                        &LaunchSpec {
                            blank: true,
                            ..Default::default()
                        },
                    )
                    .unwrap()
                })
            })
            .collect();
        let mut inbox = None;
        let mut forwarded = 0;
        for worker in workers {
            match worker.join().unwrap() {
                Instance::Primary(primary) => assert!(inbox.replace(primary).is_none()),
                Instance::Forwarded => forwarded += 1,
            }
        }
        assert_eq!(forwarded, COUNT - 1);
        let inbox = inbox.unwrap();
        assert_eq!(inbox.len(), forwarded);
        assert!((0..forwarded).all(|_| inbox.try_recv().unwrap().blank));
    }

    #[test]
    fn refuses_public_directories_and_non_socket_paths() {
        let (temp, endpoint) = fixture();
        let socket = endpoint.dir.join(SOCKET_NAME);
        fs::write(&socket, b"keep this file").unwrap();
        assert_eq!(
            Instance::start_at(&endpoint, &LaunchSpec::default())
                .err()
                .unwrap()
                .kind(),
            ErrorKind::PermissionDenied
        );
        assert_eq!(fs::read(socket).unwrap(), b"keep this file");
        fs::set_permissions(&endpoint.dir, Permissions::from_mode(0o755)).unwrap();
        assert!(Endpoint::new(endpoint.dir.clone(), endpoint.uid).is_err());
        let link = temp.path().join("symlink");
        std::os::unix::fs::symlink(endpoint.dir, &link).unwrap();
        assert!(Endpoint::new(link, endpoint.uid).is_err());
    }
}
