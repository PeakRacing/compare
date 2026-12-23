//! Readiness observations for a full workbench on a non-input Win32 desktop.
//! The opt-in build uses a disposable profile and a separate launch channel.

use std::{
    ffi::{OsStr, c_void},
    fs, io,
    path::PathBuf,
    time::Instant,
};

use ccmp_config::native::SettingsFile;
use gpui_kit::{App, Context, Window};
use serde_json::{Value, json};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;

use super::{TabView, Workbench};
use crate::{ComparisonRevision, Side, Workspace};

#[path = "windows_qa_interactions.rs"]
mod interactions;

const PROFILE_PREFIX: &str = "ccmp-qa-";
const UOI_IO: i32 = 6;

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

pub(crate) struct BackgroundQa {
    directory: PathBuf,
    namespace: String,
    started: Instant,
    measure_interactions: bool,
    #[cfg(feature = "windows-visual-qa")]
    capture_masks: bool,
    #[cfg(feature = "windows-visual-qa")]
    captured_mask: Option<u64>,
    #[cfg(feature = "windows-visual-qa")]
    syntax_settled: std::cell::Cell<bool>,
}

impl BackgroundQa {
    pub(crate) fn from_env() -> io::Result<Option<Self>> {
        let Some(path) = std::env::var_os("CCMP_NATIVE_QA_DIR") else {
            return Ok(None);
        };
        let started = Instant::now();
        let directory = fs::canonicalize(path)?;
        let namespace = directory
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| {
                name.strip_prefix(PROFILE_PREFIX)
                    .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
            })
            .filter(|_| directory.is_dir())
            .ok_or_else(|| io::Error::other("expected a ccmp-qa-<UUID> profile directory"))?
            .to_owned();
        require_non_input_desktop()?;
        Ok(Some(Self {
            directory,
            namespace,
            started,
            #[cfg(feature = "windows-visual-qa")]
            capture_masks: std::env::var_os("CCMP_QA_IMAGE_FRAMES").as_deref()
                == Some(OsStr::new("1")),
            #[cfg(feature = "windows-visual-qa")]
            captured_mask: None,
            #[cfg(feature = "windows-visual-qa")]
            syntax_settled: std::cell::Cell::new(false),
            measure_interactions: std::env::var_os("CCMP_QA_INTERACTIONS").as_deref()
                == Some(OsStr::new("1")),
        }))
    }

    pub(crate) fn namespace(&self) -> &str {
        &self.namespace
    }

    pub(crate) fn settings_file(&self) -> SettingsFile {
        SettingsFile::new(self.directory.join("settings.json"))
    }

    pub(crate) fn watch(self, window: &mut Window, cx: &mut Context<Workbench>, wait_home: bool) {
        // GPUI executes this callback at the start of the next platform
        // frame. Query layout from the completed preceding frame.
        cx.on_next_frame(window, move |workbench, window, cx| {
            if let Some(error) = &workbench.error {
                self.report("error", json!({ "message": error }));
                return;
            }
            if wait_home {
                if workbench.active.is_none() && workbench.opening.is_none() {
                    self.report("home-ready", self.frame(window));
                    self.watch(window, cx, false);
                } else {
                    self.watch(window, cx, true);
                }
                return;
            }
            let active = workbench
                .tabs
                .iter()
                .find(|tab| Some(tab.id) == workbench.active);
            #[cfg(feature = "windows-visual-qa")]
            if self.capture_masks && self.directory.join("request-image-frame").is_file() {
                let path = self.directory.join("image-frame.png");
                let stage = self.directory.join("image-frame-stage.png");
                if let Err(error) = window.render_to_image().and_then(|image| {
                    image.save(&stage)?;
                    fs::remove_file(self.directory.join("request-image-frame"))?;
                    fs::rename(stage, path)?;
                    Ok(())
                }) {
                    self.report("error", json!({ "message": error.to_string() }));
                    return;
                }
            }
            #[cfg(feature = "windows-visual-qa")]
            if self.capture_masks
                && let Some(super::Tab {
                    view: TabView::Image(view),
                    ..
                }) = active
                && let Some(revision) = view.read(cx).visible_mask_revision()
                && self.captured_mask != Some(revision)
            {
                let mut qa = self;
                cx.on_next_frame(window, move |_, window, cx| {
                    let frame = qa.directory.join(format!("mask-{revision}.png"));
                    let stage = qa.directory.join("mask-stage.png");
                    match window.render_to_image().and_then(|image| {
                        image.save(&stage)?;
                        fs::rename(stage, frame)?;
                        Ok(())
                    }) {
                        Ok(()) => qa.captured_mask = Some(revision),
                        Err(error) => qa.report("error", json!({ "message": error.to_string() })),
                    }
                    qa.watch(window, cx, false);
                });
                return;
            }
            #[cfg(feature = "windows-visual-qa")]
            if let Some(super::Tab {
                view: TabView::Folder(view),
                ..
            }) = active
                && !view.read(cx).is_busy()
                && std::env::var_os("CCMP_QA_FOLDER_FRAME").as_deref() == Some(OsStr::new("1"))
            {
                cx.on_next_frame(window, move |_, window, _| {
                    match window.render_to_image().and_then(|image| {
                        image
                            .save(self.directory.join("folder.png"))
                            .map_err(Into::into)
                    }) {
                        Ok(()) => self.report("folder-ready", self.frame(window)),
                        Err(error) => self.report("error", json!({ "message": error.to_string() })),
                    }
                });
                return;
            }
            if let Some(super::Tab {
                view: TabView::Text(view),
                ..
            }) = active
                && let Some(pair) = painted_pair(view.read(cx), window, cx)
            {
                #[cfg(feature = "windows-visual-qa")]
                if std::env::var_os("CCMP_QA_REQUIRE_SYNTAX").as_deref() == Some(OsStr::new("1"))
                    && !self.syntax_settled.replace(true)
                {
                    // Parsing is complete, but the normal editor can still be
                    // showing the preceding unstyled frame. Capture one frame later.
                    self.watch(window, cx, false);
                    return;
                }
                let mut marker = json!({ "frame": self.frame(window), "pair": pair });
                if std::env::var_os("CCMP_QA_GROUPED_TABS").as_deref() == Some(OsStr::new("1")) {
                    marker["tabs"] = workbench
                        .tabs
                        .iter()
                        .map(|tab| {
                            let kind = match &tab.view {
                                TabView::Text(view) if view.read(cx).merge.is_some() => "merge",
                                TabView::Text(_) => "text",
                                TabView::Hex(_) => "hex",
                                TabView::Image(_) => "image",
                                TabView::Folder(_) => "folder",
                                TabView::Repository(_) => "repository",
                            };
                            json!({"kind": kind, "active": Some(tab.id) == workbench.active})
                        })
                        .collect();
                }
                #[cfg(feature = "windows-visual-qa")]
                if let Err(error) = window.render_to_image().and_then(|image| {
                    image
                        .save(self.directory.join("pair.png"))
                        .map_err(Into::into)
                }) {
                    self.report("error", json!({ "message": error.to_string() }));
                    return;
                }
                #[cfg(feature = "windows-visual-qa")]
                let watch_edit = std::env::var_os("CCMP_QA_EDIT_FRAME").as_deref()
                    == Some(OsStr::new("1"));
                #[cfg(feature = "windows-visual-qa")]
                let initial_version = marker["pair"]["versions"][0].as_u64().unwrap();
                self.report("pair-ready", marker);
                #[cfg(feature = "windows-visual-qa")]
                if watch_edit {
                    self.watch_edit(view.clone(), initial_version, window, cx);
                    return;
                }
                if self.measure_interactions {
                    interactions::start(self, view.clone(), window, cx);
                }
            } else {
                self.watch(window, cx, false);
            }
        });
    }

    #[cfg(feature = "windows-visual-qa")]
    fn watch_edit(
        self,
        view: gpui_kit::Entity<Workspace>,
        initial_version: u64,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) {
        cx.on_next_frame(window, move |_, window, cx| {
            let workspace = view.read(cx);
            if let Some(doc) = &workspace.pane(Side::Left).doc
                && doc.version > initial_version
                && let Some(pair) = painted_pair(workspace, window, cx)
            {
                match window.render_to_image().and_then(|image| {
                    image.save(self.directory.join("edited.png"))?;
                    Ok(())
                }) {
                    Ok(()) => self.report("edited-ready", json!({"frame": self.frame(window), "pair": pair})),
                    Err(error) => self.report("error", json!({"message": error.to_string()})),
                }
            } else {
                self.watch_edit(view, initial_version, window, cx);
            }
        });
    }

    fn frame(&self, window: &Window) -> Value {
        let bounds = window.viewport_size();
        json!({
            "pid": std::process::id(),
            "elapsed_ms": self.started.elapsed().as_secs_f64() * 1000.,
            "viewport": [f32::from(bounds.width), f32::from(bounds.height)],
            "scale": window.scale_factor(),
        })
    }

    fn report(&self, name: &str, value: Value) {
        let marker = self.directory.join(format!("{name}.json"));
        let scratch = marker.with_extension("tmp");
        let bytes = serde_json::to_vec(&value).expect("serialize QA frame");
        fs::write(&scratch, bytes)
            .and_then(|_| fs::rename(&scratch, marker))
            .expect("publish QA frame");
    }
}

