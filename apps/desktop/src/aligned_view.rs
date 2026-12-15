//! Workspace integration of the public editor-host projection. The native
//! editor stays mounted as the edit and action owner, including when the
//! aligned display temporarily falls back to the stock presentation.

#[cfg(windows)]
mod bidi_motion;
#[cfg(windows)]
mod bidi_multi;
#[cfg(windows)]
mod bidi_row;
mod decoration;
mod multi_selection;
mod pointer;
mod scrollbar;
mod text_geometry;
mod wrapped;

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use ccmp_service::{DiffResult, TripleDiff};
use gpui_kit::{
    base::input::{BufferPoint, DisplayPoint},
    base::text::editor_host::{
        BlockNode, FlowPosition, InlineNode, LeafGeometry, Paragraph, RenderContext,
        collect_leaf_geometry,
    },
    component::input::{EditorState, Rope, RopeExt},
    *,
};
pub(crate) use scrollbar::MeasuredScrollWidth;
use scrollbar::ScrollQueue;
use text_geometry::{ShapedFragment, TextGeometry, Whitespace};
use wrapped::{PaneWrap, WrapPlan};

use crate::{
    ComparisonRevision, Side, Workspace,
    alignment_rows::AlignedRows,
    delta,
    geometry::{self, GutterGeometry, ProjectedViewport},
    projected_input::{ProjectedCoordinates, ProjectedInput},
    structure::tag_input::MarkupInput,
    syntax::PaintStamp,
    ui::Palette,
};

pub(super) type Rows = AlignedRows<3>;

#[derive(Default)]
pub(super) struct Alignment {
    // The inner Option distinguishes rejecting a layout from not trying it.
    pub(super) result: Option<(ComparisonRevision, Option<Arc<Rows>>)>,
    planning: bool,
    wrapped: Option<WrapPlan>,
    frames: [FrameSlot; 3],
    scroll: Scroll,
    pointer: pointer::Pointer,
    selection_keys: Option<Subscription>,
    opaque_selections: bool,
    measuring_scroll: bool,
    #[cfg(windows)]
    multi_motion: bidi_multi::State,
}

#[derive(Default)]
struct Scroll {
    top: Option<[f64; 3]>,
    fallback_y: Option<[Pixels; 3]>,
    queue: Rc<Cell<ScrollQueue>>,
    skip_caret_follow: bool,
}

impl Scroll {
    fn cancel_input(&mut self) {
        // Disconnect scrollbars captured by views that have not repainted.
        self.queue = Default::default();
        self.skip_caret_follow = false;
    }
}

impl Alignment {
    pub(super) fn invalidate(&mut self) {
        #[cfg(windows)]
        {
            self.multi_motion = Default::default();
        }
        self.result = None;
        self.invalidate_wrapping();
        self.scroll.cancel_input();
        self.clear_pointer();
        self.invalidate_frames();
    }

    pub(super) fn clear_pointer(&mut self) {
        self.pointer = Default::default();
    }

    pub(super) fn pointer_owns_selection(&self, side: Side) -> bool {
        self.pointer.owns(side)
    }

    pub(super) fn reset_scroll(&mut self) {
        self.scroll = Scroll::default();
    }

    pub(super) fn has_projected_scroll(&self) -> bool {
        self.scroll.top.is_some()
    }

    pub(super) fn invalidate_wrapping(&mut self) {
        self.wrapped = None;
    }

    pub(super) fn scroll_pending(&self) -> bool {
        self.scroll.queue.get().driver.is_some()
    }

    #[cfg(any(test, all(windows, feature = "windows-qa")))]
    pub(super) fn measured_viewport(&self, side: Side) -> Option<ProjectedViewport> {
        self.frames[side.index()]
            .borrow()
            .as_ref()
            .map(|frame| frame.view)
    }

    #[cfg(test)]
    pub(super) fn measured_search(&self, side: Side) -> Option<Vec<(Bounds<Pixels>, Hsla)>> {
        self.frames[side.index()].borrow().as_ref().map(|frame| {
            frame
                .paint
                .search
                .iter()
                .map(|tint| (tint.area, tint.color))
                .collect()
        })
    }

    pub(super) fn cancel_scroll_input(&mut self) {
        if self.scroll.queue.get().driver.is_some() || self.measuring_scroll {
            self.scroll.cancel_input();
        }
    }

    pub(super) fn invalidate_frames(&self) {
        for slot in &self.frames {
            slot.borrow_mut().take();
        }
    }
}

enum PlanInput {
    Pair(Arc<DiffResult>),
    Merge(Arc<TripleDiff>),
}

/// Wrapped text can need padding even when the logical ranges are identical.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AlignmentDetail {
    Lines,
    BidiLines,
    Wrapped,
}

impl PlanInput {
    fn current(workspace: &Workspace, revision: ComparisonRevision) -> Option<Self> {
        match revision {
            ComparisonRevision::Pair(expected) => workspace
                .diff
                .as_ref()
                .filter(|(stamp, _)| *stamp == expected)
                .map(|(_, diff)| Self::Pair(diff.clone())),
            ComparisonRevision::Merge(expected) => workspace
                .merge
                .as_ref()?
                .diff
                .as_ref()
                .filter(|(stamp, _)| *stamp == expected)
                .map(|(_, diff)| Self::Merge(diff.clone())),
        }
    }

    fn same_result(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Pair(a), Self::Pair(b)) => Arc::ptr_eq(a, b),
            (Self::Merge(a), Self::Merge(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    fn rows(&self, counts: [usize; 3], detail: AlignmentDetail) -> Option<Arc<Rows>> {
        match self {
            Self::Pair(diff) => pair_rows(diff, counts, detail),
            Self::Merge(diff) => merge_rows(diff, counts, detail),
        }
    }
}

pub(super) fn pair_rows(
    diff: &DiffResult,
    counts: [usize; 3],
    detail: AlignmentDetail,
) -> Option<Arc<Rows>> {
    if detail == AlignmentDetail::Lines
        && counts[0] == counts[1]
        && diff.alignment_spans().all(|(_, chunk)| {
            chunk.lines(Side::Left.pair_side()) == chunk.lines(Side::Right.pair_side())
        })
    {
        return None;
    }
    Rows::with_spans(
        counts,
        diff.alignment_spans().map(|(index, chunk)| {
            (
                index,
                [
                    chunk.lines(Side::Left.pair_side()),
                    chunk.lines(Side::Right.pair_side()),
                    0..0,
                ],
            )
        }),
    )
    .map(Arc::new)
}

pub(super) fn merge_rows(
    diff: &TripleDiff,
    counts: [usize; 3],
    detail: AlignmentDetail,
) -> Option<Arc<Rows>> {
    let spans = || {
        diff.chunks
            .iter()
            .map(|chunk| Side::STORAGE.map(|side| chunk.lines(side.merge_pane())))
    };
    if detail == AlignmentDetail::Lines
        && counts[0] == counts[1]
        && counts[0] == counts[2]
        && spans().all(|[a, b, c]| a == b && a == c)
    {
        return None;
    }
    Rows::new(counts, spans()).map(Arc::new)
}

type FrameSlot = Rc<RefCell<Option<Frame>>>;

struct Frame {
    rows: Arc<Rows>,
    text: Rope,
    view: ProjectedViewport,
    native_bounds: Bounds<Pixels>,
    native_x: Pixels,
    viewport: Size<Pixels>,
    scale: f32,
    wrapped: bool,
    fragments: Vec<Fragment>,
    leaves: HashMap<u64, LeafGeometry>,
    shaped: HashMap<usize, ShapedFragment>,
    #[cfg(windows)]
    bidi: HashMap<usize, bidi_row::Row>,
    #[cfg(windows)]
    wrap_sources: HashMap<usize, Option<Rc<bidi_row::WrapSource>>>,
    numbers: Vec<(ShapedLine, Point<Pixels>)>,
    text_bounds: Bounds<Pixels>,
    whitespace: Option<Whitespace>,
    syntax: Option<PaintStamp>,
    paint: decoration::Paint,
}

impl Frame {
    fn is_current(&self, editor: &EditorState, rows: &Arc<Rows>, window: &Window) -> bool {
        Arc::ptr_eq(&self.rows, rows)
            && delta::same_snapshot(&self.text, editor.text())
            && self.native_bounds == editor.input_bounds()
            && self.native_x == editor.scroll_offset().x
            && self.viewport == window.viewport_size()
            && self.scale == window.scale_factor()
    }

    fn fragment(&self, row: usize) -> Option<&Fragment> {
        let index = self
            .fragments
            .binary_search_by_key(&row, |f| f.native_row)
            .ok()?;
        self.fragments.get(index)
    }

    fn text_geometry(&self, fragment: &Fragment) -> Option<TextGeometry<'_>> {
        #[cfg(windows)]
        if let Some(row) = self.bidi.get(&fragment.native_row) {
            return Some(TextGeometry::Bidi(row));
        }
        self.shaped
            .get(&fragment.native_row)
            .map(TextGeometry::Shaped)
            .or_else(|| {
                self.leaves
                    .get(&(fragment.native_row as u64))
                    .map(TextGeometry::Leaf)
            })
    }

    fn index(&self, side: Side, at: Point<Pixels>) -> Option<usize> {
        self.text_hit(side, at)
            .map(|hit| self.text.byte_to_utf16_idx(hit.byte))
    }

    fn rects(&self, editor: &EditorState, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        if range.start > range.end || range.end > self.text.byte_to_utf16_idx(self.text.len()) {
            return Vec::new();
        }
        let from = self.text.utf16_to_byte_idx(range.start);
        let to = self.text.utf16_to_byte_idx(range.end);
        if self.text.byte_to_utf16_idx(from) != range.start
            || self.text.byte_to_utf16_idx(to) != range.end
        {
            return Vec::new();
        }
        if from == to {
            return self.caret_rect(editor, from).into_iter().collect();
        }
        let mut rects = Vec::new();
        self.append_range(from..to, &mut rects);
        rects
    }

    fn caret_rect(&self, editor: &EditorState, byte: usize) -> Option<Bounds<Pixels>> {
        #[cfg(windows)]
        if self.wrapped && byte == editor.cursor() && !self.bidi.is_empty() {
            let line = self.text.offset_to_point(byte).row;
            if let Some(Some(source)) = self.wrap_sources.get(&line) {
                let begin = self.fragments.partition_point(|p| p.logical_line < line);
                if let Some(first) = self.fragments.get(begin).filter(|p| p.logical_line == line)
                    && let Some(row) = self.bidi.get(&first.native_row)
                    && let Some((start, local, assoc)) =
                        row.paragraph_caret_target(byte - source.start)
                {
                    let absolute = source.start + start;
                    let i = self.fragments.partition_point(|f| f.bytes.start < absolute);
                    let part = self
                        .fragments
                        .get(i)
                        .filter(|f| f.bytes.start == absolute)?;
                    let target = self.bidi.get(&part.native_row)?;
                    return Some(Bounds::new(
                        target.position_on_row(local, assoc),
                        size(px(1.), self.view.line_height),
                    ));
                }
            }
        }
        let row = native_caret_row(editor, byte, self.wrapped);
        let part = self.fragment(row)?;
        let col = byte.saturating_sub(part.bytes.start).min(part.bytes.len());
        Some(self.text_geometry(part)?.rect(col..col))
    }

    fn append_range(&self, range: Range<usize>, rects: &mut Vec<Bounds<Pixels>>) {
        let first = self
            .fragments
            .partition_point(|part| part.select_to <= range.start);
        for part in self.fragments[first..]
            .iter()
            .take_while(|part| part.bytes.start < range.end)
        {
            let Some(geometry) = self.text_geometry(part) else {
                continue;
            };
            let start = part.bytes.start;
            let from = range.start.max(start);
            let to = range.end.min(part.select_to);
            if from < to {
                geometry.each_rect(
                    (from - start).min(geometry.len())..(to - start).min(geometry.len()),
                    |area| rects.push(area),
                );
            }
        }
    }

    fn append_secondary_selections(
        &self,
        editor: &EditorState,
        others: &[crate::structure::Selection],
        selection: &mut Vec<Bounds<Pixels>>,
        carets: &mut Vec<Bounds<Pixels>>,
        focused: bool,
        caret_rect: impl Fn(&Self, usize) -> Option<Bounds<Pixels>>,
    ) {
        let Some((first, last)) = self.fragments.first().zip(self.fragments.last()) else {
            return;
        };
        let from = others.partition_point(|s| s.range().end < first.bytes.start);
        for s in others[from..]
            .iter()
            .take_while(|s| s.range().start <= last.select_to)
        {
            if s.head != s.anchor {
                self.append_range(s.range(), selection);
            }
            if focused && s.head <= last.select_to {
                carets.extend(caret_rect(self, s.head).or_else(|| self.caret_rect(editor, s.head)));
            }
        }
    }
}

#[derive(Clone)]
struct PaneCoordinates {
    side: Side,
    rows: Arc<Rows>,
    wrap: Option<(PaneWrap, f32)>,
    slot: FrameSlot,
}

impl PaneCoordinates {
    fn read<R>(
        &self,
        editor: &EditorState,
        window: &Window,
        f: impl FnOnce(&Frame) -> R,
    ) -> Option<R> {
        if self
            .wrap
            .as_ref()
            .is_some_and(|(shape, scale)| *scale != window.scale_factor() || !shape.matches(editor))
        {
            return None;
        }
        let slot = self.slot.borrow();
        let frame = slot
            .as_ref()
            .filter(|frame| frame.is_current(editor, &self.rows, window))?;
        Some(f(frame))
    }
}

impl ProjectedCoordinates for PaneCoordinates {
    fn bounds(&self, editor: &EditorState, window: &Window) -> Option<Bounds<Pixels>> {
        self.read(editor, window, |frame| frame.view.bounds)
    }

    fn index(&self, at: Point<Pixels>, editor: &EditorState, window: &Window) -> Option<usize> {
        self.read(editor, window, |frame| frame.index(self.side, at))?
    }

    fn rects(
        &self,
        range: Range<usize>,
        editor: &EditorState,
        window: &Window,
    ) -> Vec<Bounds<Pixels>> {
        self.read(editor, window, |frame| frame.rects(editor, range))
            .unwrap_or_default()
    }
}

#[derive(Clone)]
pub(super) struct GutterProjection([PaneCoordinates; 2]);

impl GutterProjection {
    pub(super) fn is_current(
        &self,
        expected: [ProjectedViewport; 2],
        editors: [&EditorState; 2],
        window: &Window,
    ) -> bool {
        (0..2).all(|i| self.0[i].read(editors[i], window, |frame| frame.view) == Some(expected[i]))
    }
}

struct ViewportStyle {
    font: Pixels,
    fast: bool,
    line_numbers: bool,
    tab_width: u8,
    whitespace: bool,
    active_line: bool,
    palette: Palette,
}

enum VisibleContent {
    Rich(AnyElement),
    Direct,
}

impl ViewportStyle {
    fn line_height(&self) -> Pixels {
        (self.font * 1.5).ceil()
    }
}

struct NativeSnapshot {
    text: Rope,
    bounds: Bounds<Pixels>,
    scroll: Point<Pixels>,
    view: ProjectedViewport,
    visible: Range<usize>,
    fragments: Vec<Fragment>,
    active_line: Option<usize>,
    #[cfg(windows)]
    caret_byte: usize,
    #[cfg(windows)]
    wrap_sources: HashMap<usize, Option<Rc<bidi_row::WrapSource>>>,
}

struct Fragment {
    native_row: usize,
    visual_row: usize,
    logical_line: usize,
    bytes: Range<usize>,
    select_to: usize,
    first: bool,
}

fn native_row(editor: &EditorState, offset: usize, wrapped: bool) -> usize {
    let at = editor.text().offset_to_point(offset);
    if wrapped {
        editor
            .display_map()
            .buffer_pos_to_display_pos(BufferPoint::new(at.row, at.column))
            .row
    } else {
        at.row
    }
}

fn native_caret_row(editor: &EditorState, byte: usize, wrapped: bool) -> usize {
    if wrapped
        && byte == editor.cursor()
        && let Some(row) = geometry::wrapped_caret_row(editor)
    {
        return row;
    }
    native_row(editor, byte, wrapped)
}

fn fragment(state: &EditorState, native: usize, visual: usize, wrapped: bool) -> Option<Fragment> {
    let text = state.text();
    let map = state.display_map();
    let from = if wrapped {
        map.display_pos_to_buffer_pos(DisplayPoint::new(native, 0))
    } else {
        BufferPoint::new(native, 0)
    };
    let next = if wrapped && native + 1 < map.display_row_count() {
        Some(map.display_pos_to_buffer_pos(DisplayPoint::new(native + 1, 0)))
    } else {
        None
    };
    let start = text.line_start_offset(from.line);
    let begin = start.checked_add(from.col)?;
    let (end, select_to) = match next.filter(|next| next.line == from.line) {
        Some(next) => {
            let end = start.checked_add(next.col)?;
            (end, end)
        }
        None => (
            text.line_end_offset(from.line),
            text.line_start_offset(from.line + 1),
        ),
    };
    (begin <= end
        && end <= text.len()
        && text.is_char_boundary(begin)
        && text.is_char_boundary(end))
    .then_some(Fragment {
        native_row: native,
        visual_row: visual,
        logical_line: from.line,
        bytes: begin..end,
        select_to,
        first: from.col == 0,
    })
}

impl NativeSnapshot {
    fn capture(
        top: f64,
        bounds: Bounds<Pixels>,
        editor: &EditorState,
        coordinates: &PaneCoordinates,
        style: &ViewportStyle,
        window: &Window,
    ) -> Option<Self> {
        let count = coordinates.rows.line_count(coordinates.side.index());
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            return None;
        }
        let wrapped = coordinates.wrap.is_some();
        if let Some((shape, scale)) = &coordinates.wrap {
            if *scale != window.scale_factor() || count != shape.rows || !shape.matches(editor) {
                return None;
            }
        } else if editor.text().lines_len() != count {
            return None;
        }
        let view = ProjectedViewport::new(
            bounds,
            top,
            style.line_height(),
            coordinates.rows.display_len(coordinates.side.index()),
        );
        let mut visible = view.visible();
        visible.end = visible
            .end
            .min(coordinates.rows.display_len(coordinates.side.index()));
        let mut fragments = Vec::new();
        for visual in visible.clone() {
            if let Some(native) = coordinates.rows.logical(coordinates.side.index(), visual) {
                fragments.push(fragment(editor, native, visual, wrapped)?);
            }
        }
        #[cfg(windows)]
        let wrap_sources = {
            let mut sources = HashMap::new();
            if wrapped {
                let old = coordinates.slot.borrow();
                let cache = old.as_ref().filter(|f| {
                    f.wrapped
                        && Arc::ptr_eq(&f.rows, &coordinates.rows)
                        && f.native_bounds.size == editor.input_bounds().size
                        && delta::same_snapshot(&f.text, editor.text())
                });
                // A width or font change can move breaks without changing the row count.
                // Verify all visible fragments before reusing the paragraph layout.
                for parts in fragments.chunk_by(|a, b| a.logical_line == b.logical_line) {
                    let line = parts[0].logical_line;
                    let source = cache
                        .and_then(|f| f.wrap_sources.get(&line))
                        .filter(|source| {
                            source
                                .as_ref()
                                .is_none_or(|source| parts.iter().all(|p| source.matches(&p.bytes)))
                        })
                        .cloned()
                        .unwrap_or_else(|| bidi_row::WrapSource::capture(editor, line));
                    sources.insert(line, source);
                }
            }
            sources
        };
        Some(Self {
            text: editor.text().clone(),
            bounds: editor.input_bounds(),
            scroll: editor.scroll_offset(),
            view,
            visible,
            fragments,
            #[cfg(windows)]
            caret_byte: editor.cursor(),
            #[cfg(windows)]
            wrap_sources,
            active_line: style
                .active_line
                .then(|| editor.text().offset_to_point(editor.cursor()).row),
        })
    }
}

