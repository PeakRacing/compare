use std::ops::Range;

use ccmp_service::{ChunkView, PairSide as Side};
use gpui_kit::{
    base::input::BufferPoint,
    component::input::{EditorState, RopeExt},
    *,
};

pub(super) const ARROW_SIZE: f32 = 24.;
const ARROW_GAP: f32 = 2.;

#[derive(Debug, PartialEq, Clone, Copy)]
pub struct VisibleBand {
    pub index: usize,
    pub kind: &'static str,
    /// Coordinates relative to each editor's body, in logical pixels.
    pub top: [Pixels; 2],
    pub bottom: [Pixels; 2],
    pub arrow: [Option<Pixels>; 2],
}

#[derive(Clone, Copy, PartialEq)]
pub(super) struct PaneLayout {
    bounds: Bounds<Pixels>,
    scroll_y: Pixels,
    line_height: Option<Pixels>,
    display_rows: usize,
}

impl PaneLayout {
    fn read(editor: &EditorState) -> Self {
        Self {
            bounds: editor.input_bounds(),
            scroll_y: editor.scroll_offset().y,
            line_height: editor.line_height(),
            display_rows: editor.display_map().display_row_count(),
        }
    }
}

/// Snapshot shared by all arrows between the same two editor viewports.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum GutterLayout {
    Native {
        panes: [PaneLayout; 2],
        window_size: Size<Pixels>,
        scale: f32,
    },
    Projected([ProjectedViewport; 2]),
}

impl GutterLayout {
    fn new(editors: [&EditorState; 2], window: &Window) -> Self {
        Self::Native {
            panes: editors.map(PaneLayout::read),
            window_size: window.viewport_size(),
            scale: window.scale_factor(),
        }
    }

    pub(super) fn is_current(self, editors: [&EditorState; 2], window: &Window) -> bool {
        self == Self::new(editors, window)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct ProjectedViewport {
    pub bounds: Bounds<Pixels>,
    /// Fractional display rows, so neither deep offsets nor precise wheel
    /// motion need to round through a document-sized pixel coordinate.
    pub top: f64,
    pub line_height: Pixels,
}

impl ProjectedViewport {
    pub(super) fn new(bounds: Bounds<Pixels>, top: f64, line_height: Pixels, total: usize) -> Self {
        let page = f64::from(bounds.size.height.as_f32()) / f64::from(line_height.as_f32());
        Self {
            bounds,
            top: top.clamp(0., (total as f64 - page).max(0.)),
            line_height,
        }
    }

    pub(super) fn page(self) -> f64 {
        f64::from(self.bounds.size.height.as_f32()) / f64::from(self.line_height.as_f32())
    }

    pub(super) fn visible(self) -> Range<usize> {
        self.top.floor() as usize..(self.top + self.page()).ceil() as usize
    }

    pub(super) fn position(self, visual: usize) -> Pixels {
        self.line_height * (visual as f64 - self.top) as f32
    }

    pub(super) fn row_at(self, y: Pixels) -> usize {
        (self.top + f64::from(((y - self.bounds.top()) / self.line_height).max(0.))) as usize
    }

    fn band(self, display: &Range<usize>, total: usize) -> (Pixels, Pixels, Option<Pixels>) {
        let clip = |row| self.position(row).clamp(px(0.), self.bounds.size.height);
        if display.is_empty()
            && (self.visible().contains(&display.start)
                || (display.start == total && self.visible().end == total))
        {
            let height = self.bounds.size.height.min(px(3.));
            let top = clip(display.start).min(self.bounds.size.height - height);
            return (top, top + height, Some(top + height / 2.));
        }
        let top = clip(display.start);
        let bottom = clip(display.end);
        (top, bottom, (bottom > top).then(|| (top + bottom) / 2.))
    }
}

#[derive(Default, PartialEq)]
pub(super) struct GutterGeometry {
    pub(super) layout: Option<GutterLayout>,
    pub(super) bands: Vec<VisibleBand>,
}

impl GutterGeometry {
    pub(super) fn clear(&mut self) -> bool {
        self.layout = None;
        let had_bands = !self.bands.is_empty();
        self.bands.clear();
        had_bands
    }
}

pub fn composing(editor: &Entity<EditorState>, window: &mut Window, cx: &mut App) -> bool {
    editor.update(cx, |state, cx| {
        state.marked_text_range(window, cx).is_some()
    })
}

pub(super) fn wrapped_caret_row(editor: &EditorState) -> Option<usize> {
    let text = editor.text();
    let map = editor.display_map();
    if map.display_row_count() == 0
        || !map.folded_ranges().is_empty()
        || !crate::delta::same_snapshot(text, map.text())
    {
        return None;
    }
    let head = editor.cursor();
    let at = text.offset_to_point(head);
    let point = map.buffer_pos_to_display_pos(BufferPoint::new(at.row, at.column));
    if point.col == 0 && at.column != 0 {
        // Two displayed rows share this byte. The mounted editor's measured
        // caret distinguishes the end of the first from the start of the next.
        let (caret, height) = editor.cursor_layout()?;
        let start_of_next_row = editor.range_to_bounds(&(head..head))?;
        let distance = (start_of_next_row.top() - caret.top()) / height;
        if (0.5..1.5).contains(&distance) {
            return point.row.checked_sub(1);
        }
        if !(-0.5..0.5).contains(&distance) {
            return None;
        }
    }
    Some(point.row)
}

pub(super) struct Viewport<'a> {
    editor: &'a EditorState,
    visible: Range<usize>,
    bounds: Bounds<Pixels>,
}

impl<'a> Viewport<'a> {
    pub(super) fn new(editor: &'a EditorState) -> Option<Self> {
        let bounds = editor.input_bounds();
        if bounds.size.height <= px(0.) || bounds.size.width <= px(0.) {
            return None;
        }
        Some(Self {
            editor,
            visible: editor.visible_row_range()?,
            bounds,
        })
    }

