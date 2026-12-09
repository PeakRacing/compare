use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use ccmp_config::native::{FolderPreferences, RecentComparison, RecentKind};
use ccmp_config::{
    LaunchSpec, SavedFileView, format_saved_text_comparison, is_saved_comparison as is_saved,
    read_saved_comparison,
};
use ccmp_service::repository::{
    self, EntryState, RepositoryDocs, RepositoryFile, VcEntry, VcStatus,
};
use ccmp_service::{
    AppState, AutoFileOptions, BinaryComparison, DetectedFilePair, DocView, FolderRevision,
    FolderScanOptions, FolderStore, FolderSummary, InputAccess, LoadTextOptions, MergeOperation,
    detect_file_pair, register_files,
};
use gpui_kit::{
    assets::IconName,
    component::{
        StyledExt,
        button::ButtonVariants,
        input::{Rope, Search},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};

use crate::{
    DECODERS, Side, WindowTextOptions, Workspace, delta,
    file_commands::FileBinding,
    folder_view::{FolderOpeningList, FolderRequests, FolderView, OpenFolderFiles, OpenSelection},
    hex_view::HexView,
    image_view::{ImageChanged, ImageView, PreparedImages},
    repository_view::{RepositoryView, verify_snapshot_root},
    search_workspace::WindowSearch,
    ui::{ComparisonShortcut, Palette, action},
};

#[path = "workbench_chrome.rs"]
mod chrome;
#[path = "home.rs"]
mod home;
#[path = "pair_format.rs"]
mod pair_format;
#[path = "preferences.rs"]
pub(crate) mod preferences;
#[cfg(test)]
#[path = "workbench_tests.rs"]
mod tests;
#[cfg(all(windows, feature = "windows-qa"))]
#[path = "windows_qa.rs"]
pub(crate) mod windows_qa;
use home::Composer;
use preferences::{PreferencesChanged, SettingsState};

gpui_kit::actions!(
    ccmp_workbench,
    [
        NewComparison,
        CloseComparison,
        NextComparison,
        BackToFolder,
        BackToFiles,
        OpenHelp,
        CloseOverlay
    ]
);

pub fn bind_keys(cx: &mut App) {
    crate::folder_view::bind_keys(cx);
    crate::hex_view::bind_keys(cx);
    let [new, close] = if cfg!(target_os = "macos") {
        ["cmd-n", "cmd-w"]
    } else {
        ["ctrl-n", "ctrl-w"]
    };
    cx.bind_keys([
        KeyBinding::new(new, NewComparison, Some("NativeWorkbench")),
        KeyBinding::new(close, CloseComparison, Some("NativeWorkbench")),
        KeyBinding::new("ctrl-tab", NextComparison, Some("NativeWorkbench")),
        KeyBinding::new("alt-home", BackToFolder, Some("NativeWorkbench")),
        KeyBinding::new("alt-shift-home", BackToFiles, Some("NativeWorkbench")),
        KeyBinding::new("f1", OpenHelp, Some("NativeWorkbench")),
        KeyBinding::new("escape", CloseOverlay, Some("NativeWorkbench")),
    ]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenMode {
    Auto,
    AutoFiles,
    Text,
    Hex,
    Image,
    Folder,
    Saved,
    Merge,
    Repository,
}

impl OpenMode {
    fn label(self) -> &'static str {
        match self {
            Self::Auto => tr!("自动识别", "Auto"),
            Self::AutoFiles => tr!("文本（自动识别）", "Text (auto detect)"),
            Self::Text => tr!("文本", "Text"),
            Self::Hex => tr!("十六进制", "Hex"),
            Self::Image => tr!("图片", "Images"),
            Self::Folder => tr!("目录与归档", "Folders & archives"),
            Self::Saved => tr!("已保存的比较", "Saved comparison"),
            Self::Merge => tr!("三方合并", "Three-way merge"),
            Self::Repository => tr!("版本库", "Version control"),
        }
    }
}

#[derive(Clone)]
pub(crate) struct OpenRequest {
    pub paths: Vec<PathBuf>,
    pub mode: OpenMode,
    pub access: [InputAccess; 3],
    pub labels: Vec<String>,
    pub auto_compare: bool,
    pub auto_merge: bool,
    pub output: Option<PathBuf>,
    // In display order: left/right, or local/result/remote.
    decoders: [usize; 3],
    repository_entry: Option<(String, VcEntry)>,
    origin: Option<OpenOrigin>,
    source_folder: Option<usize>,
}

#[derive(Clone, Copy)]
enum OpenOrigin {
    Home(u64),
    Composer(u64),
    Tab {
        id: usize,
        navigation: u64,
    },
    Folder {
        id: usize,
        navigation: u64,
        revision: FolderRevision,
        batch: u64,
        mark: Option<u32>,
    },
}

enum OpenJob {
    Comparison(OpenRequest),
    Blank,
}

struct FolderOpen {
    request: OpenRequest,
    options: FolderScanOptions,
}

impl FolderOpen {
    fn rules_changed(&self, preferences: &FolderPreferences) -> bool {
        let options = &self.options;
        options.ignore_case != preferences.ignore_case
            || options.ignore_symlinks != preferences.ignore_symlinks
            || options.shallow != preferences.shallow
            || options.excludes != preferences.excludes
            || preferences.shallow
                && options.time_resolution_ms
                    != preferences.time_resolution_ms.min(i64::MAX as u64) as i64
    }
}

struct FolderOpenProgress {
    folder: Arc<FolderOpen>,
    page: Option<ccmp_service::FolderRootListing>,
}

type OpenResult = Result<(OpenRequest, Loaded), String>;

struct Opening {
    origin: Option<OpenOrigin>,
    cancel: Arc<AtomicBool>,
    folder: Option<Arc<FolderOpen>>,
    restart_folder: bool,
    ready: Option<OpenResult>,
}

impl Opening {
    fn new(origin: Option<OpenOrigin>) -> Self {
        Self {
            origin,
            cancel: Arc::new(AtomicBool::new(false)),
            folder: None,
            restart_folder: false,
            ready: None,
        }
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn can_cancel(&self) -> bool {
        !self.cancelled() || self.restart_folder
    }

    fn status(&self) -> &'static str {
        if self.restart_folder {
            tr!(
                "正在按新规则重新扫描…",
                "Restarting with updated folder rules…"
            )
        } else if self.cancelled() {
            tr!("正在取消…", "Cancelling…")
        } else {
            tr!("正在打开比较…", "Opening comparison…")
        }
    }
}

pub(super) enum TextInputChange {
    Decode(usize),
    Replace {
        path: PathBuf,
        detected: Option<OpenMode>,
    },
}

pub(super) struct TextInputsChanged;

pub(super) struct ViewHex;

impl OpenRequest {
    pub fn new(paths: Vec<PathBuf>, mode: OpenMode) -> Self {
        Self {
            paths,
            mode,
            access: Default::default(),
            labels: vec![],
            auto_compare: false,
            auto_merge: false,
            output: None,
            decoders: [0; 3],
            repository_entry: None,
            origin: None,
            source_folder: None,
        }
    }

    pub(crate) fn requires_protection(&self) -> bool {
        self.access.iter().any(InputAccess::is_protected)
    }

    pub(super) fn for_text_change(
        workspace: &Workspace,
        selected: Side,
        change: TextInputChange,
    ) -> Result<Self, String> {
        let mode = if workspace.merge.is_some() {
            OpenMode::Merge
        } else if let TextInputChange::Replace { detected, .. } = &change
            && !workspace.force_text
        {
            detected.unwrap_or(OpenMode::AutoFiles)
        } else {
            OpenMode::Text
        };
        let mut request = Self::new(Vec::with_capacity(workspace.sides().len()), mode);
        for (index, &side) in workspace.sides().iter().enumerate() {
            let pane = workspace.pane(side);
            if side == selected
                && let TextInputChange::Replace { path, .. } = &change
            {
                request.paths.push(path.clone());
                request.access[index] = workspace.access_for_selected_path(path)?;
                request.labels.push(String::new());
                continue;
            }
            let id = pane
                .doc
                .as_ref()
                .filter(|doc| doc.has_backing_file)
                .ok_or(tr!(
                    "无法在新标签打开：其余栏需要磁盘文件。",
                    "Cannot open a new tab: the retained panes need disk files."
                ))?
                .doc_id;
            let (path, access) = workspace.state.with_doc(id, |doc| {
                Ok((doc.path.clone(), InputAccess::from_document(doc)))
            })?;
            request.paths.push(path);
            request.access[index] = access;
            request
                .labels
                .push(workspace.labels[side.index()].clone().unwrap_or_default());
            request.decoders[index] = match change {
                TextInputChange::Decode(decoder) if side == selected => decoder,
                _ => pane.decoder,
            };
        }
        Ok(request)
    }

    fn encodings(&self) -> [Option<String>; 3] {
        self.decoders
            .map(|i| (i != 0).then(|| DECODERS[i].to_owned()))
    }

    fn from_recent(entry: &RecentComparison) -> Self {
        let mode = match entry.kind {
            RecentKind::Text if entry.auto_detect => OpenMode::AutoFiles,
            RecentKind::Text => OpenMode::Text,
            RecentKind::Merge => OpenMode::Merge,
            RecentKind::Hex => OpenMode::Hex,
            RecentKind::Image => OpenMode::Image,
            RecentKind::Folder => OpenMode::Folder,
            RecentKind::Repository => OpenMode::Repository,
        };
        let mut request = Self::new(entry.paths.clone(), mode);
        request.restore_encodings(&entry.encodings);
        request.labels.clone_from(&entry.labels);
        request
    }

    fn restore_encodings(&mut self, choices: &[Option<String>]) {
        for (slot, label) in self.decoders.iter_mut().zip(choices) {
            *slot = label
                .as_ref()
                .and_then(|s| DECODERS.iter().position(|&item| item == s))
                .unwrap_or(0);
        }
    }

    fn recent_encodings(&self, kind: RecentKind) -> Vec<Option<String>> {
        if matches!(kind, RecentKind::Text | RecentKind::Merge) {
            self.encodings()
                .into_iter()
                .take(self.paths.len())
                .collect()
        } else {
            Vec::new()
        }
    }

    pub(crate) fn repository_file(root: PathBuf, adapter: String, entry: VcEntry) -> Self {
        let mut request = Self::new(vec![root], OpenMode::Repository);
        request.labels = if entry.state == EntryState::Conflict && adapter == "git" {
            vec![
                tr!("索引阶段 2", "Index stage 2").into(),
                tr!("工作区", "Working tree").into(),
                tr!("索引阶段 3", "Index stage 3").into(),
            ]
        } else {
            let path = &entry.path;
            let base = if entry.old_path.is_none()
                && matches!(entry.state, EntryState::New | EntryState::Unversioned)
            {
                trf!("{path}（空文件）", "{path} (empty)")
            } else if adapter == "svn" {
                format!("{path} (BASE)")
            } else {
                let previous = entry.old_path.as_deref().unwrap_or(path);
                trf!("{previous}（提交版本）", "{previous} (HEAD)")
            };
            vec![base, path.clone()]
        };
        request.repository_entry = Some((adapter, entry));
        request
    }
}

fn export_comparison(
    state: &AppState,
    path: &Path,
    kind: &str,
    inputs: &[String],
    view: Option<SavedFileView>,
    encodings: &[Option<String>],
    labels: &[String],
) -> Result<(), String> {
    let text = format_saved_text_comparison(kind, inputs, view, encodings, labels)?;
    state.write_export_protecting(path, text.as_bytes(), inputs)
}

fn expand_request(mut request: OpenRequest) -> Result<OpenRequest, String> {
    if request.mode == OpenMode::Auto
        && let [path] = request.paths.as_slice()
    {
        match home::classify(path)? {
            home::Kind::Directory => request.mode = OpenMode::Repository,
            home::Kind::Saved => request.mode = OpenMode::Saved,
            home::Kind::Archive => {
                return Err(tr!(
                    "请再选择一个目录或归档比较。",
                    "Choose another folder or archive to compare."
                )
                .into());
            }
            home::Kind::File | home::Kind::Image => request.paths.push(path.clone()),
        }
    }
    if request.mode == OpenMode::Saved {
        let [path] = request.paths.as_slice() else {
            return Err(tr!(
                "请选择一份 .meldcmp 比较文件。",
                "Choose one .meldcmp comparison file."
            )
            .into());
        };
        let saved = read_saved_comparison(path)?;
        // Match the desktop importer's ordering: explicit folder/repository
        // types take precedence, then older formats fall back to their arity.
        let (mode, count) = match saved.kind.to_ascii_lowercase().as_str() {
            "folder" => (OpenMode::Folder, 3),
            "version control" => (OpenMode::Repository, 1),
            "merge" => (OpenMode::Merge, 3),
            _ if saved.paths.len() >= 3 => (OpenMode::Merge, 3),
            _ if saved.paths.len() == 2 => (
                match saved.file_view {
                    Some(SavedFileView::Text) => OpenMode::Text,
                    Some(SavedFileView::Hex) => OpenMode::Hex,
                    Some(SavedFileView::Image) => OpenMode::Image,
                    None if saved.encodings.iter().any(Option::is_some) || saved.labels.iter().any(|label| !label.is_empty()) => OpenMode::Text,
                    None => OpenMode::AutoFiles,
                },
                2,
            ),
            _ => (OpenMode::Repository, 1),
        };
        request.mode = mode;
        request.restore_encodings(&saved.encodings);
        if !saved.labels.is_empty() {
            request.labels = saved.labels;
        }
        request.paths = saved
            .paths
            .into_iter()
            .take(count)
            .map(PathBuf::from)
            .collect();
    }
    Ok(request)
}

pub(crate) struct OpenTabs(pub Vec<OpenRequest>);

#[derive(Clone, Copy)]
pub(crate) enum WorkspacePicker {
    Folders,
    Repository,
}

pub(crate) fn path_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn assign_labels(view: &mut Workspace, labels: &[String]) {
    for (side, label) in view.sides().iter().zip(labels) {
        if !label.is_empty() {
            view.labels[side.index()] = Some(label.clone());
        }
    }
}

// Worker results may arrive after the workbench has closed. Their registered
// resources are released unless an actual tab took ownership of them.
struct PendingText<const N: usize> {
    state: Arc<AppState>,
    docs: Option<[DocView; N]>,
}

impl<const N: usize> Drop for PendingText<N> {
    fn drop(&mut self) {
        if let Some(docs) = &self.docs {
            for doc in docs {
                self.state.remove(doc.meta.doc_id);
            }
        }
    }
}

struct PendingFolder {
    children: Option<FolderRequests>,
    store: Arc<FolderStore>,
    summary: Option<FolderSummary>,
}

impl Drop for PendingFolder {
    fn drop(&mut self) {
        if let Some(summary) = &self.summary {
            let _ = self.store.detach(summary.session_id);
        }
    }
}

enum Loaded {
    Text(PendingText<2>),
    Merge(PendingText<3>),
    Hex(BinaryComparison),
    Image(PreparedImages),
    Folder(PendingFolder),
    Repository(VcStatus),
}

fn load(
    state: Arc<AppState>,
    folders: Arc<FolderStore>,
    request: &mut OpenRequest,
    scan_options: FolderScanOptions,
    cancel: &AtomicBool,
    progress: async_channel::Sender<FolderOpenProgress>,
) -> Result<Loaded, String> {
    if cancel.load(Ordering::Relaxed) {
        return Err("opening cancelled".into());
    }
    if request.mode == OpenMode::Repository {
        let [root] = request.paths.as_slice() else {
            return Err(tr!(
                "请选择一个版本库目录或库内文件。",
                "Choose a repository folder or a file inside it."
            )
            .into());
        };
        if let Some((adapter, entry)) = &request.repository_entry {
            verify_snapshot_root(root, adapter)?;
            let target = RepositoryFile {
                root,
                path: &entry.path,
                previous: entry.old_path.as_deref(),
                conflicted: entry.state == EntryState::Conflict,
                untracked: entry.old_path.is_none()
                    && matches!(entry.state, EntryState::New | EntryState::Unversioned),
            };
            return match repository::register_comparison(&state, target)? {
                RepositoryDocs::Pair(docs) => Ok(Loaded::Text(PendingText {
                    state,
                    docs: Some(docs),
                })),
                RepositoryDocs::Merge(docs) => Ok(Loaded::Merge(PendingText {
                    state,
                    docs: Some(docs),
                })),
            };
        }
        return repository::status(root)
            .map(Loaded::Repository)
            .map_err(|error| error.to_string());
    }
    let mut mode = request.mode;
    if mode == OpenMode::Auto {
        let mut tree_inputs = 0;
        let mut has_directory = false;
        let mut image_inputs = 0;
        for path in &request.paths {
            match home::classify(path)? {
                home::Kind::Directory => {
                    tree_inputs += 1;
                    has_directory = true;
                }
                home::Kind::Archive => tree_inputs += 1,
                home::Kind::Image => image_inputs += 1,
                home::Kind::File | home::Kind::Saved => {}
            }
        }
        // Only an entire group of directories and archives is opened as trees.
        // A mixed group of regular files compares the underlying archive bytes.
        if tree_inputs == request.paths.len() && tree_inputs != 0 {
            mode = OpenMode::Folder;
        } else if has_directory {
            return Err(tr!(
                "请将目录或归档与同类输入比较。",
                "Compare folders and archives with other folders or archives."
            )
            .into());
        } else if image_inputs == 2 && request.paths.len() == 2 {
            mode = OpenMode::Image;
        } else if image_inputs == 3 {
            return Err(tr!(
                "图片对比支持两张。请移除其中一张。",
                "Image comparison takes two images. Remove one to compare."
            )
            .into());
        } else if request.paths.len() == 3 {
            mode = OpenMode::Merge;
        }
    }
    if mode == OpenMode::Folder {
        request.mode = OpenMode::Folder;
        let folder = Arc::new(FolderOpen {
            request: request.clone(),
            options: scan_options.clone(),
        });
        let send = |page| {
            // Every update identifies the request even if it replaces the first event.
            let _ = progress.force_send(FolderOpenProgress {
                folder: folder.clone(),
                page,
            });
        };
        send(None);
        let summary = folders.open_with_cancellable_root_updates(
            request.paths.clone(),
            scan_options,
            cancel,
            &mut |page| send(Some(page)),
        )?;
        request.access[0].protected |= summary.temporary_roots;
        return Ok(Loaded::Folder(PendingFolder {
            children: request
                .auto_compare
                .then(|| OpenSelection::Differences.requests(&folders, summary.revision())),
            store: folders,
            summary: Some(summary),
        }));
    }
    for (path, access) in request.paths.iter().zip(&mut request.access) {
        if access.lease.is_none() {
            access.lease = folders.lease_for_file(path)?;
        }
    }
    if mode == OpenMode::Merge {
        let [local, result, remote] = request.paths.as_slice() else {
            return Err(tr!(
                "请选择本地、结果和远端三个文本文件。",
                "Choose three text files: local, result, and remote."
            )
            .into());
        };
        let docs = register_files(
            &state,
            [local.as_path(), result.as_path(), remote.as_path()],
            LoadTextOptions {
                encodings: &request.encodings(),
                access: &request.access,
                ..Default::default()
            },
            None,
        )
        .map_err(|error| {
            if let Some(path) = error.strip_prefix("binary-input: ") {
                trf!(
                    "三方文件比较需要文本。这个文件是二进制格式：{path}",
                    "Three-way file comparison needs text. This input is binary: {path}"
                )
            } else {
                error
            }
        })?;
        return Ok(Loaded::Merge(PendingText {
            state,
            docs: Some(docs),
        }));
    }
    let [left, right] = request.paths.as_slice() else {
        return Err(tr!(
            "请选择两个文件，三份合并文件，或两至三个目录。",
            "Choose two files, three files to merge, or two to three folders."
        )
        .into());
    };
    if mode == OpenMode::Image
        || (mode == OpenMode::AutoFiles
            && [left, right]
                .into_iter()
                .all(|path| ccmp_service::raster::is_image_path(path)))
    {
        return PreparedImages::open(&[left.clone(), right.clone()]).map(Loaded::Image);
    }
    if mode == OpenMode::Hex {
        return BinaryComparison::open([left.clone(), right.clone()]).map(Loaded::Hex);
    }
    if mode == OpenMode::Text {
        return prepare_text_pair(state, [left, right], request).map(Loaded::Text);
    }
    match detect_file_pair(
        &state,
        [left.as_path(), right.as_path()],
        AutoFileOptions {
            encodings: &request.encodings(),
            access: &request.access[..2],
            ..Default::default()
        },
        None,
    )? {
        DetectedFilePair::Text(docs) => Ok(Loaded::Text(PendingText {
            state,
            docs: Some(docs),
        })),
        DetectedFilePair::Binary(comparison) => Ok(Loaded::Hex(comparison)),
    }
}

fn prepare_text_pair(
    state: Arc<AppState>,
    paths: [&PathBuf; 2],
    request: &OpenRequest,
) -> Result<PendingText<2>, String> {
    let docs = register_files(
        &state,
        paths.map(PathBuf::as_path),
        LoadTextOptions {
            encodings: &request.encodings(),
            force_text: true,
            access: &request.access[..2],
            ..Default::default()
        },
        None,
    )?;
    Ok(PendingText {
        state,
        docs: Some(docs),
    })
}

enum TabView {
    Text(Entity<Workspace>),
    Hex(Entity<HexView>),
    Image(Entity<ImageView>),
    Folder(Entity<FolderView>),
    Repository(Entity<RepositoryView>),
}

struct Tab {
    id: usize,
    last_used: u64,
    title: String,
    view: TabView,
    source_folder: Option<usize>,
    _watches: Vec<Subscription>,
    parked_text: Option<Entity<Workspace>>,
    switching: bool,
}

impl Tab {
    fn is_file_comparison(&self) -> bool {
        matches!(
            self.view,
            TabView::Text(_) | TabView::Hex(_) | TabView::Image(_)
        )
    }

    fn offers_back_to_files(&self) -> bool {
        matches!(
            self.view,
            TabView::Folder(_) | TabView::Repository(_) | TabView::Image(_)
        )
    }

    fn text(&self) -> Option<&Entity<Workspace>> {
        match &self.view {
            TabView::Text(view) => Some(view),
            _ => self.parked_text.as_ref(),
        }
    }

    fn can_export(&self, cx: &App) -> bool {
        match &self.view {
            TabView::Text(view) => view.read(cx).panes.iter().all(|pane| {
                pane.doc
                    .as_ref()
                    .is_some_and(|doc| doc.has_backing_file && !doc.protected)
            }),
            TabView::Hex(view) => view.read(cx).can_export(),
            TabView::Image(view) => view.read(cx).can_export(),
            TabView::Folder(view) => view.read(cx).can_export(),
            TabView::Repository(_) => true,
        }
    }

    fn saved_comparison(&self, cx: &App) -> Option<(&'static str, Vec<String>)> {
        match &self.view {
            TabView::Text(view) => {
                let view = view.read(cx);
                let paths = view
                    .sides()
                    .iter()
                    .map(|&side| {
                        view.pane(side)
                            .doc
                            .as_ref()
                            .filter(|doc| doc.has_backing_file && !doc.protected)
                            .map(|doc| doc.path.clone())
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some((
                    if view.merge.is_some() {
                        "Merge"
                    } else {
                        "File"
                    },
                    paths,
                ))
            }
            TabView::Hex(view) => Some(("File", view.read(cx).export_paths()?)),
            TabView::Image(view) => Some(("File", view.read(cx).export_paths()?)),
            TabView::Folder(view) => view
                .read(cx)
                .can_export()
                .then(|| ("Folder", view.read(cx).roots().to_vec())),
            TabView::Repository(view) => {
                Some(("Version control", vec![view.read(cx).root().into()]))
            }
        }
    }

    fn busy(&self, cx: &App) -> bool {
        self.switching
            || self.text().is_some_and(|text| text.read(cx).busy.is_some())
            || match &self.view {
                TabView::Text(_) | TabView::Hex(_) => false,
                TabView::Image(view) => view.read(cx).busy(),
                TabView::Folder(view) => view.read(cx).is_busy(),
                TabView::Repository(view) => view.read(cx).busy(),
            }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.text()
            .is_some_and(|view| view.read(cx).has_unsaved(cx))
    }

    fn release(&self, window: &mut Window, cx: &mut App) {
        if let Some(view) = self.text() {
            view.update(cx, |view, cx| view.release_documents(cx));
        }
        match &self.view {
            TabView::Hex(view) => view.update(cx, |view, cx| view.release(cx)),
            TabView::Folder(view) => view.update(cx, |view, cx| view.release(cx)),
            TabView::Image(view) => view.update(cx, |view, cx| view.release(window, cx)),
            TabView::Text(_) | TabView::Repository(_) => {}
        }
    }

    fn label(&self, cx: &App) -> String {
        match &self.view {
            TabView::Text(view) => {
                let view = view.read(cx);
                let names: Vec<_> = Side::ALL
                    .into_iter()
                    .filter_map(|side| view.pane(side).doc.as_ref().map(|doc| doc.name.as_str()))
                    .collect();
                names.join(" ↔ ")
            }
            TabView::Image(view) => view.read(cx).title(),
            TabView::Hex(_) | TabView::Folder(_) | TabView::Repository(_) => self.title.clone(),
        }
    }

    fn element(&self) -> AnyElement {
        match &self.view {
            TabView::Text(view) => view.clone().into_any_element(),
            TabView::Hex(view) => view.clone().into_any_element(),
            TabView::Image(view) => view.clone().into_any_element(),
            TabView::Folder(view) => view.clone().into_any_element(),
            TabView::Repository(view) => view.clone().into_any_element(),
        }
    }
}

#[derive(Clone, Copy)]
enum CloseTarget {
    Tab(usize),
    Window,
}

impl CloseTarget {
    fn includes(self, id: usize) -> bool {
        match self {
            Self::Tab(tab) => tab == id,
            Self::Window => true,
        }
    }
}

struct CloseDraft {
    tab: usize,
    side: Side,
    role: &'static str,
    name: SharedString,
    file: Option<FileBinding>,
    text: Rope,
}

impl CloseDraft {
    fn matches(&self, current: &Self) -> bool {
        self.tab == current.tab
            && self.side == current.side
            && self.file == current.file
            && delta::same_snapshot(&self.text, &current.text)
    }
}

#[derive(Clone)]
struct DialogReturnFocus {
    tab: Option<usize>,
    handle: Option<WeakFocusHandle>,
}

struct ClosePrompt {
    target: CloseTarget,
    drafts: Vec<CloseDraft>,
    focus: FocusHandle,
    cancel: FocusHandle,
    return_focus: DialogReturnFocus,
    changed: bool,
}

struct CloseSave {
    target: CloseTarget,
    tab: usize,
    approved: Vec<CloseDraft>,
}

pub(crate) struct Workbench {
    state: Arc<AppState>,
    folders: Arc<FolderStore>,
    tabs: Vec<Tab>,
    tab_scroll: ScrollHandle,
    tab_layout: Rc<Cell<Option<chrome::TabLayout>>>,
    #[cfg(test)]
    chrome_bounds: [crate::OverviewBounds; 8],
    #[cfg(test)]
    add_input_bounds: crate::OverviewBounds,
    next_id: usize,
    next_folder_batch: u64,
    active: Option<usize>,
    window_search: Rc<RefCell<WindowSearch>>,
    window_text_options: Rc<WindowTextOptions>,
    selection_clock: u64,
    // Automatic selection of a folder's next child stays within the same open operation.
    navigation: Rc<Cell<u64>>,
    home: Composer,
    picker: bool,
    opening: Option<Opening>,
    opening_list: Option<(OpenOrigin, FolderOpeningList)>,
    launch_merge: Option<usize>,
    queue: VecDeque<OpenJob>,
    recent: Vec<OpenRequest>,
    error: Option<String>,
    info: Option<String>,
    confirm_close: Option<Rc<ClosePrompt>>,
    saving_close: Option<CloseSave>,
    settings: SettingsState,
    focus: FocusHandle,
    _settings_observers: Vec<Subscription>,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    launch_task: Option<Task<()>>,
}

impl Workbench {
    fn accepts_file_drop(&self) -> bool {
        !self.settings.has_overlay()
            && !self.picker
            && self.confirm_close.is_none()
            && self.saving_close.is_none()
    }

    fn launch_controls_available(&self) -> bool {
        !self.picker
            && self.confirm_close.is_none()
            && self.saving_close.is_none()
            && !self.settings.has_overlay()
    }

    fn can_launch_from_menu(&self) -> bool {
        self.launch_controls_available() && self.opening.is_none()
    }

    fn can_open_recent(&self) -> bool {
        let interactive = |origin| {
            matches!(
                origin,
                Some(OpenOrigin::Home(_) | OpenOrigin::Composer(_) | OpenOrigin::Tab { .. })
            )
        };
        self.launch_controls_available()
            && self.launch_merge.is_none()
            && self
                .opening
                .as_ref()
                .is_none_or(|opening| interactive(opening.origin))
            && self.queue.iter().all(
                |job| matches!(job, OpenJob::Comparison(request) if interactive(request.origin)),
            )
    }

    fn open_recent(&mut self, request: OpenRequest, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_open_recent() {
            // The current worker still owns its result. Queue the new origin so
            // the previous result is discarded when it arrives.
            self.cancel_opening(cx);
            if self.active.is_none() {
                self.home.invalidate();
            }
            self.open_from_current_view(request, window, cx);
            self.finish_ready_open(window, cx);
        }
    }

    fn compare_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.entity().downgrade();
        action(
            "compare-menu",
            tr!("比较", "Compare"),
            self.can_launch_from_menu(),
        )
        .ghost()
        .icon(IconName::FileDiff)
        .dropdown_caret(true)
        .tooltip(tr!("新建比较", "New comparison"))
        .dropdown_menu(move |mut menu, _, cx| {
            let alternate = owner.upgrade().and_then(|workbench| {
                let workbench = workbench.read(cx);
                let tab = workbench
                    .tabs
                    .iter()
                    .find(|tab| Some(tab.id) == workbench.active)?;
                let format = tab.format_destination(cx)?;
                Some((tab.id, format, tab.busy(cx)))
            });
            if let Some((id, format, busy)) = alternate {
                let owner = owner.clone();
                menu = menu
                    .item(
                        PopupMenuItem::new(format.new_tab_label())
                            .icon(match format {
                                pair_format::PairFormat::Text => IconName::FileText,
                                pair_format::PairFormat::Hex => IconName::Hash,
                            })
                            .disabled(busy)
                            .on_click(move |_, window, cx| {
                                let owner = owner.clone();
                                window.defer(cx, move |window, cx| {
                                    let _ = owner.update(cx, |view, cx| {
                                        view.open_pair_format_in_new_tab(id, format, window, cx);
                                    });
                                });
                            }),
                    )
                    .separator();
            }
            for (mode, directories, label, icon) in [
                (
                    OpenMode::Auto,
                    false,
                    tr!("比较文件…", "Compare files…"),
                    IconName::FileText,
                ),
                (
                    OpenMode::Folder,
                    true,
                    tr!("比较目录…", "Compare folders…"),
                    IconName::Folder,
                ),
                (
                    OpenMode::Folder,
                    false,
                    tr!("比较归档…", "Compare archives…"),
                    IconName::Archive,
                ),
                (
                    OpenMode::Image,
                    false,
                    tr!("比较图片…", "Compare images…"),
                    IconName::Image,
                ),
                (
                    OpenMode::Text,
                    false,
                    tr!("按文本比较…", "Compare as text…"),
                    IconName::FileText,
                ),
                (
                    OpenMode::Hex,
                    false,
                    tr!("按十六进制比较…", "Compare as hex…"),
                    IconName::Hash,
                ),
                (
                    OpenMode::Repository,
                    true,
                    tr!("版本库…", "Version control…"),
                    IconName::GitBranch,
                ),
            ] {
                let owner = owner.clone();
                menu = menu.item(PopupMenuItem::new(label).icon(icon).on_click(
                    move |_, window, cx| {
                        let owner = owner.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                view.start_comparison(mode, Some(directories), window, cx);
                            });
                        });
                    },
                ));
            }
            let owner = owner.clone();
            menu.separator().item(
                PopupMenuItem::new(tr!("新比较标签页", "New comparison tab"))
                    .icon(IconName::Plus)
                    .on_click(move |_, window, cx| {
                        let owner = owner.clone();
                        window.defer(cx, move |window, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                this.start_comparison(OpenMode::Auto, None, window, cx);
                            });
                        });
                    }),
            )
        })
    }

    fn recent_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.entity().downgrade();
        action("recent-menu", tr!("最近", "Recent"), self.can_open_recent())
            .ghost()
            .dropdown_caret(true)
            .tooltip(tr!("最近比较", "Recent comparisons"))
            .dropdown_menu(move |mut menu, _, cx| {
                let Some(workbench) = owner.upgrade() else {
                    return menu;
                };
                let recent = &workbench.read(cx).recent;
                if recent.is_empty() {
                    return menu.item(PopupMenuItem::label(tr!(
                        "没有最近比较",
                        "No recent comparisons"
                    )));
                }
                for request in recent.iter().cloned() {
                    let title = request
                        .paths
                        .iter()
                        .map(|path| path_name(path))
                        .collect::<Vec<_>>()
                        .join(" ↔ ");
                    let label = format!("{} · {title}", request.mode.label());
                    let owner = owner.clone();
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        let owner = owner.clone();
                        let request = request.clone();
                        window.defer(cx, move |window, cx| {
                            let _ =
                                owner.update(cx, |view, cx| view.open_recent(request, window, cx));
                        });
                    }));
                }
                menu
            })
    }

    pub(crate) fn with_preferences(
        launch: LaunchSpec,
        settings: SettingsState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::i18n::set_language(settings.data.language);
        let view = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            view.update(cx, |this, cx| this.on_window_close(window, cx))
                .unwrap_or(true)
        });
        if launch.blank || launch.comparison_file.is_some() || !launch.comparisons.is_empty() {
            cx.on_next_frame(window, move |this, window, cx| {
                this.apply_launch(launch, window, cx)
            });
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let state = AppState::new();
        let mut this = Self {
            folders: state.folders.clone(),
            state,
            tabs: vec![],
            tab_scroll: ScrollHandle::new(),
            tab_layout: Default::default(),
            #[cfg(test)]
            chrome_bounds: Default::default(),
            #[cfg(test)]
            add_input_bounds: Default::default(),
            next_id: 1,
            next_folder_batch: 0,
            active: None,
            window_search: Default::default(),
            window_text_options: Default::default(),
            selection_clock: 0,
            navigation: Default::default(),
            home: Composer::default(),
            picker: false,
            opening: None,
            opening_list: None,
            launch_merge: None,
            queue: VecDeque::new(),
            recent: settings
                .data
                .recent
                .iter()
                .map(OpenRequest::from_recent)
                .collect(),
            error: None,
            info: None,
            confirm_close: None,
            saving_close: None,
            settings,
            focus,
            _settings_observers: vec![],
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            launch_task: None,
        };
        this._settings_observers = this.observe_preferences(window, cx);
        this
    }

    fn apply_launch(&mut self, launch: LaunchSpec, window: &mut Window, cx: &mut Context<Self>) {
        let mut jobs = Vec::new();
        if launch.blank {
            jobs.push(OpenJob::Blank);
        }
        let saved = launch.comparison_file.map(PathBuf::from);
        if let Some(path) = &saved {
            jobs.push(OpenJob::Comparison(OpenRequest::new(
                vec![path.clone()],
                OpenMode::Saved,
            )));
        }
        for group in launch.comparisons {
            let paths: Vec<_> = group.paths.into_iter().map(PathBuf::from).collect();
            let mode = match paths.as_slice() {
                [] => continue,
                [path] if saved.as_ref() == Some(path) => continue,
                // Positional paths can also name a repository directory with this suffix.
                // Resolve the actual type on the loader thread; explicit --comparison-file stays strict.
                [path] if is_saved(path) => OpenMode::Auto,
                [_] => OpenMode::Repository,
                [_, _] if group.auto_merge => OpenMode::AutoFiles,
                [_, _, _] if group.auto_merge => OpenMode::Merge,
                _ => OpenMode::Auto,
            };
            let mut request = OpenRequest::new(paths, mode);
            request.labels = group.labels;
            request.auto_compare = group.auto_compare;
            request.auto_merge = group.auto_merge;
            request.output = group.output.map(PathBuf::from);
            jobs.push(OpenJob::Comparison(request));
        }
        if !jobs.is_empty() {
            self.enqueue_jobs(jobs, window, cx);
        }
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub(crate) fn listen_for_launches(
        inbox: async_channel::Receiver<LaunchSpec>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Process this instance's command line before draining launches that
        // arrived while its window was being created.
        cx.on_next_frame(window, |this, window, cx| {
            this.launch_task = Some(cx.spawn_in(window, async move |view, cx| {
                while let Ok(launch) = inbox.recv().await {
                    if view
                        .update_in(cx, |view, window, cx| {
                            #[cfg(target_os = "macos")]
                            cx.activate(true);
                            activate_existing_window(window);
                            view.apply_launch(launch, window, cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        });
    }

    fn open_paths(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_none() {
            self.assign_home(None, paths, window, cx);
            return;
        }
        match paths.len() {
            0 => {}
            1..=3 => {
                self.open_from_current_view(OpenRequest::new(paths, OpenMode::Auto), window, cx);
            }
            _ => self.report(
                tr!("一次最多拖入三项。", "Drop up to three inputs at once."),
                cx,
            ),
        }
    }

    fn report(&mut self, error: impl Into<String>, cx: &mut Context<Self>) {
        self.error = Some(error.into());
        cx.notify();
    }

    fn enqueue(
        &mut self,
        requests: impl IntoIterator<Item = OpenRequest>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.enqueue_jobs(requests.into_iter().map(OpenJob::Comparison), window, cx);
    }

    fn enqueue_jobs(
        &mut self,
        jobs: impl IntoIterator<Item = OpenJob>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.opening.is_none() && self.queue.is_empty() {
            self.error = None;
        }
        self.queue.extend(jobs);
        self.drive_open(window, cx);
        cx.notify();
    }

    fn open_is_current(&self, origin: Option<OpenOrigin>, cx: &App) -> bool {
        match origin {
            Some(OpenOrigin::Home(epoch)) => self.active.is_none() && self.home.epoch == epoch,
            Some(OpenOrigin::Composer(epoch)) => self.active.is_none() && self.home.epoch == epoch,
            Some(OpenOrigin::Tab { id, navigation }) => {
                self.active == Some(id) && self.navigation.get() == navigation
            }
            Some(OpenOrigin::Folder { id, navigation, revision, .. }) => {
                self.navigation.get() == navigation && self.tabs.iter().any(|tab| {
                    tab.id == id && matches!(&tab.view, TabView::Folder(view) if view.read(cx).revision() == revision)
                })
            }
            None => true,
        }
    }

    fn drive_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            self.cancel_stale_open(cx);
            return;
        }
        // Later launch groups can use the output path of an automatic merge.
        if let Some(id) = self.launch_merge {
            if self.busy(CloseTarget::Tab(id), cx) {
                return;
            }
            self.launch_merge = None;
        }
        let mut request = loop {
            let request = match self.queue.pop_front() {
                Some(OpenJob::Comparison(request)) => request,
                Some(OpenJob::Blank) => {
                    self.select(None, window, cx);
                    self.home.clear();
                    self.error = None;
                    self.info = None;
                    continue;
                }
                None => return,
            };
            if self.open_is_current(request.origin, cx) {
                break request;
            }
            cx.background_spawn(async move { drop(request) }).detach();
        };
        let opening = Opening::new(request.origin.take());
        let cancel = opening.cancel.clone();
        let state = self.state.clone();
        let folders = self.folders.clone();
        let scan_options = preferences::scan_options(&self.settings.data.folder);
        let (progress, progress_rx) = async_channel::bounded(2);
        let work = cx.background_spawn(async move {
            let mut request = expand_request(request)?;
            let loaded = load(
                state,
                folders,
                &mut request,
                scan_options,
                &cancel,
                progress,
            )?;
            Ok::<_, String>((request, loaded))
        });
        self.observe_open(opening, progress_rx, work, window, cx);
    }

    fn cancel_opening(&mut self, cx: &mut Context<Self>) {
        if let Some(opening) = self.opening.as_mut().filter(|opening| opening.can_cancel()) {
            opening.restart_folder = false;
            opening.cancel.store(true, Ordering::Relaxed);
            self.opening_list = None;
            cx.notify();
        }
    }

    fn restart_opening_folder_if_rules_changed(&mut self, cx: &mut Context<Self>) {
        let Some(opening) = self.opening.as_mut().filter(|opening| !opening.cancelled()) else {
            return;
        };
        if opening
            .folder
            .as_ref()
            .is_some_and(|folder| folder.rules_changed(&self.settings.data.folder))
        {
            opening.restart_folder = true;
            opening.cancel.store(true, Ordering::Relaxed);
            self.opening_list = None;
            cx.notify();
        }
    }

    fn cancel_stale_open(&mut self, cx: &mut Context<Self>) {
        if self
            .opening
            .as_ref()
            .is_some_and(|opening| !self.open_is_current(opening.origin, cx))
        {
            self.cancel_opening(cx);
        }
    }

    fn visible_opening_list(&self, cx: &App) -> Option<&FolderOpeningList> {
        self.opening_list
            .as_ref()
            .filter(|(origin, _)| self.open_is_current(Some(*origin), cx))
            .map(|(_, list)| list)
    }

    fn observe_open(
        &mut self,
        opening: Opening,
        progress_rx: async_channel::Receiver<FolderOpenProgress>,
        work: Task<OpenResult>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.opening = Some(opening);
        let listing_origin =
            self.active
                .map_or(OpenOrigin::Home(self.home.epoch), |id| OpenOrigin::Tab {
                    id,
                    navigation: self.navigation.get(),
                });
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(FolderOpenProgress { folder, page }) = progress_rx.recv().await {
                let _ = this.update_in(cx, |this, _, cx| {
                    this.cancel_stale_open(cx);
                    let Some(opening) =
                        this.opening.as_mut().filter(|opening| !opening.cancelled())
                    else {
                        return;
                    };
                    if opening.folder.is_none() {
                        opening.folder = Some(folder.clone());
                        this.restart_opening_folder_if_rules_changed(cx);
                    }
                    if let Some(page) = page
                        && this
                            .opening
                            .as_ref()
                            .is_some_and(|opening| !opening.cancelled())
                        && this.open_is_current(Some(listing_origin), cx)
                    {
                        if let Some((_, list)) = &mut this.opening_list {
                            list.update(page);
                        } else {
                            this.opening_list = Some((
                                listing_origin,
                                FolderOpeningList::new(folder.request.paths.clone(), page),
                            ));
                        }
                        cx.notify();
                    }
                });
            }
            let loaded = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.opening.as_mut().expect("current open request").ready = Some(loaded);
                this.finish_ready_open(window, cx);
            });
        })
        .detach();
    }

    fn finish_ready_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(opening) = self.opening.as_ref().filter(|open| open.ready.is_some()) else {
            return;
        };
        let origin = opening.origin;
        let current = self.open_is_current(origin, cx);
        // Keep a ready comparison available while the user is choosing or validating a new input.
        if current
            && matches!(origin, Some(OpenOrigin::Composer(_)))
            && opening.can_cancel()
            && (self.picker || self.home.busy())
        {
            return;
        }
        let mut opening = self.opening.take().expect("ready open request");
        self.opening_list = None;
        if current
            && opening.restart_folder
            && let Some(folder) = &opening.folder
        {
            // The new attempt takes the latest rules and keeps its place in the queue.
            let mut request = folder.request.clone();
            request.origin = origin;
            self.queue.push_front(OpenJob::Comparison(request));
        }
        let discard = opening.cancelled() || !current;
        let result = opening.ready.take().expect("ready open result");
        if (discard || result.is_err())
            && let Some(OpenOrigin::Folder { batch, .. }) = origin
        {
            // The source folder can enqueue a separate batch while this one loads.
            let (discarded, pending): (VecDeque<_>, VecDeque<_>) = std::mem::take(&mut self.queue)
                .into_iter()
                .partition(|job| {
                    matches!(
                        job,
                        OpenJob::Comparison(OpenRequest {
                            origin: Some(OpenOrigin::Folder { batch: queued, .. }),
                            ..
                        }) if *queued == batch
                    )
                });
            self.queue = pending;
            if !discarded.is_empty() {
                cx.background_spawn(async move { drop(discarded) }).detach();
            }
        }
        match result {
            stale if discard => {
                // A discarded folder scan can own a large tree and extracted archives.
                cx.background_spawn(async move { drop(stale) }).detach();
            }
            Ok((request, loaded)) => self.add_tab(request, loaded, origin, window, cx),
            Err(error) if matches!(origin, Some(OpenOrigin::Home(_) | OpenOrigin::Composer(_))) => {
                self.home.error = Some(error);
            }
            Err(error) => self.report(error, cx),
        }
        self.drive_open(window, cx);
        self.resume_home_intake(window, cx);
        cx.notify();
    }

    fn add_tab(
        &mut self,
        mut request: OpenRequest,
        loaded: Loaded,
        origin: Option<OpenOrigin>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_id;
        self.next_id += 1;
        if let (Some((adapter, entry)), Loaded::Text(pending)) = (&request.repository_entry, &loaded)
        {
            let path = &entry.path;
            if adapter == "git" && entry.state == EntryState::Conflict {
                request.labels = vec![trf!("{path}（共同祖先）", "{path} (merge base)"), path.clone()];
            }
            // The working-tree file can move or reappear after the status scan.
            if pending.docs.as_ref().is_some_and(|docs| !docs[1].meta.has_backing_file) {
                request.labels[1] = trf!("{path}（缺失）", "{path} (missing)");
            }
        }
        let source_folder = request.source_folder;
        let mut launch_children = None;
        let from_composer = matches!(origin, Some(OpenOrigin::Composer(_)));
        let activate = !from_composer || self.home.error.is_none();
        let title = request
            .paths
            .iter()
            .map(|path| path_name(path))
            .collect::<Vec<_>>()
            .join(" ↔ ");
        if !request.requires_protection() && request.repository_entry.is_none() {
            let kind = match &loaded {
                Loaded::Text(_) => RecentKind::Text,
                Loaded::Merge(_) => RecentKind::Merge,
                Loaded::Hex(_) => RecentKind::Hex,
                Loaded::Image(_) => RecentKind::Image,
                Loaded::Folder(_) => RecentKind::Folder,
                Loaded::Repository(_) => RecentKind::Repository,
            };
            let paths = match &loaded {
                Loaded::Repository(status) => vec![PathBuf::from(&status.root)],
                Loaded::Folder(pending) => pending
                    .summary
                    .as_ref()
                    .unwrap()
                    .roots
                    .iter()
                    .map(PathBuf::from)
                    .collect(),
                _ => request.paths.clone(),
            };
            self.remember_recent(
                RecentComparison {
                    kind,
                    auto_detect: kind == RecentKind::Text && request.mode != OpenMode::Text,
                    encodings: request.recent_encodings(kind),
                    paths,
                    labels: request.labels.clone(),
                },
                window,
                cx,
            );
        }
        let mut watches = vec![];
        let view = match loaded {
            Loaded::Text(pending) => {
                let (view, subscriptions) =
                    self.build_text_pair(id, &request, pending, activate, window, cx);
                watches = subscriptions;
                TabView::Text(view)
            }
            Loaded::Merge(mut pending) => {
                let state = pending.state.clone();
                let view = cx.new(|cx| Workspace::new_comparison(state, true, window, cx));
                view.update(cx, |view, cx| {
                    view.window_search = self.window_search.clone();
                    view.window_text_options = self.window_text_options.clone();
                    view.set_visible(activate, cx);
                    assign_labels(view, &request.labels);
                    view.apply_display(self.settings.data.text, window, cx);
                    view.apply_compare(&self.settings.data.compare, window, cx);
                    view.install_merge(
                        pending.docs.take().expect("prepared merge documents"),
                        request.decoders,
                        window,
                        cx,
                    );
                    if request.auto_merge {
                        view.start_merge(MergeOperation::Auto, request.output, window, cx);
                    }
                });
                if request.auto_merge {
                    self.launch_merge = Some(id);
                }
                watches.push(cx.subscribe_in(&view, window, Self::on_preference_event));
                watches.push(cx.subscribe_in(&view, window, Self::on_text_open));
                watches.push(cx.subscribe_in(&view, window, Self::on_text_inputs_changed));
                watches.push(cx.observe_in(&view, window, move |this, _, window, cx| {
                    this.tab_changed(id, window, cx)
                }));
                TabView::Text(view)
            }
            Loaded::Hex(data) => TabView::Hex(cx.new(|cx| HexView::new(data, request, window, cx))),
            Loaded::Image(data) => {
                let view = cx.new(|cx| {
                    let mut view = ImageView::new(data, request, self.folders.clone(), window, cx);
                    view.set_visible(activate, cx);
                    view
                });
                watches.push(cx.subscribe_in(
                    &view,
                    window,
                    |this, view, event: &ImageChanged, window, cx| {
                        if matches!(event, ImageChanged::Inputs)
                            && let Some(recent) = view.read(cx).recent()
                        {
                            this.remember_recent(recent, window, cx);
                        }
                        cx.notify();
                    },
                ));
                TabView::Image(view)
            }
            Loaded::Repository(status) => {
                let view = cx.new(|cx| RepositoryView::new(status, window, cx));
                watches.push(cx.subscribe_in(
                    &view,
                    window,
                    move |this, _, event: &WorkspacePicker, window, cx| {
                        this.pick_from_workspace(id, *event, window, cx);
                    },
                ));
                watches.push(cx.subscribe_in(
                    &view,
                    window,
                    move |this, _, event: &OpenTabs, window, cx| {
                        this.open_from_tab(id, event, window, cx);
                    },
                ));
                watches.push(cx.observe_in(&view, window, |_, _, _, cx| cx.notify()));
                TabView::Repository(view)
            }
            Loaded::Folder(mut pending) => {
                let store = pending.store.clone();
                let summary = pending.summary.take().expect("prepared folder comparison");
                let view = cx.new(|cx| {
                    FolderView::new_with_preferences(
                        store,
                        summary,
                        &self.settings.data.folder,
                        self.navigation.clone(),
                        window,
                        cx,
                    )
                });
                if let Some(result) = pending.children.take() {
                    launch_children = view.update(cx, |folder, _| {
                        folder
                            .finish_open_requests(result)
                            .map(|files| (folder.revision(), files))
                    });
                }
                watches.push(cx.subscribe_in(&view, window, Self::on_preference_event));
                watches.push(cx.subscribe_in(
                    &view,
                    window,
                    move |this, _, event: &WorkspacePicker, window, cx| {
                        this.pick_from_workspace(id, *event, window, cx);
                    },
                ));
                watches.push(cx.subscribe_in(
                    &view,
                    window,
                    move |this, _, event: &OpenFolderFiles, window, cx| {
                        this.open_folder_files(id, event, window, cx);
                    },
                ));
                watches.push(cx.observe_in(&view, window, |_, _, _, cx| cx.notify()));
                TabView::Folder(view)
            }
        };
        self.tabs.push(Tab {
            id,
            last_used: 0,
            title,
            view,
            source_folder,
            _watches: watches,
            parked_text: None,
            switching: false,
        });
        if from_composer {
            self.home.remember_opened(id);
        }
        if let Some(OpenOrigin::Folder {
            id: source, mark, ..
        }) = origin
        {
            if let Some(row) = mark
                && let Some(TabView::Folder(folder)) = self
                    .tabs
                    .iter()
                    .find(|tab| tab.id == source)
                    .map(|tab| &tab.view)
            {
                folder.update(cx, |view, cx| view.acknowledge_mark(row, cx));
            }
            self.activate(Some(id), window, cx);
        } else if activate {
            self.select(Some(id), window, cx);
        }
        if let Some((revision, files)) = launch_children {
            let children = self.folder_jobs(id, self.navigation.get(), revision, files);
            for job in children.rev() {
                self.queue.push_front(job);
            }
        }
    }

    fn open_folder_files(
        &mut self,
        id: usize,
        event: &OpenFolderFiles,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id) || self.navigation.get() != event.navigation {
            return;
        }
        let jobs = self.folder_jobs(id, event.navigation, event.revision, event.files.clone());
        self.enqueue_jobs(jobs, window, cx);
    }

    fn folder_jobs(
        &mut self,
        id: usize,
        navigation: u64,
        revision: FolderRevision,
        files: Vec<(OpenRequest, Option<u32>)>,
    ) -> impl DoubleEndedIterator<Item = OpenJob> + use<> {
        let batch = self.next_folder_batch;
        self.next_folder_batch = batch.wrapping_add(1);
        files.into_iter().map(move |(mut request, mark)| {
            request.source_folder = Some(id);
            request.origin = Some(OpenOrigin::Folder {
                id,
                navigation,
                revision,
                batch,
                mark,
            });
            OpenJob::Comparison(request)
        })
    }

    fn build_text_pair(
        &self,
        id: usize,
        request: &OpenRequest,
        mut pending: PendingText<2>,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<Workspace>, Vec<Subscription>) {
        let state = pending.state.clone();
        let view = cx.new(|cx| Workspace::new(state, window, cx));
        view.update(cx, |view, cx| {
            view.window_search = self.window_search.clone();
            view.window_text_options = self.window_text_options.clone();
            view.set_visible(visible, cx);
            view.force_text = request.mode == OpenMode::Text;
            assign_labels(view, &request.labels);
            view.apply_display(self.settings.data.text, window, cx);
            view.apply_compare(&self.settings.data.compare, window, cx);
            let [left, right, _] = request.decoders;
            view.install_pair(
                pending.docs.take().expect("prepared text pair"),
                [left, right],
                window,
                cx,
            );
        });
        let watches = vec![
            cx.subscribe_in(&view, window, Self::on_preference_event),
            cx.subscribe_in(&view, window, Self::on_text_open),
            cx.subscribe_in(&view, window, Self::on_text_inputs_changed),
            cx.subscribe_in(&view, window, Self::on_view_hex),
            cx.observe_in(&view, window, move |this, _, window, cx| {
                this.tab_changed(id, window, cx)
            }),
        ];
        (view, watches)
    }

    fn on_view_hex(
        &mut self,
        entity: &Entity<Workspace>,
        _: &ViewHex,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.tabs.iter().find_map(|tab| {
            (self.active == Some(tab.id)
                && matches!(&tab.view, TabView::Text(text) if text == entity))
            .then_some(tab.id)
        }) {
            self.switch_pair_format(id, pair_format::PairFormat::Hex, window, cx);
        }
    }

    fn on_text_open(
        &mut self,
        entity: &Entity<Workspace>,
        event: &OpenTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| matches!(&tab.view, TabView::Text(text) if text == entity))
        {
            self.open_from_tab(tab.id, event, window, cx);
        }
    }

    fn open_from_tab(
        &mut self,
        id: usize,
        event: &OpenTabs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| tab.id == id && self.active == Some(id))
        else {
            return;
        };
        let source_folder = self.folder_origin(tab);
        let origin = self.begin_tab_open(id);
        self.enqueue(
            event.0.iter().cloned().map(|mut request| {
                request.source_folder = source_folder;
                request.origin = Some(origin);
                request
            }),
            window,
            cx,
        );
    }

    fn on_text_inputs_changed(
        &mut self,
        entity: &Entity<Workspace>,
        _: &TextInputsChanged,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .tabs
            .iter_mut()
            .find(|tab| matches!(&tab.view, TabView::Text(text) if text == entity))
        else {
            return;
        };
        let workspace = entity.read(cx);
        tab.title = workspace
            .sides()
            .iter()
            .filter_map(|&side| {
                workspace
                    .pane(side)
                    .doc
                    .as_ref()
                    .map(|doc| doc.name.as_str())
            })
            .collect::<Vec<_>>()
            .join(" ↔ ");
        let id = tab.id;
        if let Some((_, paths)) = tab.saved_comparison(cx) {
            self.home.verify_tab_paths(id, &paths);
            let kind = if workspace.merge.is_some() {
                RecentKind::Merge
            } else {
                RecentKind::Text
            };
            let labels = workspace
                .sides()
                .iter()
                .map(|&side| workspace.labels[side.index()].clone().unwrap_or_default())
                .collect();
            self.remember_recent(
                RecentComparison {
                    kind,
                    auto_detect: kind == RecentKind::Text && !workspace.force_text,
                    encodings: workspace.pane_encodings(),
                    paths: paths.into_iter().map(PathBuf::from).collect(),
                    labels,
                },
                window,
                cx,
            );
        } else {
            self.home.forget_tab(id);
        }
        cx.notify();
    }

    fn on_preference_event<T: 'static>(
        &mut self,
        _: &Entity<T>,
        event: &PreferencesChanged,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let PreferencesChanged::Folder(folder) = event {
            // The folder toolbar has already applied the options to its own scan.
            self.apply_folder_preferences(folder, false, window, cx);
        } else {
            self.apply_preferences(event, window, cx);
        }
    }

    fn save_comparison(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker {
            return;
        }
        let Some(((kind, paths), file_view, encodings, labels)) = self
            .active
            .and_then(|id| self.tabs.iter().find(|tab| tab.id == id))
            .and_then(|tab| {
                let saved = tab.saved_comparison(cx)?;
                let file_view = match &tab.view {
                    TabView::Text(_) if saved.0 == "File" => Some(SavedFileView::Text),
                    TabView::Hex(_) => Some(SavedFileView::Hex),
                    TabView::Image(_) => Some(SavedFileView::Image),
                    _ => None,
                };
                let (encodings, labels) = if let TabView::Text(view) = &tab.view {
                    let workspace = view.read(cx);
                    let labels = workspace.sides().iter()
                        .map(|side| workspace.labels[side.index()].clone().unwrap_or_default())
                        .collect::<Vec<_>>();
                    (workspace.pane_encodings(), labels)
                } else {
                    (Vec::new(), Vec::new())
                };
                Some((saved, file_view, encodings, labels))
            })
        else {
            return;
        };
        let picker = crate::path_picker::ExportFormat::Comparison.pick_destination(window, cx);
        let state = self.state.clone();
        self.picker = true;
        self.error = None;
        self.info = None;
        cx.spawn_in(window, async move |this, cx| {
            let result = match picker.await {
                Ok(Some(path)) => {
                    cx.background_spawn(async move {
                        export_comparison(&state, &path, kind, &paths, file_view, &encodings, &labels)?;
                        Ok(Some(path))
                    })
                    .await
                }
                Err(error) => Err(error),
                Ok(None) => Ok(None),
            };
            let _ = this.update_in(cx, |this, _, cx| {
                this.picker = false;
                match result {
                    Ok(Some(path)) => {
                        this.info = Some(trf!(
                            "已保存比较：{}",
                            "Comparison saved: {}",
                            path.display()
                        ))
                    }
                    Ok(None) => {}
                    Err(error) => this.report(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn begin_tab_open(&self, id: usize) -> OpenOrigin {
        let navigation = self.navigation.get().wrapping_add(1);
        self.navigation.set(navigation);
        OpenOrigin::Tab { id, navigation }
    }

    fn select(&mut self, id: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if self.active != id {
            self.navigation.set(self.navigation.get().wrapping_add(1));
        }
        self.activate(id, window, cx);
    }

    fn activate(&mut self, id: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        if self.active != id {
            if self.active.is_none() {
                self.home.invalidate();
            }
            for (target, visible) in [(self.active, false), (id, true)] {
                let Some(tab) = self.tabs.iter().find(|tab| Some(tab.id) == target) else {
                    continue;
                };
                match &tab.view {
                    TabView::Text(view) => {
                        view.update(cx, |view, cx| {
                            if !visible {
                                view.suspend_window_search(cx);
                            }
                            view.set_visible(visible, cx);
                        });
                    }
                    TabView::Image(view) => {
                        view.update(cx, |view, cx| view.set_visible(visible, cx))
                    }
                    TabView::Folder(view) if !visible => view.update(cx, FolderView::deactivate),
                    TabView::Repository(view) if !visible => {
                        view.update(cx, RepositoryView::deactivate)
                    }
                    _ => {}
                }
            }
            if let Some(id) = id
                && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
            {
                self.selection_clock += 1;
                tab.last_used = self.selection_clock;
            }
        }
        self.active = id;
        self.cancel_stale_open(cx);
        if let Some(id) = id {
            if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
                self.tab_scroll.scroll_to_item(index);
                if let TabView::Text(view) = &self.tabs[index].view {
                    view.update(cx, |view, cx| view.resume_window_search(window, cx));
                }
            }
            cx.on_next_frame(window, move |this, window, cx| {
                if this.active != Some(id)
                    || this.settings.has_overlay()
                    || this.confirm_close.is_some()
                {
                    return;
                }
                match this
                    .tabs
                    .iter()
                    .find(|tab| tab.id == id)
                    .map(|tab| &tab.view)
                {
                    Some(TabView::Text(view)) => {
                        view.update(cx, |view, cx| {
                            if !view.focus_tab_search(window, cx) {
                                view.focus_active(window, cx);
                            }
                        });
                    }
                    Some(TabView::Folder(view)) => {
                        view.update(cx, |view, cx| view.focus_current(window, cx));
                    }
                    Some(TabView::Repository(view)) => {
                        view.read(cx).list_focus_handle().focus(window, cx);
                    }
                    Some(TabView::Hex(view))
                        if view
                            .read(cx)
                            .comparison()
                            .is_some_and(|data| data.row_count() > 0) =>
                    {
                        view.read(cx).list_focus_handle().focus(window, cx);
                    }
                    _ => this.focus.focus(window, cx),
                }
            });
        } else if !self.settings.has_overlay() && self.confirm_close.is_none() {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn next_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            let index = self
                .active
                .and_then(|id| self.tabs.iter().position(|tab| tab.id == id))
                .map_or(0, |index| (index + 1) % self.tabs.len());
            self.select(Some(self.tabs[index].id), window, cx);
        }
    }

    fn folder_origin(&self, tab: &Tab) -> Option<usize> {
        let source = tab.source_folder?;
        self.tabs
            .iter()
            .any(|tab| tab.id == source && matches!(&tab.view, TabView::Folder(_)))
            .then_some(source)
    }

    fn back_to_folder(
        &mut self,
        child: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.active != Some(child) || !self.can_launch_from_menu() {
            return false;
        }
        let Some(source) = self
            .tabs
            .iter()
            .find(|tab| tab.id == child)
            .and_then(|tab| self.folder_origin(tab))
        else {
            return false;
        };
        self.select(Some(source), window, cx);
        true
    }

    fn back_to_files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_launch_from_menu()
            || !self
                .tabs
                .iter()
                .any(|tab| Some(tab.id) == self.active && tab.offers_back_to_files())
        {
            return false;
        }
        let target = self
            .tabs
            .iter()
            .filter(|tab| Some(tab.id) != self.active && tab.is_file_comparison())
            .max_by_key(|tab| tab.last_used)
            .map(|tab| tab.id);
        self.select(target, window, cx);
        true
    }

    fn shortcut_target<'a>(&self, tab: &'a Tab) -> Option<&'a Entity<Workspace>> {
        match &tab.view {
            TabView::Text(view)
                if !tab.switching
                    && !self.settings.has_overlay()
                    && !self.picker
                    && self.confirm_close.is_none()
                    && self.saving_close.is_none() =>
            {
                Some(view)
            }
            _ => None,
        }
    }

    fn with_text_shortcuts(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>),
    ) {
        let target = self
            .tabs
            .iter()
            .find(|tab| Some(tab.id) == self.active)
            .and_then(|tab| self.shortcut_target(tab));
        if let Some(view) = target {
            view.update(cx, |view, cx| apply(view, window, cx));
        } else {
            cx.propagate();
        }
    }

    fn busy(&self, target: CloseTarget, cx: &App) -> bool {
        (matches!(target, CloseTarget::Window) && (self.opening.is_some() || self.picker))
            || self
                .tabs
                .iter()
                .any(|tab| target.includes(tab.id) && tab.busy(cx))
    }

    fn on_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.confirm_close.is_some() {
            return false;
        }
        if self.saving_close.is_some() || self.busy(CloseTarget::Window, cx) {
            self.report(
                tr!(
                    "有打开或保存操作正在进行。",
                    "An open or save operation is in progress."
                ),
                cx,
            );
            return false;
        }
        if self.review_close(CloseTarget::Window, window, cx) {
            return false;
        }
        self.flush_settings(window);
        true
    }

    fn request_close(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirm_close.is_some() {
            return;
        }
        if self.saving_close.is_some() {
            self.report(
                tr!(
                    "请等待保存并关闭操作完成。",
                    "Wait for Save and close to finish."
                ),
                cx,
            );
            return;
        }
        let target = CloseTarget::Tab(id);
        if self.busy(target, cx) {
            self.report(
                tr!(
                    "该标签有操作正在进行。",
                    "This tab has an operation in progress."
                ),
                cx,
            );
        } else if !self.review_close(target, window, cx) {
            self.close(target, window, cx);
        }
    }

    fn close_drafts(&self, target: CloseTarget, cx: &App) -> Vec<CloseDraft> {
        let mut drafts = Vec::new();
        for tab in self.tabs.iter().filter(|tab| target.includes(tab.id)) {
            let Some(view) = tab.text() else { continue };
            let view = view.read(cx);
            for &side in view.sides() {
                let pane = view.pane(side);
                if pane.dirty(cx) {
                    let role = view.side_label(side);
                    drafts.push(CloseDraft {
                        tab: tab.id,
                        side,
                        role,
                        name: pane
                            .doc
                            .as_ref()
                            .map_or_else(|| role.into(), |doc| doc.name.clone().into()),
                        file: pane.doc.as_ref().map(FileBinding::from),
                        text: pane.editor.read(cx).text().clone(),
                    });
                }
            }
        }
        drafts
    }

    fn review_close(
        &mut self,
        target: CloseTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let drafts = self.close_drafts(target, cx);
        if drafts.is_empty() {
            return false;
        }
        let prompt = ClosePrompt {
            target,
            drafts,
            focus: cx.focus_handle(),
            cancel: cx.focus_handle().tab_stop(true),
            return_focus: self.capture_dialog_focus(window, cx),
            changed: false,
        };
        prompt.cancel.focus(window, cx);
        self.confirm_close = Some(Rc::new(prompt));
        cx.notify();
        true
    }

    fn capture_dialog_focus(&self, window: &Window, cx: &App) -> DialogReturnFocus {
        DialogReturnFocus {
            tab: self.active,
            handle: window
                .focused(cx)
                .filter(|handle| self.focus.contains(handle, window))
                .map(|handle| handle.downgrade()),
        }
    }

    fn restore_dialog_focus(
        &mut self,
        target: &DialogReturnFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active == target.tab
            && let Some(focus) = target.handle.as_ref().and_then(WeakFocusHandle::upgrade)
        {
            // The toolbar can be disabled until the dialog's closing frame.
            focus.focus(window, cx);
        } else if let Some(focus) = self.settings.overlay_focus() {
            focus.focus(window, cx);
        } else {
            self.select(self.active, window, cx);
        }
    }

    fn dismiss_close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(prompt) = self.confirm_close.take() else {
            return false;
        };
        self.restore_dialog_focus(&prompt.return_focus, window, cx);
        cx.notify();
        true
    }

    fn confirm_close_drafts(
        &mut self,
        prompt: &Rc<ClosePrompt>,
        save: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self
            .confirm_close
            .as_ref()
            .is_some_and(|current| Rc::ptr_eq(current, prompt))
            || self.busy(prompt.target, cx)
        {
            return;
        }
        let drafts = self.close_drafts(prompt.target, cx);
        if !drafts.is_empty()
            && (drafts.len() != prompt.drafts.len()
                || !prompt.drafts.iter().zip(&drafts).all(|(a, b)| a.matches(b)))
        {
            prompt.cancel.focus(window, cx);
            self.confirm_close = Some(Rc::new(ClosePrompt {
                target: prompt.target,
                drafts,
                focus: prompt.focus.clone(),
                cancel: prompt.cancel.clone(),
                return_focus: prompt.return_focus.clone(),
                changed: true,
            }));
            cx.notify();
            return;
        }
        self.dismiss_close_prompt(window, cx);
        if save {
            self.save_then_close(prompt.target, drafts, window, cx);
        } else {
            self.close(prompt.target, window, cx);
        }
    }

    fn render_close_prompt(
        &self,
        prompt: &Rc<ClosePrompt>,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = !self.busy(prompt.target, cx);
        let discard = prompt.clone();
        let save = prompt.clone();
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .gap_3()
            .p_4()
            .when(prompt.changed, |body| {
                body.child(div().text_color(p.changed).child(tr!(
                    "草稿已变化，请重新核对再确认。",
                    "The drafts changed. Review them before confirming."
                )))
            })
            .child(
                div()
                    .id("close-draft-list")
                    .max_h(px(234.))
                    .overflow_y_scroll()
                    .min_h_0()
                    .border_1()
                    .border_color(p.line)
                    .rounded_md()
                    .children(prompt.drafts.iter().enumerate().map(|(index, draft)| {
                        div()
                            .id(("close-draft", index))
                            .px_3()
                            .py_2()
                            .when(index != 0, |row| row.border_t_1().border_color(p.line))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .truncate()
                                            .font_semibold()
                                            .child(draft.name.clone()),
                                    )
                                    .child(div().text_xs().text_color(p.muted).child(draft.role)),
                            )
                            .children(draft.file.as_ref().map(|file| {
                                let path = file.path.clone();
                                div()
                                    .id("close-draft-path")
                                    .truncate()
                                    .text_xs()
                                    .text_color(p.muted)
                                    .child(path.clone())
                                    .tooltip(move |window, cx| {
                                        Tooltip::new(path.clone()).build(window, cx)
                                    })
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap_2()
                    .child(
                        action("cancel-close", tr!("取消", "Cancel"), true)
                            .track_focus(&prompt.cancel)
                            .ghost()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.dismiss_close_prompt(window, cx);
                            })),
                    )
                    .child(
                        action(
                            "discard-close",
                            tr!("放弃并关闭", "Discard and close"),
                            enabled,
                        )
                        .danger()
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.confirm_close_drafts(&discard, false, window, cx);
                            },
                        )),
                    )
                    .child(
                        action("save-close", tr!("保存并关闭", "Save and close"), enabled)
                            .primary()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_close_drafts(&save, true, window, cx);
                            })),
                    ),
            )
    }

    fn close(&mut self, target: CloseTarget, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy(target, cx) {
            self.report(
                tr!(
                    "有操作正在进行，请稍后关闭。",
                    "Wait for the current operation to finish before closing."
                ),
                cx,
            );
            return;
        }
        self.confirm_close = None;
        match target {
            CloseTarget::Window => {
                self.flush_settings(window);
                window.remove_window();
            }
            CloseTarget::Tab(id) => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
                    let tab = self.tabs.remove(index);
                    self.home.forget_tab(id);
                    tab.release(window, cx);
                    if self.active == Some(id) {
                        let next = self
                            .tabs
                            .iter()
                            .max_by_key(|tab| tab.last_used)
                            .map(|tab| tab.id);
                        self.select(next, window, cx);
                    } else {
                        self.cancel_stale_open(cx);
                    }
                }
            }
        }
        cx.notify();
    }

    fn save_then_close(
        &mut self,
        target: CloseTarget,
        approved: Vec<CloseDraft>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy(target, cx) {
            self.report(
                tr!(
                    "有操作正在进行，请稍后关闭。",
                    "Wait for the current operation to finish before closing."
                ),
                cx,
            );
            return;
        }
        self.confirm_close = None;
        let dirty = self.tabs.iter().find_map(|tab| {
            if target.includes(tab.id) && tab.dirty(cx) {
                if let Some(view) = tab.text() {
                    return Some((tab.id, view.clone()));
                }
            }
            None
        });
        if let Some((id, view)) = dirty {
            self.resume_parked_text(id, cx);
            self.select(Some(id), window, cx);
            let current = self.close_drafts(CloseTarget::Tab(id), cx);
            // A different tab can still be edited while the current save runs.
            if current
                .iter()
                .any(|draft| !approved.iter().any(|original| original.matches(draft)))
            {
                self.report(
                    tr!(
                        "保存期间草稿已变化，请检查后再关闭。",
                        "Drafts changed during saving. Review them before closing."
                    ),
                    cx,
                );
                return;
            }
            if view.update(cx, |view, cx| view.save_all(window, cx)) {
                self.saving_close = Some(CloseSave {
                    target,
                    tab: id,
                    approved,
                });
            }
        } else {
            self.close(target, window, cx);
        }
        cx.notify();
    }

    fn tab_changed(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .saving_close
            .as_ref()
            .is_some_and(|save| save.tab == id)
            && !self.busy(CloseTarget::Tab(id), cx)
            && let Some(save) = self.saving_close.take()
        {
            if self.tabs.iter().any(|tab| tab.id == id && tab.dirty(cx)) {
                self.select(Some(id), window, cx);
                self.report(
                    tr!(
                        "还有编辑未保存，请检查此标签。",
                        "This tab still has unsaved edits."
                    ),
                    cx,
                );
            } else {
                self.save_then_close(save.target, save.approved, window, cx);
            }
        }
        if self.launch_merge == Some(id) && !self.busy(CloseTarget::Tab(id), cx) {
            self.drive_open(window, cx);
        }
        cx.notify();
    }
}

