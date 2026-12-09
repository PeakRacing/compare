//! Read-only archive extraction for CodeComparison.
//!
//! Built-in support: zip (deflate/bzip2/zstd) and tar (none/gz/bz2/xz/zstd).
//! Formats that need an external helper (7z, rar, cab, iso, deb, rpm, cpio,
//! lha, xar, ar, z, lzma) are delegated to a 7-Zip executable when one is
//! available on the machine. Archives are always read-only; comparisons
//! extract them to a temporary directory and scan that directory.

#![deny(missing_docs)]

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use thiserror::Error;

/// Archive handling failures.
#[derive(Debug, Error)]
pub enum ArchiveError {
    /// The archive format is not supported.
    #[error("unsupported archive format: {0}")]
    Unsupported(String),
    /// Reading the archive failed.
    #[error("cannot read archive {path}: {source}")]
    Read {
        /// Archive path.
        path: String,
        /// Underlying I/O error.
        source: std::io::Error,
    },
    /// A zip-specific failure.
    #[error("zip error in {path}: {message}")]
    Zip {
        /// Archive path.
        path: String,
        /// Error message.
        message: String,
    },
    /// A tar-specific failure.
    #[error("tar error in {path}: {message}")]
    Tar {
        /// Archive path.
        path: String,
        /// Error message.
        message: String,
    },
    /// An entry path was unsafe (absolute or containing `..`).
    #[error("unsafe archive entry path: {0}")]
    UnsafeEntry(String),
    /// Too many entries or too much uncompressed data.
    #[error("archive extraction limit exceeded")]
    Limit,
    /// The caller cancelled extraction and should discard the destination.
    #[error("archive extraction cancelled")]
    Cancelled,
    /// An external extraction helper failed.
    #[error("archive helper failed for {path}: {message}")]
    Helper {
        /// Archive path.
        path: String,
        /// Helper message.
        message: String,
    },
}

/// Filename extensions accepted by archive detection and desktop file dialogs.
pub const ARCHIVE_EXTENSIONS: &[&str] = &[
    "zip", "jar", "apk", "tar", "tar.gz", "tgz", "tar.bz2", "tbz2", "tbz", "tar.xz", "txz",
    "tar.zst", "tzst", "7z", "rar", "cab", "iso", "deb", "rpm", "cpio", "lha", "lzh", "xar", "ar",
    "z", "lzma",
];

/// True when a path looks like an archive we can extract.
pub fn is_archive(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    ARCHIVE_EXTENSIONS.iter().any(|&ext| {
        lower
            .strip_suffix(ext)
            .is_some_and(|stem| stem.ends_with('.'))
    })
}

/// True when `path` needs an external helper instead of the built-in decoders.
pub fn needs_helper(path: &str) -> bool {
    is_archive(path) && detect(path).is_err()
}

enum Kind {
    Zip,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    Tar,
}

fn detect(path: &str) -> Result<Kind, ArchiveError> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".zip") || lower.ends_with(".jar") || lower.ends_with(".apk") {
        Ok(Kind::Zip)
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        Ok(Kind::TarGz)
    } else if lower.ends_with(".tar.bz2") || lower.ends_with(".tbz2") || lower.ends_with(".tbz") {
        Ok(Kind::TarBz2)
    } else if lower.ends_with(".tar.xz") || lower.ends_with(".txz") {
        Ok(Kind::TarXz)
    } else if lower.ends_with(".tar.zst") || lower.ends_with(".tzst") {
        Ok(Kind::TarZst)
    } else if lower.ends_with(".tar") {
        Ok(Kind::Tar)
    } else {
        Err(ArchiveError::Unsupported(path.to_owned()))
    }
}

/// Extract `archive` into `dest`, rejecting unsafe entry paths.
pub fn extract(archive: &Path, dest: &Path) -> Result<usize, ArchiveError> {
    extract_with_cancel(archive, dest, None)
}

/// Extract an archive, observing an optional cancellation flag during reads and helper calls.
///
/// On error the destination may contain partial output. The caller owns that directory.
pub fn extract_with_cancel(
    archive: &Path,
    dest: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<usize, ArchiveError> {
    check_cancelled(cancel)?;
    let result = extract_archive(archive, dest, cancel);
    check_cancelled(cancel)?;
    result
}

fn check_cancelled(cancel: Option<&AtomicBool>) -> Result<(), ArchiveError> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(ArchiveError::Cancelled);
    }
    Ok(())
}

