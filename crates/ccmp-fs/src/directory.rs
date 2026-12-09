use std::{ffi::OsString, fs, io, path::Path};

use super::{EntryInfo, EntryKind, entry_info, is_link};

pub(super) struct ListedEntry {
    pub name: OsString,
    pub info: io::Result<EntryInfo>,
}

fn check_directory(metadata: &fs::Metadata) -> io::Result<()> {
    if metadata.is_dir() && !is_link(metadata) {
        Ok(())
    } else {
        Err(io::Error::other("entry is no longer a regular directory"))
    }
}

fn read_std(path: &Path, descendant: bool) -> io::Result<fs::ReadDir> {
    if descendant {
        check_directory(&fs::symlink_metadata(path)?)?;
    }
    fs::read_dir(path)
}

fn from_std(entry: io::Result<fs::DirEntry>) -> io::Result<ListedEntry> {
    let entry = entry?;
    let info = entry.metadata().map(|meta| {
        let kind = if is_link(&meta) {
            EntryKind::Symlink
        } else if meta.is_dir() {
            EntryKind::Directory
        } else if meta.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        entry_info(&meta, kind, None)
    });
    Ok(ListedEntry {
        name: entry.file_name(),
        info,
    })
}

#[cfg(not(windows))]
pub(super) type DirectoryBuffer = ();

#[cfg(not(windows))]
pub(super) fn read_dir<'a>(
    path: &Path,
    descendant: bool,
    _buffer: &'a mut DirectoryBuffer,
) -> io::Result<impl Iterator<Item = io::Result<ListedEntry>> + 'a> {
    Ok(read_std(path, descendant)?.map(from_std))
}

#[cfg(windows)]
pub(super) type DirectoryBuffer = Vec<u64>;