    pub(super) fn rows(&self) -> &Range<usize> {
        &self.visible
    }

    /// A full-width band in the current editor layout. Empty diff sides are
    /// shown in the gutter only: they have no text rows to paint.
    pub(super) fn line_fill(&self, rows: Range<u32>) -> Option<Bounds<Pixels>> {
        if rows.is_empty()
            || rows.end as usize <= self.visible.start
            || rows.start as usize >= self.visible.end
        {
            return None;
        }
        let top = self.y(rows.start as usize)?;
        let bottom = self.y(rows.end as usize)?;
        (bottom > top).then(|| {
            Bounds::new(
                self.bounds.origin + point(px(0.), top),
                size(self.bounds.size.width, bottom - top),
            )
        })
    }

    fn y(&self, row: usize) -> Option<Pixels> {
        if row < self.visible.start {
            return Some(px(0.));
        }
        let count = self.editor.text().lines_len();
        if row == count && self.visible.contains(&count.saturating_sub(1)) {
            let end = self.editor.text().len();
            let bottom = self.editor.range_to_bounds(&(end..end))?.bottom();
            return Some((bottom - self.bounds.origin.y).clamp(px(0.), self.bounds.size.height));
        }
        if row >= self.visible.end {
            return Some(self.bounds.size.height);
        }
        let offset = self.editor.text().line_start_offset(row);
        let bounds = self.editor.range_to_bounds(&(offset..offset))?;
        Some((bounds.origin.y - self.bounds.origin.y).clamp(px(0.), self.bounds.size.height))
    }

