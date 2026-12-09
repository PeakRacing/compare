use std::{fs, io, path::Path};

/// The filesystem identity of one entry within its volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryIdentity {
    volume: u64,
    identifier: u128,
    wide: bool,
}

impl EntryIdentity {
    /// Identity of an overwrite destination. Use the handle being hashed for
    /// files. Filesystems without IDs retain byte-based overwrite checks.
    pub fn for_copy_target(path: &Path, file: Option<&fs::File>) -> io::Result<Option<Self>> {
        let result = match file {
            Some(file) => Self::of_open_file(file, &file.metadata()?),
            None => Self::at(path),
        };
        match result {
            Ok(id) => Ok(Some(id)),
            Err(err) if err.kind() == io::ErrorKind::Unsupported => Ok(None),
            Err(err) => Err(err),
        }
    }

    fn narrow(volume: u64, identifier: u64) -> Self {
        Self {
            volume,
            identifier: u128::from(identifier),
            wide: false,
        }
    }

    /// Fixed-width encoding for a confirmation digest.
    pub fn bytes(self) -> [u8; 25] {
        let mut bytes = [0; 25];
        bytes[0] = u8::from(self.wide);
        bytes[1..9].copy_from_slice(&self.volume.to_le_bytes());
        bytes[9..].copy_from_slice(&self.identifier.to_le_bytes());
        bytes
    }

    /// Open a regular file and obtain the identity of the handle used to read its bytes.
    pub fn open_regular(path: &Path) -> io::Result<(fs::File, Self)> {
        let mut options = fs::OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let file = options.open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() || crate::is_link(&metadata) {
            return Err(io::Error::other("the entry is no longer a regular file"));
        }
        let identity = Self::of_open_file(&file, &metadata)?;
        // On Unix File::open follows links. Bind the open handle to the
        // directory entry before reading, so a retargeted link cannot supply bytes.
        #[cfg(unix)]
        if Self::at(path)? != identity {
            return Err(io::Error::other("the file changed while opening it"));
        }
        Ok((file, identity))
    }
}

#[cfg(unix)]
impl EntryIdentity {
    /// Read the identity of the named entry without following a final symlink.
    pub fn at(path: &Path) -> io::Result<Self> {
        Ok(Self::of_metadata(&fs::symlink_metadata(path)?))
    }

    fn of_metadata(metadata: &fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self::narrow(metadata.dev(), metadata.ino())
    }

    fn of_open_file(_: &fs::File, metadata: &fs::Metadata) -> io::Result<Self> {
        Ok(Self::of_metadata(metadata))
    }
}

#[cfg(windows)]
impl EntryIdentity {
    /// Read the identity of the named entry without following a final reparse point.
    pub fn at(path: &Path) -> io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        };
        let file = fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        Self::of_handle(&file)
    }

    fn of_open_file(file: &fs::File, _: &fs::Metadata) -> io::Result<Self> {
        Self::of_handle(file)
    }

    fn of_handle(file: &fs::File) -> io::Result<Self> {
        use std::{
            mem::{MaybeUninit, size_of},
            os::windows::io::AsRawHandle,
        };
        use windows_sys::Win32::{
            Foundation::{ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED},
            Storage::FileSystem::{
                BY_HANDLE_FILE_INFORMATION, FILE_ID_INFO, FileIdInfo, GetFileInformationByHandle,
                GetFileInformationByHandleEx,
            },
        };

        let handle = file.as_raw_handle();
        let mut wide = MaybeUninit::<FILE_ID_INFO>::uninit();
        // The borrowed File keeps the handle alive. Windows initializes the
        // appropriately sized output structure on success.
        if unsafe {
            GetFileInformationByHandleEx(
                handle,
                FileIdInfo,
                wide.as_mut_ptr().cast(),
                size_of::<FILE_ID_INFO>() as u32,
            )
        } != 0
        {
            let wide = unsafe { wide.assume_init() };
            if wide.FileId.Identifier != [0; 16] {
                return Ok(Self {
                    volume: wide.VolumeSerialNumber,
                    identifier: u128::from_le_bytes(wide.FileId.Identifier),
                    wide: true,
                });
            }
        } else {
            let error = io::Error::last_os_error();
            if !matches!(
                error.raw_os_error().map(|code| code as u32),
                Some(ERROR_INVALID_FUNCTION | ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED)
            ) {
                return Err(error);
            }
        }

        let mut legacy = MaybeUninit::<BY_HANDLE_FILE_INFORMATION>::uninit();
        // Some filesystems provide only the older 64-bit identifier.
        if unsafe { GetFileInformationByHandle(handle, legacy.as_mut_ptr()) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let legacy = unsafe { legacy.assume_init() };
        let identifier = u64::from(legacy.nFileIndexHigh) << 32 | u64::from(legacy.nFileIndexLow);
        if identifier == 0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the filesystem did not report a file identifier",
            ));
        }
        Ok(Self::narrow(
            u64::from(legacy.dwVolumeSerialNumber),
            identifier,
        ))
    }
}

#[cfg(not(any(unix, windows)))]
impl EntryIdentity {
    /// Report that entry identities are unavailable on this platform.
    pub fn at(_: &Path) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }

    fn of_open_file(_: &fs::File, _: &fs::Metadata) -> io::Result<Self> {
        Err(io::ErrorKind::Unsupported.into())
    }
}
