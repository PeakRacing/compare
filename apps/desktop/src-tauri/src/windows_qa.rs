//! Opt-in frame receipts for the Windows background QA runner.

use std::{
    ffi::{OsStr, c_void},
    fs, io,
    path::PathBuf,
};

use serde_json::{Value, json};
use tauri::{Builder, Context, State, Wry, utils::config::AppDirectoriesOverride};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetThreadDesktop(thread: u32) -> *mut c_void;
    fn GetUserObjectInformationW(
        object: *mut c_void,
        index: i32,
        value: *mut c_void,
        bytes: u32,
        needed: *mut u32,
    ) -> i32;
}

pub(super) struct BackgroundProfile(PathBuf);

pub(super) fn configure(mut context: Context<Wry>) -> io::Result<(Builder<Wry>, Context<Wry>)> {
    let builder = Builder::default();
    let Some(path) = std::env::var_os("CCMP_TAURI_QA_DIR") else {
        return Ok((builder, context));
    };
    let directory = fs::canonicalize(path)?;
    let id = directory
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_prefix("ccmp-qa-"))
        .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .filter(|_| directory.is_dir())
        .ok_or_else(|| io::Error::other("expected a ccmp-qa-<UUID> profile directory"))?;
    require_non_input_desktop()?;
    let config = context.config_mut();
    config.identifier = format!("dev.codecomparison.qa.{id}");
    config.app.app_directories_override =
        Some(AppDirectoriesOverride::Root(directory.join("profile")));
    let main = config
        .app
        .windows
        .iter_mut()
        .find(|window| window.label == "main")
        .ok_or_else(|| io::Error::other("QA requires the main workbench window"))?;
    main.width = 960.;
    main.height = 600.;
    main.data_directory = None;
    let script = if std::env::var_os("CCMP_QA_INTERACTIONS").as_deref() == Some(OsStr::new("1")) {
        concat!(
            "globalThis.__CCMP_QA_INTERACTIONS__ = true;\n",
            include_str!("windows_qa.js")
        )
    } else {
        include_str!("windows_qa.js")
    };
    let builder = builder.manage(BackgroundProfile(directory)).plugin(
        tauri::plugin::Builder::<Wry>::new("background-qa")
            .js_init_script(script)
            .build(),
    );
    Ok((builder, context))
}

#[tauri::command]
pub(super) fn background_qa_frame(
    profile: State<'_, BackgroundProfile>,
    phase: &str,
    data: Value,
) -> Result<(), String> {
    let name = match phase {
        "home" => "home-ready",
        "pair" => "pair-ready",
        "interactions" => "interactions-ready",
        "error" => "error",
        _ => return Err("invalid QA frame phase".into()),
    };
    let path = profile.0.join(format!("{name}.json"));
    let scratch = path.with_extension("tmp");
    let bytes = serde_json::to_vec(&json!({ "pid": std::process::id(), "data": data }))
        .map_err(|error| error.to_string())?;
    let limit = if phase == "interactions" {
        32 * 1024
    } else {
        8192
    };
    if bytes.len() > limit {
        return Err("QA frame receipt is too large".into());
    }
    fs::write(&scratch, bytes)
        .and_then(|_| fs::rename(scratch, path))
        .map_err(|error| error.to_string())
}

fn require_non_input_desktop() -> io::Result<()> {
    // UOI_IO writes a Win32 BOOL for the borrowed desktop of this thread.
    const UOI_IO: i32 = 6;
    unsafe {
        let desktop = GetThreadDesktop(GetCurrentThreadId());
        let mut receives_input = 0i32;
        if desktop.is_null()
            || GetUserObjectInformationW(
                desktop,
                UOI_IO,
                (&mut receives_input as *mut i32).cast(),
                size_of::<i32>() as u32,
                std::ptr::null_mut(),
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        if receives_input != 0 {
            return Err(io::Error::other("QA requires a non-input desktop"));
        }
    }
    Ok(())
}