fn layout_pane(
    native: NativeSnapshot,
    coordinates: &PaneCoordinates,
    style: &ViewportStyle,
    sources: decoration::Sources,
    window: &mut Window,
    cx: &mut App,
) -> Option<VisibleContent> {
    let h = style.line_height();
    let p = style.palette;
    let view = native.view;
    let bounds = view.bounds;
    let visible = native.visible;
    let wrapped = coordinates.wrap.is_some();
    let context =
        (!style.fast).then(|| RenderContext::from_app(cx).with_body_font_size(style.font));
    let width = bounds.size.width;
    let digits = native.text.lines_len().ilog10() + 1;
    let number_width = if wrapped {
        (native.bounds.left() - bounds.left()).max(px(0.))
    } else {
        style.font * (digits as f32 * 0.66 + 1.5)
    };
    let inset = if style.line_numbers {
        number_width.min(width)
    } else {
        px(0.)
    };
    let text_bounds = Bounds::new(
        bounds.origin + point(inset, px(0.)),
        size(width - inset, bounds.size.height),
    );
    let mut font = window.text_style().font();
    font.family = "Consolas".into();
    let space = window.text_system().layout_width(
        window.text_system().resolve_font(&font),
        style.font,
        ' ',
    );
    let stop = space * f32::from(style.tab_width.max(1));
    let x = if wrapped {
        px(0.)
    } else {
        native.scroll.x.min(px(0.))
    };
    let mut grid = (!style.fast).then(|| div().flex().flex_col().w(width).h(h * visible.len()));
    let mut fragments = native.fragments.iter().peekable();
    let mut changes = sources
        .changes(
            &coordinates.rows,
            coordinates.side.index(),
            visible.clone(),
            p,
        )
        .peekable();
    let mut paint = decoration::Paint::default();
    #[cfg(windows)]
    let mut previous = coordinates
        .slot
        .borrow_mut()
        .as_mut()
        .filter(|f| delta::same_snapshot(&f.text, &native.text))
        .map(|f| std::mem::take(&mut f.bidi))
        .unwrap_or_default();
    #[cfg(windows)]
    let mut bidi = HashMap::new();
    let mut shaped = HashMap::new();
    let mut numbers = Vec::new();
    for visual in visible.clone() {
        let part = fragments.next_if(|part| part.visual_row == visual);
        let line_area = Bounds::new(
            bounds.origin + point(px(0.), view.position(visual)),
            size(width, h),
        );
        if part.is_some_and(|part| Some(part.logical_line) == native.active_line)
            && let Some(tint) =
                decoration::Tint::clipped(line_area, bounds, Hsla::from(p.teal).opacity(0.10))
        {
            paint.active_line.push(tint);
        }
        while changes.next_if(|(span, _)| span.end <= visual).is_some() {}
        if let Some((_, color)) = changes.peek().filter(|(span, _)| span.contains(&visual)) {
            let color = Hsla::from(*color).opacity(if part.is_some() { 0.14 } else { 0.08 });
            if let Some(tint) = decoration::Tint::clipped(line_area, bounds, color) {
                if let Some(previous) = paint
                    .lines
                    .last_mut()
                    .filter(|row| row.color == tint.color && row.area.bottom() == tint.area.top())
                {
                    previous.area.size.height += tint.area.size.height;
                } else {
                    paint.lines.push(tint);
                }
            }
        }
        let mut item =
            (!style.fast).then(|| div().flex().h(h).w_full().flex_shrink_0().overflow_hidden());
        if let Some(part) = part {
            if style.line_numbers {
                if let Some(item) = item.as_mut() {
                    item.extend([div()
                        .w(number_width)
                        .flex_shrink_0()
                        .text_right()
                        .pr_2()
                        .text_color(p.muted)
                        .children(part.first.then(|| (part.logical_line + 1).to_string()))
                        .into_any_element()]);
                } else if part.first {
                    let text = (part.logical_line + 1).to_string();
                    let run = TextRun {
                        len: text.len(),
                        font: font.clone(),
                        color: p.muted.into(),
                        background_color: None,
                        underline: None,
                        strikethrough: None,
                    };
                    let label =
                        window
                            .text_system()
                            .shape_line(text.into(), style.font, &[run], None);
                    let left = bounds.left()
                        + (inset - window.rem_size() / 2. - label.width()).max(px(0.));
                    numbers.push((label, point(left, line_area.top())));
                }
            }
            let text = native.text.slice(part.bytes.clone()).to_string();
            // The mounted editor retains at most this many leading spaces on continuations.
            let indent = if wrapped && !part.first {
                let begin = native.text.line_start_offset(part.logical_line);
                native
                    .text
                    .slice(begin..part.bytes.start)
                    .bytes()
                    .take(LineWrapper::MAX_INDENT as usize)
                    .take_while(|&byte| byte == b' ')
                    .count()
            } else {
                0
            };
            let x = x + space * indent as f32;
            #[cfg(windows)]
            let wrap_source = native
                .wrap_sources
                .get(&part.logical_line)
                .and_then(Option::as_ref);
            #[cfg(windows)]
            let wrapped_layout = wrap_source.and_then(|src| {
                src.painted(
                    part,
                    &sources,
                    &mut paint,
                    &font,
                    style.font,
                    h,
                    stop,
                    p.text.into(),
                    cx,
                )
                .map(|layout| (layout, part.bytes.start - src.start))
            });
            #[cfg(windows)]
            let native_bidi =
                (wrapped_layout.is_some() || (!wrapped && bidi_row::contains_rtl(&text))) && {
                    let runs = if wrapped_layout.is_some() {
                        Vec::new()
                    } else {
                        sources.tab_runs(part, &font, p.text.into(), &mut paint, cx)
                    };
                    let origin = bounds.origin + point(inset + x, view.position(visual));
                    if let Some(row) = bidi_row::Row::prepare(
                        previous.remove(&part.native_row),
                        &text,
                        runs,
                        wrapped_layout,
                        origin,
                        text_bounds,
                        style.font,
                        h,
                        stop,
                        window.scale_factor(),
                        cx,
                    ) {
                        row.retain_cursor(
                            native
                                .caret_byte
                                .checked_sub(part.bytes.start - row.source_start()),
                        );
                        bidi.insert(part.native_row, row);
                        true
                    } else {
                        false
                    }
                };
            #[cfg(not(windows))]
            let native_bidi = false;
            if native_bidi {
                // Drawing and hit testing share the same paragraph layout.
            } else if style.fast || text.contains('\t') {
                let runs = sources.tab_runs(part, &font, p.text.into(), &mut paint, cx);
                let line = window
                    .text_system()
                    .shape_line(text.into(), style.font, &runs, None);
                let origin = bounds.origin + point(inset + x, view.position(visual));
                shaped.insert(part.native_row, ShapedFragment::new(line, stop, origin, h));
            } else if let Some(item) = item.as_mut() {
                let mut paragraph = Paragraph::default().with_leaf_key(part.native_row as u64);
                let (node, context) = sources.style_fragment(
                    part,
                    InlineNode::new(text),
                    context.as_ref().unwrap(),
                    &mut paint,
                    cx,
                );
                paragraph.push(node);
                let block = BlockNode::Paragraph(paragraph);
                item.extend([div()
                    .relative()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .h_full()
                    .child(
                        div()
                            .relative()
                            .left(x)
                            .w_full()
                            .child(block.render_with_id(
                                ("aligned-line", part.native_row),
                                FlowPosition::at(&[&block], 0, true),
                                &context,
                                window,
                                cx,
                            )),
                    )
                    .into_any_element()]);
            }
        }
        if let Some(item) = item {
            grid.as_mut().unwrap().extend([item.into_any_element()]);
        }
    }
    let (contents, leaves) = if let Some(grid) = grid {
        let mut child = grid
            .font_family("Consolas")
            .text_size(style.font)
            .line_height(h)
            .text_color(p.text)
            .whitespace_nowrap()
            .into_any_element();
        let (_, leaves) = collect_leaf_geometry(HashMap::new(), || {
            child.layout_as_root(size(width.into(), (h * visible.len()).into()), window, cx);
            child.prepaint_at(
                bounds.origin + point(px(0.), view.position(visible.start)),
                window,
                cx,
            );
        });
        (VisibleContent::Rich(child), leaves)
    } else {
        (VisibleContent::Direct, HashMap::new())
    };
    let mut frame = Frame {
        rows: coordinates.rows.clone(),
        text: native.text,
        view,
        native_bounds: native.bounds,
        native_x: native.scroll.x,
        viewport: window.viewport_size(),
        scale: window.scale_factor(),
        wrapped,
        fragments: native.fragments,
        leaves,
        shaped,
        #[cfg(windows)]
        bidi,
        #[cfg(windows)]
        wrap_sources: native.wrap_sources,
        numbers,
        text_bounds,
        whitespace: None,
        syntax: sources.stamp(),
        paint,
    };
    frame.paint.words = sources.word_rects(&frame, text_bounds, coordinates.side, p);
    frame.paint.search = sources.search_rects(&frame, text_bounds, p);
    if style.whitespace {
        frame.whitespace = Whitespace::layout(&frame, font, style.font, p.muted.into(), window);
    }
    *coordinates.slot.borrow_mut() = Some(frame);
    Some(contents)
}