struct CancellableInput<'a, R> {
    inner: R,
    cancel: Option<&'a AtomicBool>,
}

impl<'a, R> CancellableInput<'a, R> {
    fn new(inner: R, cancel: Option<&'a AtomicBool>) -> Self {
        Self { inner, cancel }
    }
}

impl<R: Read> Read for CancellableInput<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        check_cancelled(self.cancel).map_err(io::Error::other)?;
        self.inner.read(buffer)
    }
}

impl<R: Seek> Seek for CancellableInput<'_, R> {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        check_cancelled(self.cancel).map_err(io::Error::other)?;
        self.inner.seek(from)
    }
}

fn extract_archive(
    archive: &Path,
    dest: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<usize, ArchiveError> {
    let path = archive.to_string_lossy().into_owned();
    require_empty_directory(dest)?;
    let kind = match detect(&path) {
        Ok(kind) => kind,
        Err(_) if is_archive(&path) => return extract_with_helper(archive, dest, &path, cancel),
        Err(err) => return Err(err),
    };
    let file = File::open(archive).map_err(|source| ArchiveError::Read {
        path: path.clone(),
        source,
    })?;
    let input = CancellableInput::new(file, cancel);
    match kind {
        Kind::Zip => extract_zip(input, dest, &path, cancel),
        Kind::Tar => extract_tar(input, dest, &path, cancel),
        Kind::TarGz => extract_tar(
            flate2::read::MultiGzDecoder::new(input),
            dest,
            &path,
            cancel,
        ),
        Kind::TarBz2 => extract_tar(bzip2::read::MultiBzDecoder::new(input), dest, &path, cancel),
        Kind::TarXz => extract_tar(
            xz2::read::XzDecoder::new_multi_decoder(input),
            dest,
            &path,
            cancel,
        ),
        Kind::TarZst => {
            let decoder =
                zstd::stream::read::Decoder::new(input).map_err(|source| ArchiveError::Read {
                    path: path.clone(),
                    source,
                })?;
            extract_tar(decoder, dest, &path, cancel)
        }
    }
}

const MAX_ENTRIES: usize = 200_000;
const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_LISTING_BYTES: u64 = 64 * 1024 * 1024;
const HELPER_TIMEOUT: Duration = Duration::from_secs(180);
const HELPER_POLL_INTERVAL: Duration = Duration::from_millis(30);

struct Budget {
    entries_left: usize,
    bytes_left: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            entries_left: MAX_ENTRIES,
            bytes_left: MAX_BYTES,
        }
    }
}

impl Budget {
    fn entry(&mut self, size: u64) -> Result<(), ArchiveError> {
        if self.entries_left == 0 || size > self.bytes_left {
            return Err(ArchiveError::Limit);
        }
        self.entries_left -= 1;
        Ok(())
    }
}

fn safe_relative(name: &str) -> Result<PathBuf, ArchiveError> {
    let unsafe_entry = || ArchiveError::UnsafeEntry(name.to_owned());
    if name.starts_with(['/', '\\']) || name.chars().any(char::is_control) {
        return Err(unsafe_entry());
    }
    let mut result = PathBuf::new();
    let mut depth = 0;
    for part in name
        .split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != ".")
    {
        depth += 1;
        let stem = part
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        let device = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
        if depth > 128
            || part == ".."
            || part.ends_with([' ', '.'])
            || device
            || part.contains([':', '<', '>', '"', '|', '?', '*'])
        {
            return Err(unsafe_entry());
        }
        result.push(part);
    }
    Ok(result)
}

fn require_empty_directory(dest: &Path) -> Result<(), ArchiveError> {
    let label = dest.to_string_lossy();
    std::fs::create_dir_all(dest).map_err(|source| ArchiveError::Read {
        path: label.to_string(),
        source,
    })?;
    let meta = std::fs::symlink_metadata(dest).map_err(|source| ArchiveError::Read {
        path: label.to_string(),
        source,
    })?;
    if is_link(&meta)
        || !meta.is_dir()
        || std::fs::read_dir(dest)
            .map_err(|source| ArchiveError::Read {
                path: label.to_string(),
                source,
            })?
            .next()
            .is_some()
    {
        return Err(ArchiveError::UnsafeEntry(label.to_string()));
    }
    Ok(())
}

fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.file_type().is_symlink()
}

