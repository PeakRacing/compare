use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
};

use ccmp_service::is_archive_path;
use gpui_kit::*;

use super::{
    OpenMode, OpenOrigin, OpenRequest, Tab, TabView, Workbench, WorkspacePicker, is_saved,
};

#[path = "home_view.rs"]
mod view;

#[cfg(test)]
#[path = "home_tests.rs"]
mod tests;

const LEFT: usize = 0;
const MIDDLE: usize = 1;
const RIGHT: usize = 2;
const THREE: [usize; 3] = [LEFT, MIDDLE, RIGHT];
const INTAKE_LIMIT: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    File,
    Directory,
    Archive,
    Image,
    Saved,
}

pub(super) fn classify(path: &Path) -> Result<Kind, String> {
    let meta = path.metadata().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            trf!("找不到输入：{}", "Input not found: {}", path.display())
        } else {
            format!("{}: {error}", path.display())
        }
    })?;
    if meta.is_dir() {
        return Ok(Kind::Directory);
    }
    if !meta.is_file() {
        return Err(trf!(
            "不是可比较的文件：{}",
            "Cannot compare this file: {}",
            path.display()
        ));
    }
    Ok(regular_kind(path))
}

fn regular_kind(path: &Path) -> Kind {
    if is_saved(path) {
        Kind::Saved
    } else if is_archive_path(path) {
        Kind::Archive
    } else if ccmp_service::raster::is_image_path(path) {
        Kind::Image
    } else {
        Kind::File
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Family {
    Files,
    Trees,
    Directories,
    Archives,
    Images,
}

impl Kind {
    fn family(self, mode: OpenMode) -> Option<Family> {
        use Family::*;
        use Kind::*;
        match (mode, self) {
            (OpenMode::Auto | OpenMode::AutoFiles, File)
            | (OpenMode::Text | OpenMode::Merge | OpenMode::Hex, File | Archive | Image | Saved) => Some(Files),
            (OpenMode::Auto, Directory) => Some(Directories),
            (OpenMode::Auto, Archive) => Some(Archives),
            (OpenMode::Folder, Directory | Archive) => Some(Trees),
            (OpenMode::Auto | OpenMode::AutoFiles | OpenMode::Image, Image) => Some(Images),
            _ => None,
        }
    }

    fn visual(self) -> (gpui_kit::assets::IconName, &'static str) {
        use gpui_kit::assets::IconName;
        match self {
            Self::File => (IconName::File, tr!("文件", "File")),
            Self::Directory => (IconName::Folder, tr!("目录", "Folder")),
            Self::Archive => (IconName::Archive, tr!("归档", "Archive")),
            Self::Image => (IconName::Image, tr!("图片", "Image")),
            Self::Saved => (IconName::File, tr!("已保存的比较", "Saved comparison")),
        }
    }
}

#[derive(PartialEq, Eq)]
struct Choice {
    path: PathBuf,
    kind: Kind,
}

struct Intake {
    target: Option<usize>,
    paths: Vec<PathBuf>,
}

enum PathPicker {
    Files(Option<usize>),
    Folders(Option<usize>),
    Repository,
}

impl PathPicker {
    fn target(&self) -> Option<usize> {
        match *self {
            Self::Files(target) | Self::Folders(target) => target,
            Self::Repository => None,
        }
    }

    fn fills_slots(&self) -> bool {
        !matches!(self, Self::Repository)
    }
}

struct PickerTypes {
    folders: bool,
    files: bool,
    archives: bool,
    images: bool,
}

struct OpenedSelection {
    tab: usize,
    mode: OpenMode,
    paths: [Option<PathBuf>; 3],
}

pub(super) struct Composer {
    mode: OpenMode,
    slots: [Option<Choice>; 3],
    pending: VecDeque<Intake>,
    checking: Option<u64>,
    compare_pending: bool,
    opened: Option<OpenedSelection>,
    pub(super) epoch: u64,
    pub(super) error: Option<String>,
    #[cfg(test)]
    bounds: std::rc::Rc<std::cell::Cell<[Option<Bounds<Pixels>>; 3]>>,
}

impl Default for Composer {
    fn default() -> Self {
        Self {
            mode: OpenMode::Auto,
            slots: Default::default(),
            pending: VecDeque::new(),
            checking: None,
            compare_pending: false,
            opened: None,
            epoch: 0,
            error: None,
            #[cfg(test)]
            bounds: Default::default(),
        }
    }
}

fn mismatch() -> String {
    tr!(
        "输入类型与当前模式不匹配。",
        "The inputs do not match this comparison mode."
    )
    .into()
}

fn family_required(family: Family) -> String {
    match family {
        Family::Directories => tr!("请继续选择目录。", "Choose another folder."),
        Family::Archives => tr!("请继续选择归档。", "Choose another archive."),
        Family::Files => tr!(
            "当前比较接收文件。清空输入可改为目录比较。",
            "This comparison takes files. Clear the inputs to compare folders."
        ),
        Family::Trees => tr!(
            "当前比较接收目录或归档。清空输入可改为文件比较。",
            "This comparison takes folders or archives. Clear the inputs to compare files."
        ),
        Family::Images => tr!(
            "当前比较接收图片。清空输入可切换类型。",
            "This comparison takes images. Clear the inputs to switch types."
        ),
    }
    .into()
}

impl Composer {
    pub(super) fn invalidate(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.pending.clear();
        self.compare_pending = false;
    }

    pub(super) fn busy(&self) -> bool {
        self.checking == Some(self.epoch) || !self.pending.is_empty()
    }

    fn pair_only(&self) -> bool {
        self.mode == OpenMode::Hex
            || self.mode == OpenMode::Image
            || self.family() == Some(Family::Images)
    }

    fn family(&self) -> Option<Family> {
        self.family_except(None)
    }

    fn family_except(&self, target: Option<usize>) -> Option<Family> {
        self.slots
            .iter()
            .enumerate()
            .filter(|(index, _)| Some(*index) != target)
            .find_map(|(_, slot)| slot.as_ref()?.kind.family(self.mode))
    }

    fn picker_types(&self, target: Option<usize>) -> PickerTypes {
        let family = self.family_except(target);
        PickerTypes {
            folders: matches!(self.mode, OpenMode::Auto | OpenMode::Folder)
                && matches!(family, None | Some(Family::Directories | Family::Trees)),
            files: family != Some(Family::Directories),
            archives: self.mode == OpenMode::Folder || family == Some(Family::Archives),
            images: self.mode == OpenMode::Image || family == Some(Family::Images),
        }
    }

    fn slot(&self, index: usize) -> Option<&Choice> {
        self.slots[index].as_ref()
    }

    pub(super) fn remember_opened(&mut self, tab: usize) {
        self.opened = Some(OpenedSelection {
            tab,
            mode: self.mode,
            paths: self
                .slots
                .each_ref()
                .map(|choice| choice.as_ref().map(|choice| choice.path.clone())),
        });
    }

    fn opened_selection(&self) -> Option<&OpenedSelection> {
        self.opened
            .as_ref()
            .filter(|opened| {
                opened.paths.iter().enumerate().all(|(index, path)| {
                    self.slot(index).map(|choice| &choice.path) == path.as_ref()
                })
            })
    }

    pub(super) fn forget_tab(&mut self, id: usize) {
        if self.opened.as_ref().is_some_and(|opened| opened.tab == id) {
            self.opened = None;
        }
    }

    pub(super) fn verify_tab_paths(&mut self, id: usize, paths: &[String]) {
        if self.opened.as_ref().is_some_and(|opened| {
            opened.tab == id
                && !opened
                    .paths
                    .iter()
                    .flatten()
                    .map(PathBuf::as_path)
                    .eq(paths.iter().map(Path::new))
        }) {
            self.opened = None;
        }
    }

    fn remove(&mut self, index: usize) {
        self.invalidate();
        self.slots[index] = None;
        self.error = None;
    }

    pub(super) fn clear(&mut self) {
        self.invalidate();
        self.mode = OpenMode::Auto;
        self.slots = Default::default();
        self.opened = None;
        self.error = None;
    }

    /// Only publish the new selection after checking the entire assignment,
    /// including retained slots. Opening a .meldcmp does not consume the slots.
    fn assign(
        &mut self,
        target: Option<usize>,
        choices: Vec<Choice>,
        resolved: &HashMap<PathBuf, PathBuf>,
    ) -> Result<Option<OpenRequest>, String> {
        let Some(first) = choices.first() else {
            return Ok(None);
        };
        if !matches!(self.mode, OpenMode::Text | OpenMode::Merge | OpenMode::Hex)
            && choices.iter().any(|choice| choice.kind == Kind::Saved)
        {
            let [choice] = choices.as_slice() else {
                return Err(tr!(
                    "不能把比较文件与其他输入混在一起。",
                    "A comparison file cannot be mixed with other inputs."
                )
                .into());
            };
            return Ok(Some(OpenRequest::new(
                vec![choice.path.clone()],
                OpenMode::Saved,
            )));
        }
        let family = first
            .kind
            .family(self.mode)
            .ok_or_else(|| self.family().map_or_else(mismatch, family_required))?;
        if !choices
            .iter()
            .all(|choice| choice.kind.family(self.mode) == Some(family))
        {
            return Err(family_required(self.family().unwrap_or(family)));
        }
        let count = choices.len();
        let fits = || tr!("没有足够的输入槽位。", "There are not enough input slots.").to_owned();
        if count > THREE.len() || target.is_some_and(|index| !THREE.contains(&index)) {
            return Err(fits());
        }
        let target = target.filter(|_| count == 1);
        // A pair picked together occupies the outer slots, leaving the result
        // position free. With an existing choice, fill the gaps in visual order.
        let outer_first = [LEFT, RIGHT, MIDDLE];
        let available = if count == 2 && self.slots.iter().all(Option::is_none) {
            outer_first
        } else {
            THREE
        };
        let candidates = target.into_iter().chain(
            available
                .into_iter()
                .filter(|&index| Some(index) != target && self.slots[index].is_none()),
        );
        let mut targets: Vec<_> = candidates.take(count).collect();
        if targets.len() != count {
            if count == 1 {
                return Err(fits());
            }
            // A batch that cannot fit in the gaps replaces inputs in picker
            // order. Validate the resulting selection before changing slots.
            let order = if count == THREE.len()
                || self.mode == OpenMode::Merge
                || self.slot(MIDDLE).is_some()
            {
                THREE
            } else {
                outer_first
            };
            targets.clear();
            targets.extend(order.into_iter().take(count));
        }
        let mut paths: Vec<&Path> = Vec::with_capacity(3);
        for (index, retained) in self.slots.iter().enumerate() {
            if let Some(retained) = retained.as_ref().filter(|_| !targets.contains(&index)) {
                let required = retained.kind.family(self.mode).ok_or_else(mismatch)?;
                if required != family {
                    return Err(family_required(required));
                }
                paths.push(&retained.path);
            }
        }
        if paths.len() + count > 2 {
            if family == Family::Images {
                return Err(tr!("图片比较使用两张图片。", "Compare two images at a time.").into());
            }
            if self.mode == OpenMode::Hex {
                return Err(tr!("当前模式支持两个输入。", "This mode takes two inputs.").into());
            }
        }
        for choice in &choices {
            if paths.iter().any(|&path| {
                path == choice.path || resolved.get(path).zip(resolved.get(&choice.path))
                    .is_some_and(|(left, right)| left == right)
            }) {
                return Err(tr!(
                    "该输入已在另一个槽位。",
                    "That input is already in another slot."
                )
                .into());
            }
            paths.push(&choice.path);
        }
        let changed = targets
            .iter()
            .zip(&choices)
            .any(|(&index, choice)| self.slots[index].as_ref() != Some(choice));
        for (index, choice) in targets.into_iter().zip(choices) {
            self.slots[index] = Some(choice);
        }
        if changed {
            self.epoch = self.epoch.wrapping_add(1);
        }
        Ok(None)
    }

    fn resolved_mode(&self) -> Result<OpenMode, String> {
        let chosen = self.slots.iter().flatten().count();
        if chosen < 2 {
            return Err(tr!(
                "请在任意两个槽位选择输入。",
                "Choose inputs in any two slots."
            )
            .into());
        }
        if self.mode == OpenMode::Merge && self.slots[MIDDLE].is_none() {
            return Err(tr!(
                "请在中间选择合并结果文件。",
                "Choose the merge result file in the middle slot."
            )
            .into());
        }
        if self.mode == OpenMode::Merge && chosen < 3 {
            return Err(tr!("请选择三个合并文件。", "Choose three files to merge.").into());
        }
        let family = self.family().ok_or_else(mismatch)?;
        if !self
            .slots
            .iter()
            .flatten()
            .all(|choice| choice.kind.family(self.mode) == Some(family))
        {
            return Err(family_required(family));
        }
        Ok(match (family, self.mode) {
            (Family::Trees | Family::Directories | Family::Archives, _) => OpenMode::Folder,
            (Family::Images, _) => OpenMode::Image,
            (Family::Files, OpenMode::Text) if chosen == 3 => OpenMode::Merge,
            _ => self.mode,
        })
    }

    fn request(&self) -> Result<OpenRequest, String> {
        let mode = self.resolved_mode()?;
        let paths = self
            .slots
            .iter()
            .flatten()
            .map(|choice| choice.path.clone())
            .collect();
        Ok(OpenRequest::new(paths, mode))
    }
}

impl Workbench {
    pub(super) fn opening_home_comparison(&self) -> bool {
        self.opening
            .as_ref()
            .is_some_and(|opening| matches!(opening.origin, Some(OpenOrigin::Composer(_))))
    }

    fn can_edit_home(&self) -> bool {
        self.active.is_none()
            && self.accepts_file_drop()
            && (self.opening.is_none() || self.opening_home_comparison())
    }

    pub(super) fn can_resume_home_pair(&self, tab: &Tab, cx: &App) -> bool {
        !tab.busy(cx) && Self::pair_inputs(tab, cx).is_some()
    }

    fn reusable_home_tab(&self, cx: &App) -> Option<usize> {
        let opened = self.home.opened_selection()?;
        let tab = self.tabs.iter().find(|tab| tab.id == opened.tab)?;
        let requested = self.home.resolved_mode().ok()?;
        let compatible = match (&tab.view, requested) {
            (TabView::Text(view), OpenMode::Text) => view.read(cx).merge.is_none(),
            (TabView::Text(view), OpenMode::Merge) => view.read(cx).merge.is_some(),
            (TabView::Folder(_), OpenMode::Folder)
            | (TabView::Hex(_), OpenMode::Hex)
            | (TabView::Image(_), OpenMode::Image) => true,
            (_, OpenMode::Auto | OpenMode::AutoFiles) => opened.mode == self.home.mode,
            _ => false,
        };
        compatible.then_some(tab.id)
    }

    fn matches_home_pair(&self, tab: &Tab, cx: &App) -> bool {
        self.reusable_home_tab(cx) == Some(tab.id)
            && !self.home.pair_only()
            && self.home.slots.iter().flatten().count() == 2
            && match &tab.view {
                TabView::Text(view) => view.read(cx).merge.is_none(),
                TabView::Folder(_) => true,
                _ => false,
            }
    }

    // Borrow the active tab's inputs when the composer no longer owns its
    // selection (for example, after opening a recent comparison).
    fn pair_inputs<'a>(tab: &Tab, cx: &'a App) -> Option<(Kind, [&'a str; 2])> {
        match &tab.view {
            TabView::Text(view) => {
                let workspace = view.read(cx);
                if workspace.merge.is_some() {
                    return None;
                }
                let [Some(left), Some(right)] = crate::Side::ALL.map(|side| {
                    workspace
                        .pane(side)
                        .doc
                        .as_ref()
                        .filter(|doc| doc.has_backing_file && !doc.protected)
                        .map(|doc| doc.path.as_str())
                }) else {
                    return None;
                };
                (left != right).then_some((Kind::File, [left, right]))
            }
            TabView::Folder(view) => {
                let folder = view.read(cx);
                let [left, right] = folder.roots() else {
                    return None;
                };
                folder
                    .can_export()
                    .then_some((Kind::Directory, [left.as_str(), right.as_str()]))
            }
            _ => None,
        }
    }

    pub(super) fn resume_home_pair(
        &mut self,
        id: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        if self.active != Some(id)
            || !self.can_launch_from_menu()
            || !self.can_resume_home_pair(tab, cx)
        {
            return;
        }
        if !self.matches_home_pair(tab, cx) {
            let Some((kind, paths)) = Self::pair_inputs(tab, cx) else {
                return;
            };
            let kinds = [0, 1].map(|side| match &tab.view {
                TabView::Folder(folder) if folder.read(cx).is_archive_root(side) => Kind::Archive,
                TabView::Text(_) => regular_kind(Path::new(paths[side])),
                _ => kind,
            });
            // A recent or command-line comparison may reopen the same two
            // paths in a new tab. Keep their original positions on the form.
            let keep_positions = self
                .home
                .slots
                .iter()
                .flatten()
                .map(|choice| choice.path.as_path())
                .eq(paths.map(Path::new));
            if !keep_positions {
                let [left, right] = [0, 1].map(|side| {
                    Some(Choice {
                        kind: kinds[side],
                        path: paths[side].into(),
                    })
                });
                self.home.clear();
                self.home.slots = [left, None, right];
            } else {
                self.home.invalidate();
                self.home.error = None;
                for (choice, kind) in self.home.slots.iter_mut().flatten().zip(kinds) {
                    choice.kind = kind;
                }
            }
            self.home.mode = if kind == Kind::File {
                OpenMode::Text
            } else {
                OpenMode::Folder
            };
            self.home.remember_opened(id);
        }
        self.select(None, window, cx);
    }

    fn choose_home_mode(&mut self, mode: OpenMode, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_edit_home() || self.home.busy() || self.opening.is_some() {
            return;
        }
        let choices = self.home.slots.iter().flatten();
        let family = choices.clone().find_map(|choice| choice.kind.family(mode));
        if choices.into_iter().any(|choice| family.is_none() || choice.kind.family(mode) != family) {
            self.home.error = Some(mismatch());
        } else if self.home.slots.iter().all(Option::is_some)
            && (mode == OpenMode::Hex || family == Some(Family::Images))
        {
            self.home.error = Some(tr!("当前模式支持两个输入。", "This mode takes two inputs.").into());
        } else {
            self.home.error = None;
            if self.home.mode != mode {
                self.home.invalidate();
                self.home.mode = mode;
                if self.home.resolved_mode().is_ok() {
                    self.open_home_selection(window, cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn start_comparison(
        &mut self,
        mode: OpenMode,
        pick_directories: Option<bool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_launch_from_menu() {
            return;
        }
        if mode == OpenMode::Repository {
            self.pick_home(PathPicker::Repository, window, cx);
            return;
        }
        self.select(None, window, cx);
        self.home.clear();
        self.home.mode = mode;
        if let Some(directories) = pick_directories {
            self.pick_home(
                if directories {
                    PathPicker::Folders(None)
                } else {
                    PathPicker::Files(None)
                },
                window,
                cx,
            );
        }
        cx.notify();
    }

    pub(super) fn assign_home(
        &mut self,
        target: Option<usize>,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_edit_home() || paths.is_empty() {
            return;
        }
        if paths.len() > 3 {
            self.home.error =
                Some(tr!("一次最多选择三项。", "Choose at most three inputs at once.").into());
        } else if self.home.pending.len() == INTAKE_LIMIT {
            self.home.error = Some(
                tr!(
                    "正在检查输入，请稍候。",
                    "Wait for the current inputs to be checked."
                )
                .into(),
            );
        } else {
            self.home.pending.push_back(Intake { target, paths });
            self.drive_home(window, cx);
        }
        cx.notify();
    }

    fn drive_home(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.home.checking.is_some()
            || self.active.is_some()
            || (self.opening.is_some() && !self.opening_home_comparison())
            || self.picker
        {
            return;
        }
        let Some(Intake { target, paths }) = self.home.pending.pop_front() else {
            if std::mem::take(&mut self.home.compare_pending) {
                self.open_home_selection(window, cx);
            }
            return;
        };
        let epoch = self.home.epoch;
        self.home.checking = Some(epoch);
        let retained: Vec<_> = self.home.slots.iter().flatten()
            .map(|slot| slot.path.clone())
            .collect();
        let work = cx.background_spawn(async move {
            // Resolve both new and retained names in the same intake, including
            // slots restored from a tab. Keep the original paths for opening.
            let mut resolved = HashMap::new();
            if retained.len() + paths.len() > 1 {
                for path in retained.iter().chain(&paths) {
                    if let Ok(target) = path.canonicalize() {
                        resolved.insert(path.clone(), target);
                    }
                }
            }
            let choices = paths
                .into_iter()
                .map(|path| {
                    Ok(Choice {
                        kind: classify(&path)?,
                        path,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            Ok((choices, resolved))
        });
        cx.spawn_in(window, async move |this, cx| {
            let choices = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.home.checking = None;
                if this.active.is_none() && this.home.epoch == epoch {
                    match choices.and_then(|(choices, resolved)| this.home.assign(target, choices, &resolved)) {
                        Ok(Some(request)) => {
                            this.home.compare_pending = false;
                            if this.opening_home_comparison() {
                                this.cancel_opening(cx);
                            }
                            this.open_from_current_view(request, window, cx);
                        }
                        Ok(None) => {
                            this.home.error = None;
                            let changed = this.home.epoch != epoch;
                            if changed {
                                this.cancel_stale_open(cx);
                            }
                            let running = this.opening_home_comparison()
                                && this.opening.as_ref().is_some_and(|open| open.can_cancel());
                            this.home.compare_pending |= changed || !running;
                        }
                        Err(error) => this.home.error = Some(error),
                    }
                }
                this.drive_home(window, cx);
                this.finish_ready_open(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_from_current_view(
        &mut self,
        mut request: OpenRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        request.origin = Some(match self.active {
            Some(id) => self.begin_tab_open(id),
            None => {
                self.home.error = None;
                OpenOrigin::Home(self.home.epoch)
            }
        });
        self.enqueue([request], window, cx);
    }

    pub(super) fn resume_home_intake(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drive_home(window, cx);
    }

    pub(super) fn pick_from_workspace(
        &mut self,
        id: usize,
        choice: WorkspacePicker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active != Some(id) || !self.tabs.iter().any(|tab| tab.id == id && !tab.busy(cx)) {
            return;
        }
        match choice {
            WorkspacePicker::Folders => self.start_comparison(OpenMode::Folder, None, window, cx),
            WorkspacePicker::Repository => self.pick_home(PathPicker::Repository, window, cx),
        }
    }

    fn pick_home(&mut self, picker: PathPicker, window: &mut Window, cx: &mut Context<Self>) {
        let fills_slots = picker.fills_slots();
        let types = self.home.picker_types(picker.target());
        let available = if fills_slots {
            self.can_edit_home()
                && !self.home.busy()
                && match picker {
                    PathPicker::Files(_) => types.files,
                    PathPicker::Folders(_) => types.folders,
                    PathPicker::Repository => true,
                }
        } else {
            self.can_launch_from_menu()
        };
        if !available {
            return;
        }
        self.picker = true;
        let epoch = self.home.epoch;
        let active = self.active;
        let selection_clock = self.selection_clock;
        let directory = !matches!(picker, PathPicker::Files(_));
        let images_only = !directory && types.images;
        let options = PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple: matches!(picker, PathPicker::Files(None) | PathPicker::Folders(None)),
            prompt: Some(
                match &picker {
                    PathPicker::Repository => tr!("选择版本库目录", "Choose a repository folder"),
                    PathPicker::Folders(Some(_)) => tr!("选择目录", "Choose a folder"),
                    PathPicker::Folders(None) => tr!("选择目录", "Choose folders"),
                    PathPicker::Files(_) if images_only => {
                        tr!("选择要比较的图片", "Choose images to compare")
                    }
                    PathPicker::Files(_) if types.archives => {
                        tr!("选择归档", "Choose archives")
                    }
                    PathPicker::Files(_) => tr!("选择文件或归档", "Choose files or archives"),
                }
                .into(),
            ),
        };
        let filter = if images_only {
            Some((tr!("图片", "Images"), ccmp_service::raster::IMAGE_EXTENSIONS))
        } else if !directory && types.archives {
            Some((tr!("归档", "Archives"), ccmp_service::ARCHIVE_EXTENSIONS))
        } else {
            None
        };
        let result = crate::path_picker::pick_paths(options, filter, window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = result.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.picker = false;
                if this.active == active
                    && this.selection_clock == selection_clock
                    && this.home.epoch == epoch
                    && if fills_slots {
                        this.can_edit_home()
                    } else {
                        this.can_launch_from_menu()
                    }
                {
                    match result {
                        Ok(Some(paths)) if !paths.is_empty() => match picker {
                            PathPicker::Repository if paths.len() == 1 => {
                                this.open_from_current_view(
                                    OpenRequest::new(paths, OpenMode::Repository),
                                    window,
                                    cx,
                                );
                            }
                            PathPicker::Files(target) | PathPicker::Folders(target) => {
                                this.assign_home(target, paths, window, cx);
                            }
                            PathPicker::Repository => {}
                        },
                        Err(error) if active.is_none() => this.home.error = Some(error),
                        Err(error) => this.report(error, cx),
                        _ => {}
                    }
                }
                this.drive_home(window, cx);
                this.finish_ready_open(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_home_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.reusable_home_tab(cx) {
            if self.home.error.is_none() {
                self.select(Some(id), window, cx);
            }
        } else if let Ok(mut request) = self.home.request() {
            if let Some(source) = self
                .home
                .opened
                .as_ref()
                .and_then(|opened| self.tabs.iter().find(|tab| tab.id == opened.tab))
                .and_then(|tab| tab.text())
                .map(|view| view.read(cx))
                .filter(|view| view.merge.is_none())
            {
                for side in crate::Side::ALL {
                    let pane = source.pane(side);
                    if let Some(doc) = &pane.doc
                        && let Some(index) = request
                            .paths
                            .iter()
                            .position(|path| path == Path::new(&doc.path))
                    {
                        request.decoders[index] = pane.decoder;
                        request.access[index].readonly = doc.readonly;
                        request.access[index].protected = doc.protected;
                    }
                }
            }
            request.origin = Some(OpenOrigin::Composer(self.home.epoch));
            self.enqueue([request], window, cx);
        }
    }

    fn change_home_selection(
        &mut self,
        removed_slot: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_edit_home() {
            if let Some(index) = removed_slot {
                self.home.remove(index);
                self.open_home_selection(window, cx);
            } else {
                self.home.clear();
            }
            self.cancel_stale_open(cx);
            self.finish_ready_open(window, cx);
            cx.notify();
        }
    }
}