#[cfg(windows)]
fn activate_existing_window(window: &Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow},
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = handle.hwnd.get() as HWND;
    // Run on the owning GUI thread. No synthetic input is necessary.
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd);
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn activate_existing_window(window: &Window) {
    window.activate_window();
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(cx);
        let active_tab = self
            .active
            .and_then(|id| self.tabs.iter().find(|tab| tab.id == id));
        let parked_edits = active_tab.is_some_and(|tab| tab.parked_text.is_some() && tab.dirty(cx));
        let listing = self.visible_opening_list(cx);
        let content = match (active_tab, listing) {
            (Some(tab), _) => tab.element(),
            (None, Some(list)) if !self.opening_home_comparison() => {
                list.render(p, false).into_any_element()
            }
            (None, list) => self.home(list, p, window, cx).into_any_element(),
        };
        let context = if active_tab
            .and_then(|tab| self.shortcut_target(tab))
            .is_some()
        {
            "NativeWorkbench WorkbenchText"
        } else {
            "NativeWorkbench"
        };
        div()
            .id("workbench")
            .key_context(context)
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .font_family("Segoe UI")
            .bg(p.bg)
            .text_color(p.text)
            .text_sm()
            .on_action(cx.listener(|this, _: &NewComparison, window, cx| {
                this.start_comparison(OpenMode::Auto, None, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CloseComparison, window, cx| {
                if let Some(id) = this.active.filter(|_| !this.settings.has_overlay()) {
                    this.request_close(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &NextComparison, window, cx| {
                if !this.settings.has_overlay() && this.confirm_close.is_none() {
                    this.next_tab(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &BackToFolder, window, cx| {
                if !this
                    .active
                    .is_some_and(|id| this.back_to_folder(id, window, cx))
                {
                    cx.propagate();
                }
            }))
            .on_action(cx.listener(|this, _: &BackToFiles, window, cx| {
                if !this.back_to_files(window, cx) {
                    cx.propagate();
                }
            }))
            .on_action(
                cx.listener(|this, shortcut: &ComparisonShortcut, window, cx| {
                    this.with_text_shortcuts(window, cx, |view, window, cx| {
                        view.run_comparison_shortcut(*shortcut, window, cx)
                    });
                }),
            )
            .on_action(cx.listener(|this, _: &Search, window, cx| {
                this.with_text_shortcuts(window, cx, |view, window, cx| {
                    view.find(false, window, cx)
                });
            }))
            .on_action(cx.listener(|this, _: &OpenHelp, window, cx| this.open_help(window, cx)))
            .on_action(cx.listener(|this, _: &CloseOverlay, window, cx| {
                if !this.close_overlay(window, cx) {
                    this.with_text_shortcuts(window, cx, |view, window, cx| {
                        if !view.close_text_tools(window, cx) {
                            cx.propagate();
                        }
                    });
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                if this.accepts_file_drop() {
                    this.open_paths(paths.paths().to_vec(), window, cx);
                }
            }))
            .child(self.appbar(active_tab, p, window, cx))
            .when(!self.tabs.is_empty(), |root| {
                root.child(self.tab_strip(active_tab, p, window, cx))
            })
            .children(self.error.as_ref().map(|message| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .bg(p.paper)
                    .border_b_1()
                    .border_color(p.line)
                    .child(div().flex_1().text_color(p.removed).child(message.clone()))
                    .child(
                        action("close-error", tr!("关闭提示", "Dismiss"), true)
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.error = None;
                                cx.notify();
                            })),
                    )
            }))
            .children(self.info.as_ref().map(|message| {
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_1()
                    .bg(p.paper)
                    .text_color(p.teal)
                    .child(div().flex_1().child(message.clone()))
                    .child(
                        action("close-info", tr!("关闭提示", "Dismiss"), true)
                            .ghost()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.info = None;
                                cx.notify();
                            })),
                    )
            }))
            .when(parked_edits, |body| {
                body.child(
                    div()
                        .px_3()
                        .py_1()
                        .border_b_1()
                        .border_color(p.line)
                        .bg(p.paper)
                        .text_xs()
                        .text_color(p.changed)
                        .child(tr!(
                            "● 文本中有未保存的编辑。切换到文本可继续编辑或保存。",
                            "● Text edits are unsaved. Switch to text to continue editing or save."
                        )),
                )
            })
            .children(
                listing
                    .filter(|_| active_tab.is_some())
                    .map(|list| list.render(p, true)),
            )
            .child(div().flex_1().min_h_0().overflow_hidden().child(content))
            .children((self.active.is_some() && self.accepts_file_drop()).then(|| drop_hint(p)))
            .children(self.render_overlay(p, cx))
    }
}

fn drop_hint(p: Palette) -> Div {
    div()
        .absolute()
        .inset_0()
        .invisible()
        .drag_over::<ExternalPaths>(|style, _, _, _| style.visible())
        .flex()
        .justify_center()
        .items_center()
        .border_2()
        .border_dashed()
        .border_color(p.teal)
        .bg(p.inset.opacity(0.62))
        .child(
            div()
                .px_5()
                .py_3()
                .rounded_md()
                .border_1()
                .border_color(p.teal)
                .bg(p.paper)
                .shadow_md()
                .font_semibold()
                .child(tr!("松开以打开比较", "Drop to open a comparison")),
        )
}