fn extract_with_helper(
    archive: &Path,
    dest: &Path,
    label: &str,
    cancel: Option<&AtomicBool>,
) -> Result<usize, ArchiveError> {
    let fail = |message: String| ArchiveError::Helper {
        path: label.to_owned(),
        message,
    };
    let helper = find_7zip().ok_or_else(|| {
        fail("no 7-Zip executable found (install 7-Zip or set CCMP_7ZIP)".to_owned())
    })?;
    // Preflight and extraction must use the same bytes, even if the original is replaced.
    let suffix = archive
        .extension()
        .and_then(|s| s.to_str())
        .map_or(String::new(), |s| format!(".{s}"));
    let mut snapshot = tempfile::Builder::new()
        .prefix("ccmp-helper-")
        .suffix(&suffix)
        .tempfile()
        .map_err(|e| fail(e.to_string()))?;
    let file = File::open(archive).map_err(|e| fail(e.to_string()))?;
    if !file.metadata().map_err(|e| fail(e.to_string()))?.is_file() {
        return Err(fail("not a regular archive file".into()));
    }
    let copied = if cancel.is_some() {
        let input = BufReader::with_capacity(64 * 1024, CancellableInput::new(file, cancel));
        io::copy(&mut input.take(MAX_BYTES + 1), &mut snapshot)
    } else {
        io::copy(&mut file.take(MAX_BYTES + 1), &mut snapshot)
    };
    if copied.map_err(|e| fail(e.to_string()))? > MAX_BYTES {
        return Err(ArchiveError::Limit);
    }
    let snapshot = snapshot.into_temp_path();

    let mut listing = Command::new(&helper);
    listing
        .args(["l", "-ba", "-slt", "-sccUTF-8", "-p-", "--"])
        .arg(&snapshot);
    let bytes = run_helper(
        listing,
        label,
        cancel,
        HELPER_TIMEOUT,
        Some(MAX_LISTING_BYTES),
    )?;
    let expected = parse_helper_manifest(
        std::str::from_utf8(&bytes).map_err(|e| fail(e.to_string()))?,
        cancel,
    )
    .map_err(fail)?;

    let mut unpack = Command::new(&helper);
    unpack
        .args(["x", "-y", "-bd", "-bso0", "-bsp0", "-p-"])
        .arg(format!("-o{}", dest.display()))
        .arg("--")
        .arg(&snapshot);
    run_helper(unpack, label, cancel, HELPER_TIMEOUT, None)?;
    verify_helper_output(dest, expected, cancel).map_err(fail)
}

