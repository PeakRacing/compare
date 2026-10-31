//! Read-only archive extraction for CodeComparison.
//!
//! Built-in support: zip (deflate/bzip2/zstd) and tar (none/gz/bz2/xz/zstd).
//! Archives are always read-only; comparisons extract them to a temporary
//! directory and scan that directory.

#![deny(missing_docs)]

use std::fs::File;
use std::io::Read;
use std::path::Path;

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
}

/// True when a path looks like an archive we can extract.
pub fn is_archive(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        ".zip", ".jar", ".apk", ".tar", ".tar.gz", ".tgz", ".tar.bz2", ".tbz2", ".tbz", ".tar.xz",
        ".txz", ".tar.zst", ".tzst",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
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
    let kind = detect(&path)?;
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
