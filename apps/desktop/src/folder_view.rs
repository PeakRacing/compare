use std::{
    cell::Cell,
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use ccmp_config::native::FolderPreferences;
use ccmp_service::{
    FOLDER_ALL_STATES, FOLDER_PAGE_SIZE, FolderEntryKind as EntryKind,
    FolderFileState as FileState, FolderNode as Node, FolderPage, FolderPageLocation,
    FolderPreview, FolderRevision, FolderScanOptions, FolderStore, FolderSummary,
    parse_exclusion_patterns,
};
use gpui_kit::{
    assets::IconName,
    base::FocusTrapElement as _,
    component::{
        Sizable, Size as ControlSize,
        button::{ButtonCustomVariant, ButtonVariants},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    prelude::FluentBuilder,
    *,
};
use indexmap::IndexMap;

use crate::{
    ui::{Palette, action, toolbar_icon},
    workbench::{
        OpenMode, OpenRequest, WorkspacePicker,
        preferences::{PreferencesChanged, scan_options},
    },
};

#[path = "folder_list.rs"]
mod list;
use list::{FolderColumns, FolderCursor, ROW_HEIGHT, RowKey};
pub(crate) use list::{FolderOpeningList, bind_keys};

const STATES: [&str; 6] = [
    "same",
    "modified",
    "new",
    "missing",
    "error",
    "type-conflict",
];
const STATE_SYMBOLS: [&str; 6] = ["=", "±", "+", "−", "!", "≠"];
const WRITE_CONFIRM_CONTEXT: &str = "FolderWriteConfirmation";

fn state_name(index: usize) -> &'static str {
    [
        tr!("相同", "Same"),
        tr!("差异", "Different"),
        tr!("新增", "Added"),
        tr!("缺失", "Missing"),
        tr!("错误", "Error"),
        tr!("类型冲突", "Type conflict"),
    ][index]
}

fn exclusion_placeholder() -> &'static str {
    tr!("如 *.tmp、*.bak、*.log", "e.g. *.tmp, *.bak, *.log")
}

