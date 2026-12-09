use std::{path::Path, process::Command};

/// Delegate a backing file or directory to the user's platform shell.
pub fn open_path(path: &Path, reveal: bool) -> Result<(), String> {
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir()
            .map_err(|error| error.to_string())?
            .join(path)
    };
    path.metadata()
        .map_err(|error| format!("{}: {error}", path.display()))?;

    #[cfg(target_os = "windows")]
    let mut command = {
        // Explorer accepts the normal absolute forms, including UNC paths.
        let raw = path.to_string_lossy();
        let path = if let Some(tail) = raw.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{tail}")
        } else {
            raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned()
        };
        let mut command = Command::new("explorer.exe");
        if reveal {
            command.arg(format!("/select,{path}"));
        } else {
            command.arg(path);
        }
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut command = Command::new("open");
        if reveal {
            command.arg("-R");
        }
        command.arg(&path);
        command
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut command = Command::new("xdg-open");
        command.arg(if reveal {
            path.parent().unwrap_or(&path)
        } else {
            &path
        });
        command
    };
    #[cfg(any(windows, unix))]
    return command
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("cannot open {}: {error}", path.display()));
    #[cfg(not(any(windows, unix)))]
    Err("opening a file from this platform is unsupported".into())
}
