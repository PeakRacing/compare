//! The launch protocol is shared by the Windows pipe and Unix socket.

use std::{
    io::{self, Error, ErrorKind},
    path::Path,
    time::Duration,
};

use async_channel::Sender;
use ccmp_config::LaunchSpec;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub(super) const VERSION: [u8; 4] = *b"CCN1";
pub(super) const MAX_PACKET: usize = 256 * 1024;
pub(super) const HANDOFF_TIMEOUT: Duration = Duration::from_secs(2);
pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
pub(super) const QUEUE_CAPACITY: usize = 16;
const ACCEPTED: u8 = 1;
pub(super) const REFUSED: u8 = 2;

pub(super) async fn send(
    peer: &mut (impl AsyncRead + AsyncWrite + Unpin),
    launch: &LaunchSpec,
) -> io::Result<()> {
    let bytes = serde_json::to_vec(launch)?;
    if bytes.len() > MAX_PACKET {
        return Err(invalid("launch request is too large"));
    }
    peer.write_all(&VERSION).await?;
    peer.write_u32_le(bytes.len() as u32).await?;
    peer.write_all(&bytes).await?;
    match peer.read_u8().await? {
        ACCEPTED => Ok(()),
        REFUSED => Err(Error::new(
            ErrorKind::WouldBlock,
            "the running window cannot accept this launch",
        )),
        _ => Err(invalid("invalid launch acknowledgement")),
    }
}

pub(super) async fn receive(
    peer: &mut (impl AsyncRead + AsyncWrite + Unpin),
    sender: &Sender<LaunchSpec>,
) -> io::Result<()> {
    let mut version = [0; VERSION.len()];
    peer.read_exact(&mut version).await?;
    let len = peer.read_u32_le().await? as usize;
    let accepted = if version == VERSION && (1..=MAX_PACKET).contains(&len) {
        let mut bytes = vec![0; len];
        peer.read_exact(&mut bytes).await?;
        serde_json::from_slice::<LaunchSpec>(&bytes)
            .is_ok_and(|request| validate(&request).is_ok() && sender.try_send(request).is_ok())
    } else {
        false
    };
    peer.write_u8(if accepted { ACCEPTED } else { REFUSED })
        .await
}

pub(super) fn invalid(reason: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, reason)
}

pub(super) fn validate(launch: &LaunchSpec) -> io::Result<()> {
    let absolute = |path: &str| Path::new(path).is_absolute() && !path.contains('\0');
    let paths_valid = launch.comparison_file.as_deref().is_none_or(absolute)
        && launch.comparisons.iter().all(|group| {
            group.paths.len() <= 3
                && group.paths.iter().all(|path| absolute(path))
                && group.output.as_deref().is_none_or(absolute)
        });
    if paths_valid {
        Ok(())
    } else {
        Err(invalid("invalid or unresolved path in launch request"))
    }
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
pub(super) fn try_claim(file: &std::fs::File) -> io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claim_excludes_another_open_handle_and_is_released_when_closed() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let open = || {
            std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(file.path())
                .unwrap()
        };
        let first = open();
        let other = open();
        assert!(try_claim(&first).unwrap());
        assert!(!try_claim(&other).unwrap());
        drop(first);
        assert!(try_claim(&other).unwrap());
    }

    #[test]
    fn full_queue_refuses_launch_and_an_invalid_request_cannot_consume_capacity() {
        let (sender, inbox) = async_channel::bounded(1);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let request = LaunchSpec {
            blank: true,
            ..Default::default()
        };
        let exchange = |launch: &LaunchSpec| {
            runtime.block_on(async {
                let (mut client, mut server) = tokio::io::duplex(128);
                let receiver = tokio::spawn({
                    let sender = sender.clone();
                    async move { receive(&mut server, &sender).await }
                });
                let result = send(&mut client, launch).await;
                receiver.await.unwrap().unwrap();
                result
            })
        };
        let invalid_path = LaunchSpec {
            comparison_file: Some("unresolved.meldcmp".into()),
            ..Default::default()
        };
        assert_eq!(
            exchange(&invalid_path).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        assert!(inbox.is_empty());
        exchange(&request).unwrap();
        assert_eq!(
            exchange(&request).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        assert!(inbox.try_recv().unwrap().blank);
        assert!(inbox.is_empty());
        exchange(&request).unwrap();
    }
}