fn run_helper(
    mut command: Command,
    label: &str,
    cancel: Option<&AtomicBool>,
    timeout: Duration,
    output_limit: Option<u64>,
) -> Result<Vec<u8>, ArchiveError> {
    use std::process::Stdio;
    use std::sync::mpsc::{self, RecvTimeoutError};

    let fail = |message: String| ArchiveError::Helper {
        path: label.to_owned(),
        message,
    };
    let operation = if output_limit.is_some() {
        "archive listing"
    } else {
        "extraction"
    };
    check_cancelled(cancel)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(if output_limit.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| fail(e.to_string()))?;

    let deadline = Instant::now() + timeout;
    let wait_step = || {
        check_cancelled(cancel)?;
        deadline
            .checked_duration_since(Instant::now())
            .map(|duration| duration.min(HELPER_POLL_INTERVAL))
            .ok_or_else(|| fail(format!("{operation} timed out")))
    };
    let result = (|| {
        let bytes = if let Some(limit) = output_limit {
            // Drain stdout while the caller remains able to cancel or time out.
            let stdout = child.stdout.take().expect("piped stdout");
            let (send, receive) = mpsc::sync_channel(1);
            let _reader = std::thread::Builder::new()
                .name("archive-listing".into())
                .spawn(move || {
                    let mut bytes = Vec::new();
                    let read = stdout
                        .take(limit + 1)
                        .read_to_end(&mut bytes)
                        .map(|_| bytes);
                    let _ = send.send(read);
                })
                .map_err(|e| fail(e.to_string()))?;
            let bytes = loop {
                match receive.recv_timeout(wait_step()?) {
                    Ok(read) => break read.map_err(|e| fail(e.to_string()))?,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err(fail("archive listing reader stopped".into()));
                    }
                }
            };
            if bytes.len() as u64 > limit {
                return Err(ArchiveError::Limit);
            }
            bytes
        } else {
            Vec::new()
        };

        loop {
            let delay = wait_step()?;
            if let Some(status) = child.try_wait().map_err(|e| fail(e.to_string()))? {
                if !status.success() {
                    return Err(fail(format!("{operation} exited with {status}")));
                }
                return Ok(bytes);
            }
            std::thread::sleep(delay);
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

fn parse_helper_manifest(
    manifest: &str,
    cancel: Option<&AtomicBool>,
) -> Result<std::collections::HashMap<PathBuf, u64>, String> {
    let normalized = manifest.replace("\r\n", "\n");
    let mut files = std::collections::HashMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut budget = Budget::default();
    for entry in normalized
        .split("\n\n")
        .filter(|entry| !entry.trim().is_empty())
    {
        check_cancelled(cancel).map_err(|err| err.to_string())?;
        let mut fields = std::collections::HashMap::new();
        for line in entry.lines().filter(|line| !line.is_empty()) {
            let (key, value) = line.split_once(" = ").ok_or("ambiguous archive manifest")?;
            if fields.insert(key, value).is_some() {
                return Err("ambiguous archive manifest".into());
            }
            if !value.is_empty()
                && (key.contains("Link") || key.contains("Stream") || key.contains("Reparse"))
            {
                return Err("archive contains a link or special entry".into());
            }
        }
        let path = safe_relative(fields.get("Path").ok_or("archive entry has no path")?)
            .map_err(|e| e.to_string())?;
        let attributes = fields.get("Attributes").copied().unwrap_or("");
        if fields.get("Encrypted") == Some(&"+") {
            return Err(format!("archive member is encrypted: {}", path.display()));
        }
        if attributes.split_whitespace().any(|part| matches!(part.as_bytes(), [b'l' | b'b' | b'c' | b'p' | b's', ..] if part.len() >= 10)) {
            return Err("archive contains a special entry".into());
        }
        let directory = fields.get("Folder") == Some(&"+") || attributes.starts_with('D');
        let size = fields
            .get("Size")
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or("archive entry size is unknown")?;
        budget.entry(size).map_err(|e| e.to_string())?;
        budget.bytes_left -= size;
        if path.as_os_str().is_empty() && !directory {
            return Err("archive entry has no path".into());
        }
        if !seen.insert(path.to_string_lossy().to_lowercase()) {
            return Err("archive contains ambiguous paths".into());
        }
        if !directory {
            files.insert(path, size);
        }
    }
    Ok(files)
}

fn verify_helper_output(
    dest: &Path,
    mut expected: std::collections::HashMap<PathBuf, u64>,
    cancel: Option<&AtomicBool>,
) -> Result<usize, String> {
    let count = expected.len();
    let mut directories = vec![dest.to_owned()];
    let mut entries_left = MAX_ENTRIES;
    while let Some(dir) = directories.pop() {
        check_cancelled(cancel).map_err(|err| err.to_string())?;
        for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
            check_cancelled(cancel).map_err(|err| err.to_string())?;
            let entry = entry.map_err(|e| e.to_string())?;
            entries_left = entries_left
                .checked_sub(1)
                .ok_or("archive entry limit exceeded")?;
            let meta = entry.metadata().map_err(|e| e.to_string())?;
            if is_link(&meta) {
                return Err("extracted link or reparse point".into());
            }
            if meta.is_dir() {
                directories.push(entry.path());
            } else {
                let path = entry.path();
                let relative = path.strip_prefix(dest).map_err(|e| e.to_string())?;
                if !meta.is_file() || expected.remove(relative) != Some(meta.len()) {
                    return Err(format!(
                        "unexpected extracted entry: {}",
                        relative.display()
                    ));
                }
            }
        }
    }
    if !expected.is_empty() {
        return Err("archive is missing extracted entries".into());
    }
    Ok(count)
}

fn write_member(
    reader: &mut impl Read,
    target: &Path,
    budget: &mut Budget,
    cancel: Option<&AtomicBool>,
) -> Result<(), ArchiveError> {
    let error = |source| ArchiveError::Read {
        path: target.display().to_string(),
        source,
    };
    let parent = target
        .parent()
        .ok_or_else(|| ArchiveError::UnsafeEntry(target.display().to_string()))?;
    std::fs::create_dir_all(parent).map_err(error)?;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(error)?;
    let mut reader = CancellableInput::new(reader, cancel);
    let copied =
        io::copy(&mut reader.by_ref().take(budget.bytes_left), &mut file).map_err(error)?;
    budget.bytes_left -= copied;
    if budget.bytes_left == 0 && reader.read(&mut [0]).map_err(error)? != 0 {
        return Err(ArchiveError::Limit);
    }
    Ok(())
}

fn find_7zip() -> Option<PathBuf> {
    if let Some(value) = std::env::var_os("CCMP_7ZIP") {
        let path = PathBuf::from(value);
        if path.is_file() {
            return Some(path);
        }
    }
    for name in ["7z", "7zz", "7za"] {
        if let Some(path) = which(name) {
            return Some(path);
        }
    }
    [
        r"C:\Program Files\7-Zip\7z.exe",
        r"D:\Program Files\7-Zip\7z.exe",
        "/opt/homebrew/bin/7z",
        "/usr/local/bin/7z",
        "/usr/bin/7z",
        "/usr/bin/7zz",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|path| path.is_file())
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).find_map(|dir| {
        let candidate = dir.join(if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_owned()
        });
        candidate.is_file().then_some(candidate)
    })
}