#[cfg(windows)]
pub(super) fn read_dir<'a>(
    path: &Path,
    descendant: bool,
    buffer: &'a mut DirectoryBuffer,
) -> io::Result<impl Iterator<Item = io::Result<ListedEntry>> + 'a> {
    windows::read_dir(path, descendant, buffer)
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::{
        mem::{offset_of, size_of, size_of_val},
        os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    };
    use windows_sys::Win32::{
        Foundation::{
            ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES,
            ERROR_NOT_SUPPORTED,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO, FILE_LIST_DIRECTORY,
            FileFullDirectoryInfo, GetFileInformationByHandleEx,
        },
    };

    // Keep a naturally aligned buffer for FILE_FULL_DIR_INFO. The walk reuses
    // it across directory handles and none of its entries borrow the buffer.
    const BUFFER_WORDS: usize = 64 * 1024 / size_of::<u64>();
    const FILE_NAME_OFFSET: usize = offset_of!(FILE_FULL_DIR_INFO, FileName);
    const UNIX_EPOCH_FILETIME: i64 = 116_444_736_000_000_000;

    pub(super) enum ReadDirectory<'a> {
        Batch(Batch<'a>),
        Standard(Box<fs::ReadDir>),
    }

    impl Iterator for ReadDirectory<'_> {
        type Item = io::Result<ListedEntry>;

        fn next(&mut self) -> Option<Self::Item> {
            match self {
                Self::Batch(batch) => batch.next(),
                Self::Standard(entries) => entries.next().map(from_std),
            }
        }
    }

    pub(super) fn read_dir<'a>(
        path: &Path,
        descendant: bool,
        buffer: &'a mut DirectoryBuffer,
    ) -> io::Result<ReadDirectory<'a>> {
        let mut flags = FILE_FLAG_BACKUP_SEMANTICS;
        if descendant {
            flags |= FILE_FLAG_OPEN_REPARSE_POINT;
        }
        let Ok(file) = fs::OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY)
            .custom_flags(flags)
            .open(path)
        else {
            return read_std(path, descendant)
                .map(|entries| ReadDirectory::Standard(Box::new(entries)));
        };
        if descendant {
            check_directory(&file.metadata()?)?;
        }
        buffer.resize(BUFFER_WORDS, 0);
        let mut batch = Batch {
            file,
            buffer,
            offset: None,
            done: false,
        };
        match batch.refill() {
            Ok(()) => Ok(ReadDirectory::Batch(batch)),
            Err(err) if unsupported_query(&err) => {
                read_std(path, descendant).map(|entries| ReadDirectory::Standard(Box::new(entries)))
            }
            Err(err) => Err(err),
        }
    }

    fn unsupported_query(err: &io::Error) -> bool {
        matches!(
            err.raw_os_error().map(|code| code as u32),
            Some(ERROR_INVALID_FUNCTION | ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED)
        )
    }

    pub(super) struct Batch<'a> {
        file: fs::File,
        buffer: &'a mut [u64],
        offset: Option<usize>,
        done: bool,
    }

    impl Batch<'_> {
        fn refill(&mut self) -> io::Result<()> {
            // The borrowed buffer is aligned, initialized, and writable for
            // the stated length. The File owns the handle for the call.
            let ok = unsafe {
                GetFileInformationByHandleEx(
                    self.file.as_raw_handle(),
                    FileFullDirectoryInfo,
                    self.buffer.as_mut_ptr().cast(),
                    size_of_val(self.buffer) as u32,
                )
            };
            if ok != 0 {
                self.offset = Some(0);
                return Ok(());
            }
            self.done = true;
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                Ok(())
            } else {
                Err(err)
            }
        }

        fn next_entry(&mut self, offset: usize) -> io::Result<Option<ListedEntry>> {
            let invalid =
                || io::Error::new(io::ErrorKind::InvalidData, "invalid directory listing");
            let length = size_of_val(self.buffer);
            // Viewing the initialized buffer as bytes preserves its length.
            let bytes =
                unsafe { std::slice::from_raw_parts(self.buffer.as_ptr().cast::<u8>(), length) };
            let header = bytes
                .get(offset..offset + size_of::<FILE_FULL_DIR_INFO>())
                .ok_or_else(invalid)?;
            // The structure contains only integer data. The bounds check
            // covers the complete header including its first name unit.
            let info = unsafe {
                header
                    .as_ptr()
                    .cast::<FILE_FULL_DIR_INFO>()
                    .read_unaligned()
            };
            let next = (info.NextEntryOffset != 0)
                .then(|| {
                    offset
                        .checked_add(info.NextEntryOffset as usize)
                        .ok_or_else(invalid)
                })
                .transpose()?;
            let name_start = offset + FILE_NAME_OFFSET;
            let name_length = info.FileNameLength as usize;
            let name_end = name_start.checked_add(name_length).ok_or_else(invalid)?;
            if name_length == 0
                || !name_length.is_multiple_of(2)
                || next.is_some_and(|next| {
                    next < name_end || next >= length || !next.is_multiple_of(8)
                })
            {
                return Err(invalid());
            }
            let name = bytes.get(name_start..name_end).ok_or_else(invalid)?;
            // Buffer and record offsets are aligned, as is FileName.
            let name =
                unsafe { std::slice::from_raw_parts(name.as_ptr().cast::<u16>(), name_length / 2) };
            self.offset = next;
            if matches!(name, [46] | [46, 46]) {
                return Ok(None);
            }
            let kind = if info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                EntryKind::Symlink
            } else if info.FileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                EntryKind::Directory
            } else {
                EntryKind::File
            };
            Ok(Some(ListedEntry {
                name: OsString::from_wide(name),
                info: Ok(EntryInfo {
                    size: if kind == EntryKind::Directory {
                        0
                    } else {
                        info.EndOfFile.max(0) as u64
                    },
                    mtime_ms: info
                        .LastWriteTime
                        .saturating_sub(UNIX_EPOCH_FILETIME)
                        .max(0)
                        / 10_000,
                    mode: 0,
                    is_symlink: kind == EntryKind::Symlink,
                    link_target: None,
                    kind,
                }),
            }))
        }
    }

    impl Iterator for Batch<'_> {
        type Item = io::Result<ListedEntry>;

        fn next(&mut self) -> Option<Self::Item> {
            while !self.done {
                if self.offset.is_none()
                    && let Err(err) = self.refill()
                {
                    return Some(Err(err));
                }
                let offset = self.offset?;
                match self.next_entry(offset) {
                    Ok(Some(entry)) => return Some(Ok(entry)),
                    Ok(None) => {}
                    Err(err) => {
                        self.done = true;
                        return Some(Err(err));
                    }
                }
            }
            None
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn directory_batches_preserve_all_names_and_metadata() {
            let temp = tempfile::tempdir().unwrap();
            let empty = temp.path().join("空目录");
            fs::create_dir(&empty).unwrap();
            let mut buffer = Vec::new();
            assert!(
                read_dir(&empty, true, &mut buffer)
                    .unwrap()
                    .next()
                    .is_none()
            );

            // The headers and names alone span several 64 KiB buffers.
            for index in 0..1024 {
                let name = format!("中文🧪-{index:04}.txt");
                fs::write(temp.path().join(name), [index as u8; 4]).unwrap();
            }
            let record = |entry: io::Result<ListedEntry>| {
                let entry = entry.unwrap();
                let info = entry.info.unwrap();
                (entry.name, info.kind, info.size, info.mtime_ms)
            };
            let mut standard: Vec<_> = read_std(temp.path(), true)
                .unwrap()
                .map(from_std)
                .map(record)
                .collect();
            let mut batched: Vec<_> = read_dir(temp.path(), true, &mut buffer)
                .unwrap()
                .map(record)
                .collect();
            standard.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            batched.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            assert_eq!(standard.len(), 1025);
            assert_eq!(batched, standard);
        }
    }
}