fn require_non_input_desktop() -> io::Result<()> {
    // GetThreadDesktop borrows the caller's desktop. The output buffer is a
    // Win32 BOOL tested by GetUserObjectInformationW(UOI_IO).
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

fn painted_pair(view: &Workspace, window: &Window, cx: &App) -> Option<Value> {
    let (stamp, diff) = view.diff.as_ref()?;
    if view.display.align_changes
        && !view
            .alignment
            .result
            .as_ref()
            .is_some_and(|(revision, _)| *revision == ComparisonRevision::Pair(*stamp))
    {
        return None;
    }
    let projected = view.projected_rows(cx).is_some();
    if !view.pair_frame_is_current(projected, window, cx) {
        return None;
    }
    let panes = Side::ALL.map(|side| view.pane(side));
    let editors = panes.map(|pane| pane.editor.read(cx));
    #[cfg(feature = "windows-visual-qa")]
    if std::env::var_os("CCMP_QA_REQUIRE_SYNTAX").as_deref() == Some(OsStr::new("1"))
        && !view.syntax_frame_ready(window, cx)
    {
        return None;
    }
    let [Some(left), Some(right)] = panes.map(|pane| pane.doc.as_ref()) else {
        return None;
    };
    let first_lines = editors.map(|editor| {
        editor
            .text()
            .chars()
            .take(128)
            .take_while(|&c| c != '\n')
            .collect::<String>()
    });
    Some(json!({
        "paths": [&left.path, &right.path],
        "versions": [left.version, right.version],
        "line_counts": [left.line_count, right.line_count],
        "bytes": editors.map(|editor| editor.text().len()),
        "first_lines": first_lines,
        "added": diff.added,
        "removed": diff.removed,
        "chunks": diff.chunks.len(),
        "compare_ms": diff.elapsed_ms,
        "aligned": view.display.align_changes,
        "projected": projected,
        "wrap": view.display.wrap,
        "font_size": view.display.font_size,
    }))
}