fn extract_zip<R: Read + Seek>(
    reader: R,
    dest: &Path,
    label: &str,
    cancel: Option<&AtomicBool>,
) -> Result<usize, ArchiveError> {
    let error = |err: zip::result::ZipError| ArchiveError::Zip {
        path: label.to_owned(),
        message: err.to_string(),
    };
    let mut zip = zip::ZipArchive::new(reader).map_err(error)?;
    if zip.len() > MAX_ENTRIES {
        return Err(ArchiveError::Limit);
    }
    let mut budget = Budget::default();
    let mut count = 0;
    for index in 0..zip.len() {
        check_cancelled(cancel)?;
        let mut entry = zip.by_index(index).map_err(error)?;
        budget.entry(entry.size())?;
        let path = safe_relative(&entry.name().map_err(error)?)?;
        let target = dest.join(&path);
        if entry.is_dir() {
            std::fs::create_dir_all(&target).map_err(|source| ArchiveError::Read {
                path: target.display().to_string(),
                source,
            })?;
        } else if !entry.is_symlink() {
            if path.as_os_str().is_empty() {
                return Err(ArchiveError::UnsafeEntry("empty ZIP entry".into()));
            }
            write_member(&mut entry, &target, &mut budget, cancel)?;
            count += 1;
        }
    }
    Ok(count)
}

fn extract_tar<R: Read>(
    reader: R,
    dest: &Path,
    label: &str,
    cancel: Option<&AtomicBool>,
) -> Result<usize, ArchiveError> {
    extract_tar_with_budget(reader, dest, label, Budget::default(), cancel)
}