impl Workspace {
    fn has_directional_text(&self) -> bool {
        #[cfg(windows)]
        {
            self.sides()
                .iter()
                .any(|&side| self.pane(side).bidi_byte.is_some())
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub(super) fn wants_text_projection(&self) -> bool {
        self.display.align_changes || self.has_directional_text()
    }

    fn render_rows(&self, rows: &Rows) -> bool {
        if rows.has_padding() && !rows.independent {
            self.display.align_changes
        } else {
            self.has_directional_text()
        }
    }

    pub(super) fn plan_alignment_with_diff(&self) -> Option<AlignmentDetail> {
        (self.wants_text_projection() && self.visible && !self.alignment.planning).then_some(
            if self.display.wrap {
                AlignmentDetail::Wrapped
            } else if self.has_directional_text() {
                AlignmentDetail::BidiLines
            } else {
                AlignmentDetail::Lines
            },
        )
    }

    pub(super) fn install_alignment_rows(
        &mut self,
        revision: ComparisonRevision,
        rows: Option<Arc<Rows>>,
        detail: AlignmentDetail,
    ) {
        if !self.wants_text_projection()
            || (self.display.wrap && detail == AlignmentDetail::Lines && rows.is_none())
        {
            return;
        }
        let rows = rows.map(|mut rows| {
            if !self.display.align_changes {
                Arc::make_mut(&mut rows).independent = true;
            }
            rows
        });
        if rows.as_ref().is_some_and(|rows| self.render_rows(rows)) {
            self.clear_bands();
            self.scroll_sync.rebase_after_layout();
        } else if !self.display.wrap || rows.is_none() {
            self.alignment.reset_scroll();
        }
        self.alignment.result = Some((revision, rows));
    }

    pub(super) fn prepare_alignment_plan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(detail) = self.plan_alignment_with_diff() else {
            return;
        };
        let Some(revision) = self.comparison_revision() else {
            return;
        };
        if self
            .alignment
            .result
            .as_ref()
            .is_some_and(|(stamp, _)| *stamp == revision)
        {
            return;
        }
        let Some(input) = PlanInput::current(self, revision) else {
            return;
        };
        let counts = self.line_counts();
        self.alignment.planning = true;
        let work = cx.background_spawn(async move {
            let rows = input.rows(counts, detail);
            (input, rows)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (input, rows) = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.alignment.planning = false;
                if this.wants_text_projection()
                    && this.comparison_revision() == Some(revision)
                    && PlanInput::current(this, revision)
                        .is_some_and(|current| input.same_result(&current))
                {
                    this.install_alignment_rows(revision, rows, detail);
                    if this.visible {
                        this.queue_frame(window, cx);
                        cx.notify();
                    }
                } else {
                    // Any newer plan can now start from the published comparison.
                    this.prepare_alignment_plan(window, cx);
                }
            });
        })
        .detach();
    }

    fn logical_projection(&self, cx: &App) -> Option<Arc<Rows>> {
        let (stamp, rows) = self.alignment.result.as_ref()?;
        let rows = rows.as_ref()?;
        (self.wants_text_projection()
            && self.visible
            && self.comparison_revision() == Some(*stamp)
            && self.sides().iter().all(|&side| {
                self.pane(side).editor.read(cx).text().lines_len() == rows.line_count(side.index())
            }))
        .then(|| rows.clone())
    }

    pub(super) fn projected_rows(&self, cx: &App) -> Option<Arc<Rows>> {
        let logical = self.logical_projection(cx)?;
        let rows = self.visible_rows(logical, cx)?;
        self.projected_selections_known(cx).then_some(rows)
    }

    fn visible_rows(&self, logical: Arc<Rows>, cx: &App) -> Option<Arc<Rows>> {
        if !self.display.wrap {
            return self.render_rows(&logical).then_some(logical);
        }
        let plan = self.alignment.wrapped.as_ref()?;
        let rows = plan.ready(&logical)?;
        (self.render_rows(rows)
            && self.sides().iter().all(|&side| {
                plan.pane(side)
                    .is_some_and(|(shape, _)| shape.matches(self.pane(side).editor.read(cx)))
            }))
        .then(|| rows.clone())
    }

    pub(super) fn projected_menu_anchor(
        &self,
        side: Side,
        editor: &EditorState,
        window: &Window,
        cx: &App,
    ) -> Option<Point<Pixels>> {
        let coordinates = self.pane_coordinates(side, self.projected_rows(cx)?);
        coordinates.read(editor, window, |frame| {
            let caret = editor.text().byte_to_utf16_idx(editor.cursor());
            frame
                .rects(editor, caret..caret)
                .first()
                .map(|rect| rect.bottom_left())
                .filter(|at| frame.view.bounds.contains(at))
                .unwrap_or_else(|| frame.view.bounds.center())
        })
    }

    pub(super) fn projected_logical_rows(
        &self,
        side: Side,
        rows: &Arc<Rows>,
        editor: &EditorState,
        window: &Window,
    ) -> Option<Range<usize>> {
        self.pane_coordinates(side, rows.clone())
            .read(editor, window, |frame| {
                frame
                    .fragments
                    .first()
                    .zip(frame.fragments.last())
                    .map_or(0..0, |(first, last)| {
                        first.logical_line..last.logical_line + 1
                    })
            })
    }

    pub(super) fn projected_byte_range(
        &self,
        side: Side,
        rows: &Arc<Rows>,
        editor: &EditorState,
        window: &Window,
    ) -> Option<Range<usize>> {
        self.pane_coordinates(side, rows.clone())
            .read(editor, window, |frame| {
                frame
                    .fragments
                    .first()
                    .zip(frame.fragments.last())
                    .map_or(0..0, |(first, last)| first.bytes.start..last.select_to)
            })
    }

    #[cfg(all(windows, feature = "windows-visual-qa"))]
    pub(super) fn syntax_frame_ready(&self, window: &Window, cx: &App) -> bool {
        let rows = self.projected_rows(cx);
        self.sides().iter().all(|&side| {
            let pane = self.pane(side);
            let editor = pane.editor.read(cx);
            let Some(paint) = pane.syntax_view.as_ref().and_then(|v| v.paint(editor.text())) else {
                return false;
            };
            rows.as_ref().is_none_or(|rows| {
                self.pane_coordinates(side, rows.clone())
                    .read(editor, window, |frame| frame.syntax == Some(paint.stamp))
                    == Some(true)
            })
        })
    }

    pub(super) fn refresh_projected_syntax(
        &self,
        rows: &Arc<Rows>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        for &side in self.sides() {
            let pane = self.pane(side);
            let editor = pane.editor.read(cx);
            let stamp = pane
                .syntax_view
                .as_ref()
                .and_then(|view| view.paint(editor.text()))
                .map(|paint| paint.stamp);
            if self
                .pane_coordinates(side, rows.clone())
                .read(editor, window, |frame| frame.syntax != stamp)
                == Some(true)
            {
                cx.notify();
                break;
            }
        }
    }

    fn pane_coordinates(&self, side: Side, rows: Arc<Rows>) -> PaneCoordinates {
        let wrap = if self.display.wrap {
            self.alignment
                .wrapped
                .as_ref()
                .and_then(|plan| plan.pane(side))
                .map(|(shape, scale)| (shape.clone(), scale))
        } else {
            None
        };
        PaneCoordinates {
            side,
            rows,
            wrap,
            slot: self.alignment.frames[side.index()].clone(),
        }
    }

    pub(super) fn projected_drop_position(
        &self,
        side: Side,
        at: Point<Pixels>,
        window: &Window,
        cx: &App,
    ) -> Option<(usize, Bounds<Pixels>)> {
        let rows = self.projected_rows(cx)?;
        let top = self.projected_tops(&rows, cx)[side.index()];
        let editor = self.pane(side).editor.read(cx);
        self.pane_coordinates(side, rows)
            .read(editor, window, |frame| {
                let view = ProjectedViewport::new(
                    frame.view.bounds,
                    top,
                    frame.view.line_height,
                    frame.rows.display_len(side.index()),
                );
                if frame.view.top != view.top {
                    return None;
                }
                let byte = frame.text_hit(side, at)?.byte;
                Some((byte, frame.caret_rect(editor, byte)?))
            })?
    }

    fn projected_tops(&self, rows: &Rows, cx: &App) -> [f64; 3] {
        self.alignment
            .scroll
            .top
            .unwrap_or_else(|| self.native_tops(rows, self.active, cx))
    }

    fn native_tops(&self, rows: &Rows, anchor: Side, cx: &App) -> [f64; 3] {
        let native = |side: Side| {
            let editor = self.pane(side).editor.read(cx);
            let Some(h) = editor.line_height().filter(|h| *h > px(0.)) else {
                return 0.;
            };
            let offset = f64::from((-editor.scroll_offset().y / h).max(0.));
            if offset == 0. {
                return offset;
            }
            rows.visual(side.index(), offset as usize)
                .map_or(0., |visual| visual as f64 + offset.fract())
        };
        if self.sync_scroll() {
            let top = native(anchor);
            Side::STORAGE.map(|s| rows.synced_top(anchor.index(), s.index(), top))
        } else {
            let mut tops = [0.; 3];
            for &side in self.sides() {
                tops[side.index()] = native(side);
            }
            tops
        }
    }

    pub(super) fn seed_projected_scroll(&mut self, cx: &App) -> Option<Arc<Rows>> {
        if !self.wants_text_projection() || !self.visible {
            return None;
        }
        let Some(rows) = self
            .logical_projection(cx)
            .and_then(|rows| self.visible_rows(rows, cx))
        else {
            if self.alignment.scroll.top.is_some() && self.alignment.scroll.fallback_y.is_none() {
                self.alignment.scroll.fallback_y = Some(self.native_scroll_y(cx));
            }
            return None;
        };
        let opaque = !self.projected_selections_known(cx);
        if opaque && !self.alignment.opaque_selections {
            self.alignment.reset_scroll();
            self.alignment.invalidate_frames();
            self.scroll_sync.rebase_after_layout();
        }
        self.alignment.opaque_selections = opaque;
        if opaque {
            return None;
        }
        let mut anchor = self.active;
        if let Some(previous) = self.alignment.scroll.fallback_y.take() {
            let current = self.native_scroll_y(cx);
            let moved = |side: Side| previous[side.index()] != current[side.index()];
            if let Some(side) = self.sides().iter().copied().find(|side| moved(*side)) {
                // The fallback editor may have scrolled while the new plan
                // was pending. Do not jump back to the old display offset.
                anchor = if moved(anchor) { anchor } else { side };
                self.alignment.scroll.top = None;
            }
        }
        if self.alignment.scroll.top.is_none() {
            self.alignment.scroll.top = Some(self.native_tops(&rows, anchor, cx));
        }
        Some(rows)
    }

    fn native_scroll_y(&self, cx: &App) -> [Pixels; 3] {
        Side::STORAGE.map(|side| {
            self.panes
                .get(side.index())
                .map_or(px(0.), |pane| pane.editor.read(cx).scroll_offset().y)
        })
    }

    fn projected_line_height(&self) -> Pixels {
        px((self.display.font_size as f32 * 1.5).ceil())
    }

    fn projected_viewport(&self, side: Side, top: f64, rows: &Rows, cx: &App) -> ProjectedViewport {
        let bounds = self.alignment.frames[side.index()]
            .borrow()
            .as_ref()
            .map_or_else(
                || self.pane(side).editor.read(cx).input_bounds(),
                |f| f.view.bounds,
            );
        ProjectedViewport::new(
            bounds,
            top,
            self.projected_line_height(),
            rows.display_len(side.index()),
        )
    }

    pub(super) fn reveal_projected_location(
        &mut self,
        side: Side,
        start: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(rows) = self.projected_rows(cx) else {
            return;
        };
        let editor = self.pane(side).editor.read(cx);
        let Some(visual) = rows.visual(side.index(), native_row(editor, start, self.display.wrap))
        else {
            return;
        };
        let view = self.projected_viewport(side, 0., &rows, cx);
        if view.page() <= 0. {
            return;
        }
        let queue = &self.alignment.scroll.queue;
        let mut pending = queue.get();
        pending.reveal(
            side,
            self.sync_scroll(),
            visual as f64 + 0.5 - view.page() / 2.,
            &rows,
            window,
        );
        queue.set(pending);
        self.queue_frame(window, cx);
    }

    fn queue_projected_wheel(
        &mut self,
        side: Side,
        event: &ScrollEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.projected_rows(cx).is_none() {
            return;
        }
        let mut by = event.delta.pixel_delta(self.projected_line_height());
        if event.modifiers.shift && by.x == px(0.) {
            by = point(by.y, px(0.));
        }
        if !by.x.as_f32().is_finite() || !by.y.as_f32().is_finite() || by == Point::default() {
            return;
        }
        let queue = &self.alignment.scroll.queue;
        let mut pending = queue.get();
        pending.add_wheel(side, self.sync_scroll(), by);
        queue.set(pending);
        cx.stop_propagation();
        self.queue_frame(window, cx);
    }

    /// Sample all queued events once in the workspace frame callback. Keep
    /// the visible offset in display rows even when a pane has no real line
    /// for that offset. The editor underneath follows the next real line.
    pub(super) fn drive_projected_scroll(
        &mut self,
        rows: &Rows,
        moved: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let moved = moved && !self.alignment.scroll.skip_caret_follow;
        self.alignment.scroll.skip_caret_follow = false;
        let pending = self.alignment.scroll.queue.take();
        let driver = pending.driver;
        if driver.is_none() && !moved {
            return;
        }
        let initial = self.projected_tops(rows, cx);
        let mut tops = initial;
        let before_x = Side::STORAGE.map(|side| {
            self.panes
                .get(side.index())
                .map_or(px(0.), |p| p.editor.read(cx).scroll_offset().x)
        });
        let mut horizontal = before_x;
        let height = self.projected_line_height();
        let sync_scroll = self.sync_scroll();
        if let Some(source) = driver {
            if sync_scroll {
                let request = pending.lanes[0];
                let from = source.index();
                let view = self.projected_viewport(source, initial[from], rows, cx);
                let top = self
                    .projected_viewport(source, request.vertical(rows, window, view), rows, cx)
                    .top;
                tops = Side::STORAGE.map(|s| rows.synced_top(from, s.index(), top));
                for &side in self.sides() {
                    let i = side.index();
                    horizontal[i] = request.horizontal(rows, window, before_x[i]);
                }
            } else {
                for &side in self.sides() {
                    let i = side.index();
                    let request = pending.lanes[i];
                    let view = self.projected_viewport(side, tops[i], rows, cx);
                    tops[i] = request.vertical(rows, window, view);
                    horizontal[i] = request.horizontal(rows, window, before_x[i]);
                }
            }
        } else {
            let side = self.active;
            let editor = self.pane(side).editor.read(cx);
            let caret = native_caret_row(editor, editor.cursor(), self.display.wrap);
            let Some(row) = rows.visual(side.index(), caret) else {
                return;
            };
            let view = self.projected_viewport(side, tops[side.index()], rows, cx);
            let row = row as f64;
            let page = view.page();
            let target = if row < view.top {
                row
            } else if page > 0. && row + 1. > view.top + page {
                row + 1. - page
            } else {
                return;
            };
            if sync_scroll {
                tops = Side::STORAGE.map(|s| rows.synced_top(side.index(), s.index(), target));
            } else {
                tops[side.index()] = target;
            }
        }
        for &side in self.sides() {
            let i = side.index();
            tops[i] = self.projected_viewport(side, tops[i], rows, cx).top;
        }
        if sync_scroll && !rows.independent {
            let common = self
                .sides()
                .iter()
                .map(|side| tops[side.index()])
                .fold(f64::INFINITY, f64::min);
            tops.fill(common);
        }
        self.alignment.scroll.top = Some(tops);
        for &side in self.sides() {
            let i = side.index();
            if initial[i] == tops[i] && horizontal[i] == before_x[i] {
                continue;
            }
            let editor = self.pane(side).editor.clone();
            editor.update(cx, |state, cx| {
                let before = state.scroll_offset();
                let row = tops[i] as usize;
                let y = if initial[i] != tops[i] {
                    let logical = rows
                        .following_line(i, row)
                        .unwrap_or_else(|| rows.line_count(i).saturating_sub(1));
                    let fraction = rows.logical(i, row).map_or(0., |_| tops[i].fract());
                    if self.display.wrap {
                        height * -((logical as f64 + fraction) as f32)
                    } else {
                        geometry::scroll_to_line(state, logical as f64 + fraction)
                            .unwrap_or(before.y)
                    }
                } else {
                    before.y
                };
                let after = point(horizontal[i], y);
                if before != after {
                    state.set_scroll_offset(after, cx);
                }
            });
        }
        if initial != tops || horizontal != before_x {
            self.queue_frame(window, cx);
            cx.notify();
        }
    }

    pub(super) fn align_sync_enabled(&mut self, cx: &App) {
        if self.sync_scroll()
            && let Some(rows) = self.projected_rows(cx)
        {
            let active = self.active;
            let current = self.projected_tops(&rows, cx)[active.index()];
            let top = self.projected_viewport(active, current, &rows, cx).top;
            self.alignment.scroll.top =
                Some(Side::STORAGE.map(|s| rows.synced_top(active.index(), s.index(), top)));
        }
    }

    pub(super) fn align_jump_to_change(&mut self, index: usize, cx: &App) {
        let Some(rows) = self.projected_rows(cx) else {
            return;
        };
        if let Some(change) = rows.change(index) {
            self.alignment.scroll.cancel_input();
            self.alignment.scroll.top = Some(Side::STORAGE.map(|s| {
                rows.change_in_pane(index, rows.independent.then_some(s.index()))
                    .unwrap_or_else(|| change.clone())
                    .start
                    .saturating_sub(2) as f64
            }));
            // A caret movement and a navigation jump can land in the same frame.
            // Show the requested change before following the caret again.
            self.alignment.scroll.skip_caret_follow = true;
        }
    }

    pub(super) fn gutter_projection(&self, sides: [Side; 2], rows: &Arc<Rows>) -> GutterProjection {
        GutterProjection(sides.map(|side| self.pane_coordinates(side, rows.clone())))
    }

    pub(super) fn update_projected_gutters(
        &mut self,
        rows: &Arc<Rows>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let tops = self.projected_tops(rows, cx);
        let h = self.projected_line_height();
        let measure = |sides: [Side; 2]| {
            let [Some(left), Some(right)] = sides.map(|side| {
                let i = side.index();
                let editor = self.pane(side).editor.read(cx);
                let slot = self.alignment.frames[i].borrow();
                let previous = slot
                    .as_ref()
                    .filter(|f| f.is_current(editor, rows, window))?;
                Some(ProjectedViewport::new(
                    previous.view.bounds,
                    tops[i],
                    h,
                    rows.display_len(i),
                ))
            }) else {
                return None;
            };
            Some([left, right])
        };
        let mut changed = false;
        if let Some(merge) = &self.merge {
            if let Some((_, diff)) = &merge.diff {
                let gutters =
                    [[Side::Left, Side::Result], [Side::Result, Side::Right]].map(|sides| {
                        let outside = sides.iter().find_map(|side| side.merge_source()).unwrap();
                        measure(sides).map_or_else(GutterGeometry::default, |panes| {
                            let native =
                                sides.map(|s| (!self.display.align_changes).then_some(s.index()));
                            geometry::projected_bands(panes, rows, native, |index| {
                                let chunk = diff.chunks.get(index)?;
                                chunk.changed_on(outside).then_some(chunk.kind)
                            })
                        })
                    });
                if merge.gutters != gutters {
                    self.merge.as_mut().unwrap().gutters = gutters;
                    changed = true;
                }
            }
        } else if let Some((_, diff)) = &self.diff {
            let gutter = measure(Side::ALL).map_or_else(GutterGeometry::default, |panes| {
                let native = Side::ALL.map(|s| (!self.display.align_changes).then_some(s.index()));
                geometry::projected_bands(panes, rows, native, |index| {
                    diff.chunks.get(index).map(|c| c.kind)
                })
            });
            if self.gutter != gutter {
                self.gutter = gutter;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    #[cfg(windows)]
    pub(super) fn visual_arrow(
        &mut self,
        right: bool,
        extend: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<()> {
        let side = self.focused_editor(window, cx)?;
        self.alignment.multi_motion.handled = false;
        if self.pane(side).cursors.may_have_more {
            if geometry::composing(&self.pane(side).editor, window, cx) {
                return None;
            }
            return self.visual_multi_arrow(side, right, extend, window, cx);
        }
        if self.alignment.frames[side.index()]
            .borrow()
            .as_ref()
            .is_none_or(|f| f.bidi.is_empty())
        {
            return None;
        }
        let pane = self.pane(side);
        let editor = pane.editor.clone();
        if geometry::composing(&editor, window, cx) {
            return None;
        }
        let state = editor.read(cx);
        let range = state.selected_range();
        if !extend && !range.is_empty() {
            return None;
        }
        let head = state.cursor();
        let anchor = if state.is_selection_reversed() {
            range.end
        } else {
            range.start
        };
        let coords = self.pane_coordinates(side, self.projected_rows(cx)?);
        let destination = coords.read(state, window, |frame| {
            let n = native_caret_row(state, head, frame.wrapped);
            let row = frame.bidi.get(&n)?;
            let start = frame.fragment(n)?.bytes.start;
            row.step(head.checked_sub(start)?, right)
                .map(|next| start - row.source_start() + next)
        })??;
        let anchor = if extend { anchor } else { destination };
        editor.update(cx, |editor, cx| {
            editor.set_selected_range_with_direction(
                anchor.min(destination)..anchor.max(destination),
                destination < anchor,
                cx,
            )
        });
        self.reset_occurrences(Some(side));
        cx.notify();
        Some(())
    }

    pub(super) fn render_projected(
        &self,
        side: Side,
        p: Palette,
        native: AnyElement,
        rows: &Arc<Rows>,
        markup_input: Option<MarkupInput>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let top = self.projected_tops(rows, cx)[side.index()];
        let coords = self.pane_coordinates(side, rows.clone());
        let scrollbar = self.render_projected_scrollbar(coords.clone(), p);
        let editor = self.pane(side).editor.clone();
        let composition = self.pane(side).composition.clone();
        let viewport_owner = cx.weak_entity();
        let selection_owner = viewport_owner.clone();
        let pointer_owner = viewport_owner.clone();
        let revision = self.comparison_revision();
        let hit = coords.clone();
        let menu_hit = coords.clone();
        let hit_slot = coords.slot.clone();
        let measure = coords.clone();
        let measured_editor = editor.clone();
        let style = ViewportStyle {
            font: px(self.display.font_size as f32),
            fast: self
                .pane(side)
                .doc
                .as_ref()
                .is_some_and(crate::display_workspace::fast_view),
            line_numbers: self.display.line_numbers,
            tab_width: self.display.tab_width,
            whitespace: self.display.whitespace,
            active_line: self.display.active_line,
            palette: p,
        };
        let slot = coords.slot.clone();
        // Width can change during this layout pass, e.g. when docking the
        // difference list. Keep standard drawing and hit testing if the
        // projection cannot be laid out for the new geometry yet.
        let native = canvas(
            move |bounds, window, cx| {
                let mut native = native;
                native.layout_as_root(
                    size(bounds.size.width.into(), bounds.size.height.into()),
                    window,
                    cx,
                );
                native.prepaint_at(bounds.origin, window, cx);
                native
            },
            move |_, mut native, window, cx| {
                // The editor registers keyboard actions during paint. Clip its
                // pixels when the projection owns the visible text and gutter.
                let clip = slot.borrow().as_ref().map(|_| ContentMask {
                    bounds: Bounds::default(),
                });
                window.with_content_mask(clip, |window| native.paint(window, cx));
            },
        )
        .absolute()
        .inset_0();
        let hit_area = div()
            .id(("aligned-hit-area", side.index()))
            .size_full()
            .occlude()
            .cursor(CursorStyle::IBeam)
            .on_scroll(cx.listener(move |this, event: &ScrollEvent, window, cx| {
                this.queue_projected_wheel(side, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.begin_projected_pointer(&hit, event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_projected_pointer_menu(&menu_hit, event, window, cx);
                }),
            )
            .into_any_element();

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(native)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let snapshot = NativeSnapshot::capture(
                            top,
                            bounds,
                            measured_editor.read(cx),
                            &measure,
                            &style,
                            window,
                        );
                        let (Some(snapshot), Some(owner)) = (snapshot, viewport_owner.upgrade())
                        else {
                            measure.slot.borrow_mut().take();
                            return None;
                        };
                        let sources = decoration::Sources::read(
                            owner.read(cx),
                            side,
                            &snapshot.text,
                            revision,
                            cx,
                        );
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            layout_pane(snapshot, &measure, &style, sources, window, cx)
                        })
                    },
                    move |bounds, child, window, cx| {
                        if side == Side::Left {
                            pointer::register(pointer_owner.clone(), window);
                        }
                        let Some(contents) = child else {
                            return;
                        };
                        let state = editor.read(cx);
                        let focus = state.focus_handle(cx);
                        let is_focused = focus.is_focused(window);
                        let selection_focused = state.has_selection_focus(window, cx);
                        let text = state.text();
                        let to_utf16 = |b| text.byte_to_utf16_idx(b);
                        let selection = state.selected_range();
                        let mut selection = if selection.is_empty() {
                            Vec::new()
                        } else {
                            coords.rects(
                                to_utf16(selection.start)..to_utf16(selection.end),
                                state,
                                window,
                            )
                        };
                        let caret = to_utf16(state.cursor());
                        let mut caret = if is_focused {
                            coords.rects(caret..caret, state, window)
                        } else {
                            Vec::new()
                        };
                        let layers_current = coords
                            .read(state, window, |frame| {
                                if let Some(owner) = selection_owner.upgrade()
                                    && let Some(others) =
                                        owner.read(cx).pane(side).cursors.structure_others(state)
                                    && !others.is_empty()
                                {
                                    #[cfg(windows)]
                                    let multi = &owner.read(cx).alignment.multi_motion;
                                    #[cfg(windows)]
                                    if is_focused
                                        && let Some(rect) = multi.caret(side, frame, state.cursor())
                                    {
                                        caret.clear();
                                        caret.push(rect);
                                    }
                                    frame.append_secondary_selections(
                                        state,
                                        &others,
                                        &mut selection,
                                        &mut caret,
                                        is_focused,
                                        |frame, byte| {
                                            #[cfg(windows)]
                                            {
                                                multi.caret(side, frame, byte)
                                            }
                                            #[cfg(not(windows))]
                                            {
                                                let _ = (frame, byte);
                                                None
                                            }
                                        },
                                    );
                                }
                            })
                            .is_some();
                        window.with_content_mask(Some(ContentMask { bounds }), |window| {
                            if layers_current && let Some(frame) = coords.slot.borrow().as_ref() {
                                frame.paint.draw(window);
                            }
                            for rect in selection {
                                window.paint_quad(fill(
                                    rect,
                                    p.teal.opacity(if selection_focused { 0.28 } else { 0.15 }),
                                ));
                            }
                            if let VisibleContent::Rich(mut child) = contents {
                                child.paint(window, cx);
                            }
                            if layers_current && let Some(frame) = coords.slot.borrow().as_ref() {
                                for (line, origin) in &frame.numbers {
                                    let _ = line.paint(
                                        *origin,
                                        frame.view.line_height,
                                        TextAlign::Left,
                                        None,
                                        window,
                                        cx,
                                    );
                                }
                                window.with_content_mask(
                                    Some(ContentMask {
                                        bounds: frame.text_bounds,
                                    }),
                                    |window| {
                                        #[cfg(windows)]
                                        for row in frame.bidi.values() {
                                            row.draw(window);
                                        }
                                        for line in frame.shaped.values() {
                                            line.draw(window, cx);
                                        }
                                        if let Some(white) = &frame.whitespace {
                                            white.draw(window, cx);
                                        }
                                    },
                                );
                            }
                            for rect in caret {
                                window.paint_quad(fill(rect, p.teal));
                            }
                        });
                        // Registered after the original renderer for the same focus.
                        if focus.is_focused(window) {
                            window.handle_input(
                                &focus,
                                ProjectedInput::new(editor, coords, window, cx)
                                    .with_markup_input(markup_input)
                                    .with_composition_state(composition),
                                cx,
                            );
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(
                canvas(
                    move |bounds, window, cx| {
                        hit_slot.borrow().as_ref()?;
                        let mut area = hit_area;
                        area.layout_as_root(bounds.size.into(), window, cx);
                        area.prepaint_at(bounds.origin, window, cx);
                        Some(area)
                    },
                    |_, area, window, cx| {
                        if let Some(mut area) = area {
                            area.paint(window, cx);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(scrollbar)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        fmt::Write as _,
        fs,
        sync::Arc,
        time::{Duration, Instant},
    };

    use gpui_kit::{
        InputHandler, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels,
        Point, ScrollDelta, ScrollEvent, TestAppContext, VisualTestContext, point, px,
    };

    use super::{ProjectedCoordinates, ProjectedInput};
    use crate::{Side, geometry, ui, workspace_tests::Harness};

    fn activate_projection(h: &Harness, cx: &mut TestAppContext) {
        h.update(cx, |view, window, cx| {
            view.apply_display(
                ccmp_config::native::TextPreferences {
                    align_changes: true,
                    ..view.display
                },
                window,
                cx,
            );
        });
        cx.run_until_parked();
        h.frame(cx);
        h.frame(cx);
    }

    fn caret_point(h: &Harness, cx: &mut TestAppContext, side: Side, byte: usize) -> Point<Pixels> {
        h.update(cx, |view, window, cx| {
            let rows = view.projected_rows(cx).unwrap();
            let editor = view.pane(side).editor.read(cx);
            let index = editor.text().byte_to_utf16_idx(byte);
            let coord = view.pane_coordinates(side, rows);
            let at = coord.rects(index..index, editor, window)[0].center();
            assert_eq!(coord.index(at, editor, window), Some(index));
            at
        })
    }

    #[gpui_test_core::test]
    fn triple_click_selects_complete_lines_and_line_drags_in_both_views(cx: &mut TestAppContext) {
        let line = format!("起始 {}🧪目标", "自动折行 ".repeat(16));
        let source = format!("\u{feff}head\r\n\r{line}\nfirst\rTAIL");
        let normalized = format!("head\n\n{line}\nfirst\nTAIL");
        let other = format!("head\n右侧新增\n\n{line}\nfirst\nTAIL");
        let [cut, undo] = if cfg!(target_os = "macos") {
            ["cmd-x", "cmd-z"]
        } else {
            ["ctrl-x", "ctrl-z"]
        };
        for (aligned, wrap) in [(false, false), (true, false), (false, true), (true, true)] {
            let h = Harness::open(cx, source.as_bytes(), other.as_bytes());
            h.update(cx, |view, window, cx| {
                let mut display = view.display;
                display.align_changes = aligned;
                display.wrap = wrap;
                view.apply_display(display, window, cx);
            });
            h.frame(cx);
            h.frame(cx);
            h.update(cx, |view, _, cx| {
                assert_eq!(view.projected_rows(cx).is_some(), aligned)
            });
            let pos = |cx: &mut TestAppContext, byte| {
                if aligned {
                    caret_point(&h, cx, Side::Left, byte)
                } else {
                    h.update(cx, |view, _, cx| {
                        let editor = view.pane(Side::Left).editor.read(cx);
                        let caret = editor.range_to_bounds(&(byte..byte)).unwrap();
                        point(caret.left() + px(0.5), caret.center().y)
                    })
                }
            };
            // The last fragment is only horizontally visible when wrapping.
            let inside = if wrap {
                normalized.find("目标").unwrap()
            } else {
                "head\n\n起".len()
            };
            let hit = pos(cx, inside);
            let top = pos(cx, 1);
            let blank = pos(cx, "head\n".len());
            let following = pos(cx, normalized.find("first").unwrap() + 1);
            let last = pos(cx, normalized.find("TAIL").unwrap() + 1);
            let selected = |cx: &mut TestAppContext| {
                h.update(cx, |view, _, cx| {
                    let editor = view.pane(Side::Left).editor.read(cx);
                    (
                        editor.text().slice(editor.selected_range()).to_string(),
                        editor.is_selection_reversed(),
                    )
                })
            };
            let mut mouse = h.visual(cx);
            let mut gesture = |start, end, shift| {
                let modifiers = Modifiers {
                    shift,
                    ..Default::default()
                };
                mouse.simulate_event(MouseDownEvent {
                    button: MouseButton::Left,
                    position: start,
                    click_count: 3,
                    modifiers,
                    ..Default::default()
                });
                if start != end {
                    mouse.simulate_event(MouseMoveEvent {
                        pressed_button: Some(MouseButton::Left),
                        position: end,
                        modifiers,
                        ..Default::default()
                    });
                }
                mouse.simulate_event(MouseUpEvent {
                    button: MouseButton::Left,
                    position: end,
                    click_count: 3,
                    modifiers,
                });
            };
            gesture(hit, hit, false);
            assert_eq!(
                selected(cx),
                (format!("{line}\n"), false),
                "aligned={aligned} wrap={wrap}"
            );
            gesture(hit, following, false);
            assert_eq!(selected(cx), (format!("{line}\nfirst\n"), false));
            gesture(hit, top, false);
            assert_eq!(selected(cx), (format!("head\n\n{line}\n"), true));
            gesture(blank, blank, false);
            assert_eq!(selected(cx), ("\n".into(), false));
            gesture(last, last, false);
            assert_eq!(selected(cx), ("TAIL".into(), false));
            h.update(cx, |view, _, cx| {
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.set_selected_range_with_direction(0..inside, true, cx);
                });
            });
            h.frame(cx);
            gesture(hit, hit, true);
            assert_eq!(selected(cx), (format!("{line}\n"), false));

            h.press(cx, cut);
            h.assert_text(cx, Side::Left, "head\n\nfirst\nTAIL");
            let save = |cx: &mut TestAppContext| {
                h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
                h.frame(cx);
                fs::read(&h.paths[0]).unwrap()
            };
            assert_eq!(save(cx), "\u{feff}head\r\n\rfirst\rTAIL".as_bytes());
            h.press(cx, undo);
            h.assert_text(cx, Side::Left, &normalized);
            assert_eq!(save(cx), source.as_bytes());
        }
    }

    #[gpui_test_core::test]
    fn text_drag_moves_unicode_and_keeps_endings_in_both_presentations(cx: &mut TestAppContext) {
        use gpui_kit::{MouseDownEvent, MouseMoveEvent, MouseUpEvent};

        let original = "head\r\nfirst\r中🧪\nlast\rTAIL";
        let normalized = "head\nfirst\n中🧪\nlast\nTAIL";
        let wanted = "head\nlast\nfirst\n中🧪\nTAIL";
        let after_save = "head\r\nlast\rfirst\r中🧪\nTAIL";
        let [undo, redo] = if cfg!(target_os = "macos") {
            ["cmd-z", "cmd-shift-z"]
        } else {
            ["ctrl-z", "ctrl-y"]
        };
        for projected in [false, true] {
            let h = Harness::open(
                cx,
                original.as_bytes(),
                "head\nextra\nfirst\n中🧪\nlast\nTAIL".as_bytes(),
            );
            if projected {
                activate_projection(&h, cx);
            }
            let start = normalized.find("first").unwrap();
            let end = normalized.find("last").unwrap();
            let at = normalized.find("TAIL").unwrap();
            let selection = start..end;
            h.update(cx, |view, window, cx| {
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range_with_direction(selection.clone(), true, cx);
                });
            });
            h.frame(cx);
            let point = |cx: &mut TestAppContext, byte| {
                if projected {
                    caret_point(&h, cx, Side::Left, byte)
                } else {
                    h.update(cx, |view, _, cx| {
                        let caret = view
                            .pane(Side::Left)
                            .editor
                            .read(cx)
                            .range_to_bounds(&(byte..byte))
                            .unwrap();
                        point(caret.left() + px(0.5), caret.center().y)
                    })
                }
            };
            let from = point(cx, start + 2);
            let to = point(cx, at);
            let mut mouse = h.visual(cx);
            mouse.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position: from,
                click_count: 1,
                ..Default::default()
            });
            assert!(h.update(cx, |view, _, _| view.text_drag.is_some()));
            mouse.simulate_event(MouseMoveEvent {
                pressed_button: Some(MouseButton::Left),
                position: to,
                ..Default::default()
            });
            h.assert_text(cx, Side::Left, normalized);
            mouse.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position: to,
                ..Default::default()
            });
            h.frame(cx);
            h.assert_text(cx, Side::Left, wanted);
            h.update(cx, |view, _, cx| {
                let editor = view.pane(Side::Left).editor.read(cx);
                assert_eq!(editor.selected_range(), at - selection.len()..at);
                assert!(!editor.is_selection_reversed());
            });
            h.press(cx, undo);
            h.assert_text(cx, Side::Left, normalized);
            h.update(cx, |view, _, cx| {
                let editor = view.pane(Side::Left).editor.read(cx);
                assert_eq!(editor.selected_range(), selection);
                assert!(editor.is_selection_reversed());
            });
            h.press(cx, redo);
            h.assert_text(cx, Side::Left, wanted);
            h.press(
                cx,
                if cfg!(target_os = "macos") {
                    "cmd-s"
                } else {
                    "ctrl-s"
                },
            );
            h.frame(cx);
            assert_eq!(fs::read(&h.paths[0]).unwrap(), after_save.as_bytes());
        }
    }

    #[gpui_test_core::test]
    fn preview_only_publishes_while_enabled_and_keeps_the_published_diff(cx: &mut TestAppContext) {
        use crate::ui::DisplayCommand::AlignChanges;

        let h = Harness::open(cx, b"same\nafter\n", b"same\nadded\nafter\n");
        let comparison = h.update(cx, |view, window, cx| {
            let comparison = view.diff.as_ref().unwrap().1.clone();
            assert!(!view.alignment.planning && view.alignment.result.is_none());
            view.run_display_command(AlignChanges, window, cx);
            assert!(view.alignment.planning);
            assert!(!view.calculating);
            view.run_display_command(AlignChanges, window, cx);
            assert!(!view.display.align_changes);
            comparison
        });
        h.frame(cx);
        h.update(cx, |view, _, _| {
            assert!(!view.alignment.planning && view.alignment.result.is_none());
            assert!(std::sync::Arc::ptr_eq(
                &comparison,
                &view.diff.as_ref().unwrap().1
            ));
        });
        activate_projection(&h, cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.projected_rows(cx).unwrap().change(0), Some(1..2));
            assert!(view.alignment.measured_viewport(Side::Right).is_some());
            assert!(std::sync::Arc::ptr_eq(
                &comparison,
                &view.diff.as_ref().unwrap().1
            ));
            assert!(!view.has_unsaved(cx));
        });
    }

    #[gpui_test_core::test]
    fn ignored_blank_rows_align_at_their_own_positions_without_copy_arrows(
        cx: &mut TestAppContext,
    ) {
        let left = "开头\n前缀\nkeep\n左值\nshared\n\t \n后续\n末尾\n";
        let right = "开头\n\n前缀\nkeep\n右值\nshared\n后续\n末尾\n";
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            view.run_compare_command(ui::CompareCommand::IgnoreBlank, window, cx);
        });
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        activate_projection(&h, cx);
        let arrow = h.update(cx, |view, _, _| {
            let rows = view.alignment.result.as_ref().unwrap().1.as_ref().unwrap();
            assert_eq!(rows.change(0), Some(4..5));
            assert_eq!(rows.change(1), None);
            for (lane, expected) in [
                (
                    Side::Left,
                    [
                        Some(0),
                        None,
                        Some(1),
                        Some(2),
                        Some(3),
                        Some(4),
                        Some(5),
                        Some(6),
                    ],
                ),
                (
                    Side::Right,
                    [
                        Some(0),
                        Some(1),
                        Some(2),
                        Some(3),
                        Some(4),
                        Some(5),
                        None,
                        Some(6),
                    ],
                ),
            ] {
                let slot = view.alignment.frames[lane.index()].borrow();
                let frame = slot.as_ref().unwrap();
                for (row, logical) in expected.into_iter().enumerate() {
                    let fragment = frame.fragments.iter().find(|part| part.visual_row == row);
                    assert_eq!(
                        fragment.map(|part| part.logical_line),
                        logical,
                        "{lane:?} row {row}"
                    );
                }
                assert_eq!(frame.paint.lines.len(), 1);
                assert_eq!(
                    frame.paint.lines[0].area.top(),
                    frame.view.bounds.top() + frame.view.position(4)
                );
            }
            assert_eq!(view.gutter.bands.len(), 1);
            let band = view.gutter.bands[0];
            assert_eq!(band.index, 0);
            let gutter = view.test_gutter_bounds.get();
            gutter.origin
                + point(
                    ui::arrow_left(None, Side::Left) + px(12.),
                    band.arrow[0].unwrap() + px(12.),
                )
        });
        h.visual(cx).simulate_click(arrow, Modifiers::default());
        h.frame(cx);
        h.assert_text(cx, Side::Right, &right.replace("右值", "左值"));
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Right, right);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), left.as_bytes());
        assert_eq!(fs::read(&h.paths[1]).unwrap(), right.as_bytes());
    }

    #[gpui_test_core::test]
    fn fallback_wheel_keeps_its_new_position_when_alignment_returns(cx: &mut TestAppContext) {
        let prefix: String = (0..40).map(|i| format!("prefix {i}\n")).collect();
        let added: String = (0..56).map(|i| format!("inserted {i}\n")).collect();
        let suffix: String = (0..160).map(|i| format!("suffix {i}\n")).collect();
        let left = format!("{prefix}{suffix}");
        let right = format!("{prefix}{added}{suffix}");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        activate_projection(&h, cx);
        let old_top = h.update(cx, |view, _, _| {
            view.alignment.measured_viewport(Side::Left).unwrap().top
        });
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(Some(0..0), "草稿🧪 ", window, cx);
        });
        h.frame(cx);
        let (at, height) = h.update(cx, |view, _, cx| {
            assert!(view.calculating && view.projected_rows(cx).is_none());
            let editor = view.pane(Side::Left).editor.read(cx);
            (
                editor.input_bounds().center(),
                editor.line_height().unwrap(),
            )
        });
        h.visual(cx).simulate_event(ScrollEvent {
            position: at,
            delta: ScrollDelta::Pixels(point(px(0.), height * -80.)),
            ..Default::default()
        });
        h.frame(cx);
        let native_top = h.update(cx, |view, _, cx| {
            let offset = view.pane(Side::Left).editor.read(cx).scroll_offset().y;
            f64::from(-offset / height)
        });
        assert!(native_top > 40.);
        cx.executor().advance_clock(Duration::from_millis(80));
        for _ in 0..4 {
            h.frame(cx);
        }
        h.update(cx, |view, _, cx| {
            let rows = view.projected_rows(cx).unwrap();
            let expected = rows
                .visual(Side::Left.index(), native_top as usize)
                .unwrap() as f64
                + native_top.fract();
            let [left, right] =
                Side::ALL.map(|side| view.alignment.measured_viewport(side).unwrap().top);
            assert_eq!(left, right);
            assert!(
                (left - expected).abs() < 0.05 && left > old_top + 40.,
                "old {old_top}, current {left}, expected {expected}"
            );
            assert!(view.has_unsaved(cx));
        });
        h.assert_text(cx, Side::Left, &format!("草稿🧪 {left}"));
        assert_eq!(fs::read(&h.paths[0]).unwrap(), left.as_bytes());
    }

    #[gpui_test_core::test]
    fn jumping_to_a_long_insertion_shows_its_start_even_on_the_missing_side(
        cx: &mut TestAppContext,
    ) {
        let prefix: String = (0..80).map(|i| format!("prefix {i}\n")).collect();
        let added: String = (0..96).map(|i| format!("inserted {i}\n")).collect();
        let suffix: String = (0..80).map(|i| format!("suffix {i}\n")).collect();
        let left = format!("{prefix}{suffix}");
        let right = format!("{prefix}{added}{suffix}");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        activate_projection(&h, cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.active, Side::Left);
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range_with_direction(2..5, true, cx);
            });
            view.jump_to_change(0, window, cx);
        });
        h.frame(cx);
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            let rows = view.projected_rows(cx).unwrap();
            let change = rows.change(0).unwrap();
            assert_eq!(change, 80..176);
            for side in Side::ALL {
                let viewport = view.alignment.measured_viewport(side).unwrap();
                assert_eq!(viewport.top, 78.);
                assert!(viewport.visible().contains(&change.start));
                assert!(!viewport.visible().contains(&change.end));
            }
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(editor.selected_range(), 2..5);
            assert!(editor.is_selection_reversed());
            assert_eq!(view.gutter.bands[0].index, 0);
            assert!(!view.has_unsaved(cx));
        });
    }

    fn assert_projected_marks(
        h: &Harness,
        cx: &mut TestAppContext,
        side: Side,
        ranges: &[std::ops::Range<usize>],
    ) {
        h.update(cx, |view, window, cx| {
            let state = view.pane(side).editor.read(cx);
            let coordinates = view.pane_coordinates(side, view.projected_rows(cx).unwrap());
            let scene = window.painted_quads();
            let scale = window.scale_factor();
            let color = ui::Palette::current(cx).teal;
            let painted = |area: gpui_kit::Bounds<Pixels>, background: gpui_kit::Background| {
                let bounds = area.scale(scale);
                // GPUI snaps every quad edge to the nearest device pixel.
                let close = |actual: gpui_kit::ScaledPixels, expected: gpui_kit::ScaledPixels| {
                    (f64::from(actual) - f64::from(expected)).abs() <= 0.51
                };
                assert!(
                    scene.iter().any(|quad| quad.background == background
                        && close(quad.bounds.left(), bounds.left())
                        && close(quad.bounds.top(), bounds.top())
                        && close(quad.bounds.right(), bounds.right())
                        && close(quad.bounds.bottom(), bounds.bottom())),
                    "missing selection mark at {bounds:?}"
                );
            };
            coordinates
                .read(state, window, |frame| {
                    for range in ranges {
                        if !range.is_empty() {
                            let from = state.text().byte_to_utf16_idx(range.start);
                            let to = state.text().byte_to_utf16_idx(range.end);
                            for area in frame.rects(state, from..to) {
                                painted(area, color.opacity(0.28).into());
                            }
                        }
                        painted(frame.caret_rect(state, range.end).unwrap(), color.into());
                    }
                })
                .unwrap();
        });
    }

    #[gpui_test_core::test]
    fn vertical_extra_caret_crosses_soft_wraps_and_alignment_gaps(cx: &mut TestAppContext) {
        let long = "abcdefgh ".repeat(13);
        let left = format!("{long}\nnext");
        let right = format!("{long}\ninserted\nnext");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.resize(cx, 620., 600.);
        h.update(cx, |v, window, cx| {
            v.apply_display(
                ccmp_config::native::TextPreferences {
                    wrap: true,
                    align_changes: true,
                    ..v.display
                },
                window,
                cx,
            );
            v.pane(Side::Left).editor.update(cx, |state, cx| {
                state.focus(window, cx);
                state.set_selected_range(1..1, cx);
            });
        });
        for _ in 0..5 {
            h.frame(cx);
        }
        h.update(cx, |v, _, cx| {
            let e = v.pane(Side::Left).editor.read(cx);
            assert!(e.display_map().display_row_count() > 2);
            assert!(v.projected_rows(cx).unwrap().has_padding());
        });
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-alt-down"
            } else {
                "ctrl-alt-down"
            },
        );
        h.frame(cx);
        let next = long.len() + 2;
        h.update(cx, |v, _, cx| {
            assert_eq!(v.pane(Side::Left).editor.read(cx).cursor(), next)
        });
        assert_projected_marks(&h, cx, Side::Left, &[1..1, next..next]);
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(None, "!", window, cx)
        });
        h.assert_text(cx, Side::Left, &format!("a!{}\nn!ext", &long[1..]));
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, &left);
    }

    #[gpui_test_core::test]
    fn projected_alt_click_keeps_secondary_carets_current_after_movement(cx: &mut TestAppContext) {
        let left = "first\n甲🧪 name\nlast\n";
        let right = "first\ninserted\nmore\n甲🧪 name\nlast\n";
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        activate_projection(&h, cx);
        let mut visual = h.visual(cx);
        let primary = caret_point(&h, cx, Side::Left, 0);
        visual.simulate_click(primary, Modifiers::default());
        h.frame(cx);
        let extra = left.find(" name").unwrap();
        let at = caret_point(&h, cx, Side::Left, extra);
        let alt = Modifiers {
            alt: true,
            ..Default::default()
        };
        visual.simulate_click(at, alt);
        h.frame(cx);
        visual.simulate_click(at, alt); // Duplicate Alt-click doesn't create another edit target.
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            let pane = view.pane(Side::Left);
            assert_eq!(
                pane.cursors.projected_others(pane.editor.read(cx)),
                Some(&[extra..extra][..])
            );
        });
        assert_projected_marks(&h, cx, Side::Left, &[0..0, extra..extra]);

        // This moves the secondary caret but leaves the primary at byte zero.
        // An active-selection-only check would erroneously keep the old mark.
        h.press(cx, "left");
        h.frame(cx);
        #[cfg(windows)]
        {
            let before_emoji = left.find('🧪').unwrap();
            assert_projected_marks(&h, cx, Side::Left, &[0..0, before_emoji..before_emoji]);
            h.press(cx, "shift-right");
            h.frame(cx);
            assert_projected_marks(&h, cx, Side::Left, &[0..1, before_emoji..extra]);
            h.press(cx, "left");
            h.frame(cx);
        }
        #[cfg(not(windows))]
        h.update(cx, |view, _, cx| {
            assert_eq!(view.pane(Side::Left).editor.read(cx).cursor(), 0);
            assert!(view.projected_rows(cx).is_none());
            assert!(view.alignment.measured_viewport(Side::Left).is_none());
        });
        h.press(cx, "escape");
        h.frame(cx);
        assert_projected_marks(&h, cx, Side::Left, &[0..0]);
        h.assert_text(cx, Side::Left, left);
        h.assert_text(cx, Side::Right, right);
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn plain_occurrence_carets_survive_movement_and_switching_to_aligned_view(
        cx: &mut TestAppContext,
    ) {
        let left = "word甲\nword👩‍💻";
        let h = Harness::open(cx, left.as_bytes(), b"inserted\nword\nend");
        h.update(cx, |v, window, cx| {
            assert!(v.projected_rows(cx).is_none());
            v.pane(Side::Left).editor.update(cx, |state, cx| {
                state.focus(window, cx);
                state.set_selected_range(0..4, cx);
            });
        });
        h.press(cx, "ctrl-d");
        h.press(cx, "right");
        h.press(cx, "shift-right");
        activate_projection(&h, cx);
        let second = left.find("👩‍💻").unwrap();
        assert_projected_marks(&h, cx, Side::Left, &[4..7, second..left.len()]);
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(None, "!", window, cx);
        });
        h.assert_text(cx, Side::Left, "word!\nword!");
        h.press(cx, "ctrl-z");
        h.assert_text(cx, Side::Left, left);
    }

    #[gpui_test_core::test]
    fn projected_occurrences_draw_real_ranges_and_undo_keeps_the_native_selection_set(
        cx: &mut TestAppContext,
    ) {
        let left = "word\n甲🧪 word\nend word\n";
        let right = "word\nnew\nlines\n甲🧪 word\nend word\n";
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        activate_projection(&h, cx);
        let ranges: Vec<_> = left
            .match_indices("word")
            .map(|(at, word)| at..at + word.len())
            .collect();
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |state, cx| {
                state.set_selected_range(ranges[0].clone(), cx);
                state.focus(window, cx);
            });
        });
        let prefix = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        h.press(cx, &format!("{prefix}-d"));
        h.frame(cx);
        assert_projected_marks(&h, cx, Side::Left, &ranges[..2]);
        h.press(cx, &format!("{prefix}-shift-l"));
        h.frame(cx);
        assert_projected_marks(&h, cx, Side::Left, &ranges);
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(None, "替换", window, cx);
        });
        h.assert_text(cx, Side::Left, "替换\n甲🧪 替换\nend 替换\n");
        h.press(cx, &format!("{prefix}-z"));
        h.assert_text(cx, Side::Left, left);
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert!(view.diff.is_some());
            assert!(view.projected_rows(cx).is_none());
        });
        // Ask the native editor, not our display cache, which selections Undo restored.
        h.press(cx, &format!("{prefix}-c"));
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().as_deref(),
            Some("word\nword\nword")
        );
        h.press(cx, "escape");
        h.frame(cx);
        assert_projected_marks(&h, cx, Side::Left, &ranges[..1]);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), left.as_bytes());
        assert_eq!(fs::read(&h.paths[1]).unwrap(), right.as_bytes());
    }

    #[gpui_test_core::test]
    fn projected_context_menu_uses_the_visible_text_and_keeps_paste_undoable(
        cx: &mut TestAppContext,
    ) {
        let code = "fn 甲🧪target() {}\n";
        let left = format!("header\n{code}tail\n");
        let right = format!("header\ninserted\nmore\n{code}tail\n");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        activate_projection(&h, cx);
        let mut visual = h.visual(cx);
        let start = left.find('甲').unwrap();
        let inside = start + '甲'.len_utf8();
        let end = inside + '🧪'.len_utf8();
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.update(cx, |state, cx| {
                state.set_selected_range_with_direction(start..end, true, cx);
            });
        });
        h.frame(cx);
        let gap = h.update(cx, |view, _, cx| {
            let rows = view.projected_rows(cx).unwrap();
            let frame = view.alignment.measured_viewport(Side::Left).unwrap();
            assert!(rows.logical(Side::Left.index(), 1).is_none());
            point(
                frame.bounds.left() + px(72.),
                frame.bounds.top() + frame.position(1) + frame.line_height / 2.,
            )
        });
        let click_right = |visual: &mut VisualTestContext, position| {
            visual.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
            visual.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
        };
        click_right(&mut visual, gap);
        h.update(cx, |view, _, cx| {
            assert!(view.editor_menu.is_none());
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                start..end
            );
        });
        let obsolete = caret_point(&h, cx, Side::Left, inside);
        h.update(cx, |view, _, _| view.alignment.invalidate_frames());
        click_right(&mut visual, obsolete);
        h.update(cx, |view, _, _| assert!(view.editor_menu.is_none()));
        h.frame(cx);
        let at = caret_point(&h, cx, Side::Left, inside);
        click_right(&mut visual, at);
        h.update(cx, |view, window, cx| {
            assert!(view.editor_menu.is_some());
            let editor = view.pane(Side::Left).editor.read(cx);
            assert_eq!(editor.selected_range(), start..end);
            assert!(editor.is_selection_reversed());
            assert!(editor.has_selection_focus(window, cx));
        });
        h.press(cx, "down down enter");
        assert_eq!(
            visual.read_from_clipboard().unwrap().text().as_deref(),
            Some("甲🧪")
        );
        h.frame(cx);
        let position = right.find("target").unwrap();
        let at = caret_point(&h, cx, Side::Right, position);
        click_right(&mut visual, at);
        h.update(cx, |view, _, cx| {
            assert!(view.editor_menu.is_some());
            assert_eq!(view.active, Side::Right);
            assert_eq!(
                view.pane(Side::Right).editor.read(cx).selected_range(),
                position..position
            );
        });
        visual.write_to_clipboard(gpui_kit::ClipboardItem::new_string("新\r\n行\r文".into()));
        h.press(cx, "down down down enter"); // Cut, Copy and Paste are available at a caret.
        let edited = format!("{}新\n行\n文{}", &right[..position], &right[position..]);
        h.assert_text(cx, Side::Right, &edited);
        h.assert_text(cx, Side::Left, &left);
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Right, &right);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), left.as_bytes());
        assert_eq!(fs::read(&h.paths[1]).unwrap(), right.as_bytes());
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn wrapped_bidi_visual_arrow_crosses_a_soft_break_without_changing_the_anchor(
        cx: &mut TestAppContext,
    ) {
        let left = format!("head\n{}אבגד\ntail", "אבגד ".repeat(16));
        let right = format!("added\n{left}");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.resize(cx, 620., 600.);
        h.update(cx, |view, window, cx| {
            view.apply_display(
                ccmp_config::native::TextPreferences {
                    wrap: true,
                    ..view.display
                },
                window,
                cx,
            )
        });
        activate_projection(&h, cx);
        for _ in 0..4 {
            h.frame(cx);
        }
        let cut = h.update(cx, |view, _, _| {
            let slot = view.alignment.frames[Side::Left.index()].borrow();
            let frame = slot.as_ref().unwrap();
            frame
                .fragments
                .iter()
                .find(|p| p.logical_line == 1 && !p.first)
                .unwrap()
                .bytes
                .start
        });
        let start = cut + left[cut..].chars().next().unwrap().len_utf8();
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left).editor.update(cx, |e, cx| {
                e.focus(window, cx);
                e.set_selected_range(start..start, cx);
            })
        });
        for expected in [
            cut,
            cut - left[..cut].chars().next_back().unwrap().len_utf8(),
        ] {
            h.press(cx, "shift-right");
            h.frame(cx);
            h.update(cx, |view, _, cx| {
                let editor = view.pane(Side::Left).editor.read(cx);
                assert_eq!(editor.cursor(), expected);
                assert_eq!(editor.selected_range(), expected..start);
                let slot = view.alignment.frames[Side::Left.index()].borrow();
                let frame = slot.as_ref().unwrap();
                let caret = frame.caret_rect(editor, expected).unwrap();
                let next = frame
                    .fragments
                    .iter()
                    .find(|p| p.bytes.contains(&expected))
                    .unwrap();
                assert_eq!(frame.view.row_at(caret.center().y), next.visual_row);
            });
        }
        h.assert_text(cx, Side::Left, &left);
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn wrapped_bidi_fragments_use_native_breaks_and_preserve_document_offsets(
        cx: &mut TestAppContext,
    ) {
        let line = format!("    {} tail", "abc שלום 123 سَ 👩‍💻 ".repeat(7));
        let left = format!("header\n{line}\nend");
        let right = format!("header\ninserted\n{line}\nend");
        let encoded = |text: &str| format!("\u{feff}{}", text.replace('\n', "\r\n")).into_bytes();
        let h = Harness::open(cx, &encoded(&left), right.as_bytes());
        h.resize(cx, 620., 600.);
        h.update(cx, |view, window, cx| {
            view.apply_display(
                ccmp_config::native::TextPreferences {
                    wrap: true,
                    ..view.display
                },
                window,
                cx,
            )
        });
        for (align, width) in [(false, 620.), (true, 800.)] {
            h.update(cx, |view, window, cx| {
                view.apply_display(
                    ccmp_config::native::TextPreferences {
                        align_changes: align,
                        ..view.display
                    },
                    window,
                    cx,
                )
            });
            h.resize(cx, width, 600.);
            for _ in 0..5 {
                h.frame(cx);
            }
            let (byte, click) = h.update(cx, |view, window, cx| {
                let rows = view.projected_rows(cx).unwrap();
                let coord = view.pane_coordinates(Side::Left, rows);
                let state = view.pane(Side::Left).editor.read(cx);
                coord
                    .read(state, window, |frame| {
                        let parts: Vec<_> = frame
                            .fragments
                            .iter()
                            .filter(|p| p.logical_line == 1)
                            .collect();
                        assert!(parts.len() > 2);
                        let mut clicked = None;
                        for part in &parts {
                            let row = frame.bidi.get(&part.native_row).expect("wrapped bidi row");
                            assert!(row.has_ink(), "wrapped row {} missing ink", part.native_row);
                            assert_eq!(
                                row.source_start(),
                                part.bytes.start - left.find(&line).unwrap()
                            );
                            if !part.first
                                && let Some(i) = row.text().find("שלום")
                            {
                                let local = i + "של".len();
                                let at = row.position(local);
                                let click = point(at.x - px(0.2), at.y + px(5.));
                                assert_eq!(
                                    frame.text_hit(Side::Left, click).unwrap().byte,
                                    part.bytes.start + local
                                );
                                clicked = Some((part.bytes.start + local, click));
                            }
                        }
                        let mut rects = Vec::new();
                        frame.append_range(
                            parts[0].bytes.start..parts.last().unwrap().bytes.end,
                            &mut rects,
                        );
                        assert!(rects.len() > parts.len());
                        clicked.unwrap()
                    })
                    .unwrap()
            });
            h.visual(cx).simulate_click(click, Modifiers::default());
            h.press(cx, "shift-right");
            h.update(cx, |view, _, cx| {
                let state = view.pane(Side::Left).editor.read(cx);
                assert_eq!(state.cursor(), byte - "ל".len());
                assert_eq!(state.selected_range(), byte - "ל".len()..byte);
            });
        }
        let selected = h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.read(cx).selected_range()
        });
        assert_eq!(&left[selected.clone()], "ל");
        let mut edited = left.clone();
        edited.replace_range(selected, "");
        h.press(cx, "ctrl-x");
        h.assert_text(cx, Side::Left, &edited);
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            std::fs::read(&h.paths[0]).unwrap()
        };
        assert_eq!(save(cx), encoded(&edited));
        h.press(cx, "ctrl-z");
        h.assert_text(cx, Side::Left, &left);
        assert_eq!(save(cx), encoded(&left));
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn projected_bidi_click_retains_the_run_for_the_next_arrow(cx: &mut TestAppContext) {
        let doc = "let שלום = x;";
        let h = Harness::open(cx, doc.as_bytes(), format!("inserted\n{doc}").as_bytes());
        activate_projection(&h, cx);
        let mut visual = h.visual(cx);
        for (range, next) in [(3..4, 7), (4..6, 9)] {
            let at = h.update(cx, |view, window, cx| {
                let rows = view.projected_rows(cx).unwrap();
                let coord = view.pane_coordinates(Side::Left, rows);
                let editor = view.pane(Side::Left).editor.read(cx);
                coord
                    .read(editor, window, |frame| {
                        let part = frame.fragment(0).unwrap();
                        let area = frame.text_geometry(part).unwrap().rect(range);
                        point(area.right() - px(0.2), area.center().y)
                    })
                    .unwrap()
            });
            visual.simulate_mouse_down(at, MouseButton::Left, Modifiers::default());
            visual.simulate_mouse_up(at, MouseButton::Left, Modifiers::default());
            h.update(cx, |view, _, cx| {
                assert_eq!(view.pane(Side::Left).editor.read(cx).cursor(), 4)
            });
            h.press(cx, "right");
            h.update(cx, |view, _, cx| {
                let editor = view.pane(Side::Left).editor.read(cx);
                assert_eq!(editor.text().byte_to_utf16_idx(editor.cursor()), next);
            });
        }
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn bidi_secondary_reversed_selections_edit_visible_and_offscreen_text_atomically(
        cx: &mut TestAppContext,
    ) {
        use crate::structure::Selection;
        let doc = format!(
            "let שלום = x; let שלום = y;\n{}let שלום = z;",
            "code\n".repeat(80)
        );
        let encoded = |s: &str| format!("\u{feff}{}", s.replace('\n', "\r\n")).into_bytes();
        let h = Harness::open(cx, &encoded(&doc), &encoded(&doc));
        let heads: Vec<_> = doc
            .match_indices("של")
            .map(|(n, token)| n + token.len())
            .collect();
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
            view.install_editor_selections(
                Side::Left,
                Selection::forward(heads[0]..heads[0]),
                Some(
                    heads[1..]
                        .iter()
                        .map(|&n| Selection::forward(n..n))
                        .collect(),
                ),
                cx,
            );
        });
        h.press(cx, "shift-right");
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let pane = view.pane(Side::Left);
            let e = pane.editor.read(cx);
            assert_eq!(e.selected_range(), heads[0] - 2..heads[0]);
            assert!(e.is_selection_reversed());
            let others = pane.cursors.structure_others(e).unwrap();
            for (selection, &anchor) in others.iter().zip(&heads[1..]) {
                assert_eq!(
                    *selection,
                    Selection {
                        anchor,
                        head: anchor - 2
                    }
                );
            }
            assert_eq!(others.len(), 2);
            let slot = view.alignment.frames[Side::Left.index()].borrow();
            let frame = slot.as_ref().unwrap();
            let rect = view
                .alignment
                .multi_motion
                .caret(Side::Left, frame, heads[1] - 2)
                .unwrap();
            let expected = rect.scale(window.scale_factor());
            let color: gpui_kit::Background = ui::Palette::current(cx).teal.into();
            assert!(window.painted_quads().iter().any(|q| q.background == color
                && (f64::from(q.bounds.left()) - f64::from(expected.left())).abs() <= 0.51
                && (f64::from(q.bounds.top()) - f64::from(expected.top())).abs() <= 0.51));
            assert!(
                view.alignment
                    .multi_motion
                    .caret(Side::Left, frame, heads[2] - 2)
                    .is_none()
            );
        });
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(None, "新", window, cx)
        });
        let edited = doc.replace("של", "ש新");
        h.assert_text(cx, Side::Left, &edited);
        let save = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| assert!(view.save_all(window, cx)));
            h.frame(cx);
            std::fs::read(&h.paths[0]).unwrap()
        };
        assert_eq!(save(cx), encoded(&edited));
        h.press(cx, "ctrl-z");
        h.assert_text(cx, Side::Left, &doc);
        assert_eq!(save(cx), encoded(&doc));
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn bidi_multiple_cursors_keep_visual_direction_and_selection_anchors(cx: &mut TestAppContext) {
        use crate::structure::Selection;
        let doc = "let שלום = x;\n甲👩‍💻zabcdef\nlet שלום = y;";
        let h = Harness::open(cx, doc.as_bytes(), doc.as_bytes());
        let chinese = doc.find('甲').unwrap();
        let last = doc.rfind("let").unwrap();
        let anchors = [0, chinese, last];
        h.update(cx, |view, window, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |e, cx| e.focus(window, cx));
            view.install_editor_selections(
                Side::Left,
                Selection::forward(0..0),
                Some(
                    anchors[1..]
                        .iter()
                        .map(|&i| Selection::forward(i..i))
                        .collect(),
                ),
                cx,
            );
        });
        for _ in 0..5 {
            h.press(cx, "shift-right");
        }
        h.update(cx, |view, _, cx| {
            let pane = view.pane(Side::Left);
            let e = pane.editor.read(cx);
            let head = e.text().utf16_to_byte_idx(7);
            assert_eq!(e.cursor(), head);
            assert_eq!(e.selected_range(), 0..head);
            let others = pane
                .cursors
                .structure_others(e)
                .expect("secondary directions retained");
            assert!(
                others
                    .iter()
                    .any(|s| s.anchor == chinese && &doc[chinese..s.head] == "甲👩‍💻zab")
            );

            assert!(
                others
                    .iter()
                    .any(|s| s.anchor == last && s.head == last + head)
            );
        });
        for key in ["ctrl-s", "f5"] {
            h.press(cx, key);
            h.update(cx, |view, _, cx| {
                let pane = view.pane(Side::Left);
                let others = pane.cursors.structure_others(pane.editor.read(cx)).unwrap();
                assert_eq!(others.len(), 2, "lost secondary selections after {key}");
            });
        }
        h.press(cx, "left");
        h.update(cx, |view, _, cx| {
            let pane = view.pane(Side::Left);
            let e = pane.editor.read(cx);
            assert_eq!(e.selected_range(), 0..0);
            assert!(
                pane.cursors
                    .structure_others(e)
                    .unwrap()
                    .iter()
                    .all(|s| s.anchor == s.head)
            );
        });
        h.assert_text(cx, Side::Left, doc);
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn independent_bidi_scroll_maps_corresponding_rows_without_drawing_spacers(
        cx: &mut TestAppContext,
    ) {
        let prefix = "אבג 123\n".repeat(16);
        let extra = "inserted\n".repeat(31);
        let tail: String = (0..240).map(|i| format!("tail {i}\n")).collect();
        let h = Harness::open(
            cx,
            format!("{prefix}{tail}").as_bytes(),
            format!("{prefix}{extra}{tail}").as_bytes(),
        );
        for _ in 0..4 {
            h.frame(cx);
        }
        let (position, height) = h.update(cx, |view, _, cx| {
            assert!(view.sync_scroll() && !view.display.align_changes);
            assert!(view.projected_rows(cx).unwrap().independent);
            let v = view.alignment.measured_viewport(Side::Left).unwrap();
            (v.bounds.center(), v.line_height)
        });
        h.visual(cx).simulate_event(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.), height * -60.5)),
            ..Default::default()
        });
        for _ in 0..3 {
            h.frame(cx);
        }
        h.update(cx, |view, _, _| {
            let tops = Side::ALL.map(|side| {
                let slot = view.alignment.frames[side.index()].borrow();
                let frame = slot.as_ref().unwrap();
                assert!(
                    frame
                        .fragments
                        .iter()
                        .all(|part| part.native_row == part.visual_row)
                );
                frame.view.top
            });
            assert!(tops[0] > 16.);
            assert!((tops[1] - tops[0] - 31.).abs() < 0.05, "{tops:?}");
        });
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn bidi_ordinary_wrapping_keeps_each_panes_natural_height(cx: &mut TestAppContext) {
        let long = "אבג hello 123 ".repeat(12);
        for (other, equal) in [(long.as_str(), true), ("short", false)] {
            let h = Harness::open(cx, long.as_bytes(), other.as_bytes());
            h.resize(cx, 620., 600.);
            h.update(cx, |view, window, cx| {
                view.apply_display(
                    ccmp_config::native::TextPreferences {
                        wrap: true,
                        align_changes: false,
                        ..view.display
                    },
                    window,
                    cx,
                )
            });
            for _ in 0..5 {
                h.frame(cx);
            }
            h.update(cx, |view, _, cx| {
                let left = view
                    .pane(Side::Left)
                    .editor
                    .read(cx)
                    .display_map()
                    .display_row_count();
                let right = view
                    .pane(Side::Right)
                    .editor
                    .read(cx)
                    .display_map()
                    .display_row_count();
                assert!(left > 1);
                assert_eq!(left == right, equal);
                assert!(view.projected_rows(cx).is_some());
                {
                    let slot = view.alignment.frames[Side::Left.index()].borrow();
                    let frame = slot.as_ref().unwrap();
                    assert!(frame.bidi.len() > 1);
                    assert_eq!(frame.rows.display_len(0), left);
                    assert_eq!(frame.rows.display_len(1), right);
                }
            });
        }
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn bidi_layout_tracks_edits_and_undo_in_an_unaligned_pair(cx: &mut TestAppContext) {
        let h = Harness::open(cx, b"abc", b"abc");
        let wait = |cx: &mut TestAppContext| {
            cx.executor().advance_clock(Duration::from_millis(80));
            cx.run_until_parked();
            h.frame(cx);
        };
        h.input(cx, Side::Left, |input, window, cx| {
            input.replace_text_in_range(Some(1..1), "אב", window, cx)
        });
        wait(cx);
        h.update(cx, |view, window, cx| {
            assert_eq!(view.pane(Side::Left).bidi_byte, Some(1));
            assert!(view.projected_rows(cx).is_some());
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.focus(window, cx));
        });
        h.press(cx, "ctrl-z");
        wait(cx);
        h.assert_text(cx, Side::Left, "abc");
        h.update(cx, |view, _, cx| {
            assert_eq!(view.pane(Side::Left).bidi_byte, None);
            assert!(view.projected_rows(cx).is_none());
        });
        h.press(cx, "ctrl-y");
        wait(cx);
        h.assert_text(cx, Side::Left, "aאבbc");
        h.update(cx, |view, _, cx| assert!(view.projected_rows(cx).is_some()));
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn bidi_three_way_result_keeps_equal_rows_and_readonly_sources(cx: &mut TestAppContext) {
        let h = Harness::open_merge(cx, [b"left", "let שלום".as_bytes(), b"right"]);
        for aligned in [false, true] {
            h.update(cx, |view, window, cx| {
                view.apply_display(
                    ccmp_config::native::TextPreferences {
                        align_changes: aligned,
                        ..view.display
                    },
                    window,
                    cx,
                )
            });
            for _ in 0..3 {
                h.frame(cx);
            }
            h.update(cx, |view, window, cx| {
                let rows = view.projected_rows(cx).unwrap();
                assert!(!rows.has_padding());
                let result = view
                    .sides()
                    .iter()
                    .copied()
                    .find(|&s| !view.pane(s).readonly())
                    .unwrap();
                let editor = view.pane(result).editor.read(cx);
                assert_eq!(editor.text().to_string(), "let שלום");
                view.pane_coordinates(result, rows)
                    .read(editor, window, |frame| assert!(frame.bidi.contains_key(&0)))
                    .unwrap();
                assert_eq!(
                    view.sides()
                        .iter()
                        .filter(|&&s| view.pane(s).readonly())
                        .count(),
                    2
                );
            });
        }
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn bidi_comparison_without_padding_routes_only_directional_documents(cx: &mut TestAppContext) {
        let text = "let שלום = x;";
        let h = Harness::open(cx, text.as_bytes(), b"let name = x;");
        let assert_row = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                let rows = view
                    .projected_rows(cx)
                    .expect("directional geometry for equal line counts");
                assert!(!rows.has_padding());
                assert_eq!(rows.change(0), Some(0..1));
                let editor = view.pane(Side::Left).editor.read(cx);
                let coords = view.pane_coordinates(Side::Left, rows);
                coords
                    .read(editor, window, |frame| assert!(frame.bidi.contains_key(&0)))
                    .unwrap();
            })
        };
        for align in [false, true] {
            h.update(cx, |view, window, cx| {
                view.apply_display(
                    ccmp_config::native::TextPreferences {
                        align_changes: align,
                        ..view.display
                    },
                    window,
                    cx,
                )
            });
            for _ in 0..3 {
                h.frame(cx);
            }
            assert_row(cx);
            h.update(cx, |view, window, cx| {
                view.pane(Side::Left).editor.update(cx, |e, cx| {
                    e.focus(window, cx);
                    e.set_selected_range(0..0, cx);
                })
            });
            h.press(cx, "right right right right right");
            h.update(cx, |view, _, cx| {
                let e = view.pane(Side::Left).editor.read(cx);
                assert_eq!(e.text().byte_to_utf16_idx(e.cursor()), 7);
            });
        }
        let plain = Harness::open(cx, b"left", b"right");
        activate_projection(&plain, cx);
        plain.update(cx, |view, _, cx| assert!(view.projected_rows(cx).is_none()));
        let gaps = Harness::open(cx, text.as_bytes(), format!("extra\n{text}").as_bytes());
        for _ in 0..3 {
            gaps.frame(cx);
        }
        gaps.update(cx, |view, _, cx| {
            assert!(!view.display.align_changes);
            let rows = view.projected_rows(cx).unwrap();
            assert!(rows.independent);
            for (side, line) in [(Side::Left, 0), (Side::Right, 1)] {
                let slot = view.alignment.frames[side.index()].borrow();
                let frame = slot.as_ref().unwrap();
                assert!(frame.bidi.contains_key(&line));
                assert_eq!(frame.fragments[0].logical_line, 0);
            }
        });
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn projected_bidi_arrows_match_codemirror_key_by_key(cx: &mut TestAppContext) {
        let fixtures: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/editor-bidi.json")).unwrap();
        for fixture in fixtures.as_array().unwrap() {
            let doc = fixture["doc"].as_str().unwrap();
            let right = format!("inserted\n{doc}");
            let h = Harness::open(cx, doc.as_bytes(), right.as_bytes());
            activate_projection(&h, cx);
            for (direction, key, extend) in [
                ("right", "right", false),
                ("left", "left", false),
                ("right", "shift-right", true),
                ("left", "shift-left", true),
            ] {
                let anchor = if direction == "right" { 0 } else { doc.len() };
                h.update(cx, |view, window, cx| {
                    view.pane(Side::Left).editor.update(cx, |editor, cx| {
                        editor.focus(window, cx);
                        editor.set_selected_range(anchor..anchor, cx);
                    });
                });
                for expected in fixture[direction].as_array().unwrap().iter().skip(1) {
                    h.press(cx, key);
                    h.update(cx, |view, _, cx| {
                        let editor = view.pane(Side::Left).editor.read(cx);
                        let offset = editor
                            .text()
                            .utf16_to_byte_idx(expected[0].as_u64().unwrap() as usize);
                        assert_eq!(
                            editor.cursor(),
                            offset,
                            "{} {key} {expected}",
                            fixture["name"]
                        );
                        let fixed = if extend { anchor } else { offset };
                        assert_eq!(
                            editor.selected_range(),
                            fixed.min(offset)..fixed.max(offset)
                        );
                    });
                }
            }
            h.assert_text(cx, Side::Left, doc);
        }
    }

    #[cfg(windows)]
    #[gpui_test_core::test]
    fn projected_bidi_row_uses_visual_hit_and_disjoint_selection(cx: &mut TestAppContext) {
        let line = "let אבג = 42;";
        let left = format!("header\n{line}\nend\n");
        let right = format!("header\ninserted\n{line}\nend\n");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        activate_projection(&h, cx);
        h.update(cx, |view, window, cx| {
            let rows = view.projected_rows(cx).unwrap();
            let coord = view.pane_coordinates(Side::Left, rows);
            let editor = view.pane(Side::Left).editor.read(cx);
            coord
                .read(editor, window, |frame| {
                    assert_eq!(frame.bidi.len(), 1);
                    let part = frame.fragment(1).unwrap();
                    let geometry = frame.text_geometry(part).unwrap();
                    let bet = line.find('ב').unwrap();
                    let gimel = line.find('ג').unwrap();
                    let start = geometry.position(bet);
                    let end = geometry.position(gimel);
                    assert!(end.x < start.x);
                    let hit = frame
                        .text_hit(Side::Left, point(start.x - px(0.2), start.y + px(5.)))
                        .unwrap();
                    assert_eq!(hit.byte, part.bytes.start + bet);
                    let mut rects = Vec::new();
                    frame.append_range(part.bytes.start + 1..part.bytes.start + bet, &mut rects);
                    assert!(rects.len() >= 2);
                })
                .unwrap();
        });
        h.assert_text(cx, Side::Left, &left);
    }

    #[gpui_test_core::test]
    fn projected_tabs_match_native_stops_and_keep_utf8_positions_when_display_settings_change(
        cx: &mut TestAppContext,
    ) {
        let line = "\t甲🧪\t\tvalue\tZ  \t";
        let left = format!("header\n{line}\nend\n");
        let right = format!("header\ninserted\n{line}\nend\n");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        let tabs: Vec<_> = left.match_indices('\t').map(|(byte, _)| byte).collect();
        let native_widths = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                let state = view.pane(Side::Left).editor.read(cx);
                tabs.iter()
                    .map(|&byte| state.range_to_bounds(&(byte..byte + 1)).unwrap().size.width)
                    .collect::<Vec<_>>()
            })
        };
        let native = native_widths(cx);
        activate_projection(&h, cx);
        let inspect = |cx: &mut TestAppContext, expected: &[Pixels], whitespace| {
            h.update(cx, |view, window, cx| {
                let rows = view.projected_rows(cx).unwrap();
                let coord = view.pane_coordinates(Side::Left, rows);
                let state = view.pane(Side::Left).editor.read(cx);
                coord
                    .read(state, window, |frame| {
                        assert_eq!(frame.shaped.len(), 1);
                        let marks: Vec<_> = frame
                            .whitespace
                            .as_ref()
                            .map_or_else(Vec::new, |white| white.sample().collect());
                        assert_eq!(frame.whitespace.is_some(), whitespace);
                        tabs.iter()
                            .zip(expected)
                            .map(|(&byte, want)| {
                                let a = frame.text.byte_to_utf16_idx(byte);
                                let rect = frame.rects(state, a..a + 1)[0];
                                assert!(
                                    (rect.size.width - *want).abs() < px(1.),
                                    "Tab at {byte}: expected {want:?}, got {rect:?}"
                                );
                                let inside =
                                    |n| point(rect.left() + rect.size.width * n, rect.center().y);
                                assert_eq!(frame.index(Side::Left, inside(0.2)), Some(a));
                                assert_eq!(frame.index(Side::Left, inside(0.8)), Some(a + 1));
                                if whitespace {
                                    assert!(
                                        marks.iter().any(|(offset, tab, area)| *offset == byte
                                            && *tab
                                            && *area == rect)
                                    );
                                }
                                rect
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap()
            })
        };
        let initial = inspect(cx, &native, false);
        h.update(cx, |view, window, cx| {
            view.apply_display(
                ccmp_config::native::TextPreferences {
                    whitespace: true,
                    active_line: true,
                    ..view.display
                },
                window,
                cx,
            );
        });
        for _ in 0..3 {
            h.frame(cx);
        }
        assert_eq!(
            inspect(cx, &native, true),
            initial,
            "markers must not change tab geometry"
        );

        h.update(cx, |view, window, cx| {
            view.apply_display(
                ccmp_config::native::TextPreferences {
                    tab_width: 8,
                    ..view.display
                },
                window,
                cx,
            );
        });
        for _ in 0..3 {
            h.frame(cx);
        }
        let wide = native_widths(cx);
        let widened = inspect(cx, &wide, true);
        assert!(widened[0].size.width > initial[0].size.width);
        let end_tab = tabs[1] + 1;
        let area = widened[1];
        h.visual(cx).simulate_click(
            point(area.left() + area.size.width * 0.8, area.center().y),
            Modifiers::default(),
        );
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.pane(Side::Left).editor.read(cx).cursor(), end_tab);
            let slot = view.alignment.frames[Side::Left.index()].borrow();
            let frame = slot.as_ref().unwrap();
            assert_eq!(frame.paint.active_line.len(), 1);
            assert!(frame.paint.active_line[0].area.contains(&area.center()));
            assert!(!view.has_unsaved(cx));
        });
        h.assert_text(cx, Side::Left, &left);
        assert_eq!(fs::read_to_string(&h.paths[0]).unwrap(), left);
    }

    #[gpui_test_core::test]
    fn wrapped_projection_retains_native_indentation_and_marks_only_visible_whitespace(
        cx: &mut TestAppContext,
    ) {
        let wrapped = format!("    {}甲\t🧪  尾\n", "code line ".repeat(19));
        let left = format!("header\n{wrapped}end\n");
        let right = format!("header\n\tinserted only here\n{wrapped}end\n");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.resize(cx, 620., 600.);
        h.update(cx, |view, window, cx| {
            view.apply_display(
                ccmp_config::native::TextPreferences {
                    wrap: true,
                    whitespace: true,
                    active_line: true,
                    ..view.display
                },
                window,
                cx,
            );
        });
        activate_projection(&h, cx);
        for _ in 0..4 {
            h.frame(cx);
        }
        let at = left.find('甲').unwrap();
        let pointer = caret_point(&h, cx, Side::Left, at);
        h.visual(cx).simulate_click(pointer, Modifiers::default());
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            let vp = view.alignment.measured_viewport(Side::Left).unwrap();
            let rows = view.projected_rows(cx).unwrap();
            let gap = rows.change(0).unwrap();
            let state = view.pane(Side::Left).editor.read(cx);
            assert_eq!(state.cursor(), at);
            let slot = view.alignment.frames[Side::Left.index()].borrow();
            let frame = slot.as_ref().unwrap();
            let lines: Vec<_> = frame
                .fragments
                .iter()
                .filter(|part| part.logical_line == 1)
                .collect();
            assert!(lines.len() > 2);
            let decoration = frame.whitespace.as_ref().unwrap();
            let cells: Vec<_> = decoration.sample().collect();
            assert!(cells.iter().all(|(byte, tab, area)| {
                let real = left.as_bytes()[*byte];
                (if *tab { real == b'\t' } else { real == b' ' })
                    && !gap.contains(&vp.row_at(area.center().y))
            }));
            assert_eq!(cells.iter().filter(|(_, tab, _)| *tab).count(), 1);
            assert_eq!(frame.paint.active_line.len(), lines.len());
            assert!(
                frame
                    .paint
                    .active_line
                    .iter()
                    .all(|tint| !gap.contains(&vp.row_at(tint.area.center().y)))
            );
            let origin = frame.text_geometry(lines[0]).unwrap().position(0).x;
            let column = frame.text_geometry(lines[1]).unwrap().position(0).x;
            let normal_x = |byte| state.range_to_bounds(&(byte..byte)).unwrap().origin.x;
            let indent = normal_x(lines[1].bytes.start) - normal_x(lines[0].bytes.start);
            assert!(indent > px(0.));
            assert!((column - origin - indent).abs() < px(1.));
        });
        h.assert_text(cx, Side::Left, &left);
        h.assert_text(cx, Side::Right, &right);
    }

    #[gpui_test_core::test]
    fn projected_mouse_selects_words_lines_and_text_across_gaps_and_wraps(cx: &mut TestAppContext) {
        let prefix = "A🧪 tail\n";
        let wrapped = format!("{}复核👩‍💻终点\n", "word ".repeat(18));
        let left = format!("{prefix}{wrapped}last line\n");
        let right = format!("{prefix}right only\nmore padding\n{wrapped}last line\n");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.resize(cx, 640., 600.);
        h.update(cx, |view, window, cx| {
            view.apply_display(
                ccmp_config::native::TextPreferences {
                    wrap: true,
                    ..view.display
                },
                window,
                cx,
            );
        });
        activate_projection(&h, cx);
        for _ in 0..3 {
            h.frame(cx);
        }
        let start = "A🧪".len();
        let end = left.find('终').unwrap();
        let start_at = caret_point(&h, cx, Side::Left, start);
        let end_at = caret_point(&h, cx, Side::Left, end);
        let inside_word = caret_point(&h, cx, Side::Left, prefix.find("tail").unwrap() + 2);
        let gap = h.update(cx, |view, _, cx| {
            let row = view.projected_rows(cx).unwrap().change(0).unwrap().start;
            let vp = view.alignment.measured_viewport(Side::Left).unwrap();
            point(
                start_at.x,
                vp.bounds.top() + vp.position(row) + vp.line_height / 2.,
            )
        });
        let mut visual = h.visual(cx);
        let down = |visual: &mut VisualTestContext, position, click_count, modifiers| {
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count,
                modifiers,
                ..Default::default()
            });
        };
        let up = |visual: &mut VisualTestContext, position| {
            visual.simulate_event(MouseUpEvent {
                button: MouseButton::Left,
                position,
                ..Default::default()
            });
        };
        let move_drag = |visual: &mut VisualTestContext, position| {
            visual.simulate_event(MouseMoveEvent {
                pressed_button: Some(MouseButton::Left),
                position,
                ..Default::default()
            });
        };
        let selected = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, cx| {
                let state = view.pane(Side::Left).editor.read(cx);
                (state.selected_range(), state.is_selection_reversed())
            })
        };
        down(&mut visual, inside_word, 2, Modifiers::default());
        up(&mut visual, inside_word);
        assert_eq!(&left[selected(cx).0], "tail");
        down(&mut visual, end_at, 3, Modifiers::default());
        up(&mut visual, end_at);
        assert_eq!(&left[selected(cx).0], wrapped);
        down(&mut visual, end_at, 1, Modifiers::default());
        up(&mut visual, end_at);
        down(
            &mut visual,
            start_at,
            1,
            Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        up(&mut visual, start_at);
        assert_eq!(selected(cx), (start..end, true));

        // Establish a known selection history entry before starting the drag.
        h.update(cx, |view, _, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(0..0, cx))
        });
        h.frame(cx);
        down(&mut visual, start_at, 1, Modifiers::default());
        move_drag(&mut visual, gap);
        h.frame(cx);
        assert_eq!(selected(cx), (start..prefix.len(), false));
        move_drag(&mut visual, end_at);
        // Do not wait for a repaint: Copy must already see the completed drag.
        up(&mut visual, end_at);
        assert_eq!(selected(cx), (start..end, false));
        h.update(cx, |view, _, cx| assert!(!view.has_unsaved(cx)));
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-u"
            } else {
                "ctrl-u"
            },
        );
        assert_eq!(
            selected(cx).0,
            0..0,
            "drag samples should form one selection history entry"
        );
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-shift-u"
            } else {
                "alt-u"
            },
        );
        assert_eq!(selected(cx), (start..end, false));
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            },
        );
        assert_eq!(
            cx.read_from_clipboard().unwrap().text().unwrap(),
            left[start..end]
        );
        visual.simulate_input("Z");
        h.frame(cx);
        let mut edited = left.clone();
        edited.replace_range(start..end, "Z");
        h.assert_text(cx, Side::Left, &edited);
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, &left);
        assert_eq!(fs::read_to_string(&h.paths[0]).unwrap(), left);
        assert_eq!(fs::read_to_string(&h.paths[1]).unwrap(), right);
    }

    #[gpui_test_core::test]
    fn projected_pointer_autoscrolls_through_a_gap_and_stops_on_release_or_edit(
        cx: &mut TestAppContext,
    ) {
        let mut left = String::from("first🧪\n");
        for row in 0..100 {
            writeln!(&mut left, "left line {row}").unwrap();
        }
        let boundary = "first🧪\n".len();
        let right = format!(
            "{}{}{}",
            &left[..boundary],
            "display only\n".repeat(88),
            &left[boundary..]
        );
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        activate_projection(&h, cx);
        let start = caret_point(&h, cx, Side::Left, 0);
        let viewport = h.update(cx, |view, _, _| {
            view.alignment.measured_viewport(Side::Left).unwrap()
        });
        let end = point(
            start.x,
            viewport.bounds.bottom() + viewport.line_height * 5.,
        );
        let mut visual = h.visual(cx);
        let start_drag = |visual: &mut VisualTestContext, position| {
            visual.simulate_event(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count: 1,
                ..Default::default()
            });
        };
        let move_drag = |visual: &mut VisualTestContext, position| {
            visual.simulate_event(MouseMoveEvent {
                pressed_button: Some(MouseButton::Left),
                position,
                ..Default::default()
            });
        };
        start_drag(&mut visual, start);
        move_drag(&mut visual, end);
        for _ in 0..7 {
            h.frame(cx);
        }
        let top = h.update(cx, |view, _, cx| {
            let top = view.alignment.measured_viewport(Side::Left).unwrap().top;
            assert!(
                top >= 15. && top < 88.,
                "unexpected projected drag top: {top}"
            );
            assert_eq!(
                top,
                view.alignment.measured_viewport(Side::Right).unwrap().top
            );
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).selected_range(),
                0..boundary
            );
            top
        });
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: end,
            ..Default::default()
        });
        for _ in 0..3 {
            h.frame(cx);
        }
        h.update(cx, |view, _, cx| {
            assert!(!view.alignment.pointer_owns_selection(Side::Left));
            assert_eq!(
                view.alignment.measured_viewport(Side::Left).unwrap().top,
                top
            );
            assert!(!view.has_unsaved(cx));
        });

        // Start another gesture, then change the document before its next
        // sample. The old anchor must not be applied to a new text revision.
        let right_bounds = h.update(cx, |view, _, _| {
            view.alignment
                .measured_viewport(Side::Right)
                .unwrap()
                .bounds
        });
        start_drag(&mut visual, right_bounds.center());
        h.update(cx, |view, _, _| {
            assert!(view.alignment.pointer_owns_selection(Side::Right))
        });
        h.input(cx, Side::Right, |input, window, cx| {
            input.replace_text_in_range(Some(0..0), "X", window, cx)
        });
        cx.executor().advance_clock(Duration::from_millis(80));
        for _ in 0..3 {
            h.frame(cx);
        }
        move_drag(&mut visual, right_bounds.center() + point(px(0.), px(50.)));
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert!(!view.alignment.pointer_owns_selection(Side::Right));
            assert!(
                view.pane(Side::Right)
                    .editor
                    .read(cx)
                    .selected_range()
                    .is_empty()
            );
        });
        h.assert_text(cx, Side::Right, &format!("X{right}"));
        h.assert_text(cx, Side::Left, &left);
    }

    #[gpui_test_core::test]
    fn wrapped_projection_reuses_syntax_and_marks_only_current_visible_changes(
        cx: &mut TestAppContext,
    ) {
        use gpui_kit::{
            Hsla,
            base::input::HighlightStyleResolver,
            component::{ActiveTheme, Theme, ThemeMode},
        };

        let common = format!("    let same = \"{}\";\n", "共有🧪".repeat(44));
        let left = format!("fn main() {{\n{common}    let value = \"旧值🧪\";\n}}\n");
        let right =
            format!("fn main() {{\n    let added = 27;\n{common}    let value = \"新值🧪\";\n}}\n");
        let h = Harness::open_named(
            cx,
            ["left.rs", "right.rs"],
            [left.as_bytes(), right.as_bytes()],
        );
        h.resize(cx, 640., 600.);
        h.update(cx, |view, window, cx| {
            let display = ccmp_config::native::TextPreferences {
                wrap: true,
                ..view.display
            };
            view.apply_display(display, window, cx);
        });
        activate_projection(&h, cx);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            h.frame(cx);
            let syntax_ready = h.update(cx, |view, _, _| {
                Side::ALL.iter().all(|side| {
                    view.alignment.frames[side.index()]
                        .borrow()
                        .as_ref()
                        .is_some_and(|frame| {
                            !frame.paint.syntax.is_empty() && !frame.paint.words.is_empty()
                        })
                })
            });
            if syntax_ready {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "projected decorations were never drawn"
            );
            std::thread::sleep(Duration::from_millis(4));
        }

        let inspect = |cx: &mut TestAppContext| {
            h.update(cx, |view, window, cx| {
                let rows = view.projected_rows(cx).expect("wrapped projection");
                let diff = &view.diff.as_ref().unwrap().1;
                let insertion = diff
                    .chunks
                    .iter()
                    .position(|chunk| chunk.kind == "insert")
                    .unwrap();
                let change = rows.change(insertion).unwrap();
                let palette = ui::Palette::current(cx);
                let keyword = cx
                    .theme()
                    .highlight_theme
                    .style("keyword")
                    .unwrap()
                    .color
                    .unwrap();
                Side::ALL.map(|side| {
                    let pane = view.pane(side);
                    let editor = pane.editor.read(cx);
                    let source = if side == Side::Left { &left } else { &right };
                    let coord = view.pane_coordinates(side, rows.clone());
                    coord
                        .read(editor, window, |frame| {
                            let fn_color = frame
                                .paint
                                .syntax
                                .iter()
                                .find(|(_, bytes, _)| bytes.contains(&0))
                                .unwrap()
                                .2;
                            assert_eq!(fn_color, keyword);
                            let start = source.find('共').unwrap();
                            let end = start + "共有🧪".len() * 44;
                            let colored_rows: BTreeSet<_> = frame
                                .paint
                                .syntax
                                .iter()
                                .filter(|(_, bytes, _)| bytes.start < end && start < bytes.end)
                                .map(|(row, bytes, _)| {
                                    assert!(
                                        source.is_char_boundary(bytes.start)
                                            && source.is_char_boundary(bytes.end)
                                    );
                                    *row
                                })
                                .collect();
                            assert!(
                                colored_rows.len() > 1,
                                "syntax should continue onto wrapped fragments"
                            );
                            let inside = |row| {
                                point(
                                    frame.view.bounds.left() + px(1.),
                                    frame.view.bounds.top() + frame.view.position(row) + px(1.),
                                )
                            };
                            let insertion_tint = frame
                                .paint
                                .lines
                                .iter()
                                .find(|paint| paint.area.contains(&inside(change.start)))
                                .unwrap();
                            assert_eq!(
                                insertion_tint.color,
                                Hsla::from(palette.added).opacity(if side == Side::Left {
                                    0.08
                                } else {
                                    0.14
                                })
                            );
                            assert!(
                                frame
                                    .paint
                                    .lines
                                    .iter()
                                    .all(|paint| !paint.area.contains(&inside(0)))
                            );
                            let word = if side == Side::Left {
                                "旧值"
                            } else {
                                "新值"
                            };
                            let at = source.find(word).unwrap();
                            assert!(frame.paint.syntax.iter().any(|(_, bytes, ink)| {
                                bytes.contains(&at) && *ink == palette.inline_ink(side)
                            }), "changed Chinese glyph lost its pane foreground on {side:?}");
                            let at = source[..at].encode_utf16().count();
                            let word_area =
                                frame.rects(editor, at..at + word.encode_utf16().count())[0];
                            assert!(frame.paint.words.iter().any(|paint| {
                                paint.area.intersect(&word_area).size.width > px(0.)
                                    && paint.area.intersect(&word_area).size.height > px(0.)
                            }));
                            fn_color
                        })
                        .unwrap()
                })
            })
        };
        h.update(cx, |_, window, cx| {
            Theme::change(ThemeMode::Light, Some(window), cx)
        });
        h.frame(cx);
        h.frame(cx);
        let light = inspect(cx);
        h.update(cx, |_, window, cx| {
            Theme::change(ThemeMode::Dark, Some(window), cx)
        });
        h.frame(cx);
        h.frame(cx);
        let dark = inspect(cx);
        assert_ne!(dark, light);

        h.update(cx, |view, window, cx| {
            let display = ccmp_config::native::TextPreferences {
                syntax_highlight: false,
                inline_changes: false,
                ..view.display
            };
            view.apply_display(display, window, cx);
        });
        for _ in 0..4 {
            h.frame(cx);
        }
        h.update(cx, |view, _, _| {
            for side in Side::ALL {
                let slot = view.alignment.frames[side.index()].borrow();
                let paint = &slot.as_ref().unwrap().paint;
                assert!(paint.syntax.is_empty() && paint.words.is_empty());
                assert!(!paint.lines.is_empty());
            }
        });
        assert_eq!(fs::read_to_string(&h.paths[0]).unwrap(), left);
        assert_eq!(fs::read_to_string(&h.paths[1]).unwrap(), right);
    }

    #[gpui_test_core::test]
    fn projected_large_text_preserves_line_fills_without_syntax_or_word_marks(
        cx: &mut TestAppContext,
    ) {
        let mut tail = String::new();
        for row in 0..100_000 {
            writeln!(&mut tail, "// line {row}").unwrap();
        }
        let left = format!("let 甲🧪old\t= 1;\nlet keep = 4;\n{tail}");
        let right = format!("let 甲🧪new\t= 2;\nlet keep = 4;\nlet inserted = 5;\n{tail}");
        let h = Harness::open_named(
            cx,
            ["left.rs", "right.rs"],
            [left.as_bytes(), right.as_bytes()],
        );
        activate_projection(&h, cx);
        h.update(cx, |view, _, _| {
            for side in Side::ALL {
                assert!(view.pane(side).syntax_view.is_none());
                let slot = view.alignment.frames[side.index()].borrow();
                let frame = slot.as_ref().unwrap();
                assert!(frame.syntax.is_none() && frame.paint.words.is_empty());
                assert!(frame.fragments.len() < 40);
                assert!(!frame.paint.lines.is_empty());
                assert!(frame.leaves.is_empty());
                assert_eq!(frame.shaped.len(), frame.fragments.len());
                assert_eq!(
                    frame.numbers.len(),
                    frame.fragments.iter().filter(|part| part.first).count()
                );
            }
        });
        let byte = left.find('=').unwrap();
        let at = caret_point(&h, cx, Side::Left, byte);
        h.visual(cx).simulate_click(at, Modifiers::default());
        h.update(cx, |view, _, cx| {
            assert_eq!(view.pane(Side::Left).editor.read(cx).cursor(), byte)
        });
        h.assert_text(cx, Side::Left, &left);
    }

    #[gpui_test_core::test]
    #[cfg(windows)]
    fn windows_ime_cancel_restores_selected_text_without_an_edit(cx: &mut TestAppContext) {
        let original = "\u{feff}共同\r\n甲🧪原文Z\r末行";
        let normalized = "共同\n甲🧪原文Z\n末行";
        let prefix = "共同\n甲";
        let range = prefix.len()..prefix.len() + "🧪原文".len();
        for (aligned, end_only) in [(false, false), (true, false), (false, true), (true, true)] {
            let h = Harness::open_named(
                cx,
                ["notes.txt", "other.txt"],
                [
                    original.as_bytes(),
                    "共同\n插入\n甲🧪原文Z\n末行".as_bytes(),
                ],
            );
            h.update(cx, |view, window, cx| {
                view.pane(Side::Left).editor.update(cx, |editor, cx| {
                    editor.focus(window, cx);
                    editor.set_selected_range(normalized.len()..normalized.len(), cx);
                });
            });
            h.input(cx, Side::Left, |input, window, cx| {
                input.replace_text_in_range(None, "!", window, cx);
            });
            if aligned {
                activate_projection(&h, cx);
                cx.executor().advance_clock(Duration::from_millis(80));
            }
            let before = format!("{normalized}!");
            let version = h.update(cx, |view, _, cx| {
                let pane = view.pane(Side::Left);
                pane.editor.update(cx, |editor, cx| {
                    editor.set_selected_range_with_direction(range.clone(), true, cx);
                });
                pane.doc.as_ref().unwrap().version
            });
            h.frame(cx);
            let input = |view: &crate::Workspace,
                         window: &gpui_kit::Window,
                         cx: &gpui_kit::Context<crate::Workspace>| {
                let pane = view.pane(Side::Left);
                let editor = pane.editor.clone();
                if aligned {
                    let coords =
                        view.pane_coordinates(Side::Left, view.projected_rows(cx).unwrap());
                    ProjectedInput::new(editor, coords, window, cx)
                } else {
                    ProjectedInput::stock(editor, cx)
                }
                .with_composition_state(pane.composition.clone())
            };
            h.update(cx, |view, window, cx| {
                let mut handler = input(view, window, cx);
                handler.replace_and_mark_text_in_range(None, "zhong", None, window, cx);
                assert!(handler.marked_text_range(window, cx).is_some());
            });
            h.frame(cx);
            h.update(cx, |view, window, cx| {
                let mut handler = input(view, window, cx);
                handler.replace_and_mark_text_in_range(None, "中文", None, window, cx);
                let pane = view.pane(Side::Left);
                assert_eq!(
                    view.state.text(pane.doc.as_ref().unwrap().doc_id).unwrap(),
                    before
                );
                if end_only {
                    handler.end_composition_for_test(window, cx);
                } else if aligned {
                    handler.replace_and_mark_text_in_range(None, "", None, window, cx);
                } else {
                    handler.replace_text_in_range(None, "", window, cx);
                }
                assert!(handler.marked_text_range(window, cx).is_none());
                handler.replace_text_in_range(None, "", window, cx);
            });
            h.frame(cx);
            h.assert_text(cx, Side::Left, &before);
            h.update(cx, |view, _, cx| {
                let pane = view.pane(Side::Left);
                assert_eq!(pane.doc.as_ref().unwrap().version, version);
                assert_eq!(pane.editor.read(cx).selected_range(), range);
                assert!(pane.editor.read(cx).is_selection_reversed());
            });
            h.press(cx, "ctrl-z");
            h.assert_text(cx, Side::Left, normalized);
            assert_eq!(fs::read(&h.paths[0]).unwrap(), original.as_bytes());
        }
    }

    #[gpui_test_core::test]
    fn workspace_projection_uses_current_comparison_and_native_editing(cx: &mut TestAppContext) {
        let original = "\u{feff}共同\r\n甲🧪尾\n末行\r\n";
        let right = "共同\n插入1\n插入2\n甲🧪尾\n末行\n";
        let h = Harness::open(cx, original.as_bytes(), right.as_bytes());
        activate_projection(&h, cx);
        let prefix = "共同\n甲🧪";
        let left_index = prefix.encode_utf16().count();
        let right_index = "共同\n插入1\n插入2\n甲🧪".encode_utf16().count();
        let left_selection = left_index..left_index;
        let (gap, caret) = h.update(cx, |view, window, cx| {
            let rows = view
                .projected_rows(cx)
                .expect("comparison should publish its projection");
            assert_eq!(rows.change(0), Some(1..3));
            assert_eq!(rows.segment_count(), 3);
            assert!(
                view.alignment.result.as_ref().map(|(stamp, _)| *stamp)
                    == view.comparison_revision()
            );
            let positions = Side::ALL.map(|side| {
                let coords = view.pane_coordinates(side, rows.clone());
                let editor = view.pane(side).editor.read(cx);
                let index = if side == Side::Left {
                    left_index
                } else {
                    right_index
                };
                let bounds = coords
                    .bounds(editor, window)
                    .expect("pane should be measured");
                let caret = coords.rects(index..index, editor, window)[0];
                (bounds, caret)
            });
            assert_eq!(positions[0].1.origin.y, positions[1].1.origin.y);
            let left = view.alignment.frames[0].borrow();
            let frame = left.as_ref().unwrap();
            let gap = frame.view.bounds.origin + point(px(10.), frame.view.line_height * 1.5);
            assert!(frame.index(Side::Left, gap).is_none());
            (gap, positions[0].1.origin + point(px(0.), px(2.)))
        });
        let mut visual = h.visual(cx);
        visual.simulate_click(gap, Modifiers::default());
        h.update(cx, |view, _, cx| {
            assert_eq!(view.pane(Side::Left).editor.read(cx).cursor(), 0)
        });
        visual.simulate_click(caret, Modifiers::default());
        h.frame(cx);
        let mut input = h.update(cx, |view, window, cx| {
            let coordinates = view.pane_coordinates(Side::Left, view.projected_rows(cx).unwrap());
            let mut input = ProjectedInput::new(
                view.pane(Side::Left).editor.clone(),
                coordinates,
                window,
                cx,
            )
            .with_composition_state(view.pane(Side::Left).composition.clone());
            assert_eq!(
                input.selected_text_range(false, window, cx).unwrap().range,
                left_selection
            );
            input.replace_and_mark_text_in_range(None, "ni", Some(2..2), window, cx);
            let mark = input.marked_text_range(window, cx).unwrap();
            assert_eq!(mark, left_index..left_index + 2);
            assert!(
                input.bounds_for_range(mark, window, cx).is_none(),
                "old frame must not be reused"
            );
            input
        });
        h.frame(cx);
        h.update(cx, |view, window, cx| {
            let mark = input.marked_text_range(window, cx).unwrap();
            assert_eq!(
                input.bounds_for_range(mark, window, cx).unwrap().origin.y,
                caret.y - px(2.)
            );
            for side in Side::ALL {
                let slot = view.alignment.frames[side.index()].borrow();
                let paint = &slot.as_ref().unwrap().paint;
                assert!(
                    paint.lines.is_empty() && paint.words.is_empty(),
                    "preedit makes either side's diff decorations stale"
                );
            }
            input.replace_text_in_range(None, "你", window, cx);
        });
        h.frame(cx);
        h.assert_text(cx, Side::Left, "共同\n甲🧪你尾\n末行\n");
        h.update(cx, |view, window, cx| {
            assert!(view.alignment.result.is_none());
            assert!(input.element_bounds(window, cx).is_none());
            assert!(view.has_unsaved(cx));
        });
        assert_eq!(fs::read(&h.paths[0]).unwrap(), original.as_bytes());

        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, "共同\n甲🧪尾\n末行\n");
        cx.executor().advance_clock(Duration::from_millis(80));
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert!(view.projected_rows(cx).is_some());
        });
    }

    #[gpui_test_core::test]
    fn projected_wrap_boundary_draws_the_caret_on_the_keyboards_row(cx: &mut TestAppContext) {
        let long = format!("  {}", "甲🧪 word wrap ".repeat(25));
        let left = format!("共同\n{long}\n尾\n");
        let right = format!("共同\n插入一\n插入二\n{long}\n尾\n");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            let display = ccmp_config::native::TextPreferences {
                wrap: true,
                ..view.display
            };
            view.apply_display(display, window, cx);
        });
        activate_projection(&h, cx);
        h.resize(cx, 640., 600.);
        for _ in 0..4 {
            h.frame(cx);
        }

        let start = "共同\n  甲".len();
        let (row, boundary) = h.update(cx, |view, window, cx| {
            let editor = &view.pane(Side::Left).editor;
            let row = super::native_row(editor.read(cx), start, true);
            let rows = view.projected_rows(cx).unwrap();
            let coordinates = view.pane_coordinates(Side::Left, rows.clone());
            let boundary = coordinates
                .read(editor.read(cx), window, |frame| {
                    let before = frame.fragment(row).unwrap();
                    let after = frame.fragment(row + 1).unwrap();
                    assert_eq!(before.logical_line, after.logical_line);
                    assert_eq!(before.bytes.end, after.bytes.start);
                    assert!(before.visual_row > before.native_row);
                    before.bytes.end
                })
                .unwrap();
            editor.update(cx, |editor, cx| {
                editor.focus(window, cx);
                editor.set_selected_range(start..start, cx);
            });
            (row, boundary)
        });
        let assert_row = |cx: &mut TestAppContext, expected_row: usize| {
            h.update(cx, |view, window, cx| {
                let editor = view.pane(Side::Left).editor.clone();
                let coordinates =
                    view.pane_coordinates(Side::Left, view.projected_rows(cx).unwrap());
                let (offset, expected) = {
                    let state = editor.read(cx);
                    assert_eq!(state.cursor(), boundary);
                    let offset = state.text().byte_to_utf16_idx(boundary);
                    let expected = coordinates
                        .read(state, window, |frame| {
                            let fragment = frame.fragment(expected_row).unwrap();
                            let col = boundary - fragment.bytes.start;
                            assert!(col <= fragment.bytes.len());
                            frame.text_geometry(fragment).unwrap().rect(col..col)
                        })
                        .unwrap();
                    (offset, expected)
                };
                let mut input = ProjectedInput::new(editor, coordinates, window, cx);
                assert_eq!(
                    input.bounds_for_range(offset..offset, window, cx),
                    Some(expected),
                    "input caret must be on display row {expected_row}"
                );
            });
        };

        h.press(cx, "end");
        h.frame(cx);
        assert_row(cx, row);
        assert_projected_marks(&h, cx, Side::Left, &[boundary..boundary]);
        h.press(cx, "end");
        h.update(cx, |view, _, cx| {
            assert_eq!(
                view.pane(Side::Left).editor.read(cx).cursor(),
                "共同\n".len() + long.len()
            );
        });

        h.update(cx, |view, _, cx| {
            view.pane(Side::Left).editor.update(cx, |editor, cx| {
                editor.set_selected_range(boundary..boundary, cx)
            });
        });
        h.frame(cx);
        assert_row(cx, row + 1);

        h.update(cx, |view, _, cx| {
            view.pane(Side::Left)
                .editor
                .update(cx, |editor, cx| editor.set_selected_range(start..start, cx));
        });
        h.press(cx, "shift-end");
        h.frame(cx);
        assert_row(cx, row);
        assert_projected_marks(&h, cx, Side::Left, &[start..boundary]);
        h.update(cx, |view, window, cx| {
            let editor = view.pane(Side::Left).editor.clone();
            let coordinates = view.pane_coordinates(Side::Left, view.projected_rows(cx).unwrap());
            let mut input = ProjectedInput::new(editor, coordinates, window, cx);
            input.replace_text_in_range(None, "替换🧪", window, cx);
        });
        h.frame(cx);
        let mut draft = left.clone();
        draft.replace_range(start..boundary, "替换🧪");
        h.assert_text(cx, Side::Left, &draft);
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, &left);
        h.assert_text(cx, Side::Right, &right);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), left.as_bytes());
    }

    #[gpui_test_core::test]
    fn projected_pointer_keeps_each_side_of_a_shared_wrap_boundary(cx: &mut TestAppContext) {
        let line = format!("  {}", "甲🧪 word wrap ".repeat(25));
        let left = format!("共同\n{line}\n尾\n");
        let right = format!("共同\n插入一\n插入二\n{line}\n尾\n");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            let mut display = view.display;
            display.wrap = true;
            view.apply_display(display, window, cx);
        });
        activate_projection(&h, cx);
        h.resize(cx, 640., 600.);
        for _ in 0..4 {
            h.frame(cx);
        }

        let start = "共同\n  甲".len();
        let (row, boundary, press, end, next, after_press, after_byte) =
            h.update(cx, |view, window, cx| {
                let state = view.pane(Side::Left).editor.read(cx);
                let row = super::native_row(state, start, true);
                let rows = view.projected_rows(cx).unwrap();
                let coords = view.pane_coordinates(Side::Left, rows);
                coords
                    .read(state, window, |frame| {
                        let before = frame.fragment(row).unwrap();
                        let after = frame.fragment(row + 1).unwrap();
                        let layout = frame.text_geometry(before).unwrap();
                        let next_row = frame.text_geometry(after).unwrap();
                        let start_col = start - before.bytes.start;
                        let end_col = before.bytes.len();
                        let after_col = frame
                            .text
                            .chars_at(after.bytes.start)
                            .next()
                            .unwrap()
                            .len_utf8();
                        assert_eq!(before.logical_line, after.logical_line);
                        assert_eq!(before.bytes.end, after.bytes.start);
                        assert!(before.visual_row > before.native_row);
                        (
                            row,
                            before.bytes.end,
                            layout.rect(start_col..start_col).center(),
                            layout.rect(end_col..end_col).center(),
                            next_row.rect(0..0).center(),
                            next_row.rect(after_col..after_col).center(),
                            after.bytes.start + after_col,
                        )
                    })
                    .unwrap()
            });
        let assert_caret = |cx: &mut TestAppContext, caret_row, selection| {
            h.frame(cx);
            h.update(cx, |view, _, cx| {
                let state = view.pane(Side::Left).editor.read(cx);
                assert_eq!(state.cursor(), boundary);
                assert_eq!(state.selected_range(), selection);
                assert_eq!(geometry::wrapped_caret_row(state), Some(caret_row));
            });
        };
        let mut visual = h.visual(cx);
        visual.simulate_click(end, Modifiers::default());
        assert_caret(cx, row, boundary..boundary);
        assert_projected_marks(&h, cx, Side::Left, &[boundary..boundary]);
        h.press(cx, "end");
        h.update(cx, |view, _, cx| {
            let doc = view.pane(Side::Left).editor.read(cx);
            assert_eq!(doc.cursor(), "共同\n".len() + line.len());
        });

        visual.simulate_click(after_press, Modifiers::default());
        visual.simulate_click(
            end,
            Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        assert_caret(cx, row, boundary..after_byte);
        h.update(cx, |view, _, cx| {
            assert!(
                view.pane(Side::Left)
                    .editor
                    .read(cx)
                    .is_selection_reversed()
            );
        });

        visual.simulate_click(next, Modifiers::default());
        assert_caret(cx, row + 1, boundary..boundary);
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: press,
            click_count: 1,
            ..Default::default()
        });
        for (position, caret_row) in [(end, row), (next, row + 1), (end, row)] {
            visual.simulate_event(MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            });
            assert_caret(cx, caret_row, start..boundary);
        }
        visual.simulate_event(MouseUpEvent {
            button: MouseButton::Left,
            position: next,
            ..Default::default()
        });
        assert_caret(cx, row + 1, start..boundary);
        visual.simulate_event(MouseDownEvent {
            button: MouseButton::Right,
            position: end,
            click_count: 1,
            ..Default::default()
        });
        assert_caret(cx, row, boundary..boundary);
        h.update(cx, |view, _, _| assert!(view.editor_menu.is_some()));
        h.press(cx, "escape");
        assert_caret(cx, row, boundary..boundary);
        h.assert_text(cx, Side::Left, &left);
        h.assert_text(cx, Side::Right, &right);
        assert_eq!(fs::read(&h.paths[0]).unwrap(), left.as_bytes());
    }

    #[gpui_test_core::test]
    fn soft_wrap_keeps_inserted_rows_aligned_and_rebuilds_clicks_after_resize(
        cx: &mut TestAppContext,
    ) {
        let long = format!("插入 {} 甲🧪尾", "word-long ".repeat(22));
        let left = "起始\n接续🧪\n末尾\n";
        let right = format!("起始\n{long}\n接续🧪\n末尾\n");
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        h.update(cx, |view, window, cx| {
            let display = ccmp_config::native::TextPreferences {
                wrap: true,
                ..view.display
            };
            view.apply_display(display, window, cx);
        });
        activate_projection(&h, cx);
        for _ in 0..3 {
            h.frame(cx);
        }
        let (old, old_len) = h.update(cx, |view, _, cx| {
            let rows = view
                .projected_rows(cx)
                .expect("actual GPUI wrap map should be ready");
            let len = rows.change(0).unwrap().len();
            assert!(len > 1);
            (view.pane_coordinates(Side::Right, rows), len)
        });

        h.resize(cx, 620., 600.);
        for _ in 0..4 {
            h.frame(cx);
        }
        let end = right.find('尾').unwrap();
        let end16 = right[..end].encode_utf16().count();
        let (target, source) = h.update(cx, |view, window, cx| {
            let rows = view.projected_rows(cx).unwrap();
            let right_editor = view.pane(Side::Right).editor.read(cx);
            assert!(old.bounds(right_editor, window).is_none());
            assert!(!Arc::ptr_eq(&old.rows, &rows));
            assert!(rows.change(0).unwrap().len() > old_len);

            let head_after = |side| {
                let editor = view.pane(side).editor.read(cx);
                let at = editor.text().to_string().find("接续").unwrap();
                let pos = editor.text().byte_to_utf16_idx(at);
                let coords = view.pane_coordinates(side, rows.clone());
                coords.rects(pos..pos, editor, window)[0].origin.y
            };
            assert_eq!(head_after(Side::Left), head_after(Side::Right));

            let coords = view.pane_coordinates(Side::Right, rows.clone());
            let caret = coords.rects(end16..end16, right_editor, window)[0];
            let start16 = "起始\n".encode_utf16().count();
            assert!(coords.rects(start16..end16, right_editor, window).len() > 2);
            let point = caret.origin + point(px(0.), px(2.));
            assert_eq!(coords.index(point, right_editor, window), Some(end16));
            let native_start = super::native_row(right_editor, "起始\n".len(), true);
            assert!(super::native_row(right_editor, end, true) > native_start);
            (point, rows)
        });
        let mut visual = h.visual(cx);
        visual.simulate_click(target, Modifiers::default());
        h.frame(cx);
        h.update(cx, |view, _, cx| {
            assert_eq!(view.pane(Side::Right).editor.read(cx).cursor(), end);
        });
        visual.simulate_input("X");
        h.frame(cx);
        let mut edited = right.clone();
        edited.insert(end, 'X');
        h.assert_text(cx, Side::Right, &edited);
        let undo = if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        };
        h.press(cx, undo);
        h.assert_text(cx, Side::Right, &right);
        cx.executor().advance_clock(Duration::from_millis(80));
        for _ in 0..4 {
            h.frame(cx);
        }
        let arrow = h.update(cx, |view, _, cx| {
            let rows = view.projected_rows(cx).unwrap();
            assert!(
                !Arc::ptr_eq(&source, &rows),
                "new document versions require new geometry"
            );
            let band = view
                .gutter
                .bands
                .iter()
                .find(|band| band.index == 0)
                .unwrap();
            assert_eq!(band.top[0], band.top[1]);
            assert_eq!(band.bottom[0], band.bottom[1]);
            let half = px(geometry::ARROW_SIZE / 2.);
            view.test_gutter_bounds.get().origin
                + point(
                    ui::arrow_left(None, Side::Right) + half,
                    band.arrow[1].unwrap() + half,
                )
        });
        visual.simulate_click(arrow, Modifiers::default());
        h.frame(cx);
        h.assert_text(cx, Side::Left, &right);
        h.press(cx, undo);
        h.assert_text(cx, Side::Left, left);
        assert_eq!(fs::read_to_string(&h.paths[0]).unwrap(), left);
        assert_eq!(fs::read_to_string(&h.paths[1]).unwrap(), right);
    }

    #[gpui_test_core::test]
    fn wheel_through_display_gaps_and_copy_only_the_current_visible_chunk(cx: &mut TestAppContext) {
        let mut left = String::new();
        let mut right = String::new();
        for i in 0..130 {
            writeln!(left, "same-{i:03}").unwrap();
            if i == 4 {
                for line in 0..56 {
                    writeln!(right, "inserted-{line:03}").unwrap();
                }
            }
            if i == 18 {
                writeln!(right, "different-{i:03}").unwrap();
            } else {
                writeln!(right, "same-{i:03}").unwrap();
            }
        }
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        activate_projection(&h, cx);
        let mut visual = h.visual(cx);
        let (at, height) = h.update(cx, |view, _, cx| {
            let rows = view.projected_rows(cx).unwrap();
            assert_eq!(rows.change(0), Some(4..60));
            assert_eq!(rows.change(1), Some(74..75));
            let slot = view.alignment.frames[Side::Left.index()].borrow();
            let area = slot.as_ref().unwrap().view;
            (area.bounds.center(), area.line_height)
        });
        let wheel = |visual: &mut VisualTestContext, rows: f32| {
            visual.simulate_event(ScrollEvent {
                position: at,
                delta: ScrollDelta::Pixels(point(px(0.), height * -rows)),
                ..Default::default()
            });
        };
        let tops = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, _| {
                Side::ALL.map(|side| {
                    view.alignment.frames[side.index()]
                        .borrow()
                        .as_ref()
                        .unwrap()
                        .view
                        .top
                })
            })
        };
        let arrow = |index, cx: &mut TestAppContext| {
            h.update(cx, |view, _, _| {
                let band = view
                    .gutter
                    .bands
                    .iter()
                    .find(|band| band.index == index)
                    .unwrap();
                assert!(matches!(
                    view.gutter.layout,
                    Some(geometry::GutterLayout::Projected(_))
                ));
                let half = px(geometry::ARROW_SIZE / 2.);
                view.test_gutter_bounds.get().origin
                    + point(
                        ui::arrow_left(None, Side::Right) + half,
                        band.arrow[Side::Right.index()].unwrap() + half,
                    )
            })
        };
        wheel(&mut visual, 5.25);
        wheel(&mut visual, 5.25);
        h.update(cx, |view, _, _| {
            assert_eq!(
                view.alignment.scroll.queue.get().lanes[0].delta.y,
                height * -10.5
            );
            assert!(view.alignment.scroll_pending());
        });
        assert_eq!(tops(cx), [0., 0.]);
        h.frame(cx);
        h.frame(cx);
        assert_eq!(tops(cx), [10.5, 10.5]);
        h.update(cx, |view, _, cx| {
            assert!(!view.alignment.scroll_pending());
            let left_frame = view.alignment.frames[0].borrow();
            let left_frame = left_frame.as_ref().unwrap();
            assert!(
                left_frame.leaves.is_empty(),
                "short pane is entirely over a display gap"
            );
            assert!(left_frame.index(Side::Left, at).is_none());
            assert_eq!(view.pane(Side::Left).editor.read(cx).cursor(), 0);
            let band = view.gutter.bands.iter().find(|b| b.index == 0).unwrap();
            assert_eq!(band.top[0], band.top[1]);
            assert_eq!(band.bottom[0], band.bottom[1]);
        });

        // While a scroll is queued, clicking the old arrow must not copy
        // the fifty-six inserted lines into the shorter document.
        h.update(cx, |view, _, cx| view.toggle_scroll_sync(cx));
        h.frame(cx);
        let stale = arrow(0, cx);
        wheel(&mut visual, 56.);
        visual.simulate_click(stale, Modifiers::default());
        h.update(cx, |view, _, cx| assert!(!view.has_unsaved(cx)));
        h.frame(cx);
        h.frame(cx);
        assert_eq!(tops(cx), [66.5, 10.5]);
        h.update(cx, |view, _, cx| view.toggle_scroll_sync(cx));
        h.frame(cx);
        h.frame(cx);
        assert_eq!(tops(cx), [66.5, 66.5]);

        let target = arrow(1, cx);
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        h.frame(cx);
        visual.simulate_click(target, Modifiers::default());
        h.assert_text(cx, Side::Left, &left);
        h.update(cx, |view, window, cx| view.toggle_lock(Side::Left, window, cx));
        h.frame(cx);
        visual.simulate_click(arrow(1, cx), Modifiers::default());
        h.frame(cx);
        h.assert_text(cx, Side::Left, &left.replace("same-018", "different-018"));
        h.assert_text(cx, Side::Right, &right);
        h.press(
            cx,
            if cfg!(target_os = "macos") {
                "cmd-z"
            } else {
                "ctrl-z"
            },
        );
        h.assert_text(cx, Side::Left, &left);
        assert_eq!(fs::read_to_string(&h.paths[0]).unwrap(), left);
    }

    #[gpui_test_core::test]
    fn projected_scrollbars_drag_over_gaps_and_respect_sync_and_current_geometry(
        cx: &mut TestAppContext,
    ) {
        let wide = "alpha-bcd ".repeat(48);
        let left = format!(
            "{wide}\nstart\n{}",
            (0..90)
                .map(|i| format!("left-{i:03}\n"))
                .collect::<String>()
        );
        let right = format!(
            "{wide}\nstart\n{}{}",
            (0..120)
                .map(|i| format!("insert-{i:03}\n"))
                .collect::<String>(),
            left.splitn(3, '\n').nth(2).unwrap()
        );
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        activate_projection(&h, cx);
        h.frame(cx);
        let mut visual = h.visual(cx);
        let measure = |cx: &mut TestAppContext| {
            h.update(cx, |view, _, _| {
                view.alignment.measured_viewport(Side::Left).unwrap()
            })
        };
        let paint = |cx: &mut TestAppContext| {
            h.frame(cx);
            h.frame(cx);
        };
        let motion = |visual: &mut VisualTestContext, start, middle, end| {
            let mods = Modifiers::default();
            visual.simulate_mouse_down(start, MouseButton::Left, mods);
            visual.simulate_mouse_move(middle, MouseButton::Left, mods);
            visual.simulate_mouse_move(end, MouseButton::Left, mods);
            visual.simulate_mouse_up(end, MouseButton::Left, mods);
        };
        let bounds = measure(cx).bounds;
        h.update(cx, |view, _, _| {
            assert!(
                view.pane(Side::Left)
                    .measured_scroll_width
                    .as_ref()
                    .unwrap()
                    .get()
                    > px(800.)
            );
        });
        let bottom = bounds.bottom() - px(6.);
        motion(
            &mut visual,
            point(bounds.left() + px(8.), bottom),
            point(bounds.left() + bounds.size.width * 0.3, bottom),
            point(bounds.left() + bounds.size.width * 0.55, bottom),
        );
        paint(cx);
        h.update(cx, |view, _, cx| {
            let x = Side::ALL.map(|side| view.pane(side).editor.read(cx).scroll_offset().x);
            assert!(
                x.into_iter().all(|x| x < px(-100.)),
                "horizontal offsets: {x:?}"
            );
            assert_eq!(
                view.alignment.measured_viewport(Side::Left).unwrap().top,
                0.
            );
        });
        let old = h.update(cx, |view, _, _| {
            let band = view.gutter.bands.iter().find(|b| b.index == 0).unwrap();
            let q = px(geometry::ARROW_SIZE / 2.);
            view.test_gutter_bounds.get().origin
                + point(
                    ui::arrow_left(None, Side::Right) + q,
                    band.arrow[1].unwrap() + q,
                )
        });
        let x = bounds.right() - px(6.);
        motion(
            &mut visual,
            point(x, bounds.top() + px(8.)),
            point(x, bounds.top() + bounds.size.height * 0.22),
            point(x, bounds.top() + bounds.size.height * 0.45),
        );
        h.update(cx, |view, _, _| {
            assert!(view.alignment.scroll_pending());
            assert_eq!(
                view.alignment.measured_viewport(Side::Left).unwrap().top,
                0.
            );
        });
        visual.simulate_click(old, Modifiers::default());
        paint(cx);
        let shared = h.update(cx, |view, _, cx| {
            let left = view.alignment.frames[0].borrow();
            let left = left.as_ref().unwrap();
            let right = view.alignment.measured_viewport(Side::Right).unwrap();
            assert_eq!(left.view.top, right.top);
            assert!(left.view.top > 25.);
            assert!(
                left.leaves.is_empty(),
                "dragged into the blank region on the short side"
            );
            assert!(!view.has_unsaved(cx));
            left.view.top
        });

        h.update(cx, |view, _, cx| view.toggle_scroll_sync(cx));
        paint(cx);
        visual.simulate_click(point(x, bounds.bottom() - px(3.)), Modifiers::default());
        paint(cx);
        h.update(cx, |view, _, cx| {
            let left = view.alignment.measured_viewport(Side::Left).unwrap();
            let right = view.alignment.measured_viewport(Side::Right).unwrap();
            let last = view.projected_rows(cx).unwrap().len() as f64 - left.page();
            assert_eq!(left.top, last);
            assert_eq!(right.top, shared);
            assert!(!view.has_unsaved(cx));
        });
        h.assert_text(cx, Side::Left, &left);
        h.assert_text(cx, Side::Right, &right);
    }
}