    fn band(&self, lines: Range<u32>) -> Option<(Pixels, Pixels, Option<Pixels>)> {
        let mut top = self.y(lines.start as usize)?;
        let mut bottom = self.y(lines.end as usize)?;
        let height = self.bounds.size.height;
        let anchor_visible = lines.is_empty()
            && (self.visible.contains(&(lines.start as usize))
                || (lines.start as usize == self.editor.text().lines_len()
                    && lines.start as usize == self.visible.end));
        let span_visible = !lines.is_empty() && bottom > top;
        if anchor_visible && height >= px(3.) {
            top = top.min(height - px(3.));
            bottom = top + px(3.);
        }
        let arrow = (anchor_visible || span_visible).then(|| (top + bottom) / 2.);
        Some((top, bottom.max(top), arrow))
    }
}

fn place_arrow(center: Pixels, height: Pixels, previous: Option<Pixels>) -> Option<Pixels> {
    let min = previous.map_or(px(1.), |y| y + px(ARROW_SIZE + ARROW_GAP));
    let max = height - px(ARROW_SIZE + 1.);
    let top = (center - px(ARROW_SIZE / 2.)).min(max).max(min);
    (top <= max).then_some(top)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn crowded_arrow_anchors_use_available_space_without_overlap() {
    let first = place_arrow(px(12.), px(80.), None);
    let second = place_arrow(px(20.), px(80.), first);
    let third = place_arrow(px(32.), px(80.), second);
    assert_eq!(
        [first, second, third],
        [Some(px(1.)), Some(px(27.)), Some(px(53.))]
    );
    assert_eq!(place_arrow(px(65.), px(80.), third), None);
    assert_eq!(place_arrow(px(4.), px(25.), None), None);
    assert_eq!(place_arrow(px(4.), px(26.), None), Some(px(1.)));
}

// Each pane sees one contiguous range of change indices. Visit their union
// in document order even when the user scrolls the panes far apart.
fn visible_indices([a, b]: [Range<usize>; 2]) -> impl Iterator<Item = usize> {
    let (first, second) = if a.start <= b.start { (a, b) } else { (b, a) };
    let next = first.end.max(second.start)..second.end;
    first.chain(next)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn independent_viewports_visit_each_visible_change_once_in_order() {
    for first in 0..5 {
        for first_end in first..=5 {
            for second in 0..5 {
                for second_end in second..=5 {
                    let panels = [first..first_end, second..second_end];
                    let expected = (0..5).filter(|i| panels.iter().any(|range| range.contains(i)));
                    assert!(visible_indices(panels.clone()).eq(expected), "{panels:?}");
                }
            }
        }
    }
    assert!(visible_indices([999_998..1_000_000, 0..1]).eq([0, 999_998, 999_999]));
}

pub(super) fn visible_bands(
    editors: [&EditorState; 2],
    window: &Window,
    chunks: &[ChunkView],
) -> GutterGeometry {
    visible_bands_with(
        editors,
        window,
        chunks,
        |chunk, index| chunk.lines(Side::ALL[index]),
        |chunk| Some(chunk.kind),
    )
}

pub(super) fn projected_bands<const N: usize>(
    panes: [ProjectedViewport; 2],
    rows: &crate::alignment_rows::AlignedRows<N>,
    native_sides: [Option<usize>; 2],
    kind: impl Fn(usize) -> Option<&'static str>,
) -> GutterGeometry {
    let indices = visible_indices(std::array::from_fn(|i| {
        rows.visible_changes(panes[i].visible(), native_sides[i])
    }));
    let mut previous = [None; 2];
    let bands: Vec<_> = indices
        .filter_map(|index| {
            let kind = kind(index)?;
            let [(lt, lb, left), (rt, rb, right)] = [0, 1].map(|i| {
                let side = native_sides[i];
                let range = rows.change_in_pane(index, side).expect("visible change");
                panes[i].band(
                    &range,
                    side.map_or_else(|| rows.len(), |s| rows.line_count(s)),
                )
            });
            if left.is_none() && right.is_none() {
                return None;
            }
            let mut arrow = [left, right];
            for (i, center) in arrow.iter_mut().enumerate() {
                *center =
                    center.and_then(|y| place_arrow(y, panes[i].bounds.size.height, previous[i]));
                if center.is_some() {
                    previous[i] = *center;
                }
            }
            Some(VisibleBand {
                index,
                kind,
                top: [lt, rt],
                bottom: [lb, rb],
                arrow,
            })
        })
        .collect();
    GutterGeometry {
        layout: (!bands.is_empty()).then_some(GutterLayout::Projected(panes)),
        bands,
    }
}

#[::core::prelude::v1::test]
fn independent_gutters_use_each_panes_rows_and_keep_the_eof_anchor() {
    let rows = crate::alignment_rows::AlignedRows::new(
        [6, 9, 8],
        [[2..2, 2..4, 2..3], [6..6, 8..9, 7..8]],
    )
    .unwrap();
    let bounds = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(60.)));
    let views = [
        ProjectedViewport::new(bounds, 3., px(20.), 6),
        ProjectedViewport::new(bounds, 6., px(20.), 9),
    ];
    let gutter = projected_bands(views, &rows, [Some(0), Some(1)], |_| Some("insert"));
    assert_eq!(gutter.bands.len(), 1);
    let band = &gutter.bands[0];
    assert_eq!(band.index, 1);
    assert_eq!(band.top, [px(57.), px(40.)]);
    assert_eq!(band.bottom, [px(60.), px(60.)]);
    assert!(band.arrow.iter().all(Option::is_some));
}

pub(super) fn visible_bands_with<C>(
    editors: [&EditorState; 2],
    window: &Window,
    chunks: &[C],
    lines: impl Fn(&C, usize) -> Range<u32>,
    kind: impl Fn(&C) -> Option<&'static str>,
) -> GutterGeometry {
    let [Some(left), Some(right)] = editors.map(Viewport::new) else {
        return GutterGeometry::default();
    };
    let viewports = [left, right];
    let indices = visible_indices(std::array::from_fn(|side| {
        let view = &viewports[side];
        let start = chunks.partition_point(|c| (lines(c, side).end as usize) < view.visible.start);
        let count =
            chunks[start..].partition_point(|c| lines(c, side).start as usize <= view.visible.end);
        start..start + count
    }));
    let mut last_arrow = [None; 2];
    let bands: Vec<_> = indices
        .filter_map(|index| {
            let chunk = &chunks[index];
            let kind = kind(chunk)?;
            let (lt, lb, la) = viewports[0].band(lines(chunk, 0))?;
            let (rt, rb, ra) = viewports[1].band(lines(chunk, 1))?;
            if lb <= lt && rb <= rt {
                return None;
            }
            let mut arrow = [la, ra];
            for (i, y) in arrow.iter_mut().enumerate() {
                *y = y.and_then(|center| {
                    place_arrow(center, viewports[i].bounds.size.height, last_arrow[i])
                });
                if y.is_some() {
                    last_arrow[i] = *y;
                }
            }
            Some(VisibleBand {
                index,
                kind,
                top: [lt, rt],
                bottom: [lb, rb],
                arrow,
            })
        })
        .collect();
    GutterGeometry {
        layout: (!bands.is_empty()).then(|| GutterLayout::new(editors, window)),
        bands,
    }
}

pub fn line_at_anchor(editor: &EditorState) -> Option<f64> {
    let map = editor.display_map();
    let line_height = f64::from(editor.line_height()?.as_f32());
    let rows = map.display_row_count();
    if line_height <= 0. || rows == 0 {
        return None;
    }
    let center = editor.input_bounds().size.height * 0.5;
    let display = (f64::from((center - editor.scroll_offset().y).as_f32()) / line_height)
        .clamp(0., rows as f64);
    let row = map.display_row_to_buffer_line((display as usize).min(rows - 1));
    let span = map.buffer_line_to_display_row_range(row)?;
    let fraction = (display - span.start as f64) / span.len().max(1) as f64;
    Some(row as f64 + fraction)
}

pub fn scroll_to_line(editor: &EditorState, line: f64) -> Option<Pixels> {
    let map = editor.display_map();
    let count = map.buffer_line_count();
    if count == 0 {
        return None;
    }
    let row = (line as usize).min(count - 1);
    let span = map.buffer_line_to_display_row_range(row)?;
    let fraction = (line - row as f64).clamp(0., 1.);
    let display = span.start as f64 + fraction * span.len() as f64;
    Some(px(-(display as f32) * editor.line_height()?.as_f32()))
}

pub fn offset_for_anchor(editor: &EditorState, line: f64) -> Option<Pixels> {
    let y = scroll_to_line(editor, line)? + editor.input_bounds().size.height * 0.5;
    Some(y.min(px(0.)))
}

pub fn center_selection(
    editor: &mut EditorState,
    range: Range<usize>,
    cx: &mut Context<EditorState>,
) {
    let offset = range.start;
    editor.set_selected_range(range, cx);
    let position = editor.text().offset_to_point(offset);
    if let Some(height) = editor.line_height() {
        let row = editor
            .display_map()
            .buffer_pos_to_display_pos(BufferPoint::new(position.row, position.column))
            .row;
        let y = (editor.input_bounds().size.height / 2. - height * row).min(px(0.));
        editor.set_scroll_offset(point(editor.scroll_offset().x, y), cx);
    }
}

pub(super) fn reveal_column(
    editor: &mut EditorState,
    offset: usize,
    cx: &mut Context<EditorState>,
) {
    let row = editor.text().offset_to_point(offset).row;
    if !editor
        .visible_row_range()
        .is_some_and(|visible| visible.contains(&row))
    {
        return;
    }
    let Some(caret) = editor.range_to_bounds(&(offset..offset)) else {
        return;
    };
    let viewport = editor.input_bounds();
    let margin = px(36.).min(viewport.size.width / 4.);
    let mut scroll = editor.scroll_offset();
    if caret.left() > viewport.right() - margin {
        scroll.x += viewport.right() - margin - caret.left();
    } else if caret.left() < viewport.left() + margin && scroll.x < px(0.) {
        scroll.x = (scroll.x + viewport.left() + margin - caret.left()).min(px(0.));
    } else {
        return;
    }
    editor.set_scroll_offset(scroll, cx);
}