fn extract_tar_with_budget<R: Read>(
    reader: R,
    dest: &Path,
    label: &str,
    mut budget: Budget,
    cancel: Option<&AtomicBool>,
) -> Result<usize, ArchiveError> {
    let mut archive = tar::Archive::new(CancellableInput::new(reader, cancel));
    let error = |err: std::io::Error| ArchiveError::Tar {
        path: label.to_owned(),
        message: err.to_string(),
    };
    let mut count = 0;
    for entry in archive.entries().map_err(error)? {
        check_cancelled(cancel)?;
        let mut entry = entry.map_err(error)?;
        budget.entry(entry.size())?;
        let kind = entry.header().entry_type();
        let path = safe_relative(
            std::str::from_utf8(&entry.path_bytes())
                .map_err(|_| ArchiveError::UnsafeEntry("non-UTF-8 TAR path".into()))?,
        )?;
        let target = dest.join(&path);
        if kind.is_dir() {
            std::fs::create_dir_all(&target).map_err(|source| ArchiveError::Read {
                path: target.display().to_string(),
                source,
            })?;
        } else if kind.is_file() {
            if path.as_os_str().is_empty() {
                return Err(ArchiveError::UnsafeEntry("empty TAR entry".into()));
            }
            write_member(&mut entry, &target, &mut budget, cancel)?;
            count += 1;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_extensions_match_archive_detection() {
        for ext in ARCHIVE_EXTENSIONS {
            assert!(is_archive(&format!("测试.{}", ext.to_ascii_uppercase())));
            assert!(is_archive(&format!(".{ext}")));
        }
        for other in [
            "zip",
            "archivezip",
            "file.zip.tmp",
            "data.gz",
            "file.tar.bz",
        ] {
            assert!(!is_archive(other), "{other}");
        }
    }

    fn tar_bytes(name: &str, contents: &[u8]) -> Vec<u8> {
        let mut header = tar::Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(contents.len() as u64);
        // Use the raw entry field so this fixture also works on Windows,
        // where the public path setter rejects unsafe names before encoding.
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_cksum();
        let mut writer = tar::Builder::new(Vec::new());
        writer.append(&header, contents).unwrap();
        writer.into_inner().unwrap()
    }

    #[test]
    fn reads_all_compression_streams_in_one_tar_archive() {
        use std::io::Write;

        let mut tar = tar::Builder::new(Vec::new());
        for (name, data) in [("first.txt", &b"left"[..]), ("second.txt", &b"right"[..])] {
            let mut header = tar::Header::new_ustar();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            tar.append_data(&mut header, name, data).unwrap();
        }
        let tar = tar.into_inner().unwrap();
        let tmp = tempfile::tempdir().unwrap();
        for extension in ["tgz", "tbz2", "txz"] {
            for split in [1024, 1538] {
                // between entries and inside the second file
                let archive = tmp.path().join(format!("{split}.{extension}"));
                let dest = tmp.path().join(format!("{extension}-{split}"));
                let mut file = File::create(&archive).unwrap();
                for block in [&tar[..split], &tar[split..]] {
                    match extension {
                        "tgz" => {
                            let mut writer =
                                flate2::write::GzEncoder::new(&mut file, Default::default());
                            writer.write_all(block).unwrap();
                            writer.finish().unwrap();
                        }
                        "tbz2" => {
                            let mut writer =
                                bzip2::write::BzEncoder::new(&mut file, Default::default());
                            writer.write_all(block).unwrap();
                            writer.finish().unwrap();
                        }
                        "txz" => {
                            let mut writer = xz2::write::XzEncoder::new(&mut file, 1);
                            writer.write_all(block).unwrap();
                            writer.finish().unwrap();
                        }
                        _ => unreachable!(),
                    }
                }
                drop(file);
                assert_eq!(
                    extract(&archive, &dest).unwrap(),
                    2,
                    "{extension}, split={split}"
                );
                assert_eq!(std::fs::read(dest.join("first.txt")).unwrap(), b"left");
                assert_eq!(std::fs::read(dest.join("second.txt")).unwrap(), b"right");
            }
        }
    }

    #[test]
    fn drive_relative_and_special_members_never_reach_the_destination() {
        let tmp = tempfile::tempdir().unwrap();
        for name in [
            "C:escape.txt",
            "../escape.txt",
            "/root.txt",
            "dir\\..\\bad.txt",
            "dir/CON.txt",
            "dir/file:stream",
            "dir/name. ",
        ] {
            let bytes = tar_bytes(name, b"example");
            assert!(
                matches!(
                    extract_tar(&bytes[..], tmp.path(), "fixture", None),
                    Err(ArchiveError::UnsafeEntry(_))
                ),
                "{name}"
            );
        }
        assert!(std::fs::read_dir(tmp.path()).unwrap().next().is_none());
        assert!(parse_helper_manifest("Path = C:escape.txt\nSize = 1\n", None).is_err());
        assert!(
            parse_helper_manifest("Path = link\nSize = 0\nSymbolic Link = ../escape\n", None)
                .is_err()
        );
    }

    #[test]
    fn archive_limits_stop_before_writing_an_oversized_member() {
        let tmp = tempfile::tempdir().unwrap();
        let bytes = tar_bytes("safe.txt", b"example");
        for budget in [
            Budget {
                entries_left: 0,
                bytes_left: 50,
            },
            Budget {
                entries_left: 10,
                bytes_left: 3,
            },
        ] {
            assert!(matches!(
                extract_tar_with_budget(&bytes[..], tmp.path(), "fixture", budget, None),
                Err(ArchiveError::Limit)
            ));
            assert!(!tmp.path().join("safe.txt").exists());
        }
    }

    #[test]
    fn one_extraction_budget_spans_all_gzip_streams() {
        use std::io::Write;

        let first = tar_bytes("first.txt", b"1234");
        let second = tar_bytes("second.txt", b"56789");
        let mut compressed = Vec::new();
        // Combine the entries into a single TAR, keeping its end marker only at the end.
        for block in [&first[..1024], &second] {
            let mut member = flate2::write::GzEncoder::new(&mut compressed, Default::default());
            member.write_all(block).unwrap();
            member.finish().unwrap();
        }
        for (entries_left, bytes_left, complete) in [(2, 9, true), (1, 9, false), (2, 8, false)] {
            let dest = tempfile::tempdir().unwrap();
            let input = flate2::read::MultiGzDecoder::new(compressed.as_slice());
            let result = extract_tar_with_budget(
                input,
                dest.path(),
                "fixture",
                Budget {
                    entries_left,
                    bytes_left,
                },
                None,
            );
            assert_eq!(
                std::fs::read(dest.path().join("first.txt")).unwrap(),
                b"1234"
            );
            if complete {
                assert_eq!(result.unwrap(), 2);
                assert_eq!(
                    std::fs::read(dest.path().join("second.txt")).unwrap(),
                    b"56789"
                );
            } else {
                assert!(matches!(result, Err(ArchiveError::Limit)));
                assert!(!dest.path().join("second.txt").exists());
            }
        }
    }

    #[test]
    fn cancellation_is_observed_inside_a_tar_member() {
        use std::io::Cursor;

        struct CancelDuringMember<'a> {
            bytes: Cursor<Vec<u8>>,
            cancel: &'a AtomicBool,
        }

        impl Read for CancelDuringMember<'_> {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                let chunk = buffer.len().min(4096);
                let count = self.bytes.read(&mut buffer[..chunk])?;
                if self.bytes.position() > 512 {
                    self.cancel.store(true, Ordering::Relaxed);
                }
                Ok(count)
            }
        }

        let temp = tempfile::tempdir().unwrap();
        let payload = [1; 64 * 1024];
        let cancel = AtomicBool::new(false);
        let input = CancelDuringMember {
            bytes: Cursor::new(tar_bytes("member.txt", &payload)),
            cancel: &cancel,
        };
        let result = extract_tar(input, temp.path(), "fixture", Some(&cancel));
        assert!(cancel.load(Ordering::Relaxed));
        assert!(result.is_err(), "extraction finished after cancellation");
        let written = std::fs::metadata(temp.path().join("member.txt"))
            .unwrap()
            .len();
        assert!(written > 0 && written < payload.len() as u64);
    }

    #[test]
    fn a_cancelled_archive_does_not_create_the_destination() {
        let temp = tempfile::tempdir().unwrap();
        let dest = temp.path().join("out");
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            extract_with_cancel(&temp.path().join("input.zip"), &dest, Some(&cancel)),
            Err(ArchiveError::Cancelled)
        ));
        assert!(!dest.exists());
    }

    fn helper_fixture_command(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--ignored",
                "--exact",
                "tests::helper_fixture_child",
                "--nocapture",
            ])
            .env("CCMP_ARCHIVE_TEST_HELPER_MODE", mode);
        command
    }

    #[test]
    #[ignore = "subprocess fixture for the helper tests"]
    fn helper_fixture_child() {
        use std::io::Write;

        match std::env::var("CCMP_ARCHIVE_TEST_HELPER_MODE").as_deref() {
            Ok("wait") => {
                println!("Path = example.txt");
                io::stdout().flush().unwrap();
                if let Some(ready) = std::env::var_os("CCMP_ARCHIVE_TEST_HELPER_READY") {
                    std::fs::write(ready, b"started").unwrap();
                }
                std::thread::sleep(Duration::from_secs(20));
            }
            Ok("overflow") => {
                let _ = io::stdout().write_all(&[b'x'; 8192]);
            }
            _ => {}
        }
    }

    #[test]
    fn stalled_helper_listing_and_extraction_time_out() {
        let start = Instant::now();
        for (limit, expected) in [
            (Some(16 * 1024), "archive listing timed out"),
            (None, "extraction timed out"),
        ] {
            let result = run_helper(
                helper_fixture_command("wait"),
                "fixture",
                None,
                Duration::from_millis(250),
                limit,
            );
            assert!(matches!(
                result,
                Err(ArchiveError::Helper { message, .. }) if message == expected
            ));
        }
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn oversized_helper_output_is_rejected() {
        assert!(matches!(
            run_helper(
                helper_fixture_command("overflow"),
                "fixture",
                None,
                Duration::from_secs(5),
                Some(1024),
            ),
            Err(ArchiveError::Limit)
        ));
    }

    #[test]
    fn a_running_helper_can_be_cancelled() {
        let temp = tempfile::tempdir().unwrap();
        let marker = temp.path().join("ready");
        let mut command = helper_fixture_command("wait");
        command.env("CCMP_ARCHIVE_TEST_HELPER_READY", &marker);
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| {
                let deadline = Instant::now() + Duration::from_secs(5);
                while Instant::now() < deadline && !marker.is_file() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                if marker.is_file() {
                    cancel.store(true, Ordering::Relaxed);
                }
            });
            let result = run_helper(
                command,
                "fixture",
                Some(&cancel),
                Duration::from_secs(6),
                Some(16 * 1024),
            );
            waiter.join().unwrap();
            assert!(marker.is_file(), "the helper did not start");
            assert!(matches!(result, Err(ArchiveError::Cancelled)));
        });
    }

    #[test]
    fn detects_supported_archives() {
        assert!(is_archive("a.zip"));
        assert!(is_archive("A.TAR.GZ"));
        assert!(is_archive("pkg.tar.zst"));
        assert!(!is_archive("a.txt"));
    }

    #[test]
    fn detects_archives_and_helper_formats() {
        assert!(is_archive("a.zip"));
        assert!(is_archive("a.7z"));
        assert!(is_archive("a.rar"));
        assert!(!is_archive("a.txt"));
        assert!(needs_helper("a.7z"));
        assert!(!needs_helper("a.zip"));
        assert!(!needs_helper("a.txt"));
    }

    #[test]
    fn extracts_7z_with_helper_when_available() {
        let Some(helper) = find_7zip() else {
            return;
        };
        let temp = tempfile::tempdir().expect("tempdir");
        let source = temp.path().join("src");
        std::fs::create_dir_all(source.join("sub")).expect("mkdir");
        std::fs::write(source.join("a.txt"), b"alpha\n").expect("write");
        std::fs::write(source.join("sub/b.txt"), b"beta\n").expect("write");
        let archive = temp.path().join("sample.7z");
        let status = Command::new(&helper)
            .current_dir(&source)
            .arg("a")
            .arg("-bd")
            .arg("-bso0")
            .arg(&archive)
            .arg("a.txt")
            .arg("sub")
            .status()
            .expect("7z add");
        assert!(status.success(), "7z could not create the test archive");
        let out = temp.path().join("out");
        assert_eq!(extract(&archive, &out).expect("extract 7z"), 2);
        assert_eq!(
            std::fs::read_to_string(out.join("sub/b.txt")).expect("read"),
            "beta\n"
        );
    }

    #[test]
    fn extracts_zip_and_tar() {
        let temp = tempfile::tempdir().expect("tempdir");
        let source = temp.path().join("src");
        std::fs::create_dir_all(source.join("sub")).expect("mkdir");
        std::fs::write(source.join("a.txt"), b"alpha\n").expect("write");
        std::fs::write(source.join("sub/b.txt"), b"beta\n").expect("write");

        let zip_path = temp.path().join("sample.zip");
        {
            let file = File::create(&zip_path).expect("zip file");
            let mut zip = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            zip.add_directory("sub", options).expect("dir");
            zip.start_file("a.txt", options).expect("entry");
            std::io::Write::write_all(&mut zip, b"alpha\n").expect("write");
            zip.start_file("sub/b.txt", options).expect("entry");
            std::io::Write::write_all(&mut zip, b"beta\n").expect("write");
            zip.finish().expect("finish");
        }
        let zip_out = temp.path().join("zip-out");
        assert_eq!(extract(&zip_path, &zip_out).expect("extract zip"), 2);
        assert_eq!(
            std::fs::read_to_string(zip_out.join("sub/b.txt")).expect("read"),
            "beta\n"
        );

        let tar_path = temp.path().join("sample.tar.gz");
        {
            let file = File::create(&tar_path).expect("tar file");
            let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
            let mut tar = tar::Builder::new(encoder);
            tar.append_dir_all(".", &source).expect("append");
            tar.into_inner().expect("finish").finish().expect("gz");
        }
        let tar_out = temp.path().join("tar-out");
        assert!(extract(&tar_path, &tar_out).expect("extract tar") >= 2);
        assert_eq!(
            std::fs::read_to_string(tar_out.join("a.txt")).expect("read"),
            "alpha\n"
        );
    }
}
