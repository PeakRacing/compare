//! Read-only archive extraction for CodeComparison.
//!
//! Built-in support: zip (deflate/bzip2/zstd) and tar (none/gz/bz2/xz/zstd).
//! Formats that need an external helper (7z, rar, cab, iso, deb, rpm, cpio,
//! lha, xar, ar, z, lzma) are delegated to a 7-Zip executable when one is
//! available on the machine. Archives are always read-only; comparisons
//! extract them to a temporary directory and scan that directory.

#![deny(missing_docs)]

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    /// An external extraction helper failed.
    #[error("archive helper failed for {path}: {message}")]
    Helper {
        /// Archive path.
        path: String,
        /// Helper message.
        message: String,
    },
}

/// True when a path looks like an archive we can extract.
pub fn is_archive(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".zip", ".jar", ".apk", ".tar", ".tar.gz", ".tgz", ".tar.bz2", ".tbz2", ".tbz", ".tar.xz",
        ".txz", ".tar.zst", ".tzst", ".7z", ".rar", ".cab", ".iso", ".deb", ".rpm", ".cpio",
        ".lha", ".lzh", ".xar", ".ar", ".z", ".lzma",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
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
    let path = archive.to_string_lossy().into_owned();
    let kind = match detect(&path) {
        Ok(kind) => kind,
        Err(err) => {
            if is_archive(&path) {
                return extract_with_helper(archive, dest, &path);
            }
            return Err(err);
        }
    };
    std::fs::create_dir_all(dest).map_err(|source| ArchiveError::Read {
        path: path.clone(),
        source,
    })?;
    match kind {
        Kind::Zip => extract_zip(archive, dest, &path),
        Kind::Tar => {
            let file = File::open(archive).map_err(|source| ArchiveError::Read {
                path: path.clone(),
                source,
            })?;
            extract_tar(file, dest, &path)
        }
        Kind::TarGz => {
            let file = File::open(archive).map_err(|source| ArchiveError::Read {
                path: path.clone(),
                source,
            })?;
            extract_tar(flate2::read::GzDecoder::new(file), dest, &path)
        }
        Kind::TarBz2 => {
            let file = File::open(archive).map_err(|source| ArchiveError::Read {
                path: path.clone(),
                source,
            })?;
            extract_tar(bzip2::read::BzDecoder::new(file), dest, &path)
        }
        Kind::TarXz => {
            let file = File::open(archive).map_err(|source| ArchiveError::Read {
                path: path.clone(),
                source,
            })?;
            extract_tar(xz2::read::XzDecoder::new(file), dest, &path)
        }
        Kind::TarZst => {
            let file = File::open(archive).map_err(|source| ArchiveError::Read {
                path: path.clone(),
                source,
            })?;
            let decoder =
                zstd::stream::read::Decoder::new(file).map_err(|source| ArchiveError::Read {
                    path: path.clone(),
                    source,
                })?;
            extract_tar(decoder, dest, &path)
        }
    }
}

fn extract_with_helper(archive: &Path, dest: &Path, label: &str) -> Result<usize, ArchiveError> {
    let helper = find_7zip().ok_or_else(|| ArchiveError::Helper {
        path: label.to_owned(),
        message: "no 7-Zip executable found (install 7-Zip or set CCMP_7ZIP)".to_owned(),
    })?;
    std::fs::create_dir_all(dest).map_err(|source| ArchiveError::Read {
        path: label.to_owned(),
        source,
    })?;
    let output = Command::new(&helper)
        .arg("x")
        .arg("-y")
        .arg("-bd")
        .arg("-bso0")
        .arg("-bsp0")
        .arg(format!("-o{}", dest.display()))
        .arg(archive)
        .output()
        .map_err(|err| ArchiveError::Helper {
            path: label.to_owned(),
            message: format!("cannot run {}: {err}", helper.display()),
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if stderr.trim().is_empty() {
            stdout.trim().to_owned()
        } else {
            stderr.trim().to_owned()
        };
        return Err(ArchiveError::Helper {
            path: label.to_owned(),
            message: detail,
        });
    }
    Ok(count_files(dest))
}

fn count_files(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => count_files(&entry.path()),
            Ok(_) => 1,
            Err(_) => 0,
        })
        .sum()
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

fn extract_zip(archive: &Path, dest: &Path, label: &str) -> Result<usize, ArchiveError> {
    let file = File::open(archive).map_err(|source| ArchiveError::Read {
        path: label.to_owned(),
        source,
    })?;
    let mut zip = zip::ZipArchive::new(file).map_err(|err| ArchiveError::Zip {
        path: label.to_owned(),
        message: err.to_string(),
    })?;
    let mut count = 0;
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).map_err(|err| ArchiveError::Zip {
            path: label.to_owned(),
            message: err.to_string(),
        })?;
        let Some(relative) = entry.enclosed_name() else {
            let name = entry
                .name()
                .map(|name| name.into_owned())
                .unwrap_or_else(|_| "<invalid>".to_owned());
            return Err(ArchiveError::UnsafeEntry(name));
        };
        let target = dest.join(relative);
        if entry.is_dir() {
            std::fs::create_dir_all(&target).map_err(|source| ArchiveError::Read {
                path: target.to_string_lossy().into_owned(),
                source,
            })?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|source| ArchiveError::Read {
                path: parent.to_string_lossy().into_owned(),
                source,
            })?;
        }
        let mut output = File::create(&target).map_err(|source| ArchiveError::Read {
            path: target.to_string_lossy().into_owned(),
            source,
        })?;
        std::io::copy(&mut entry, &mut output).map_err(|source| ArchiveError::Read {
            path: target.to_string_lossy().into_owned(),
            source,
        })?;
        count += 1;
    }
    Ok(count)
}

fn extract_tar<R: Read>(reader: R, dest: &Path, label: &str) -> Result<usize, ArchiveError> {
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|err| ArchiveError::Tar {
        path: label.to_owned(),
        message: err.to_string(),
    })?;
    let mut count = 0;
    for entry in entries {
        let mut entry = entry.map_err(|err| ArchiveError::Tar {
            path: label.to_owned(),
            message: err.to_string(),
        })?;
        let header = entry.header();
        let kind = header.entry_type();
        if !(kind.is_file() || kind.is_dir()) {
            // Symlinks, hard links and devices are skipped for safety.
            continue;
        }
        let relative = entry.path().map_err(|err| ArchiveError::Tar {
            path: label.to_owned(),
            message: err.to_string(),
        })?;
        if relative.components().any(|part| {
            matches!(
                part,
                std::path::Component::ParentDir | std::path::Component::RootDir
            )
        }) {
            return Err(ArchiveError::UnsafeEntry(
                relative.to_string_lossy().into_owned(),
            ));
        }
        let target = dest.join(&relative);
        if kind.is_dir() {
            std::fs::create_dir_all(&target).map_err(|source| ArchiveError::Read {
                path: target.to_string_lossy().into_owned(),
                source,
            })?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|source| ArchiveError::Read {
                path: parent.to_string_lossy().into_owned(),
                source,
            })?;
        }
        entry.unpack(&target).map_err(|source| ArchiveError::Read {
            path: target.to_string_lossy().into_owned(),
            source,
        })?;
        count += 1;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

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