fn filter_count(summary: &FolderSummary, flat: bool, key: &str) -> usize {
    let counts = if flat {
        &summary.flat_state_counts
    } else {
        &summary.state_counts
    };
    counts.get(key).copied().unwrap_or(0)
}
fn scan_status_counts(summary: &FolderSummary, flat: bool, compact: bool) -> String {
    let counts = &summary.counts;
    let mut text = if compact {
        trf!("{} 文件", "Files {}", counts.files)
    } else {
        trf!(
            "{} 文件 · {} 目录 · {} 差异 · {} 新增 · {} 缺失 · {} 冲突",
            "Files {} · Folders {} · Different {} · Added {} · Missing {} · Conflicts {}",
            counts.files,
            counts.dirs,
            filter_count(summary, flat, "modified"),
            filter_count(summary, flat, "new"),
            filter_count(summary, flat, "missing"),
            filter_count(summary, flat, "type-conflict"),
        )
    };
    if counts.errors > 0 {
        text.push_str(&trf!(" · {} 错误", " · Errors {}", counts.errors));
    }
    if !summary.problems.is_empty() {
        text.push_str(tr!(" · 扫描不完整", " · Incomplete"));
    }
    text
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Listing {
    Children(u32),
    Files,
}

impl From<Option<u32>> for Listing {
    fn from(parent: Option<u32>) -> Self {
        parent.map_or(Self::Files, Self::Children)
    }
}

struct Page {
    first: usize,
    nodes: Vec<Arc<Node>>,
    next: Option<usize>,
}

impl Page {
    fn read(
        store: &FolderStore,
        at: FolderRevision,
        listing: Listing,
        first: usize,
        filter: u8,
    ) -> Result<Self, String> {
        let FolderPage { rows, next, .. } = match listing {
            Listing::Children(parent) => store.filtered_children(at, parent, first, filter)?,
            Listing::Files => store.filtered_flat(at, first, false, filter)?,
        };
        Ok(Self {
            first,
            nodes: rows.into_iter().map(Arc::new).collect(),
            next,
        })
    }

    fn from_summary(summary: &mut FolderSummary) -> Self {
        let children = std::mem::take(&mut summary.children);
        let next = (children.len() < summary.child_count).then_some(children.len());
        Self {
            first: 0,
            nodes: children.into_iter().map(Arc::new).collect(),
            next,
        }
    }

    fn before(&self) -> Option<usize> {
        self.first.checked_sub(FOLDER_PAGE_SIZE)
    }

    fn contains_offset(&self, offset: usize) -> bool {
        (self.first..self.first + self.nodes.len()).contains(&offset)
    }

    fn extend(&mut self, mut page: Self) -> Result<(), String> {
        if self.next == Some(page.first) {
            self.nodes.extend(page.nodes);
            self.next = page.next;
        } else if page.next == Some(self.first) {
            page.nodes.append(&mut self.nodes);
            self.first = page.first;
            self.nodes = page.nodes;
        } else {
            return Err(tr!("页面已变化，请重新加载。", "The list changed. Reload it.").into());
        }
        Ok(())
    }
}

#[derive(Clone)]
enum Row {
    Node(Arc<Node>, usize),
    More {
        listing: Listing,
        start: usize,
        filter: u8,
        depth: usize,
        earlier: bool,
    },
}

/// Immutable row chunks can be shared by a draw while a new page is appended.
/// The flat list's continuation row is kept separately so it can be replaced.
#[derive(Clone, Default)]
struct Rows {
    chunks: Arc<Vec<RowChunk>>,
    count: usize,
    more: Option<Row>,
}

#[derive(Clone)]
struct RowChunk {
    end: usize,
    rows: Arc<[Row]>,
}

impl Rows {
    fn len(&self) -> usize {
        self.count + usize::from(self.more.is_some())
    }

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn get(&self, index: usize) -> Option<&Row> {
        if index >= self.count {
            return if index == self.count {
                self.more.as_ref()
            } else {
                None
            };
        }
        let chunk = &self.chunks[self.chunks.partition_point(|chunk| chunk.end <= index)];
        chunk.rows.get(index - (chunk.end - chunk.rows.len()))
    }

    fn index_of(&self, key: RowKey) -> Option<usize> {
        self.chunks
            .iter()
            .find_map(|chunk| {
                chunk
                    .rows
                    .iter()
                    .position(|row| row.key() == key)
                    .map(|index| chunk.end - chunk.rows.len() + index)
            })
            .or_else(|| {
                (self.more.as_ref().is_some_and(|row| row.key() == key)).then_some(self.count)
            })
    }

    fn append(&mut self, rows: Vec<Row>, more: Option<Row>) {
        if !rows.is_empty() {
            self.count += rows.len();
            Arc::make_mut(&mut self.chunks).push(RowChunk {
                end: self.count,
                rows: rows.into(),
            });
        }
        self.more = more;
    }
}

impl std::ops::Index<usize> for Rows {
    type Output = Row;

    fn index(&self, index: usize) -> &Row {
        self.get(index).expect("folder row index out of range")
    }
}

pub(super) enum OpenSelection {
    Entry(u32),
    Marked(Vec<u32>),
    Differences,
}

pub(super) type FolderRequests = Result<Vec<(OpenRequest, Option<u32>)>, String>;

impl OpenSelection {
    pub(super) fn requests(self, store: &FolderStore, revision: FolderRevision) -> FolderRequests {
        let marked = matches!(&self, OpenSelection::Marked(_));
        let ids = match &self {
            OpenSelection::Entry(id) => Some(std::slice::from_ref(id)),
            OpenSelection::Marked(ids) => Some(ids.as_slice()),
            OpenSelection::Differences => None,
        };
        let batch = store.comparison_batch(revision, ids)?;
        if batch.total > batch.limit {
            return Err(trf!(
                "可比较 {} 项，一次最多打开 {} 项。",
                "{} files can be compared. Open up to {} at a time.",
                batch.total,
                batch.limit
            ));
        }
        let mut access = store
            .inputs_at(
                revision,
                batch
                    .comparisons
                    .iter()
                    .flat_map(|(_, paths)| paths.iter().map(|path| path.as_path())),
            )?
            .into_iter();
        let mut requests = Vec::with_capacity(batch.comparisons.len());
        for (id, paths) in batch.comparisons {
            let sides = paths.len();
            let mode = if sides == 2 {
                OpenMode::AutoFiles
            } else {
                OpenMode::Merge
            };
            let mut request = OpenRequest::new(paths, mode);
            for (slot, access) in request.access.iter_mut().zip(access.by_ref().take(sides)) {
                *slot = access;
            }
            requests.push((request, marked.then_some(id)));
        }
        Ok(requests)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct WriteRequest {
    revision: FolderRevision,
    node: u32,
    side: usize,
    destination: Option<usize>,
}

struct Confirmation {
    request: WriteRequest,
    preview: FolderPreview,
    focus: FocusHandle,
    cancel: FocusHandle,
}

type SelectedEntry = (Arc<Node>, Option<usize>);
const ANCHOR_NEIGHBORS: usize = 12;

struct FolderPosition {
    flat: bool,
    expanded: Arc<HashMap<u32, String>>,
    marked: Arc<IndexMap<u32, Arc<Node>>>,
    selected: Option<SelectedEntry>,
    near_top: Vec<Arc<Node>>,
    filter: u8,
}

#[derive(Default)]
struct RestoredFolder {
    cache: HashMap<Listing, Page>,
    expanded: HashMap<u32, String>,
    marked: Arc<IndexMap<u32, Arc<Node>>>,
    selected: Option<SelectedEntry>,
    top: Option<u32>,
    filter: u8,
}

type ScanResult = Result<(FolderSummary, Option<RestoredFolder>), String>;

impl FolderPosition {
    fn after_scan(
        self,
        store: &FolderStore,
        result: Result<FolderSummary, String>,
        write: Option<(WriteRequest, Option<&str>)>,
    ) -> ScanResult {
        let mut summary = result?;
        let completed = write.filter(|_| summary.action_error.is_none());
        let restored = self.restore(store, &mut summary, completed).ok();
        Ok((summary, restored))
    }

    fn restore(
        self,
        store: &FolderStore,
        summary: &mut FolderSummary,
        completed: Option<(WriteRequest, Option<&str>)>,
    ) -> Result<RestoredFolder, String> {
        let revision = summary.revision();
        let paths: Vec<_> = self
            .expanded
            .values()
            .map(String::as_str)
            .chain(self.marked.values().map(|node| node.path.as_str()))
            .chain(self.selected.iter().map(|(node, _)| node.path.as_str()))
            .chain(self.near_top.iter().map(|node| node.path.as_str()))
            .collect();
        let mut resolved = store.lookup_paths(revision, &paths)?.into_iter();
        let mut restored = RestoredFolder {
            filter: self.filter,
            ..RestoredFolder::default()
        };
        for node in resolved
            .by_ref()
            .take(self.expanded.len())
            .flatten()
            .filter(|node| node.is_dir)
        {
            restored.expanded.insert(node.id, node.path);
        }
        // A case-folded union key can survive a change in the actual paths
        // or file types. Rebind a cell only to the inputs the user saw.
        let same_cell = |old: &Node, current: &Node, side: usize| {
            let kind = |row: &Node| row.entries[side].as_ref().map(|entry| entry.kind);
            if let Some((op, target)) = completed.filter(|(op, _)| {
                op.node == old.id && op.destination.unwrap_or(op.side) == side
            }) {
                return match target {
                    Some(path) => kind(current) == write_kind(old, op.side)
                        && std::path::Path::new(path).ends_with(current.display_path(side)),
                    None => kind(current).is_none(),
                };
            }
            kind(current) == kind(old)
                && (kind(old).is_none() || old.display_path(side) == current.display_path(side))
        };
        let sides = summary.roots.len();
        let same_row = |old: &Node, current: &Node| (0..sides).all(|side| same_cell(old, current, side));
        let marked = Arc::make_mut(&mut restored.marked);
        for (old, current) in self.marked.values().zip(resolved.by_ref()) {
            if let Some(node) = current.filter(|node| mark_side(node).is_some()
                && same_row(old, node)) {
                marked.insert(node.id, Arc::new(node));
            }
        }
        restored.selected = self.selected.and_then(|(old, side)| {
            let node = resolved.next().flatten()?;
            if let Some(side) = side {
                // Mixed rows can keep the same aggregate type while the selected
                // cell changes from a file into a directory (or vice versa).
                if !same_cell(&old, &node, side) {
                    return None;
                }
                // A missing cell has no path or type of its own. Its copy
                // action refers to the other entries on this row.
                if old.entries[side].is_none() && !same_row(&old, &node) {
                    return None;
                }
            } else if node.is_dir != old.is_dir {
                return None;
            }
            Some((Arc::new(node), side))
        });
        let root = Listing::Children(summary.root);
        let top = self
            .near_top
            .iter()
            .zip(resolved)
            .find_map(|(old, current)| {
                current.filter(|node| {
                    node.is_dir == old.is_dir
                        && visible_in_filters(node, sides, self.filter, self.flat)
                })
            });
        if let Some(id) = top
            .as_ref()
            .or_else(|| restored.selected.as_ref().map(|(node, _)| node.as_ref()))
            .filter(|node| visible_in_filters(node, sides, self.filter, self.flat))
            .map(|node| node.id)
        {
            let location = store.filtered_page_locations(revision, id, self.flat, self.filter)?;
            if restored.seek(store, revision, &location, root)? {
                restored.top = Some(id);
                // At a page seam, keep the rows following the restored viewport available.
                if let Some(last) = location.last() {
                    let listing = last.parent.into();
                    let page = &restored.cache[&listing];
                    if let Some(next) = page.next.filter(|_| {
                        page.nodes
                            .iter()
                            .rev()
                            .take(ANCHOR_NEIGHBORS)
                            .any(|row| row.id == id)
                    }) {
                        restored.read_page(store, revision, listing, next)?;
                    }
                }
            }
        }
        if let Some((node, _)) = restored
            .selected
            .clone()
            .filter(|(node, _)| visible_in_filters(node, sides, self.filter, self.flat))
        {
            let location =
                store.filtered_page_locations(revision, node.id, self.flat, self.filter)?;
            restored.seek(store, revision, &location, root)?;
        }
        if self.flat && !restored.cache.contains_key(&Listing::Files) {
            restored.read_page(store, revision, Listing::Files, 0)?;
        }
        for &id in restored.expanded.keys() {
            let listing = Listing::Children(id);
            if let std::collections::hash_map::Entry::Vacant(entry) = restored.cache.entry(listing)
            {
                entry.insert(Page::read(store, revision, listing, 0, self.filter)?);
            }
        }
        if !restored.cache.contains_key(&root) {
            if self.filter == FOLDER_ALL_STATES && !summary.children.is_empty() {
                restored.cache.insert(root, Page::from_summary(summary));
            } else {
                restored.read_page(store, revision, root, 0)?;
            }
        }
        summary.children.clear();
        Ok(restored)
    }
}

impl RestoredFolder {
    fn seek(
        &mut self,
        store: &FolderStore,
        at: FolderRevision,
        pages: &[FolderPageLocation],
        root: Listing,
    ) -> Result<bool, String> {
        // Keep the viewport contiguous. A distant selection remains parked until
        // the user pages back to it; it is never used as a visible write target.
        let reachable = pages.iter().all(|page| {
            let listing = Listing::from(page.parent);
            if let Listing::Children(parent) = listing {
                if listing != root && !self.expanded.contains_key(&parent) {
                    return false;
                }
            }
            self.cache.get(&listing).is_none_or(|cached| {
                cached.contains_offset(page.offset)
                    || cached.next == Some(page.offset)
                    || cached.before() == Some(page.offset)
            })
        });
        if reachable {
            for page in pages {
                let listing = Listing::from(page.parent);
                if !self
                    .cache
                    .get(&listing)
                    .is_some_and(|cached| cached.contains_offset(page.offset))
                {
                    self.read_page(store, at, listing, page.offset)?;
                }
            }
        }
        Ok(reachable)
    }

    fn read_page(
        &mut self,
        store: &FolderStore,
        at: FolderRevision,
        listing: Listing,
        start: usize,
    ) -> Result<(), String> {
        add_page(
            &mut self.cache,
            listing,
            Page::read(store, at, listing, start, self.filter)?,
        )
    }
}

fn add_page(
    cache: &mut HashMap<Listing, Page>,
    listing: Listing,
    page: Page,
) -> Result<(), String> {
    use std::collections::hash_map::Entry;
    match cache.entry(listing) {
        Entry::Occupied(mut current) => current.get_mut().extend(page),
        Entry::Vacant(entry) => {
            entry.insert(page);
            Ok(())
        }
    }
}

fn visible_in_filters(node: &Node, sides: usize, filter: u8, flat: bool) -> bool {
    if flat && !node.in_flat_list() {
        return false;
    }
    let mask = if flat {
        node.state_mask(sides)
    } else {
        node.tree_states.unwrap_or_else(|| node.state_mask(sides))
    };
    filter & mask != 0
}

pub(crate) struct FolderView {
    #[cfg(test)]
    pub(crate) picker_controls: [crate::OverviewBounds; 2],
    store: Arc<FolderStore>,
    summary: FolderSummary,
    owns_session: bool,
    navigation: Rc<Cell<u64>>,
    cache: HashMap<Listing, Page>,
    rows: Rows,
    expanded: Arc<HashMap<u32, String>>,
    flat: bool,
    cursor: Option<FolderCursor>,
    parked_selection: Option<SelectedEntry>,
    list_focus: FocusHandle,
    marked: Arc<IndexMap<u32, Arc<Node>>>,
    filter: u8,
    scan_options: FolderScanOptions,
    preferences: FolderPreferences,
    scan_open: bool,
    globs: Entity<InputState>,
    _apply_globs: Subscription,
    iso: bool,
    permissions: bool,
    busy: bool,
    scan_cancel: Option<Arc<AtomicBool>>,
    pending_scan: Option<FolderScanOptions>,
    write_preview_generation: u64,
    confirmation: Option<Confirmation>,
    notice: Option<(String, bool)>,
    scroll: UniformListScrollHandle,
}

pub(crate) struct OpenFolderFiles {
    pub navigation: u64,
    pub revision: FolderRevision,
    pub files: Vec<(OpenRequest, Option<u32>)>,
}

impl EventEmitter<OpenFolderFiles> for FolderView {}
impl EventEmitter<WorkspacePicker> for FolderView {}
impl EventEmitter<PreferencesChanged> for FolderView {}

impl FolderView {
    #[cfg(test)]
    pub fn new(
        store: Arc<FolderStore>,
        summary: FolderSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new_with_preferences(
            store,
            summary,
            &FolderPreferences::default(),
            Default::default(),
            window,
            cx,
        )
    }

    pub fn new_with_preferences(
        store: Arc<FolderStore>,
        summary: FolderSummary,
        preferences: &FolderPreferences,
        navigation: Rc<Cell<u64>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let globs = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(exclusion_placeholder())
                .default_value(preferences.excludes.join(", "))
        });
        let apply_globs =
            cx.subscribe_in(&globs, window, |view, _, event: &InputEvent, window, cx| {
                if view.scan_open
                    && matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
                {
                    view.refresh(true, window, cx);
                }
            });
        let mut view = Self {
            #[cfg(test)]
            picker_controls: Default::default(),
            store,
            summary,
            owns_session: true,
            navigation,
            cache: HashMap::new(),
            rows: Rows::default(),
            expanded: Arc::default(),
            flat: false,
            cursor: None,
            parked_selection: None,
            list_focus: cx.focus_handle().tab_stop(true),
            marked: Arc::default(),
            filter: FOLDER_ALL_STATES,
            scan_options: scan_options(preferences),
            preferences: preferences.clone(),
            scan_open: false,
            globs,
            _apply_globs: apply_globs,
            iso: preferences.iso_dates,
            permissions: preferences.show_permissions,
            busy: false,
            scan_cancel: None,
            pending_scan: None,
            write_preview_generation: 0,
            confirmation: None,
            notice: None,
            scroll: UniformListScrollHandle::default(),
        };
        view.reset_rows();
        view
    }

    pub fn apply_preferences(
        &mut self,
        preferences: &FolderPreferences,
        rescan: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preferences == *preferences {
            return;
        }
        let excludes = self.preferences.excludes != preferences.excludes;
        let case = self.preferences.ignore_case != preferences.ignore_case;
        let links = self.preferences.ignore_symlinks != preferences.ignore_symlinks;
        let shallow = self.preferences.shallow != preferences.shallow;
        let tolerance = preferences.shallow
            && self.preferences.time_resolution_ms != preferences.time_resolution_ms;
        // Keep unrelated draft options while updating the applied defaults.
        if excludes {
            self.globs.update(cx, |input, cx| {
                input.set_value(preferences.excludes.join(", "), window, cx)
            });
        }
        if case {
            self.scan_options.ignore_case = preferences.ignore_case;
        }
        if links {
            self.scan_options.ignore_symlinks = preferences.ignore_symlinks;
        }
        if shallow {
            self.scan_options.shallow = preferences.shallow;
        }
        self.iso = preferences.iso_dates;
        self.permissions = preferences.show_permissions;
        self.preferences.clone_from(preferences);
        if rescan && (excludes || case || links || shallow || tolerance) {
            self.request_scan(scan_options(preferences), window, cx);
            return;
        }
        cx.notify();
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    fn interactive(&self) -> bool {
        !self.busy && self.confirmation.is_none()
    }

    pub(crate) fn relabel_inputs(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.globs.update(cx, |input, cx| {
            input.set_placeholder(exclusion_placeholder(), window, cx)
        });
    }

    pub fn can_export(&self) -> bool {
        !self.summary.temporary_roots
    }

    pub fn roots(&self) -> &[String] {
        &self.summary.roots
    }

    pub fn is_archive_root(&self, side: usize) -> bool {
        self.summary.archive_sides.contains(&side)
    }

    pub fn revision(&self) -> FolderRevision {
        self.summary.revision()
    }

    pub fn acknowledge_mark(&mut self, id: u32, cx: &mut Context<Self>) {
        Arc::make_mut(&mut self.marked).shift_remove(&id);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn list_snapshot(
        &self,
    ) -> (Option<&str>, Option<usize>, Pixels, usize, FolderRevision) {
        (
            self.selected_node().map(|node| node.name.as_str()),
            self.selected_side(),
            self.scroll.0.borrow().base_handle.offset().y,
            self.marked.len(),
            self.summary.revision(),
        )
    }

    pub fn open_differences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_nodes(OpenSelection::Differences, window, cx);
    }

    pub fn release(&mut self, cx: &mut Context<Self>) {
        if self.owns_session {
            self.owns_session = false;
            self.pending_scan = None;
            if let Some(cancel) = self.scan_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            if let Ok(lease) = self.store.detach(self.summary.session_id) {
                cx.background_spawn(async move { drop(lease) }).detach();
            }
        }
    }

    fn reset_rows(&mut self) {
        self.cache.clear();
        let root = Listing::Children(self.summary.root);
        if self.filter == FOLDER_ALL_STATES {
            self.cache
                .insert(root, Page::from_summary(&mut self.summary));
        } else if let Err(error) = self.load_page(root, 0) {
            self.notice = Some((error, true));
        }
        self.expanded = Arc::default();
        self.marked = Arc::default();
        self.cursor = None;
        self.parked_selection = None;
        self.confirmation = None;
        if self.flat && self.load_page(Listing::Files, 0).is_err() {
            self.flat = false;
        }
        self.rebuild_rows();
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
    }

    fn top_index(&self) -> usize {
        let scroll = self.scroll.0.borrow();
        let index = (-scroll.base_handle.offset().y / ROW_HEIGHT).floor() as usize;
        index.min(self.rows.len().saturating_sub(1))
    }

    fn position(&self) -> FolderPosition {
        let first = self.top_index();
        let near_top = (first..(first + ANCHOR_NEIGHBORS).min(self.rows.len()))
            .chain((first.saturating_sub(ANCHOR_NEIGHBORS)..first).rev())
            .filter_map(|index| match self.rows.get(index) {
                Some(Row::Node(node, _)) => Some(node.clone()),
                _ => None,
            })
            .collect();
        FolderPosition {
            flat: self.flat,
            expanded: self.expanded.clone(),
            marked: self.marked.clone(),
            selected: self.parked_selection.clone().or_else(|| {
                self.selected_node()
                    .cloned()
                    .map(|node| (node, self.selected_side()))
            }),
            near_top,
            filter: self.filter,
        }
    }

    fn load_page(&mut self, listing: Listing, start: usize) -> Result<(), String> {
        let page = Page::read(
            &self.store,
            self.summary.revision(),
            listing,
            start,
            self.filter,
        )?;
        add_page(&mut self.cache, listing, page)
    }

    fn more(&mut self, listing: Listing, start: usize, earlier: bool, cx: &mut Context<Self>) {
        if !self.interactive() {
            return;
        }
        let continuation = self.cursor.filter(|cursor| {
            self.rows.get(cursor.index).map(Row::key)
                == Some(RowKey::More(listing, start, self.filter))
        });
        let previous_len = self.rows.len();
        let had_parked_selection = self.parked_selection.is_some();
        match self.load_page(listing, start) {
            Ok(()) => {
                if self.flat && listing == Listing::Files && !earlier {
                    self.append_flat_rows(start);
                } else {
                    self.rebuild_rows();
                }
                let restored_selection = had_parked_selection && self.parked_selection.is_none();
                if restored_selection {
                    if let Some(cursor) = self.cursor {
                        self.scroll
                            .scroll_to_item(cursor.index, ScrollStrategy::Nearest);
                    }
                } else if let Some(cursor) = continuation {
                    // Only the clicked continuation is replaced by the new visible
                    // rows. A filtered-out page must never select an adjacent file.
                    let inserted = self.rows.len().saturating_sub(previous_len - 1);
                    if inserted == 0 {
                        self.cursor = None;
                    } else {
                        let index = if earlier {
                            cursor.index + inserted - 1
                        } else {
                            cursor.index
                        };
                        if self.parked_selection.is_some() {
                            self.cursor = None;
                            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                        } else {
                            self.choose_row(index, cursor.side, true, cx);
                        }
                    }
                }
            }
            Err(error) => self.notice = Some((error, true)),
        }
        cx.notify();
    }

    fn append_flat_rows(&mut self, start: usize) {
        let page = &self.cache[&Listing::Files];
        let rows: Vec<_> = page.nodes[start - page.first..]
            .iter()
            .map(|node| Row::Node(node.clone(), 0))
            .collect();
        if let Some((node, side)) = &self.parked_selection {
            if let Some(index) = rows
                .iter()
                .position(|row| row.key() == RowKey::Node(node.id))
            {
                self.cursor = Some(FolderCursor {
                    index: self.rows.count + index,
                    side: *side,
                });
                self.parked_selection = None;
            }
        }
        self.rows.append(
            rows,
            page.next.map(|start| Row::More {
                listing: Listing::Files,
                start,
                filter: self.filter,
                depth: 0,
                earlier: false,
            }),
        );
    }

    fn rebuild_rows(&mut self) {
        let push_page = |stack: &mut Vec<Row>, listing: Listing, depth| {
            if let Some(page) = self.cache.get(&listing) {
                if let Some(next) = page.next {
                    stack.push(Row::More {
                        listing,
                        start: next,
                        filter: self.filter,
                        depth,
                        earlier: false,
                    });
                }
                stack.extend(
                    page.nodes
                        .iter()
                        .rev()
                        .map(|node| Row::Node(node.clone(), depth)),
                );
                if let Some(start) = page.before() {
                    stack.push(Row::More {
                        listing,
                        start,
                        filter: self.filter,
                        depth,
                        earlier: true,
                    });
                }
            }
        };
        let previous = self
            .cursor
            .and_then(|cursor| Some((self.rows.get(cursor.index)?.key(), cursor.side)));
        let parked = self
            .parked_selection
            .as_ref()
            .map(|(node, side)| (RowKey::Node(node.id), *side));
        let mut revealed = None;
        let mut cursor = None;
        let mut rows = Vec::new();
        let mut stack = Vec::new();
        if self.filter != 0 {
            push_page(
                &mut stack,
                if self.flat {
                    Listing::Files
                } else {
                    Listing::Children(self.summary.root)
                },
                0,
            );
        }
        while let Some(row) = stack.pop() {
            if let Row::Node(node, depth) = &row
                && !self.flat
                && self.expanded.contains_key(&node.id)
            {
                push_page(&mut stack, Listing::Children(node.id), depth + 1);
            }
            let key = row.key();
            if let Some((_, side)) = previous.filter(|(old, _)| *old == key) {
                cursor = Some(FolderCursor {
                    index: rows.len(),
                    side,
                });
            }
            if let Some((_, side)) = parked.filter(|(old, _)| *old == key) {
                revealed = Some(FolderCursor {
                    index: rows.len(),
                    side,
                });
            }
            rows.push(row);
        }
        if cursor.is_none() {
            self.confirmation = None;
            if self.parked_selection.is_none() {
                self.parked_selection = self
                    .selected_node()
                    .cloned()
                    .map(|node| (node, self.selected_side()));
            }
        }
        if revealed.is_some() {
            self.parked_selection = None;
        }
        self.cursor = revealed.or(cursor);
        let more = if self.flat && matches!(rows.last(), Some(Row::More { earlier: false, .. })) {
            rows.pop()
        } else {
            None
        };
        let mut rebuilt = Rows::default();
        rebuilt.append(rows, more);
        self.rows = rebuilt;
    }

    fn toggle_flat(&mut self, cx: &mut Context<Self>) {
        if !self.interactive() {
            return;
        }
        if !self.flat && !self.cache.contains_key(&Listing::Files) {
            if let Err(error) = self.load_page(Listing::Files, 0) {
                self.notice = Some((error, true));
                cx.notify();
                return;
            }
        }
        self.flat = !self.flat;
        self.scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.rebuild_rows();
        cx.notify();
    }

    fn toggle_directory(&mut self, node: &Node, cx: &mut Context<Self>) {
        if !self.interactive() {
            return;
        }
        if Arc::make_mut(&mut self.expanded).remove(&node.id).is_none() {
            let listing = Listing::Children(node.id);
            if !self.cache.contains_key(&listing) {
                if let Err(error) = self.load_page(listing, 0) {
                    self.notice = Some((error, true));
                    cx.notify();
                    return;
                }
            }
            Arc::make_mut(&mut self.expanded).insert(node.id, node.path.clone());
        }
        self.rebuild_rows();
        cx.notify();
    }

    fn activate(&mut self, node: Arc<Node>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive() {
            return;
        }
        if opens_directory(&node, self.selected_side()) {
            if self.flat {
                self.notice = Some((
                    tr!(
                        "请切换到树形视图展开目录。",
                        "Switch to tree view to expand a folder."
                    )
                    .into(),
                    false,
                ));
                cx.notify();
            } else {
                self.toggle_directory(&node, cx);
            }
        } else if node.regular_file_sides().nth(1).is_none() {
            self.notice = Some((
                trf!(
                    "「{}」没有两侧可比较的普通文件。",
                    "{} does not have two regular files to compare.",
                    self.selected_side()
                        .map_or(node.name.as_str(), |side| node.display_name(side))
                ),
                false,
            ));
            cx.notify();
        } else {
            self.open_nodes(OpenSelection::Entry(node.id), window, cx);
        }
    }

    pub(crate) fn open_marked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive() || self.marked.is_empty() {
            return;
        }
        self.open_nodes(
            OpenSelection::Marked(self.marked.keys().copied().collect()),
            window,
            cx,
        );
    }

    pub(super) fn finish_open_requests(
        &mut self,
        result: FolderRequests,
    ) -> Option<Vec<(OpenRequest, Option<u32>)>> {
        match result {
            Ok(files) if !files.is_empty() => return Some(files),
            Ok(_) => {
                self.notice = Some((
                    tr!(
                        "没有可配对的普通文件。",
                        "There are no matching regular files to compare."
                    )
                    .into(),
                    false,
                ))
            }
            Err(error) => self.notice = Some((error, true)),
        }
        None
    }

    fn open_nodes(&mut self, targets: OpenSelection, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive() {
            return;
        }
        self.busy = true;
        self.notice = None;
        let store = self.store.clone();
        let revision = self.summary.revision();
        let navigation = self.navigation.get();
        let work = cx.background_spawn(async move { targets.requests(&store, revision) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                if this.start_pending_scan(revision, false, window, cx) {
                    return;
                }
                if this.navigation.get() != navigation {
                    cx.notify();
                    return;
                }
                if let Some(files) = this.finish_open_requests(result) {
                    cx.emit(OpenFolderFiles {
                        navigation,
                        revision,
                        files,
                    });
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn refresh(&mut self, apply_options: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.confirmation.is_some() {
            return;
        }
        if apply_options {
            let mut preferences = self.preferences.clone();
            let composing = self.globs.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            });
            if !composing {
                let input = self.globs.read(cx).value();
                if input.as_str() != preferences.excludes.join(", ") {
                    preferences.excludes = parse_exclusion_patterns(input.as_str());
                }
            }
            preferences.ignore_case = self.scan_options.ignore_case;
            preferences.ignore_symlinks = self.scan_options.ignore_symlinks;
            preferences.shallow = self.scan_options.shallow;
            if preferences == self.preferences {
                return;
            }
            self.preferences = preferences.clone();
            cx.emit(PreferencesChanged::Folder(preferences));
            self.notice = None;
            self.request_scan(scan_options(&self.preferences), window, cx);
        } else if !self.busy {
            self.notice = None;
            self.start_scan(
                self.revision(),
                scan_options(&self.preferences),
                true,
                window,
                cx,
            );
        }
    }

    fn request_scan(
        &mut self,
        options: FolderScanOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            self.pending_scan = Some(options);
            if let Some(cancel) = &self.scan_cancel {
                cancel.store(true, Ordering::Relaxed);
            }
            cx.notify();
        } else {
            self.start_scan(self.revision(), options, false, window, cx);
        }
    }

    fn start_pending_scan(
        &mut self,
        revision: FolderRevision,
        reload_sources: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(options) = self.pending_scan.take() else {
            return false;
        };
        self.start_scan(revision, options, reload_sources, window, cx);
        true
    }

    fn start_scan(
        &mut self,
        revision: FolderRevision,
        options: FolderScanOptions,
        reload_sources: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_confirmation(window, cx);
        self.busy = true;
        let store = self.store.clone();
        let position = self.position();
        let cancel = Arc::new(AtomicBool::new(false));
        self.scan_cancel = Some(cancel.clone());
        let work = cx.background_spawn(async move {
            let summary = if reload_sources {
                store.refresh_sources_cancellable(revision, Some(options), &cancel)
            } else {
                store.refresh_cancellable(revision, Some(options), &cancel)
            };
            position.after_scan(&store, summary, None)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.scan_cancel = None;
                if !this.owns_session {
                    this.busy = false;
                    return;
                }
                let (revision, reload_sources) = match &result {
                    Ok((summary, _)) => (summary.revision(), false),
                    // A superseding options scan still owes the explicit refresh
                    // if the previous worker did not commit its new snapshot.
                    Err(_) => (revision, reload_sources),
                };
                if this.start_pending_scan(revision, reload_sources, window, cx) {
                    // Retain the visible paths and marks through intermediate scans.
                    cx.background_spawn(async move { drop(result) }).detach();
                } else {
                    this.finished_scan(result, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn finished_scan(&mut self, result: ScanResult, cx: &mut Context<Self>) {
        self.busy = false;
        match result {
            Ok((mut summary, restored)) => {
                self.notice = summary.action_error.take().map(|error| (error, true));
                self.summary = summary;
                if let Some(restored) = restored {
                    self.restore_rows(restored, cx);
                } else {
                    self.reset_rows();
                }
            }
            Err(error) => self.notice = Some((error, true)),
        }
        cx.notify();
    }

    fn restore_rows(&mut self, restored: RestoredFolder, cx: &mut Context<Self>) {
        self.confirmation = None;
        self.cursor = None;
        self.parked_selection = restored.selected;
        let old_cache = std::mem::replace(&mut self.cache, restored.cache);
        let old_rows = std::mem::take(&mut self.rows);
        let old_marks = std::mem::replace(&mut self.marked, restored.marked);
        self.expanded = Arc::new(restored.expanded);
        self.rebuild_rows();
        let top = restored
            .top
            .and_then(|id| self.rows.index_of(RowKey::Node(id)))
            .unwrap_or(0);
        self.scroll.scroll_to_item_strict(top, ScrollStrategy::Top);
        cx.background_spawn(async move { drop((old_cache, old_rows, old_marks)) })
            .detach();
    }

    fn preview(
        &mut self,
        side: usize,
        destination: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.interactive() || self.summary.readonly {
            return;
        }
        let Some(selected) = self.selected_node() else {
            return;
        };
        if !destination.map_or_else(
            || can_delete(selected, side),
            |to| can_copy(selected, self.summary.roots.len(), side, to),
        ) {
            return;
        }
        let request = WriteRequest {
            revision: self.summary.revision(),
            node: selected.id,
            side,
            destination,
        };
        self.busy = true;
        self.confirmation = None;
        let generation = self.write_preview_generation;
        let initiating_focus = window.focused(cx);
        let store = self.store.clone();
        let work = cx.background_spawn(async move {
            store.preview(
                request.revision,
                request.node,
                request.side,
                request.destination,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                if this.start_pending_scan(request.revision, false, window, cx) {
                    return;
                }
                if this.write_preview_generation != generation
                    || window.focused(cx) != initiating_focus
                {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(preview)
                        if this.summary.revision() == request.revision
                            && this
                                .selected_node()
                                .is_some_and(|node| node.id == request.node) =>
                    {
                        let confirmation = Confirmation {
                            request,
                            preview,
                            focus: cx.focus_handle(),
                            cancel: cx.focus_handle(),
                        };
                        confirmation.cancel.focus(window, cx);
                        this.confirmation = Some(confirmation);
                    }
                    Ok(_) => {}
                    Err(error) => this.notice = Some((error, true)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn deactivate(&mut self, cx: &mut Context<Self>) {
        self.write_preview_generation = self.write_preview_generation.wrapping_add(1);
        if self.confirmation.take().is_some() {
            cx.notify();
        }
    }

    pub(crate) fn focus_current(&self, window: &mut Window, cx: &mut App) {
        if let Some(confirmation) = &self.confirmation {
            confirmation.cancel.focus(window, cx);
        } else {
            self.focus_list(window, cx);
        }
    }

    fn dismiss_confirmation(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(confirmation) = self.confirmation.take() else {
            return false;
        };
        if confirmation.cancel.is_focused(window) || confirmation.focus.contains_focused(window, cx)
        {
            self.focus_list(window, cx);
        }
        cx.notify();
        true
    }

    fn confirm(&mut self, confirmation_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(confirmation) = self.confirmation.as_ref() else {
            return;
        };
        let request = confirmation.request;
        if self.busy
            || self.summary.readonly
            || confirmation.preview.confirmation_id != confirmation_id
            || request.revision != self.summary.revision()
            || !self
                .selected_node()
                .is_some_and(|node| node.id == request.node)
        {
            return;
        }
        let overwrite = confirmation.preview.overwrite;
        let target = confirmation.preview.target.clone();
        self.dismiss_confirmation(window, cx);
        self.busy = true;
        let store = self.store.clone();
        let position = self.position();
        let work = cx.background_spawn(async move {
            let summary = if let Some(to) = request.destination {
                store.copy(
                    request.revision,
                    request.node,
                    request.side,
                    to,
                    overwrite,
                    confirmation_id,
                )
            } else {
                store.delete(
                    request.revision,
                    request.node,
                    request.side,
                    confirmation_id,
                )
            };
            position.after_scan(&store, summary, Some((request, target.as_deref())))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let success = result
                    .as_ref()
                    .is_ok_and(|(next, _)| next.action_error.is_none());
                this.finished_scan(result, cx);
                if success {
                    this.notice = Some((
                        if request.destination.is_some() {
                            tr!("已复制并刷新。", "Copied and rescanned.")
                        } else {
                            tr!(
                                "已移至回收站并刷新。",
                                "Moved to the Recycle Bin and rescanned."
                            )
                        }
                        .into(),
                        false,
                    ));
                    cx.notify();
                }
                this.start_pending_scan(this.revision(), false, window, cx);
            });
        })
        .detach();
        cx.notify();
    }
}

impl Drop for FolderView {
    fn drop(&mut self) {
        if let Some(cancel) = &self.scan_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        if self.owns_session {
            let _ = self.store.detach(self.summary.session_id);
        }
    }
}

fn state_color(index: usize, p: Palette) -> Hsla {
    let dark = p.bg.r < 0.4;
    match index {
        0 => p.muted,
        1 => rgb(if dark { 0x89c4ff } else { 0x165fb4 }),
        2 => rgb(if dark { 0x7ce3a1 } else { 0x14753f }),
        3 => rgb(if dark { 0xffab74 } else { 0xb44812 }),
        4 => rgb(if dark { 0xff8ca3 } else { 0xbf2445 }),
        _ => rgb(if dark { 0xdbabff } else { 0x8739ad }),
    }
    .into()
}

fn folder_notice(message: &str) -> &str {
    if !crate::i18n::is_chinese() {
        return message;
    }
    match message {
        ccmp_service::FOLDER_ENTRY_CHANGED => "打开确认框后，文件或目录已发生变化。请重新扫描，核对路径后再次确认。",
        ccmp_service::FOLDER_TARGET_APPEARED => "目标位置已有新条目。请重新扫描并核对目标，再决定是否覆盖。",
        ccmp_service::FOLDER_CONFIRMATION_EXPIRED => "此次确认已失效。请重新选择操作并核对路径。",
        ccmp_service::FOLDER_TYPE_CONFLICT => "一侧是文件，另一侧是目录。请先处理类型冲突，再复制。",
        _ => message,
    }
}

fn side_name(sides: usize, index: usize) -> &'static str {
    if sides == 3 {
        [tr!("左", "Left"), tr!("中", "Middle"), tr!("右", "Right")][index]
    } else {
        [tr!("左", "Left"), tr!("右", "Right")][index]
    }
}

fn entry_kind(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::File => tr!("文件", "File"),
        EntryKind::Directory => tr!("目录", "Folder"),
        EntryKind::Symlink => tr!("链接", "Link"),
        EntryKind::Other => tr!("其他", "Other"),
    }
}

fn opens_directory(node: &Node, side: Option<usize>) -> bool {
    node.is_dir
        && side
            .and_then(|s| node.entries.get(s)?.as_ref())
            .is_none_or(|entry| entry.kind == EntryKind::Directory)
}

fn mark_side(node: &Node) -> Option<usize> {
    let mut files = node.regular_file_sides();
    let first = files.next();
    if files.next().is_some() {
        first
    } else if node.is_dir {
        None
    } else {
        node.first_present()
    }
}

fn write_kind(node: &Node, side: usize) -> Option<EntryKind> {
    node.entries
        .get(side)?
        .as_ref()
        .map(|entry| entry.kind)
        .filter(|kind| matches!(kind, EntryKind::File | EntryKind::Directory))
}

fn can_delete(node: &Node, side: usize) -> bool {
    write_kind(node, side).is_some()
}

fn can_copy(node: &Node, sides: usize, from: usize, to: usize) -> bool {
    from < sides
        && to < sides
        && from != to
        && write_kind(node, from).is_some_and(|kind| {
            node.entries[to]
                .as_ref()
                .is_none_or(|entry| entry.kind == kind)
        })
}

fn time_label(ms: i64, iso: bool) -> String {
    if ms == 0 {
        return "—".into();
    }
    chrono::DateTime::from_timestamp_millis(ms).map_or_else(
        || "—".into(),
        |time| {
            let local = time.with_timezone(&chrono::Local);
            if iso {
                return local.format("%Y-%m-%d %H:%M:%S").to_string();
            }
            #[cfg(windows)]
            if let Some(label) = windows_local_time(local.naive_local()) {
                return label;
            }
            local.format("%Y/%m/%d %H:%M:%S").to_string()
        },
    )
}

#[cfg(windows)]
fn windows_local_time(local: chrono::NaiveDateTime) -> Option<String> {
    use chrono::{Datelike, Timelike};
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::SYSTEMTIME,
        Globalization::{DATE_SHORTDATE, GetDateFormatEx, GetTimeFormatEx},
    };

    let stamp = SYSTEMTIME {
        wYear: local.year().try_into().ok()?,
        wMonth: local.month() as u16,
        wDay: local.day() as u16,
        wDayOfWeek: local.weekday().num_days_from_sunday() as u16,
        wHour: local.hour() as u16,
        wMinute: local.minute() as u16,
        wSecond: local.second() as u16,
        wMilliseconds: 0,
    };
    // Null locale/format select the current user's regional date and long time.
    // Each call includes its terminating NUL in the returned UTF-16 length.
    let mut text = [0u16; 128];
    let date = unsafe {
        GetDateFormatEx(
            null(),
            DATE_SHORTDATE,
            &stamp,
            null(),
            text.as_mut_ptr(),
            text.len() as i32,
            null(),
        )
    } as usize;
    if date == 0 || date >= text.len() {
        return None;
    }
    text[date - 1] = u16::from(b' ');
    let tail = &mut text[date..];
    let time = unsafe {
        GetTimeFormatEx(
            null(),
            0,
            &stamp,
            null(),
            tail.as_mut_ptr(),
            tail.len() as i32,
        )
    } as usize;
    (time > 0).then(|| String::from_utf16_lossy(&text[..date + time - 1]))
}

fn permissions_label(mode: u32, kind: EntryKind) -> String {
    if mode == 0 {
        return "—".into();
    }
    let prefix = match kind {
        EntryKind::Directory => 'd',
        EntryKind::Symlink => 'l',
        _ => '-',
    };
    std::iter::once(prefix)
        .chain((0..9).map(|index| {
            if mode & (1 << (8 - index)) == 0 {
                '-'
            } else {
                ['r', 'w', 'x'][index % 3]
            }
        }))
        .collect()
}

impl Render for FolderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::current(cx);
        let sides = self.summary.roots.len();
        let width = window.viewport_size().width;
        let columns = FolderColumns::new(width, sides, self.permissions);
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_hidden()
            .bg(p.paper)
            .text_color(p.text)
            .child(self.toolbar(sides, p, cx))
            .when(self.scan_open, |body| body.child(self.options(p, cx)))
            .child(self.filters(p, cx))
            .children(self.notice.as_ref().map(|(message, error)| {
                let label = folder_notice(message).to_owned();
                div()
                    .id("folder-operation-notice")
                    .role(if *error { Role::Alert } else { Role::Status })
                    .aria_label(label.clone())
                    .px_3()
                    .py_2()
                    .text_color(if *error { p.removed } else { p.teal })
                    .child(label)
            }))
            .when(self.summary.readonly, |body| {
                let banner = div()
                    .id("folder-read-only")
                    .px_3()
                    .py_1()
                    .bg(p.inset)
                    .text_color(p.removed);
                if let Some(first) = self.summary.problems.first() {
                    let view = cx.entity().downgrade();
                    let count = self.summary.problems.len();
                    body.child(
                        banner
                            .truncate()
                            .child(trf!(
                                "扫描不完整（{count} 项问题），已禁用写入：{first}",
                                "Incomplete scan ({count}). Writing is disabled: {first}"
                            ))
                            .tooltip(move |window, cx| {
                                let details = view
                                    .upgrade()
                                    .map(|v| v.read(cx).summary.problems.join("\n"))
                                    .unwrap_or_default();
                                Tooltip::new(details).build(window, cx)
                            }),
                    )
                } else {
                    body.child(
                        banner.child(tr!("归档比较只读。", "Archive comparisons are read-only.")),
                    )
                }
            })
            .children(
                self.confirmation
                    .as_ref()
                    .map(|confirmation| self.confirmation(confirmation, p, cx)),
            )
            .child(self.list_heading(columns, p))
            .child(self.listing(columns, p, cx))
            .child(self.status_bar(sides, width, p, cx))
    }
}

#[derive(Clone, Copy)]
enum FolderDisplayAction {
    IsoDates,
    Permissions,
    ClearMarks,
}

impl FolderView {
    fn picker_control(&self, _slot: usize, control: impl IntoElement) -> impl IntoElement {
        #[cfg(test)]
        return crate::ui::measure_control(control, self.picker_controls[_slot].clone());
        #[cfg(not(test))]
        control
    }

    fn toolbar(&self, sides: usize, p: Palette, cx: &mut Context<Self>) -> Div {
        let selected = self.selected_node();
        let actions = self.interactive();
        let writing = actions && !self.summary.readonly;
        let modified = self.summary.counts.comparable_modified;
        let flat = if self.flat {
            tr!("树形视图", "Tree view")
        } else {
            tr!("平铺列表", "Flat list")
        };
        let group = || div().flex().items_center().flex_shrink_0().gap_1();
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_1()
            .bg(p.inset)
            .border_b_1()
            .border_color(p.line)
            .child(
                group()
                    .child(
                        self.picker_control(
                            0,
                            action(
                                "folder-choose",
                                tr!("选择目录…", "Choose folders…"),
                                actions,
                            )
                            .icon(IconName::FolderOpen)
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(WorkspacePicker::Folders))),
                        ),
                    )
                    .child(
                        toolbar_icon(
                            "folder-refresh",
                            tr!("重新扫描", "Rescan"),
                            IconName::RefreshCw,
                            actions,
                        )
                        .on_click(
                            cx.listener(|this, _, window, cx| this.refresh(false, window, cx)),
                        ),
                    )
                    .when(sides == 2, |bar| {
                        bar.child(
                            toolbar_icon(
                                "folder-copy-left",
                                tr!("复制到左侧", "Copy to left"),
                                IconName::ArrowLeft,
                                writing && selected.is_some_and(|node| can_copy(node, sides, 1, 0)),
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| this.preview_pair_copy(false, window, cx),
                            )),
                        )
                        .child(
                            toolbar_icon(
                                "folder-copy-right",
                                tr!("复制到右侧", "Copy to right"),
                                IconName::ArrowRight,
                                writing && selected.is_some_and(|node| can_copy(node, sides, 0, 1)),
                            )
                            .on_click(cx.listener(
                                |this, _, window, cx| this.preview_pair_copy(true, window, cx),
                            )),
                        )
                    })
                    .child(
                        toolbar_icon(
                            "folder-delete-active",
                            tr!("删除所选侧…", "Delete selected side…"),
                            IconName::Trash,
                            writing
                                && selected
                                    .zip(self.selected_side())
                                    .is_some_and(|(node, side)| can_delete(node, side)),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.preview_selected_delete(window, cx)
                        })),
                    ),
            )
            .child(
                group()
                    .pl_2()
                    .border_l_1()
                    .border_color(p.line)
                    .child(
                        action("folder-flat", flat, actions)
                            .ghost()
                            .tooltip(flat)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_flat(cx))),
                    )
                    .child(
                        self.picker_control(
                            1,
                            toolbar_icon(
                                "folder-options",
                                tr!("扫描设置", "Scan settings"),
                                IconName::Settings,
                                actions,
                            )
                            .toggled(self.scan_open)
                            .when(self.scan_open, |button| button.custom(p.selected(cx)))
                            .on_click(cx.listener(
                                |this, _, window, cx| {
                                    if this.scan_open {
                                        this.refresh(true, window, cx);
                                    }
                                    this.scan_open = !this.scan_open;
                                    cx.notify();
                                },
                            )),
                        ),
                    )
                    .child(self.folder_display_menu(cx)),
            )
            .child(
                group()
                    .ml_auto()
                    .child(
                        action(
                            "folder-marked",
                            trf!("比较已标记 ({})", "Compare marked ({})", self.marked.len()),
                            actions && !self.marked.is_empty(),
                        )
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.open_marked(window, cx))),
                    )
                    .child(
                        action(
                            "folder-batch",
                            trf!(
                                "比较差异文件 ({modified})",
                                "Compare differing ({modified})"
                            ),
                            actions && modified != 0,
                        )
                        .custom(p.primary(cx))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_differences(window, cx)),
                        ),
                    ),
            )
    }

    fn folder_display_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let owner = cx.entity().downgrade();
        toolbar_icon(
            "folder-display",
            tr!("目录显示选项", "Folder display options"),
            IconName::Ellipsis,
            self.interactive(),
        )
        .dropdown_menu(move |menu, _, cx| {
            let Some(view) = owner.upgrade() else {
                return menu;
            };
            let view = view.read(cx);
            let item = |action, label, checked, disabled| {
                let owner = owner.clone();
                PopupMenuItem::new(label)
                    .checked(checked)
                    .disabled(disabled)
                    .on_click(move |_, window, cx| {
                        let owner = owner.clone();
                        window.defer(cx, move |_, cx| {
                            let _ =
                                owner.update(cx, |view, cx| view.apply_folder_display(action, cx));
                        });
                    })
            };
            menu.item(item(
                FolderDisplayAction::IsoDates,
                tr!("ISO 时间", "ISO dates"),
                view.iso,
                false,
            ))
            .item(item(
                FolderDisplayAction::Permissions,
                tr!("显示权限", "Show permissions"),
                view.permissions,
                false,
            ))
            .separator()
            .item(item(
                FolderDisplayAction::ClearMarks,
                tr!("清除标记", "Clear marks"),
                false,
                view.marked.is_empty(),
            ))
        })
    }

    fn apply_folder_display(&mut self, action: FolderDisplayAction, cx: &mut Context<Self>) {
        if !self.interactive() {
            return;
        }
        match action {
            FolderDisplayAction::IsoDates => {
                self.iso = !self.iso;
                self.preferences.iso_dates = self.iso;
            }
            FolderDisplayAction::Permissions => {
                self.permissions = !self.permissions;
                self.preferences.show_permissions = self.permissions;
            }
            FolderDisplayAction::ClearMarks => {
                self.marked = Arc::default();
                cx.notify();
                return;
            }
        }
        cx.emit(PreferencesChanged::Folder(self.preferences.clone()));
        cx.notify();
    }
    fn options(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        // Scan rules can still be changed while a scan is running.
        let enabled = self.confirmation.is_none();
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .px_3()
            .py_2()
            .bg(p.inset)
            .child(
                action(
                    "ignore-case",
                    if self.scan_options.ignore_case {
                        tr!("忽略大小写 ✓", "Ignore case ✓")
                    } else {
                        tr!("忽略大小写", "Ignore case")
                    },
                    enabled,
                )
                .ghost()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.scan_options.ignore_case = !this.scan_options.ignore_case;
                    this.refresh(true, window, cx);
                })),
            )
            .child(
                action(
                    "ignore-links",
                    if self.scan_options.ignore_symlinks {
                        tr!("忽略链接 ✓", "Ignore links ✓")
                    } else {
                        tr!("忽略链接", "Ignore links")
                    },
                    enabled,
                )
                .ghost()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.scan_options.ignore_symlinks = !this.scan_options.ignore_symlinks;
                    this.refresh(true, window, cx);
                })),
            )
            .child(
                action(
                    "shallow",
                    if self.scan_options.shallow {
                        tr!("比较大小与时间 ✓", "Size and date ✓")
                    } else {
                        tr!("比较大小与时间", "Size and date")
                    },
                    enabled,
                )
                .ghost()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.scan_options.shallow = !this.scan_options.shallow;
                    this.refresh(true, window, cx);
                })),
            )
            .child(
                div().w(px(240.)).child(
                    Input::new(&self.globs)
                        .with_size(ControlSize::Small)
                        .disabled(!enabled)
                        .aria_label(tr!("目录与文件排除规则", "Folder and file exclusions")),
                ),
            )
            .child(
                action(
                    "folder-apply-options",
                    tr!("应用并扫描", "Apply and scan"),
                    enabled,
                )
                .primary()
                .on_click(cx.listener(|this, _, window, cx| this.refresh(true, window, cx))),
            )
    }

    fn reset_filters(&mut self, cx: &mut Context<Self>) {
        self.set_filter(FOLDER_ALL_STATES, cx);
    }

    fn set_filter(&mut self, mask: u8, cx: &mut Context<Self>) {
        if !self.interactive() || self.filter == mask {
            return;
        }
        let mut position = self.position();
        position.filter = mask;
        // Filtering uses the same scan revision, so even hidden marks retain
        // valid row IDs. Only a rescan needs to resolve them by path.
        let marked = std::mem::take(&mut position.marked);
        match position.restore(&self.store, &mut self.summary, None) {
            Ok(mut restored) => {
                restored.marked = marked;
                self.filter = mask;
                self.restore_rows(restored, cx);
            }
            Err(error) => self.notice = Some((error, true)),
        }
        cx.notify();
    }

    fn filters(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_wrap()
            .gap_1()
            .px_3()
            .py_1()
            .flex_shrink_0()
            .border_b_1()
            .border_color(p.line)
            .children(STATES.into_iter().enumerate().filter(|(_, key)| {
                !matches!(*key, "error" | "type-conflict")
                    || self.summary.counts.errors > 0
                    || self.summary.counts.type_conflicts > 0
            }).map(|(index, key)| {
                let count = filter_count(&self.summary, self.flat, key);
                let tone = state_color(index, p);
                let button = action(
                    ("folder-filter", index),
                    format!("{} {}  {count}", STATE_SYMBOLS[index], state_name(index)),
                    self.interactive(),
                );
                let active = self.filter & (1 << index) != 0;
                (if active {
                    button.custom(
                        ButtonCustomVariant::new(cx)
                            .color(p.paper.blend(tone.opacity(0.07).into()).into())
                            .foreground(tone)
                            .hover(p.paper.blend(tone.opacity(0.085).into()).into())
                            .active(p.paper.blend(tone.opacity(0.10).into()).into()),
                    )
                } else {
                    button.ghost().text_color(p.muted)
                })
                .toggled(active)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_filter(this.filter ^ (1 << index), cx);
                }))
            }))
            .when(self.filter != FOLDER_ALL_STATES, |bar| {
                bar.child(
                    action(
                        "folder-show-all",
                        tr!("显示全部", "Show all"),
                        self.interactive(),
                    )
                    .ghost()
                    .on_click(cx.listener(|this, _, _, cx| this.reset_filters(cx))),
                )
            })
    }

    fn status_bar(&self, sides: usize, width: Pixels, p: Palette, cx: &mut Context<Self>) -> Div {
        let selection = if self.busy {
            Some(div().flex_1().child(tr!("正在处理…", "Working…")))
        } else {
            self.selected_node()
                .map(|node| self.selection(node, sides, width, p, cx))
        };
        let compact = selection.is_some();
        let counts = scan_status_counts(&self.summary, self.flat, false);
        let elapsed = trf!(
            "{} 项 · 扫描 {} ms",
            "{} entries · Scan {} ms",
            self.summary.node_count,
            self.summary.elapsed_ms
        );
        let tooltip = format!("{counts} · {elapsed}");
        let counts = if compact {
            scan_status_counts(&self.summary, self.flat, true)
        } else {
            counts
        };
        let elapsed = if compact {
            format!("{} ms", self.summary.elapsed_ms)
        } else {
            elapsed
        };
        div()
            .h(px(35.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .border_t_1()
            .border_color(p.line)
            .bg(p.inset)
            .text_xs()
            .text_color(p.muted)
            .children(selection)
            .child(
                div()
                    .id("folder-scan-status")
                    .role(Role::Status)
                    .aria_label(tooltip.clone())
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .when(compact, |status| {
                        status.flex_shrink_0().max_w(width * 0.38).pl_2()
                    })
                    .when(!compact, |status| status.flex_1())
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx))
                    .child(div().flex_1().min_w_0().truncate().child(counts))
                    .child(div().flex_shrink_0().child(elapsed)),
            )
    }

    fn selection(
        &self,
        node: &Arc<Node>,
        sides: usize,
        width: Pixels,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let selected = self.selected_side();
        let directory = opens_directory(node, selected);
        let active = self.interactive();
        let side = selected.map_or_else(
            || tr!("所选条目", "Selected entry"),
            |side| side_name(sides, side),
        );
        let show_labels = width >= px(680.);
        let label = if directory {
            if self.expanded.contains_key(&node.id) {
                tr!("收起目录", "Collapse folder")
            } else {
                tr!("展开目录", "Expand folder")
            }
        } else {
            tr!("比较此文件", "Compare this file")
        };
        let mark = self.marked.contains_key(&node.id);
        let mark_label = if mark {
            tr!("取消标记", "Unmark")
        } else {
            tr!("标记", "Mark")
        };
        let path = format!(
            "{side} · {}",
            selected.map_or(node.path.as_str(), |s| node.display_path(s))
        );
        let tooltip = path.clone();
        let mut bar = div()
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .items_center()
            .gap_1()
            .child(
                div()
                    .id("folder-selection")
                    .flex_1()
                    .min_w_0()
                    .text_color(p.muted)
                    .truncate()
                    .child(path)
                    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx)),
            )
            .child(
                toolbar_icon(
                    "folder-open-selected",
                    label,
                    if directory {
                        if self.expanded.contains_key(&node.id) {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        }
                    } else {
                        IconName::FileDiff
                    },
                    active
                        && if directory {
                            !self.flat
                        } else {
                            node.regular_file_sides().nth(1).is_some()
                        },
                )
                .when(show_labels, |button| button.label(label))
                .on_click(cx.listener(|this, _, window, cx| this.activate_cursor(window, cx))),
            )
            .child(
                toolbar_icon(
                    "folder-mark",
                    mark_label,
                    if mark {
                        IconName::SquareCheck
                    } else {
                        IconName::Square
                    },
                    active && !directory && mark_side(node).is_some(),
                )
                .when(show_labels, |button| button.label(mark_label))
                .on_click(cx.listener(|this, _, _, cx| this.toggle_mark(cx))),
            );
        if let Some(from) = selected.filter(|_| sides == 3 && !self.summary.readonly) {
            for to in (0..sides).filter(|&to| can_copy(node, sides, from, to)) {
                bar = bar.child(
                    action(
                        ("folder-copy", to),
                        trf!("复制到{}侧", "Copy to {}", side_name(sides, to)),
                        active,
                    )
                    .ghost()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.preview(from, Some(to), window, cx)
                    })),
                );
            }
        }
        bar
    }

    fn confirmation(
        &self,
        confirmation: &Confirmation,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let preview = &confirmation.preview;
        let id = preview.confirmation_id;
        let path_label = |id: &'static str, text: String| {
            div().id(id).role(Role::Label).aria_value(text.clone()).child(text)
        };
        let action_label = if preview.target.is_none() {
            tr!("移至回收站", "Move to Recycle Bin")
        } else if preview.overwrite {
            tr!("覆盖并复制", "Overwrite and copy")
        } else {
            tr!("确认复制", "Confirm copy")
        };
        let accept = action("confirm-folder-action", action_label, !self.busy);
        let accept = if preview.target.is_none() || preview.overwrite {
            accept.danger()
        } else {
            accept.primary()
        };
        div()
            .id("folder-write-confirmation-panel")
            .key_context(WRITE_CONFIRM_CONTEXT)
            .role(Role::AlertDialog)
            .aria_label(action_label)
            .on_action(
                cx.listener(|this, _: &list::CancelFolderAction, window, cx| {
                    this.dismiss_confirmation(window, cx);
                }),
            )
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .bg(p.inset)
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_xs()
                    .child(path_label("folder-write-source", trf!("来源：{}", "Source: {}", preview.source)))
                    .children(
                        preview
                            .target
                            .as_ref()
                            .map(|target| path_label("folder-write-target", trf!("目标：{target}", "Target: {target}"))),
                    ),
            )
            .child(
                action("cancel-folder-action", tr!("取消", "Cancel"), true)
                    .track_focus(&confirmation.cancel)
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dismiss_confirmation(window, cx);
                    })),
            )
            .child(
                accept
                    .on_click(cx.listener(move |this, _, window, cx| this.confirm(id, window, cx))),
            )
            .focus_trap("folder-write-confirmation", &confirmation.focus)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{
        AnyWindowHandle, AppContext, Bounds, Context, Entity, Focusable, KeyDownEvent, KeyUpEvent,
        Keystroke, Modifiers, TestAppContext, VisualTestContext, Window, WindowBounds,
        WindowOptions, point, px, size,
    };
    use std::{cell::RefCell, fs, rc::Rc, sync::Arc};

    use super::{
        FOLDER_PAGE_SIZE, FileState, FolderScanOptions, FolderStore, FolderSummary, FolderView,
        Listing, Node, OpenFolderFiles, Page, Row, RowKey, Rows, bind_keys, scan_status_counts,
    };

    fn assert_preview_path(actual: &str, expected: &std::path::Path) {
        let actual = std::path::Path::new(actual);
        assert!(actual.is_absolute());
        assert_eq!(actual.file_name(), expected.file_name());
        // A copy target may not exist yet. Resolve only its parent, whose
        // spelling can differ from the Windows temporary-directory variable.
        assert_eq!(
            actual.parent().unwrap().canonicalize().unwrap(),
            expected.parent().unwrap().canonicalize().unwrap()
        );
    }

    #[test]
    fn folder_scan_status_keeps_totals_and_distinguishes_errors_from_incomplete_scans() {
        let temp = tempfile::tempdir().unwrap();
        let [left, right] = ["left", "right"].map(|side| temp.path().join(side));
        for root in [&left, &right] {
            fs::create_dir(root).unwrap();
        }
        fs::write(left.join("only-left.txt"), "one file").unwrap();
        let store = FolderStore::default();
        let mut summary = store
            .open(vec![left, right], FolderScanOptions::default())
            .unwrap();
        assert_eq!(scan_status_counts(&summary, false, true), "Files 1");
        for flat in [false, true] {
            let full = scan_status_counts(&summary, flat, false);
            assert!(full.contains("Added 1 · Missing 1"), "{full}");
        }

        summary.problems.push("The test scan hit a limit".into());
        assert_eq!(
            scan_status_counts(&summary, false, true),
            "Files 1 · Incomplete"
        );
        summary.counts.errors = 2;
        let full = scan_status_counts(&summary, false, false);
        assert!(full.starts_with("Files 1 · Folders 0"), "{full}");
        assert!(full.ends_with("Errors 2 · Incomplete"), "{full}");
        assert_eq!(
            scan_status_counts(&summary, false, true),
            "Files 1 · Errors 2 · Incomplete"
        );
    }

    #[test]
    fn folder_dates_use_local_wall_time_and_keep_seconds_in_iso_mode() {
        let ms = 1_735_689_648_000;
        let local = chrono::DateTime::from_timestamp_millis(ms)
            .unwrap()
            .with_timezone(&chrono::Local);
        assert_eq!(
            super::time_label(ms, true),
            local.format("%Y-%m-%d %H:%M:%S").to_string()
        );
        assert_ne!(
            super::time_label(ms, true),
            super::time_label(ms + 1_000, true)
        );
        assert_eq!(super::time_label(0, false), "—");
        assert_eq!(super::time_label(i64::MAX, true), "—");
        #[cfg(windows)]
        assert_eq!(
            Some(super::time_label(ms, false)),
            super::windows_local_time(local.naive_local())
        );
        #[cfg(not(windows))]
        assert_eq!(
            super::time_label(ms, false),
            local.format("%Y/%m/%d %H:%M:%S").to_string()
        );
    }
    struct FolderHarness {
        window: AnyWindowHandle,
        view: Entity<FolderView>,
    }

    impl FolderHarness {
        fn new(cx: &mut TestAppContext, store: Arc<FolderStore>, summary: FolderSummary) -> Self {
            let pending_window = cx.update(|cx| {
                gpui_kit::init(cx);
                bind_keys(cx);
                gpui_kit::open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            point(px(0.), px(0.)),
                            size(px(960.), px(600.)),
                        ))),
                        ..Default::default()
                    },
                    cx,
                    move |window, cx| cx.new(|cx| FolderView::new(store, summary, window, cx)),
                )
            });
            cx.run_until_parked();
            let (window, view) = futures_lite::future::block_on(pending_window).unwrap();
            let harness = Self { window, view };
            harness.update(cx, |view, window, cx| view.focus_list(window, cx));
            harness.draw(cx);
            harness
        }

        fn update<R>(
            &self,
            cx: &mut TestAppContext,
            action: impl FnOnce(&mut FolderView, &mut Window, &mut Context<FolderView>) -> R,
        ) -> R {
            cx.update_window(self.window, |_, window, cx| {
                self.view.update(cx, |view, cx| action(view, window, cx))
            })
            .unwrap()
        }

        fn draw(&self, cx: &mut TestAppContext) {
            cx.run_until_parked();
            cx.update_window(self.window, |_, window, cx| {
                window.simulate_next_frame(cx);
                window.refresh();
                window.draw(cx).clear(cx);
            })
            .unwrap();
            cx.run_until_parked();
        }

        fn keys(&self, cx: &mut TestAppContext, keys: &str) {
            cx.simulate_keystrokes(self.window, keys);
            self.draw(cx);
        }

        fn press_button_key(&self, cx: &mut TestAppContext, key: &str) {
            let mut visual = VisualTestContext::from_window(self.window, cx);
            let keystroke = visual
                .update(|_, cx| Keystroke::parse_with_os(key, cx.platform_info().os).unwrap());
            visual.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            visual.simulate_event(KeyUpEvent { keystroke });
            self.draw(cx);
        }
    }

    #[gpui_test_core::test]
    fn enter_applies_file_and_directory_exclusions_to_the_current_scan(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| tmp.path().join(side));
        for root in &roots {
            fs::create_dir_all(root.join("nested/build")).unwrap();
            fs::write(root.join("nested/keep.txt"), "keep").unwrap();
            fs::write(root.join("nested/skip.log"), "skip").unwrap();
            fs::write(root.join("nested/skip.tmp"), "skip").unwrap();
            fs::write(root.join("nested/build/output.txt"), "skip").unwrap();
        }
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let initial_revision = summary.revision();
        let h = FolderHarness::new(cx, store, summary);
        h.update(cx, |view, window, cx| {
            view.toggle_flat(cx);
            assert_eq!(view.rows.len(), 4);
            view.scan_open = true;
            view.scan_options.shallow = true;
            view.globs.update(cx, |input, cx| {
                input.set_value("*.{log,tmp}, build/", window, cx);
                input.focus_handle(cx).focus(window, cx);
            });
            cx.notify();
        });
        h.draw(cx);
        h.keys(cx, "enter");
        h.update(cx, |view, _, _| {
            assert_eq!(view.summary.session_id, initial_revision.session_id);
            assert_eq!(
                view.summary.scan_revision,
                initial_revision.scan_revision + 1
            );
            assert!(view.preferences.shallow);
            assert_eq!(view.preferences.excludes, ["*.{log,tmp}", "build/"]);
            assert_eq!(view.rows.len(), 1);
            assert!(matches!(&view.rows[0], Row::Node(node, _) if node.name == "keep.txt"));
        });
    }

    #[gpui_test_core::test]
    fn leaving_folder_exclusions_applies_once_and_manual_refresh_rescans(cx: &mut TestAppContext) {
        use super::PreferencesChanged;

        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| temp.path().join(side));
        for root in &roots {
            fs::create_dir(root).unwrap();
            for file in ["keep.txt", "trace.log"] {
                fs::write(root.join(file), file).unwrap();
            }
        }
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let initial = summary.revision();
        let h = FolderHarness::new(cx, store, summary);
        let applied = Rc::new(RefCell::new(Vec::new()));
        let observed = applied.clone();
        let _watch = h.update(cx, |view, window, cx| {
            window.activate_window();
            view.scan_open = true;
            cx.notify();
            cx.subscribe_self(move |_, event: &PreferencesChanged, _| {
                if let PreferencesChanged::Folder(preferences) = event {
                    observed.borrow_mut().push(preferences.excludes.clone());
                }
            })
        });
        h.draw(cx);
        h.update(cx, |view, window, cx| {
            view.globs.update(cx, |input, cx| {
                input.set_value("*.log", window, cx);
                input.focus_handle(cx).focus(window, cx);
            });
        });
        h.draw(cx);
        h.update(cx, |view, window, cx| view.focus_list(window, cx));
        h.draw(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.revision().scan_revision, initial.scan_revision + 1);
            assert_eq!(view.summary.session_id, initial.session_id);
            assert_eq!(view.preferences.excludes, ["*.log"]);
            assert_eq!(view.rows.len(), 1);
            assert!(matches!(&view.rows[0], Row::Node(node, _) if node.name == "keep.txt"));
            view.globs.read(cx).focus_handle(cx).focus(window, cx);
        });
        assert_eq!(*applied.borrow(), [vec!["*.log".to_owned()]]);
        h.draw(cx);
        h.keys(cx, "enter");
        h.update(cx, |view, window, cx| view.focus_list(window, cx));
        h.draw(cx);
        h.update(cx, |view, window, cx| view.refresh(true, window, cx));
        h.draw(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.revision().scan_revision, initial.scan_revision + 1);
            view.refresh(false, window, cx);
        });
        h.draw(cx);
        h.update(cx, |view, _, _| {
            assert_eq!(view.revision().scan_revision, initial.scan_revision + 2);
            assert_eq!(view.preferences.excludes, ["*.log"]);
        });
        assert_eq!(*applied.borrow(), [vec!["*.log".to_owned()]]);
    }

    #[gpui_test_core::test]
    fn archive_refresh_reloads_sources_with_latest_options_and_preserves_open_inputs(
        cx: &mut TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let archive = temp.path().join("left.tar");
        let right = temp.path().join("right");
        fs::create_dir(&right).unwrap();
        fs::write(right.join("item.txt"), "ordinary file").unwrap();
        let write_archive = |entries: &[(&str, &[u8])]| {
            let mut tar = tar::Builder::new(fs::File::create(&archive).unwrap());
            for &(name, bytes) in entries {
                let mut header = tar::Header::new_gnu();
                header.set_mode(0o644);
                header.set_size(bytes.len() as u64);
                header.set_cksum();
                tar.append_data(&mut header, name, bytes).unwrap();
            }
            drop(tar.into_inner().unwrap());
        };
        write_archive(&[("item.txt", b"old contents"), ("old.txt", b"old entry")]);

        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(vec![archive.clone(), right], FolderScanOptions::default())
            .unwrap();
        let initial = summary.revision();
        let h = FolderHarness::new(cx, store, summary);
        let opened = Rc::new(RefCell::new(Vec::new()));
        let observed = opened.clone();
        let _watch = h.update(cx, |view, window, cx| {
            let watch = cx.subscribe_self(move |_, event: &OpenFolderFiles, _| {
                for (request, _) in &event.files {
                    observed
                        .borrow_mut()
                        .push((event.revision, request.clone()));
                }
            });
            view.open_differences(window, cx);
            watch
        });
        h.draw(cx);
        let (revision, old_request) = opened.borrow_mut().pop().unwrap();
        assert_eq!(revision, initial);
        assert!(old_request.access[0].lease.is_some());
        assert!(
            old_request.access[..2]
                .iter()
                .all(|access| access.protected)
        );
        let old_path = old_request.paths[0].clone();
        assert_eq!(fs::read(&old_path).unwrap(), b"old contents");

        write_archive(&[
            ("item.txt", b"new contents"),
            ("new.txt", b"new entry"),
            ("exclude.log", b"excluded by latest settings"),
        ]);
        let assert_rows = |cx: &mut TestAppContext, expected: &[&str]| {
            h.update(cx, |view, _, _| {
                assert!(view.notice.is_none());
                let names: Vec<_> = (0..view.rows.len())
                    .map(|index| match &view.rows[index] {
                        Row::Node(node, _) => node.name.as_str(),
                        _ => panic!("expected an archive member"),
                    })
                    .collect();
                assert_eq!(names, expected);
            });
        };
        h.update(cx, |view, window, cx| {
            view.globs
                .update(cx, |input, cx| input.set_value("*.tmp", window, cx));
            view.refresh(true, window, cx);
        });
        h.draw(cx);
        assert_rows(cx, &["item.txt", "old.txt"]);
        let filtered = h.update(cx, |view, window, cx| {
            let revision = view.revision();
            view.refresh(false, window, cx);
            view.globs
                .update(cx, |input, cx| input.set_value("*.log", window, cx));
            view.refresh(true, window, cx);
            assert!(view.pending_scan.is_some());
            revision
        });
        h.draw(cx);
        assert_rows(cx, &["item.txt", "new.txt"]);
        let refreshed = h.update(cx, |view, window, cx| {
            assert_eq!(view.revision().session_id, filtered.session_id);
            assert!(view.revision().scan_revision > filtered.scan_revision);
            assert_eq!(view.preferences.excludes, ["*.log"]);
            view.open_differences(window, cx);
            view.revision()
        });
        h.draw(cx);
        let (revision, new_request) = opened.borrow_mut().pop().unwrap();
        assert_eq!(revision, refreshed);
        assert!(new_request.access[0].lease.is_some());
        assert_ne!(new_request.paths[0], old_path);
        assert_eq!(fs::read(&new_request.paths[0]).unwrap(), b"new contents");
        assert_eq!(fs::read(&old_path).unwrap(), b"old contents");
        drop(old_request);
        assert!(!old_path.exists());

        h.update(cx, |view, window, cx| {
            view.refresh(false, window, cx);
            view.globs
                .update(cx, |input, cx| input.set_value("*.tmp", window, cx));
            view.refresh(true, window, cx);
            let cancel = view.scan_cancel.as_ref().unwrap().clone();
            assert!(view.pending_scan.is_some());
            view.release(cx);
            assert!(cancel.load(std::sync::atomic::Ordering::Relaxed));
            assert!(view.pending_scan.is_none());
        });
        h.draw(cx);
        h.update(cx, |view, _, _| {
            assert!(!view.busy && view.scan_cancel.is_none());
            assert!(
                view.store
                    .children(refreshed, view.summary.root, 0)
                    .is_err()
            );
        });
        let new_path = new_request.paths[0].clone();
        assert_eq!(fs::read(&new_path).unwrap(), b"new contents");
        drop(new_request);
        assert!(!new_path.exists());
    }

    #[gpui_test_core::test]
    fn applying_scan_options_replaces_an_inflight_folder_scan(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| temp.path().join(side));
        for root in &roots {
            fs::create_dir(root).unwrap();
            for file in ["keep.txt", "trace.log", "cache.tmp"] {
                fs::write(root.join(file), file).unwrap();
            }
        }
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let initial = summary.revision();
        let h = FolderHarness::new(cx, store, summary);
        h.update(cx, |view, window, cx| {
            view.scan_options.ignore_case = true;
            view.globs
                .update(cx, |input, cx| input.set_value("*.tmp", window, cx));
            view.refresh(true, window, cx);
            assert!(view.busy);
            assert!(view.pending_scan.is_none());

            view.scan_options.shallow = true;
            view.globs
                .update(cx, |input, cx| input.set_value("*.log", window, cx));
            view.refresh(true, window, cx);
            assert!(
                view.scan_cancel
                    .as_ref()
                    .unwrap()
                    .load(std::sync::atomic::Ordering::Relaxed)
            );
            let pending = view.pending_scan.as_ref().unwrap();
            assert!(pending.ignore_case && pending.shallow);
            assert_eq!(pending.excludes, ["*.log"]);
        });
        h.draw(cx);
        h.update(cx, |view, _, _| {
            assert!(!view.busy && view.pending_scan.is_none());
            assert_eq!(view.revision().scan_revision, initial.scan_revision + 1);
            assert_eq!(view.preferences.excludes, ["*.log"]);
            assert_eq!(view.rows.len(), 2);
            assert!(view.rows.get(0).is_some_and(|row| {
                matches!(row, Row::Node(node, _) if node.name == "cache.tmp")
            }));
        });
    }

    #[gpui_test_core::test]
    fn new_preferences_cancel_stale_rescans_and_preserve_the_list_position(
        cx: &mut TestAppContext,
    ) {
        use ccmp_config::native::FolderPreferences;
        use std::sync::atomic::Ordering;

        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| temp.path().join(side));
        for root in &roots {
            fs::create_dir(root).unwrap();
            for file in ["keep.txt", "stay.tmp", "omit.log"] {
                fs::write(root.join(file), file).unwrap();
            }
        }
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let initial = summary.revision();
        let h = FolderHarness::new(cx, store, summary);
        h.update(cx, |view, window, cx| {
            view.toggle_flat(cx);
            let selected = (0..view.rows.len())
                .find(|&index| matches!(&view.rows[index], Row::Node(node, _) if node.name == "stay.tmp"))
                .unwrap();
            view.choose_row(selected, Some(0), true, cx);
            view.toggle_mark(cx);
            view.preview(0, None, window, cx);
        });
        h.draw(cx);
        let folder_preferences = |patterns: &[&str]| FolderPreferences {
            excludes: patterns.iter().map(|&pattern| pattern.to_owned()).collect(),
            ..Default::default()
        };
        h.update(cx, |view, window, cx| {
            assert!(view.confirmation.is_some());
            for patterns in [&["*.tmp"][..], &["*.tmp", "*.log"], &["*.log"]] {
                view.apply_preferences(&folder_preferences(patterns), true, window, cx);
            }
            assert!(view.busy && view.confirmation.is_none());
            assert!(view.scan_cancel.as_ref().unwrap().load(Ordering::Relaxed));
            assert_eq!(view.pending_scan.as_ref().unwrap().excludes, ["*.log"]);
        });
        h.draw(cx);
        h.update(cx, |view, window, cx| {
            assert!(!view.busy && view.pending_scan.is_none() && view.scan_cancel.is_none());
            assert!(view.notice.is_none());
            assert_eq!(view.revision().scan_revision, initial.scan_revision + 1);
            assert_eq!(view.rows.len(), 2);
            let selected = view.selected_node().unwrap();
            assert_eq!(selected.name, "stay.tmp");
            assert_eq!(view.selected_side(), Some(0));
            assert!(view.marked.contains_key(&selected.id));
            view.preview(0, None, window, cx);
            view.apply_preferences(&folder_preferences(&["keep.txt"]), true, window, cx);
            assert!(view.scan_cancel.is_none());
        });
        h.draw(cx);
        h.update(cx, |view, _, _| {
            assert!(!view.busy && view.pending_scan.is_none());
            assert_eq!(view.revision().scan_revision, initial.scan_revision + 2);
            assert!(view.confirmation.is_none());
            assert_eq!(view.selected_node().unwrap().name, "stay.tmp");
            assert_eq!(view.rows.len(), 2);
        });
        assert_eq!(fs::read(roots[0].join("stay.tmp")).unwrap(), b"stay.tmp");
    }

    #[gpui_test_core::test]
    fn mixed_directory_row_expands_the_folder_and_opens_its_two_regular_files(
        cx: &mut TestAppContext,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "middle", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        let names = ["Main.rs", "MAIN.RS", "main.rs"];
        let files = [roots[0].join(names[0]), roots[2].join(names[2])];
        fs::write(&files[0], "左").unwrap();
        fs::write(&files[1], "右").unwrap();
        let dir = roots[1].join(names[1]);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("child"), b"child").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(
                roots.to_vec(),
                FolderScanOptions {
                    ignore_case: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let h = FolderHarness::new(cx, store, summary);
        let opened = Rc::new(RefCell::new(Vec::new()));
        let observed = opened.clone();
        let _watch = h.update(cx, |_, _, cx| {
            cx.subscribe_self(move |_, event: &OpenFolderFiles, _| {
                for (request, mark) in &event.files {
                    observed
                        .borrow_mut()
                        .push((request.paths.clone(), mark.is_some()));
                }
            })
        });
        h.keys(cx, "home right enter");
        h.update(cx, |view, _, _| {
            assert_eq!(view.rows.len(), 2);
            assert_eq!(view.expanded.len(), 1);
            assert_eq!(view.selected_side(), Some(1));
        });
        assert!(opened.borrow().is_empty());
        h.keys(cx, "space enter");
        let position = h.update(cx, |view, _, _| {
            let list = view.scroll.0.borrow().base_handle.bounds();
            point(
                list.left() + list.size.width * (5.0 / 6.0),
                list.top() + px(18.),
            )
        });
        let mut visual = VisualTestContext::from_window(h.window, cx);
        for click_count in 1..=3 {
            visual.simulate_event(gpui_kit::MouseDownEvent {
                position,
                click_count,
                button: gpui_kit::MouseButton::Left,
                modifiers: Modifiers::default(),
                first_mouse: false,
            });
            visual.simulate_event(gpui_kit::MouseUpEvent {
                position,
                click_count,
                button: gpui_kit::MouseButton::Left,
                modifiers: Modifiers::default(),
            });
            h.draw(cx);
            assert_eq!(opened.borrow().len(), usize::from(click_count >= 2));
        }
        h.keys(cx, "enter");
        h.keys(cx, "space");
        h.update(cx, |view, _, cx| {
            assert!(view.expanded.is_empty());
            assert_eq!(view.marked.len(), 1);
            view.toggle_flat(cx);
            assert_eq!(view.rows.len(), 2); // conflict and the directory side's child
            assert_eq!(
                view.selected_node().unwrap().id,
                *view.marked.keys().next().unwrap()
            );
            view.set_filter(
                super::FOLDER_ALL_STATES ^ (1 << FileState::TypeConflict.filter_index()),
                cx,
            );
            assert_eq!(view.rows.len(), 1);
            assert!(view.selected_node().is_none());
            view.reset_filters(cx);
            assert_eq!(view.selected_side(), Some(2));
            assert_eq!(view.selected_node().unwrap().display_name(2), "main.rs");
        });
        h.draw(cx);
        // The right-hand file was selected before filtering. Move left to
        // exercise the middle directory in the flat list.
        h.keys(cx, "left enter");
        h.update(cx, |view, _, _| {
            assert!(view.notice.as_ref().is_some_and(|(_, error)| !error));
            assert!(view.expanded.is_empty());
            assert_eq!(view.selected_side(), Some(1));
        });
        assert_eq!(opened.borrow().len(), 2);
        h.keys(cx, "right");
        h.update(cx, |view, window, cx| {
            view.scan_options.ignore_case = true;
            view.refresh(true, window, cx);
        });
        h.draw(cx);
        h.update(cx, |view, window, cx| {
            assert!(view.flat);
            assert_eq!(view.selected_side(), Some(2));
            assert_eq!(view.marked.len(), 1);
            view.open_marked(window, cx);
        });
        h.draw(cx);
        let events = opened.borrow();
        assert_eq!(events.len(), 3);
        assert!(!events[0].1 && !events[1].1 && events[2].1);
        for (paths, _) in events.iter() {
            assert_eq!(paths.len(), 2);
            for (actual, expected) in paths.iter().zip(&files) {
                assert_eq!(
                    actual.canonicalize().unwrap(),
                    expected.canonicalize().unwrap()
                );
                assert_eq!(actual.file_name(), expected.file_name());
            }
        }
    }

    #[gpui_test_core::test]
    fn rescan_restores_confirmed_case_sensitive_target_and_drops_repurposed_marks(
        cx: &mut TestAppContext,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| tmp.path().join(side));
        let source_dir = roots[0].join("Src");
        let target_dir = roots[1].join("SRC");
        for dir in [&source_dir, &target_dir] {
            fs::create_dir_all(dir).unwrap();
        }
        let source = source_dir.join("Main.RS");
        let target = target_dir.join("Main.RS");
        fs::write(&source, b"first").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store.open(roots.to_vec(), FolderScanOptions {
            ignore_case: true,
            ..Default::default()
        }).unwrap();
        let h = FolderHarness::new(cx, store, summary);
        h.update(cx, |view, window, cx| {
            let mut preferences = view.preferences.clone();
            preferences.ignore_case = true;
            view.apply_preferences(&preferences, false, window, cx);
            view.toggle_flat(cx);
        });
        h.keys(cx, "home space right alt-right");
        h.update(cx, |view, window, cx| {
            let approval = view.confirmation.as_ref().unwrap();
            assert_preview_path(approval.preview.target.as_ref().unwrap(), &target);
            view.confirm(approval.preview.confirmation_id, window, cx);
        });
        h.draw(cx);
        h.update(cx, |view, _, _| {
            assert_eq!(view.selected_side(), Some(1));
            let node = view.selected_node().unwrap();
            assert_eq!(node.display_path(1), "SRC/Main.RS");
            assert!(view.marked.contains_key(&node.id));
        });
        assert_eq!(fs::read(&target).unwrap(), b"first");
        // Keep the union row and both file types, but replace the other
        // participant's path. Only the unchanged selected cell may survive.
        let renamed = source_dir.join("MAIN.rs");
        let temporary = source_dir.join("rename.tmp");
        fs::rename(&source, &temporary).unwrap();
        fs::rename(&temporary, &renamed).unwrap();
        h.update(cx, |view, window, cx| view.refresh(false, window, cx));
        h.draw(cx);
        h.update(cx, |view, _, _| {
            assert_eq!(view.selected_node().unwrap().display_path(1), "SRC/Main.RS");
            assert!(view.marked.is_empty());
        });
        fs::remove_file(&target).unwrap();
        fs::create_dir(&target).unwrap();
        h.update(cx, |view, window, cx| view.refresh(false, window, cx));
        h.draw(cx);
        h.update(cx, |view, _, _| {
            assert!(view.selected_node().is_none());
            assert!(view.marked.is_empty());
        });
        assert_eq!(fs::read(&renamed).unwrap(), b"first");
    }

    #[gpui_test_core::test]
    fn marking_files_and_expanding_directories_preserve_the_write_target(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir_all(root.join("dir")).unwrap();
            for file in ["dir/child.txt", "mark.txt", "selected.txt"] {
                fs::write(root.join(file), file).unwrap();
            }
        }
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let h = FolderHarness::new(cx, store, summary);
        let mut visual = VisualTestContext::from_window(h.window, cx);
        let click =
            |visual: &mut VisualTestContext, cx: &mut TestAppContext, row: usize, marker: bool| {
                let bounds = h.update(cx, |view, _, _| view.scroll.0.borrow().base_handle.bounds());
                let x = if marker {
                    px(18.)
                } else {
                    bounds.size.width * 0.75
                };
                visual.simulate_click(
                    point(
                        bounds.left() + x,
                        bounds.top() + super::ROW_HEIGHT * (row as f32 + 0.5),
                    ),
                    Modifiers::default(),
                );
                h.draw(cx);
            };
        let selected = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, _| {
                view.selected_node()
                    .map(|node| (node.path.clone(), view.selected_side()))
            })
        };
        click(&mut visual, cx, 1, true);
        assert_eq!(selected(cx), None);
        click(&mut visual, cx, 2, false);
        click(&mut visual, cx, 1, true);
        click(&mut visual, cx, 1, true);
        click(&mut visual, cx, 0, true);
        assert_eq!(selected(cx), Some(("selected.txt".into(), Some(1))));
        h.update(cx, |view, _, _| {
            assert_eq!(view.rows.len(), 4);
            assert_eq!(view.marked.values().next().unwrap().name, "mark.txt");
        });
        h.keys(cx, "delete");
        h.update(cx, |view, _, _| {
            assert_preview_path(
                &view.confirmation.as_ref().unwrap().preview.source,
                &roots[1].join("selected.txt"),
            );
        });
        h.keys(cx, "escape");
        click(&mut visual, cx, 1, false);
        click(&mut visual, cx, 0, true);
        h.keys(cx, "delete");
        assert_eq!(selected(cx), None);
        h.update(cx, |view, _, _| assert!(view.confirmation.is_none()));
        click(&mut visual, cx, 0, true);
        assert_eq!(selected(cx), Some(("dir/child.txt".into(), Some(1))));
        // An explicit selection while the child is hidden supersedes it.
        click(&mut visual, cx, 0, true);
        click(&mut visual, cx, 1, false);
        click(&mut visual, cx, 0, true);
        assert_eq!(selected(cx), Some(("mark.txt".into(), Some(1))));
    }

    #[gpui_test_core::test]
    fn folder_cells_select_the_visible_side_without_moving_the_list(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["01-左侧源码", "02-中间", "03-右侧源码"].map(|root| tmp.path().join(root));
        for root in &roots {
            fs::create_dir_all(root.join("00-src")).unwrap();
        }
        for (side, root) in roots.iter().enumerate() {
            fs::write(
                root.join("00-src/main.rs"),
                format!("const SIDE: i32 = {side};"),
            )
            .unwrap();
        }
        fs::create_dir(roots[0].join("10-conflict")).unwrap();
        fs::write(roots[2].join("10-Conflict"), "type conflict").unwrap();
        let one_sided = roots[2].join("20-only-right.txt");
        fs::write(&one_sided, "new").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(
                roots.to_vec(),
                FolderScanOptions {
                    ignore_case: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let h = FolderHarness::new(cx, store, summary);
        let mut visual = VisualTestContext::from_window(h.window, cx);
        let geometry = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, _| {
                let scroll = view.scroll.0.borrow();
                (
                    scroll.base_handle.bounds(),
                    scroll.last_item_size.unwrap().contents.height / view.rows.len() as f32,
                )
            })
        };
        for (language, width) in [
            (ccmp_config::native::NativeLanguage::English, 960.),
            (ccmp_config::native::NativeLanguage::Chinese, 540.),
        ] {
            crate::i18n::set_language(language);
            cx.simulate_window_resize(h.window, size(px(width), px(600.)));
            h.update(cx, |view, _, cx| {
                view.cursor = None;
                cx.notify();
            });
            h.draw(cx);
            let (list, row_height) = geometry(cx);
            assert_eq!(row_height, px(36.));
            assert!(list.size.width > px(width - 24.) && list.size.height >= row_height * 3.);
            let hit = |row: usize, side: usize| {
                point(
                    list.left() + (list.size.width / 3.) * (side as f32 + 0.5),
                    list.top() + row_height * (row as f32 + 0.5),
                )
            };
            visual.simulate_click(hit(2, 1), Modifiers::default());
            h.draw(cx);
            assert_eq!(geometry(cx), (list, row_height));
            h.keys(cx, "delete");
            h.update(cx, |view, _, _| {
                let node = view.selected_node().unwrap();
                assert_eq!(node.name, "20-only-right.txt");
                assert_eq!(
                    node.states,
                    [FileState::Missing, FileState::Missing, FileState::New]
                );
                assert_eq!(view.selected_side(), Some(1));
                assert!(view.confirmation.is_none());
            });
            visual.simulate_click(hit(2, 2), Modifiers::default());
            h.draw(cx);
            assert_eq!(geometry(cx), (list, row_height));
            h.keys(cx, "delete");
            h.update(cx, |view, _, _| {
                assert_eq!(view.selected_side(), Some(2));
                assert_preview_path(
                    &view.confirmation.as_ref().unwrap().preview.source,
                    &one_sided,
                );
            });
            h.keys(cx, "escape");
            assert!(one_sided.exists());
            visual.simulate_click(hit(1, 0), Modifiers::default());
            h.draw(cx);
            h.update(cx, |view, _, _| {
                let node = view.selected_node().unwrap();
                assert_eq!(node.name, "10-conflict");
                assert_eq!(view.selected_side(), Some(0));
                assert_eq!(
                    node.entries[0].as_ref().unwrap().kind,
                    super::EntryKind::Directory
                );
                assert_eq!(
                    node.entries[2].as_ref().unwrap().kind,
                    super::EntryKind::File
                );
            });
            visual.simulate_click(hit(1, 2), Modifiers::default());
            h.draw(cx);
            h.keys(cx, "enter");
            h.update(cx, |view, _, _| {
                assert_eq!(view.selected_side(), Some(2));
                assert!(view.notice.as_ref().unwrap().0.contains("10-Conflict"));
            });
        }
        crate::i18n::set_language(ccmp_config::native::NativeLanguage::English);
    }

    #[gpui_test_core::test]
    fn three_roots_copy_to_missing_middle_then_overwrite_only_the_right(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "middle", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        let files = roots.each_ref().map(|root| root.join("配置.txt"));
        fs::write(&files[0], b"left").unwrap();
        fs::write(&files[2], b"right").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store.open(roots.to_vec(), Default::default()).unwrap();
        let h = FolderHarness::new(cx, store, summary);
        h.keys(cx, "home");
        for (destination, cancel) in [(1, true), (1, false), (2, false)] {
            h.update(cx, |view, window, cx| {
                assert_eq!(view.selected_side(), Some(0));
                view.preview(0, Some(destination), window, cx);
            });
            cx.run_until_parked();
            h.update(cx, |view, window, cx| {
                let prompt = view.confirmation.as_ref().unwrap();
                assert_preview_path(&prompt.preview.source, &files[0]);
                assert_preview_path(prompt.preview.target.as_ref().unwrap(), &files[destination]);
                assert_eq!(prompt.preview.overwrite, destination == 2);
                if cancel {
                    view.dismiss_confirmation(window, cx);
                } else {
                    view.confirm(prompt.preview.confirmation_id, window, cx);
                }
            });
            cx.run_until_parked();
            assert_eq!(files[1].exists(), !cancel);
            if !cancel { assert_eq!(fs::read(&files[1]).unwrap(), b"left"); }
            assert_eq!(fs::read(&files[0]).unwrap(), b"left");
            assert_eq!(fs::read(&files[2]).unwrap(), if destination == 2 { &b"left"[..] } else { &b"right"[..] });
        }
        h.update(cx, |view, _, _| assert!(view.selected_node().unwrap().states.iter().all(|s| *s == FileState::Same)));
    }

    #[gpui_test_core::test]
    fn folder_copy_shows_real_target_and_refreshes_only_after_confirmation(
        cx: &mut TestAppContext,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = [tmp.path().join("left"), tmp.path().join("right")];
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        let file = roots.each_ref().map(|root| root.join("shared.txt"));
        fs::write(&file[0], "left contents").unwrap();
        fs::write(&file[1], "old right").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let at = summary.revision();
        let h = FolderHarness::new(cx, store.clone(), summary);
        h.keys(cx, "down right delete");
        h.update(cx, |view, _, _| {
            let Row::Node(node, _) = &view.rows[0] else {
                panic!("expected the file row")
            };
            assert_eq!(node.states[0], FileState::Modified);
            assert_eq!(view.selected_side(), Some(1));
            let delete = view.confirmation.as_ref().unwrap();
            assert_preview_path(&delete.preview.source, &file[1]);
            assert!(delete.preview.target.is_none());
        });
        // Cancel holds focus when the confirmation opens.
        h.press_button_key(cx, "enter");
        h.update(cx, |view, _, _| assert!(view.confirmation.is_none()));
        assert!(file[1].is_file());
        h.keys(cx, "alt-right");
        assert_eq!(fs::read_to_string(&file[1]).unwrap(), "old right");
        let previous = h.update(cx, |view, _, _| {
            view.confirmation.as_ref().unwrap().preview.confirmation_id
        });
        h.keys(cx, "escape alt-right");
        let saved = h.update(cx, |view, window, cx| {
            view.confirm(previous, window, cx);
            assert!(!view.busy);
            let confirmation = view.confirmation.as_ref().unwrap();
            assert_ne!(confirmation.preview.confirmation_id, previous);
            assert!(confirmation.preview.overwrite);
            assert_preview_path(&confirmation.preview.source, &file[0]);
            assert_preview_path(confirmation.preview.target.as_ref().unwrap(), &file[1]);
            let id = confirmation.preview.confirmation_id;
            view.confirm(id, window, cx);
            id
        });
        cx.run_until_parked();
        assert_eq!(fs::read_to_string(&file[1]).unwrap(), "left contents");
        h.update(cx, |view, window, cx| {
            assert_eq!(view.summary.scan_revision, at.scan_revision + 1);
            assert!(view.confirmation.is_none());
            view.confirm(saved, window, cx);
            assert!(!view.busy);
            assert!(store.children(at, view.summary.root, 0).is_err());
        });
    }

    #[gpui_test_core::test]
    fn folder_write_confirmation_keeps_keyboard_focus_and_returns_to_the_list(
        cx: &mut TestAppContext,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| temp.path().join(side));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        let [source, target] = roots.each_ref().map(|root| root.join("修改 🧪.txt"));
        fs::write(&source, "修改\r\n").unwrap();
        fs::write(&target, "original\n").unwrap();
        let other = roots[0].join("修改 🧪.txt.other");
        fs::write(&other, "untouched\n").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let original = summary.revision();
        let h = FolderHarness::new(cx, store.clone(), summary);
        let mut visual = VisualTestContext::from_window(h.window, cx);
        let other_row = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, _| {
                let list = view.scroll.0.borrow().base_handle.bounds();
                assert!(list.size.height >= super::ROW_HEIGHT * 2.);
                point(
                    list.left() + list.size.width / 4.,
                    list.top() + super::ROW_HEIGHT * 1.5,
                )
            })
        };

        h.keys(cx, "down right delete");
        h.update(cx, |view, window, _| {
            let confirmation = view.confirmation.as_ref().unwrap();
            assert!(confirmation.cancel.is_focused(window));
            assert_preview_path(&confirmation.preview.source, &target);
        });
        h.press_button_key(cx, "enter");
        h.update(cx, |view, window, _| {
            assert!(
                view.confirmation.is_none(),
                "Enter activates Cancel by default"
            );
            assert!(view.list_focus_handle().is_focused(window));
        });
        assert_eq!(fs::read(&target).unwrap(), b"original\n");

        h.keys(cx, "alt-right");
        let (cancel, id) = h.update(cx, |view, window, cx| {
            let preview = &view.confirmation.as_ref().unwrap().preview;
            assert_preview_path(&preview.source, &source);
            assert_preview_path(preview.target.as_ref().unwrap(), &target);
            (window.focused(cx).unwrap(), preview.confirmation_id)
        });
        h.update(cx, |view, _, cx| {
            view.set_filter(0, cx);
            assert_eq!(view.filter, super::FOLDER_ALL_STATES);
            assert!(!view.choose_row(1, Some(0), true, cx));
        });
        visual.simulate_click(other_row(cx), Modifiers::default());
        h.draw(cx);
        h.update(cx, |view, window, _| {
            assert!(cancel.is_focused(window));
            assert_eq!(view.revision(), original);
            assert_eq!(view.selected_side(), Some(1));
            assert_eq!(view.selected_node().unwrap().name, "修改 🧪.txt");
            assert_eq!(
                view.confirmation.as_ref().unwrap().preview.confirmation_id,
                id
            );
        });
        assert_eq!(fs::read(&target).unwrap(), b"original\n");
        h.keys(cx, "tab tab");
        assert!(h.update(cx, |_, window, _| cancel.is_focused(window)));
        h.keys(cx, "shift-tab");
        assert!(!h.update(cx, |_, window, _| cancel.is_focused(window)));
        h.press_button_key(cx, "enter");
        assert_eq!(fs::read(&target).unwrap(), "修改\r\n".as_bytes());
        h.update(cx, |view, window, cx| {
            assert_eq!(view.summary.scan_revision, original.scan_revision + 1);
            assert!(view.confirmation.is_none() && view.list_focus_handle().is_focused(window));
            assert_eq!(view.selected_side(), Some(1));
            assert!(store.children(original, view.summary.root, 0).is_err());
            view.confirm(id, window, cx);
            assert!(!view.busy);
        });
        h.keys(cx, "delete");
        assert!(h.update(cx, |view, _, _| view.confirmation.is_some()));
        h.keys(cx, "escape");
        h.update(cx, |view, window, _| {
            assert!(view.confirmation.is_none() && view.list_focus_handle().is_focused(window));
        });
        assert_eq!(fs::read(&target).unwrap(), "修改\r\n".as_bytes());
        visual.simulate_click(other_row(cx), Modifiers::default());
        h.draw(cx);
        h.update(cx, |view, window, cx| {
            assert!(view.list_focus_handle().is_focused(window));
            assert_eq!(view.selected_node().unwrap().name, "修改 🧪.txt.other");
            view.set_filter(0, cx);
            assert!(view.rows.is_empty());
        });
        assert_eq!(fs::read(other).unwrap(), b"untouched\n");
    }

    #[gpui_test_core::test]
    fn folder_preview_from_a_departed_tab_cannot_take_focus_or_commit(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|side| temp.path().join(side));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        let file = roots[0].join("delete-me.txt");
        fs::write(&file, "keep").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let h = FolderHarness::new(cx, store, summary);
        h.keys(cx, "down delete");
        h.update(cx, |view, window, cx| {
            let old = view.confirmation.as_ref().unwrap().preview.confirmation_id;
            view.deactivate(cx);
            view.confirm(old, window, cx);
            assert!(!view.busy && view.confirmation.is_none());
            view.focus_current(window, cx);
            view.preview_selected_delete(window, cx);
            assert!(view.busy);
            view.deactivate(cx);
        });
        h.draw(cx);
        h.update(cx, |view, window, _| {
            assert!(!view.busy && view.confirmation.is_none());
            assert!(view.list_focus_handle().is_focused(window));
        });
        assert_eq!(fs::read(file).unwrap(), b"keep");
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    #[ignore = "uses the Windows Recycle Bin for temporary fixtures"]
    fn folder_keyboard_copy_and_recycle_updates_states_and_restores_target(
        cx: &mut TestAppContext,
    ) {
        let temp = tempfile::Builder::new()
            .prefix("ccmp-folder-workflow-")
            .tempdir()
            .unwrap();
        let roots = ["left", "right"].map(|side| temp.path().join(side));
        for root in &roots {
            fs::create_dir(root).unwrap();
            fs::write(root.join("z-保留.txt"), b"unchanged").unwrap();
        }
        let [source, target] = roots.each_ref().map(|root| root.join("a-目标 🧪.txt"));
        let content = "\u{feff}中文 🧪\r\n";
        fs::write(&source, content).unwrap();
        fs::write(&target, "before\n").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let start = summary.revision();
        let h = FolderHarness::new(cx, store.clone(), summary);
        h.keys(cx, "down right alt-right");
        let copy_id = h.update(cx, |view, _, _| {
            let preview = &view.confirmation.as_ref().unwrap().preview;
            assert_preview_path(&preview.source, &source);
            assert_preview_path(preview.target.as_ref().unwrap(), &target);
            assert!(preview.overwrite);
            preview.confirmation_id
        });
        h.keys(cx, "tab");
        h.press_button_key(cx, "enter");
        assert_eq!(fs::read(&target).unwrap(), content.as_bytes());
        let copied = h.update(cx, |view, _, _| {
            assert_eq!(view.revision().scan_revision, start.scan_revision + 1);
            assert_eq!(
                view.selected_node().unwrap().states[..2],
                [FileState::Same; 2]
            );
            view.revision()
        });
        h.keys(cx, "delete");
        h.update(cx, |view, window, cx| {
            view.confirm(copy_id, window, cx);
            assert!(!view.busy);
            let preview = &view.confirmation.as_ref().unwrap().preview;
            assert_preview_path(&preview.source, &target);
            assert!(preview.target.is_none());
        });
        h.keys(cx, "shift-tab");
        h.press_button_key(cx, "enter");
        assert!(
            !target.exists(),
            "only the confirmed right-hand file is recycled"
        );
        let canonical = roots[1].canonicalize().unwrap();
        let mut recycled = trash::os_limited::list()
            .unwrap()
            .into_iter()
            .filter(|item| {
                Some(item.name.as_os_str()) == target.file_name()
                    && item.original_parent.canonicalize().ok().as_ref() == Some(&canonical)
            });
        let item = recycled
            .next()
            .expect("the confirmed file must be in the Recycle Bin");
        assert!(recycled.next().is_none());
        trash::os_limited::restore_all([item]).unwrap();

        h.update(cx, |view, window, _| {
            assert_eq!(view.revision().scan_revision, copied.scan_revision + 1);
            assert_eq!(view.selected_side(), Some(1));
            assert!(!super::can_delete(view.selected_node().unwrap(), 1));
            assert_eq!(
                view.selected_node().unwrap().states[..2],
                [FileState::New, FileState::Missing]
            );
            assert!(view.confirmation.is_none() && view.list_focus_handle().is_focused(window));
            assert!(store.children(copied, view.summary.root, 0).is_err());
        });
        assert_eq!(fs::read(source).unwrap(), content.as_bytes());
        assert_eq!(fs::read(target).unwrap(), content.as_bytes());
        for root in &roots {
            assert_eq!(fs::read(root.join("z-保留.txt")).unwrap(), b"unchanged");
        }
    }

    #[gpui_test_core::test]
    fn copy_to_selected_missing_side_keeps_that_cell_selected(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        fs::write(roots[0].join("new.txt"), b"new").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let h = FolderHarness::new(cx, store, summary);
        h.keys(cx, "home right alt-right");
        h.update(cx, |view, window, cx| {
            let id = view.confirmation.as_ref().unwrap().preview.confirmation_id;
            view.confirm(id, window, cx);
        });
        h.draw(cx);
        h.update(cx, |view, _, _| {
            assert_eq!(view.selected_side(), Some(1));
            assert_eq!(
                view.selected_node().unwrap().states[..2],
                [FileState::Same; 2]
            );
        });
        assert_eq!(fs::read(roots[1].join("new.txt")).unwrap(), b"new");
    }

    #[gpui_test_core::test]
    fn missing_destination_does_not_follow_a_replaced_copy_source(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        let source = roots[0].join("entry");
        fs::write(&source, b"original file").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store.open(roots.to_vec(), FolderScanOptions::default()).unwrap();
        let h = FolderHarness::new(cx, store, summary);
        h.keys(cx, "home right");
        h.update(cx, |view, window, cx| view.refresh(false, window, cx));
        h.draw(cx);
        h.update(cx, |view, _, _| assert_eq!(view.selected_side(), Some(1)));

        fs::remove_file(&source).unwrap();
        fs::create_dir(&source).unwrap();
        fs::write(source.join("keep"), b"new directory contents").unwrap();
        h.update(cx, |view, window, cx| view.refresh(false, window, cx));
        h.draw(cx);
        h.keys(cx, "alt-right");
        h.update(cx, |view, _, _| {
            assert!(view.selected_node().is_none());
            assert!(view.parked_selection.is_none());
            assert!(view.confirmation.is_none());
        });
        assert!(!roots[1].join("entry").exists());
        // An explicit new selection can still copy the replacement directory.
        h.keys(cx, "home right alt-right");
        h.update(cx, |view, window, cx| {
            let preview = &view.confirmation.as_ref().unwrap().preview;
            assert_preview_path(&preview.source, &source);
            assert_preview_path(preview.target.as_ref().unwrap(), &roots[1].join("entry"));
            view.confirm(preview.confirmation_id, window, cx);
        });
        h.draw(cx);
        assert_eq!(fs::read(roots[1].join("entry/keep")).unwrap(), b"new directory contents");
        assert_eq!(fs::read(source.join("keep")).unwrap(), b"new directory contents");
    }

    #[gpui_test_core::test]
    fn rescan_restores_selection_by_the_actual_entry_on_the_selected_side(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
            fs::write(root.join("mixed"), b"file").unwrap();
        }
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let h = FolderHarness::new(cx, store, summary);
        h.keys(cx, "home right");
        for (side, root) in roots.iter().enumerate() {
            let path = root.join("mixed");
            fs::remove_file(&path).unwrap();
            fs::create_dir(&path).unwrap();
            fs::write(path.join("keep"), b"contents").unwrap();
            h.update(cx, |view, window, cx| view.refresh(false, window, cx));
            h.draw(cx);
            h.update(cx, |view, _, _| {
                if side == 0 {
                    assert_eq!(view.selected_side(), Some(1));
                    assert_eq!(view.selected_node().unwrap().name, "mixed");
                } else {
                    assert!(view.selected_node().is_none());
                    assert!(view.parked_selection.is_none());
                }
            });
        }
        h.keys(cx, "delete");
        h.update(cx, |view, _, _| assert!(view.confirmation.is_none()));
        assert_eq!(fs::read(roots[1].join("mixed/keep")).unwrap(), b"contents");
    }

    #[gpui_test_core::test]
    fn folder_copy_restores_nested_viewport_and_marks_with_fresh_ids(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        let folder = "src/模块";
        for root in &roots {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        for i in 0..790 {
            fs::write(roots[0].join(format!("{folder}/item-{i:03}.txt")), b"left").unwrap();
        }
        let anchor = format!("{folder}/item-560.txt");
        let selected = format!("{folder}/item-566.txt");
        let target = roots[1].join(&selected);
        fs::write(&target, b"old right").unwrap();
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let at = summary.revision();
        let h = FolderHarness::new(cx, store.clone(), summary);
        h.keys(cx, "home enter down enter end enter end enter");
        let old = h.update(cx, |view, _, cx| {
            let [anchor_row, selected_row]: [_; 2] = store
                .lookup_paths(at, &[&anchor, &selected])
                .unwrap()
                .try_into()
                .unwrap();
            let anchor_row = anchor_row.unwrap();
            let selected_row = selected_row.unwrap();
            let index = |view: &FolderView, id| view.rows.index_of(RowKey::Node(id)).unwrap();
            view.choose_row(index(view, selected_row.id), Some(1), false, cx);
            view.toggle_mark(cx);
            view.choose_row(index(view, anchor_row.id), Some(0), false, cx);
            view.toggle_mark(cx);
            view.choose_row(index(view, selected_row.id), Some(1), false, cx);
            view.scroll
                .scroll_to_item_strict(index(view, anchor_row.id), super::ScrollStrategy::Top);
            cx.notify();
            selected_row.id
        });
        h.draw(cx);
        h.keys(cx, "alt-right");
        // Inserting a sibling shifts row IDs while the preview still points to the same file.
        fs::write(roots[0].join(format!("{folder}/000-first.txt")), []).unwrap();
        let stale = h.update(cx, |view, window, cx| {
            let confirmation = view.confirmation.as_ref().unwrap();
            assert_preview_path(confirmation.preview.target.as_ref().unwrap(), &target);
            let id = confirmation.preview.confirmation_id;
            view.confirm(id, window, cx);
            id
        });
        h.draw(cx);
        assert_eq!(fs::read(&target).unwrap(), b"left");
        h.update(cx, |view, window, cx| {
            assert_eq!(view.summary.scan_revision, at.scan_revision + 1);
            let node = view.selected_node().unwrap();
            assert_ne!(node.id, old);
            assert_eq!(node.path, selected);
            assert_eq!(view.selected_side(), Some(1));
            assert_eq!(view.marked[&node.id].path, selected);
            assert_eq!(
                view.marked
                    .values()
                    .map(|marked| marked.path.as_str())
                    .collect::<Vec<_>>(),
                [selected.as_str(), anchor.as_str()]
            );
            assert!(
                matches!(&view.rows[view.top_index()], Row::Node(node, 2) if node.path == anchor)
            );
            assert_eq!(view.expanded.len(), 2);
            let page = &view.cache[&Listing::Children(node.parent.unwrap())];
            assert_eq!(page.first, 2 * FOLDER_PAGE_SIZE);
            assert_eq!(page.nodes.len(), FOLDER_PAGE_SIZE);
            assert!(view.confirmation.is_none());
            view.confirm(stale, window, cx);
            assert!(!view.busy);
            assert!(store.lookup_paths(at, &[&selected]).is_err());
        });

        // When both selections disappear on disk, preserve the nearby viewport
        // but clear the selection and mark instead of reusing the old row ID.
        fs::remove_file(&target).unwrap();
        fs::remove_file(roots[0].join(&selected)).unwrap();
        fs::remove_file(roots[0].join(&anchor)).unwrap();
        h.update(cx, |view, window, cx| view.refresh(false, window, cx));
        h.draw(cx);
        h.update(cx, |view, _, _| {
            assert_eq!(view.summary.scan_revision, at.scan_revision + 2);
            assert!(view.selected_node().is_none());
            assert!(view.parked_selection.is_none());
            assert!(view.marked.is_empty());
            assert!(matches!(&view.rows[view.top_index()], Row::Node(node, 2) if node.name == "item-561.txt"));
        });
    }

    #[gpui_test_core::test]
    fn flat_rescan_keeps_local_pages_and_restores_selection_when_earlier_page_returns(
        cx: &mut TestAppContext,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        for i in 0..600 {
            fs::write(roots[0].join(format!("item-{i:03}.txt")), []).unwrap();
        }
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let h = FolderHarness::new(cx, store, summary);
        h.update(cx, |view, _, cx| view.toggle_flat(cx));
        h.keys(cx, "end enter end enter");
        h.update(cx, |view, _, cx| {
            view.choose_row(3, Some(1), false, cx);
            assert_eq!(view.selected_node().unwrap().name, "item-003.txt");
            view.scroll
                .scroll_to_item_strict(550, super::ScrollStrategy::Top);
            cx.notify();
        });
        h.draw(cx);
        h.update(cx, |view, window, cx| view.refresh(false, window, cx));
        h.draw(cx);
        h.update(cx, |view, window, cx| {
            assert!(matches!(&view.rows[view.top_index()], Row::Node(node, 0) if node.name == "item-550.txt"));
            assert_eq!(view.cache[&Listing::Files].first, 2 * FOLDER_PAGE_SIZE);
            assert!(view.selected_node().is_none());
            assert_eq!(view.parked_selection.as_ref().unwrap().0.name, "item-003.txt");
            view.preview_selected_delete(window, cx);
            assert!(view.confirmation.is_none() && !view.busy);
        });
        h.keys(cx, "home enter");
        h.update(cx, |view, _, _| {
            assert_eq!(view.cache[&Listing::Files].first, FOLDER_PAGE_SIZE);
            assert!(view.selected_node().is_none());
        });
        h.keys(cx, "home enter");
        h.update(cx, |view, _, _| {
            assert_eq!(view.cache[&Listing::Files].first, 0);
            assert_eq!(view.rows.len(), 600);
            assert_eq!(view.selected_node().unwrap().name, "item-003.txt");
            assert_eq!(view.selected_side(), Some(1));
            assert!(view.parked_selection.is_none());
        });
    }

    #[gpui_test_core::test]
    fn changing_flat_filters_reaches_a_late_difference_and_parks_the_old_selection(
        cx: &mut TestAppContext,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        fs::write(roots[0].join("zz-shared.txt"), "left").unwrap();
        fs::write(roots[1].join("zz-shared.txt"), "right").unwrap();
        for index in 0..260 {
            fs::write(roots[0].join(format!("row-{index:03}.txt")), []).unwrap();
        }
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let h = FolderHarness::new(cx, store, summary);
        h.update(cx, |view, _, cx| view.toggle_flat(cx));
        h.keys(cx, "home left space");
        h.update(cx, |view, _, cx| {
            let first = view.selected_node().unwrap().id;
            let revision = view.revision();
            let previous = view.rows.clone();
            let marks = view.marked.clone();
            let continuation = previous[FOLDER_PAGE_SIZE].key();
            view.set_filter(1 << FileState::Modified.filter_index(), cx);
            assert_eq!(view.rows.len(), 1);
            assert!(view.cursor.is_none());
            assert!(view.selected_node().is_none());
            assert_eq!(view.parked_selection.as_ref().unwrap().0.id, first);
            assert!(view.marked.contains_key(&first));
            assert!(matches!(&view.rows[0], Row::Node(node, 0) if node.name == "zz-shared.txt"));
            assert_eq!(view.revision(), revision);
            // This filter has its own continuation at the same position.
            view.set_filter(1 << FileState::Missing.filter_index(), cx);
            assert!(view.rows[FOLDER_PAGE_SIZE].key() != continuation);
            view.reset_filters(cx);
            assert_eq!(view.selected_node().unwrap().id, first);
            assert_eq!(view.selected_side(), Some(0));
            assert!(view.marked.contains_key(&first));
            assert!(Arc::ptr_eq(&view.marked, &marks));
        });
    }

    #[gpui_test_core::test]
    #[ignore = "manual in-memory folder pagination benchmark"]
    fn benchmark_flat_paging_100k(cx: &mut TestAppContext) {
        use std::{
            hint::black_box,
            time::{Duration, Instant},
        };
        const TOTAL: usize = 100_000;
        const PAGE: usize = 256;
        let tmp = tempfile::tempdir().unwrap();
        let roots = ["left", "right"].map(|name| tmp.path().join(name));
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let h = FolderHarness::new(cx, store, summary);
        let nodes: Vec<_> = (0..TOTAL)
            .map(|id| {
                Arc::new(Node {
                    id: (id + 1) as u32,
                    parent: Some(0),
                    name: format!("entry-{id:06}.txt"),
                    path: String::new(),
                    side_paths: None,
                    is_dir: false,
                    entries: Default::default(),
                    states: [FileState::Modified; 3],
                    tree_states: None,
                    children: vec![],
                    error: None,
                })
            })
            .collect();
        h.update(cx, |view, _, _| {
            view.flat = true;
            for sample in 0..7 {
                for rebuild in if sample % 2 == 0 {
                    [true, false]
                } else {
                    [false, true]
                } {
                    view.rows = Rows::default();
                    view.cache.insert(
                        Listing::Files,
                        Page {
                            first: 0,
                            nodes: Vec::with_capacity(TOTAL),
                            next: None,
                        },
                    );
                    let mut elapsed = Duration::ZERO;
                    let mut tail = Duration::ZERO;
                    for (page_index, page) in nodes.chunks(PAGE).enumerate() {
                        let start = page_index * PAGE;
                        let end = start + page.len();
                        let cached = view.cache.get_mut(&Listing::Files).unwrap();
                        cached.nodes.extend_from_slice(page);
                        cached.next = (end < TOTAL).then_some(end);
                        let start_time = Instant::now();
                        if rebuild {
                            view.rebuild_rows();
                        } else {
                            view.append_flat_rows(start);
                        }
                        black_box(view.rows.get(end - 1));
                        tail = start_time.elapsed();
                        elapsed += tail;
                    }
                    assert_eq!(view.rows.len(), TOTAL);
                    println!(
                        "{sample},{rebuild},{:.3},{:.3}",
                        elapsed.as_secs_f64() * 1000.,
                        tail.as_secs_f64() * 1000.
                    );
                }
            }
        });
    }

    #[gpui_test_core::test]
    fn filtered_tree_keeps_ancestors_and_keyboard_paginates_and_opens_marked_files(
        cx: &mut TestAppContext,
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let roots = [tmp.path().join("left"), tmp.path().join("right")];
        for root in &roots {
            fs::create_dir_all(root.join("parent")).unwrap();
            fs::create_dir(root.join("00-identical-empty")).unwrap();
        }
        let shared = roots
            .each_ref()
            .map(|root| root.join("parent/00-shared.txt"));
        fs::write(&shared[0], b"left").unwrap();
        fs::write(&shared[1], b"right").unwrap();
        fs::write(roots[0].join("parent/10-only-left.txt"), b"only left").unwrap();
        for i in 0..257 {
            fs::write(roots[0].join(format!("row-{i:03}.txt")), []).unwrap();
        }
        let store = Arc::new(FolderStore::default());
        let summary = store
            .open(roots.to_vec(), FolderScanOptions::default())
            .unwrap();
        let revision = summary.revision();
        let h = FolderHarness::new(cx, store, summary);
        h.update(cx, |view, _, cx| {
            view.set_filter(0, cx);
            assert!(view.rows.is_empty());
            view.set_filter(1 << FileState::Missing.filter_index(), cx);
            assert!(matches!(&view.rows[0], Row::Node(node, 0) if node.name == "parent"));
            assert!(view.selected_node().is_none());
            cx.notify();
        });
        h.draw(cx);
        h.keys(cx, "home enter down right delete");
        h.update(cx, |view, _, cx| {
            let Row::Node(parent, 0) = &view.rows[0] else {
                panic!("parent directory must stay visible");
            };
            assert_eq!(
                parent.states[..2],
                [FileState::Modified, FileState::Modified]
            );
            let selected = view.selected_node().unwrap();
            assert_eq!(selected.name, "10-only-left.txt");
            assert_eq!(view.selected_side(), Some(1));
            assert!(!view.busy && view.confirmation.is_none()); // Missing side never falls back to the existing file.
            view.reset_filters(cx);
            view.toggle_flat(cx);
        });
        h.draw(cx);
        h.keys(cx, "home right pagedown");
        let page = h.update(cx, |view, _, _| {
            let height = view.scroll.0.borrow().base_handle.bounds().size.height;
            let page = (height / super::ROW_HEIGHT).floor() as usize;
            assert!(page > 1 && page < FOLDER_PAGE_SIZE);
            assert_eq!(view.cursor.unwrap().index, page);
            assert_eq!(view.selected_side(), Some(1));
            page
        });
        h.keys(cx, "pagedown pageup");
        h.update(cx, |view, _, _| {
            assert_eq!(view.cursor.unwrap().index, page)
        });
        h.keys(cx, "end");
        h.update(cx, |view, _, _| {
            assert!(matches!(
                &view.rows[view.cursor.unwrap().index],
                Row::More { .. }
            ))
        });
        h.keys(cx, "enter delete");
        h.update(cx, |view, _, _| {
            assert_eq!(view.rows.len(), 259);
            assert_eq!(view.cursor.unwrap().index, 256);
            assert!(view.selected_node().is_some());
            assert_eq!(view.selected_side(), Some(1));
            assert!(!view.busy && view.confirmation.is_none());
            assert_eq!(view.summary.revision(), revision);
        });
        let received = Rc::new(RefCell::new(Vec::new()));
        let observed = received.clone();
        let _watch = h.update(cx, |_, _, cx| {
            cx.subscribe_self(move |_, event: &OpenFolderFiles, _| {
                observed
                    .borrow_mut()
                    .extend(event.files.iter().map(|(request, _)| request.paths.clone()));
            })
        });
        h.keys(cx, "home space");
        h.update(cx, |view, window, cx| {
            assert_eq!(view.selected_node().unwrap().name, "00-shared.txt");
            assert_eq!(view.marked.len(), 1);
            view.open_marked(window, cx);
        });
        h.draw(cx);
        h.update(cx, |view, _, _| assert_eq!(view.marked.len(), 1)); // Prepared, awaiting successful open.
        let paths = received.borrow();
        assert_eq!(paths.len(), 1);
        for (actual, expected) in paths[0].iter().zip(shared) {
            assert_eq!(
                actual.canonicalize().unwrap(),
                expected.canonicalize().unwrap()
            );
        }
    }
}
