//! Bounded, display-only decorations. Byte ranges always refer to committed editor text.

use std::{cell::Cell, ops::Range, rc::Rc, sync::Arc};

use ccmp_service::{ChunkView, DocMeta, MergePane, TripleDiff};
use unicode_properties::general_category::{GeneralCategoryGroup, UnicodeGeneralCategory};
use gpui_kit::{
    component::{
        ActiveTheme,
        input::{GutterDecoration, RangeDecoration, RangeDecorationStyle, Rope, RopeExt, TextDecoration},
    },
    *,
};

use super::{ComparisonRevision, PairStamp, Side, Workspace, delta, geometry, ui::Palette};

const BINS: usize = 160;
const INLINE_ROWS_PER_CHUNK: usize = 400;
const INLINE_UTF16_UNITS: usize = 100_000;
const LINE_PAIR_UTF16_UNITS: usize = 8_000;
mod word_lcs;

const LINE_PAIR_LCS_CELLS: usize = 250_000;

pub(super) fn fast_view(doc: &DocMeta) -> bool {
    fast_view_size(doc.byte_length, doc.line_count as usize)
}

pub(super) fn fast_view_size(bytes: usize, lines: usize) -> bool {
    bytes >= 4 * 1024 * 1024 || lines >= 100_000
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tone {
    Changed,
    Inserted,
    Deleted,
    Conflict,
}

impl Tone {
    fn of(kind: &str) -> Option<Self> {
        match kind {
            "equal" => None,
            "insert" => Some(Self::Inserted),
            "delete" => Some(Self::Deleted),
            "conflict" => Some(Self::Conflict),
            _ => Some(Self::Changed),
        }
    }

    fn color(self, p: Palette) -> Rgba {
        match self {
            Self::Changed => p.changed,
            Self::Inserted => p.added,
            Self::Deleted => p.removed,
            Self::Conflict => p.conflict,
        }
    }
}

pub(super) enum LineFills {
    Pair(Arc<ccmp_service::DiffResult>),
    Merge(Arc<TripleDiff>),
}

impl LineFills {
    pub(super) fn color(&self, index: usize, palette: Palette) -> Option<Rgba> {
        let kind = match self {
            Self::Pair(diff) => diff.chunks.get(index)?.kind,
            Self::Merge(diff) => diff.chunks.get(index)?.kind,
        };
        Tone::of(kind).map(|tone| tone.color(palette))
    }

    fn is_empty(&self) -> bool {
        match self {
            Self::Pair(diff) => diff.chunks.is_empty(),
            Self::Merge(diff) => diff.chunks.is_empty(),
        }
    }
}

fn visible_line_fills<C>(
    viewport: &geometry::Viewport<'_>,
    chunks: &[C],
    rows: impl Fn(&C) -> Range<u32>,
    kind: impl Fn(&C) -> &'static str,
    mut visit: impl FnMut(Bounds<Pixels>, Tone),
) {
    let visible = viewport.rows();
    let first = chunks.partition_point(|chunk| rows(chunk).end as usize <= visible.start);
    for chunk in &chunks[first..] {
        let rows = rows(chunk);
        if rows.start as usize >= visible.end {
            break;
        }
        if let Some(tone) = Tone::of(kind(chunk))
            && let Some(bounds) = viewport.line_fill(rows)
        {
            visit(bounds, tone);
        }
    }
}

#[derive(Debug)]
pub(super) struct Overview {
    bins: [[Option<Tone>; BINS]; 3],
    lines: [usize; 3],
}

impl Overview {
    fn new(lines: [usize; 3]) -> Self {
        Self {
            bins: [[None; BINS]; 3],
            lines,
        }
    }

    fn mark(&mut self, side: Side, lines: Range<u32>, tone: Tone) {
        let side = side.index();
        let count = self.lines[side].max(1) as u64;
        let bin = |row: u32| ((u64::from(row) * BINS as u64) / count).min(BINS as u64 - 1) as usize;
        let start = bin(lines.start);
        let end = bin(lines.end.saturating_sub(1).max(lines.start));
        for slot in &mut self.bins[side][start..=end] {
            *slot = (*slot).max(Some(tone));
        }
    }

    pub(super) fn pair(chunks: &[ChunkView], lines: [usize; 3]) -> Self {
        let mut overview = Self::new(lines);
        for chunk in chunks {
            let Some(tone) = Tone::of(chunk.kind) else {
                continue;
            };
            overview.mark(Side::Left, chunk.base_start..chunk.base_end, tone);
            overview.mark(Side::Right, chunk.target_start..chunk.target_end, tone);
        }
        overview
    }

    pub(super) fn merge(diff: &TripleDiff, lines: [usize; 3]) -> Self {
        let mut overview = Self::new(lines);
        for chunk in &diff.chunks {
            let Some(tone) = Tone::of(chunk.kind) else {
                continue;
            };
            for (side, pane) in [
                (Side::Left, MergePane::Local),
                (Side::Result, MergePane::Result),
                (Side::Right, MergePane::Remote),
            ] {
                overview.mark(side, chunk.lines(pane), tone);
            }
        }
        overview
    }

    fn line_at(&self, side: Side, fraction: f32) -> usize {
        let count = self.lines[side.index()];
        ((fraction.clamp(0., 1.) * count as f32) as usize).min(count.saturating_sub(1))
    }
}

#[derive(PartialEq, Eq)]
pub(super) struct InlineKey {
    stamp: PairStamp,
    rows: [Range<usize>; 2],
    dark: bool,
}

#[derive(PartialEq, Eq)]
pub(super) struct LineMarksKey {
    revision: ComparisonRevision,
    visible: [Option<Range<usize>>; 3],
    dark: bool,
}

fn gutter_marks<C>(
    chunks: &[C],
    lines: impl Fn(&C) -> Range<u32>,
    tone: impl Fn(&C) -> Option<Tone>,
    text: &Rope,
    visible: &Range<usize>,
    p: Palette,
) -> Vec<GutterDecoration> {
    let count = text.lines_len();
    let offset = |row: usize| {
        if row >= count {
            text.len()
        } else {
            text.line_start_offset(row)
        }
    };
    let first = chunks.partition_point(|chunk| (lines(chunk).end as usize) < visible.start);
    chunks[first..]
        .iter()
        .map(|chunk| (chunk, lines(chunk)))
        .take_while(|(_, rows)| (rows.start as usize) <= visible.end)
        .filter_map(|(chunk, rows)| {
            let tone = tone(chunk)?;
            let start = rows.start as usize;
            let end = rows.end as usize;
            let bytes = if rows.is_empty() {
                if !visible.contains(&start) && !(start == count && visible.end >= count) {
                    return None;
                }
                let at = offset(start);
                at..at
            } else {
                let from = start.max(visible.start);
                let to = end.min(visible.end).min(count);
                if from >= to {
                    return None;
                }
                offset(from)..offset(to)
            };
            Some(GutterDecoration::new(bytes).with_color(tone.color(p).into()))
        })
        .collect()
}

impl Workspace {
    #[cfg(any(test, all(windows, feature = "windows-qa")))]
    pub(super) fn pair_frame_is_current(&self, aligned: bool, window: &Window, cx: &App) -> bool {
        let Some((stamp, diff)) = self.diff.as_ref() else {
            return false;
        };
        if self.revision() != Some(*stamp) || self.calculating {
            return false;
        }
        let editors = Side::ALL.map(|side| self.pane(side).editor.read(cx));
        if aligned {
            let Some(rows) = self.projected_rows(cx) else {
                return false;
            };
            let [Some(left), Some(right)] =
                Side::ALL.map(|side| self.alignment.measured_viewport(side))
            else {
                return false;
            };
            let panes = [left, right];
            if !self
                .gutter_projection(Side::ALL, &rows)
                .is_current(panes, editors, window)
            {
                return false;
            }
            match self.gutter.layout {
                Some(geometry::GutterLayout::Projected(measured)) => measured == panes,
                Some(geometry::GutterLayout::Native { .. }) => false,
                None => Side::ALL.into_iter().zip(panes).all(|(side, pane)| {
                    let native = (!self.display.align_changes).then_some(side.index());
                    rows.visible_changes(pane.visible(), native).is_empty()
                }),
            }
        } else {
            match self.gutter.layout {
                Some(layout @ geometry::GutterLayout::Native { .. }) => {
                    layout.is_current(editors, window)
                }
                Some(geometry::GutterLayout::Projected(_)) => false,
                // The gutter omits its layout when no differences are
                // visible, including equal text and off-screen changes.
                None => editors
                    .iter()
                    .all(|editor| geometry::Viewport::new(editor).is_some())
                    && geometry::visible_bands(editors, window, &diff.chunks).bands.is_empty(),
            }
        }
    }

    pub(super) fn current_line_fills(&self) -> Option<LineFills> {
        match self.comparison_revision()? {
            ComparisonRevision::Pair(revision) => {
                let (shown, diff) = self.diff.as_ref()?;
                (*shown == revision).then(|| LineFills::Pair(diff.clone()))
            }
            ComparisonRevision::Merge(revision) => {
                let (shown, diff) = self.merge.as_ref()?.diff.as_ref()?;
                (*shown == revision).then(|| LineFills::Merge(diff.clone()))
            }
        }
    }

    pub(super) fn render_line_fills(&self, side: Side, p: Palette) -> Option<impl IntoElement> {
        let fills = self.current_line_fills()?;
        let points = (self.merge.is_none() && !self.rules.points.is_empty())
            .then(|| self.rules.points.clone());
        if fills.is_empty() && points.is_none() {
            return None;
        }
        let editor = self.pane(side).editor.clone();
        let committed = self.pane(side).committed.clone();
        Some(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    // The canvas paints below the transparent editor. By paint time all
                    // children have completed prepaint, so use this frame's editor layout.
                    let editor = editor.read(cx);
                    if !delta::same_snapshot(&committed, editor.text()) {
                        return;
                    }
                    let Some(viewport) = geometry::Viewport::new(editor) else {
                        return;
                    };
                    let mut paint = |area: Bounds<Pixels>, color: Hsla| {
                        let area = bounds.intersect(&area);
                        if area.size.width > px(0.) && area.size.height > px(0.) {
                            window.paint_quad(fill(area, color));
                        }
                    };
                    let change = |area, tone: Tone| {
                        paint(area, Hsla::from(tone.color(p)).opacity(0.14));
                    };
                    match &fills {
                        LineFills::Pair(diff) => visible_line_fills(
                            &viewport,
                            &diff.chunks,
                            |chunk| chunk.lines(side.pair_side()),
                            |chunk| chunk.kind,
                            change,
                        ),
                        LineFills::Merge(diff) => visible_line_fills(
                            &viewport,
                            &diff.chunks,
                            |chunk| chunk.lines(side.merge_pane()),
                            |chunk| chunk.kind,
                            change,
                        ),
                    }
                    if let Some(points) = &points {
                        let line = |point: &ccmp_service::SyncPoint| {
                            if side == Side::Left {
                                point.base
                            } else {
                                point.target
                            }
                        };
                        let first = points.partition_point(|point| {
                            (line(point) as usize) < viewport.rows().start
                        });
                        for point in &points[first..] {
                            let row = line(point);
                            if row as usize >= viewport.rows().end {
                                break;
                            }
                            if let Some(area) = viewport.line_fill(row..row.saturating_add(1)) {
                                paint(area, Hsla::from(p.teal).opacity(0.09));
                            }
                        }
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
    }

    pub(super) fn clear_line_marks(&mut self, cx: &mut App) {
        if self.line_marks_key.take().is_some() {
            for &side in self.sides() {
                self.pane(side).line_marks.clear(cx);
            }
        }
    }

    pub(super) fn paint_line_marks(&mut self, cx: &mut Context<Self>) {
        let pair = self.diff.as_ref();
        let merge = self.merge.as_ref().and_then(|merge| merge.diff.as_ref());
        let shown = pair
            .map(|(stamp, _)| ComparisonRevision::Pair(*stamp))
            .or_else(|| merge.map(|(stamp, _)| ComparisonRevision::Merge(*stamp)));
        let Some(revision) =
            shown.filter(|shown| self.visible && self.comparison_revision() == Some(*shown))
        else {
            self.clear_line_marks(cx);
            return;
        };
        let mut visible = [None, None, None];
        for &side in self.sides() {
            visible[side.index()] = self.pane(side).editor.read(cx).visible_row_range();
        }
        let key = LineMarksKey {
            revision,
            visible,
            dark: cx.theme().mode.is_dark(),
        };
        if self.line_marks_key.as_ref() == Some(&key) {
            return;
        }
        let p = Palette::current(cx);
        for &side in self.sides() {
            let pane = self.pane(side);
            let marks = key.visible[side.index()]
                .as_ref()
                .map_or_else(Vec::new, |visible| {
                    if let Some((_, diff)) = pair {
                        gutter_marks(
                            &diff.chunks,
                            |chunk| chunk.lines(side.pair_side()),
                            |chunk| Tone::of(chunk.kind),
                            &pane.committed,
                            visible,
                            p,
                        )
                    } else if let Some((_, diff)) = merge {
                        gutter_marks(
                            &diff.chunks,
                            |chunk| chunk.lines(side.merge_pane()),
                            |chunk| {
                                if side
                                    .merge_source()
                                    .is_some_and(|source| !chunk.changed_on(source))
                                {
                                    None
                                } else {
                                    Tone::of(chunk.kind)
                                }
                            },
                            &pane.committed,
                            visible,
                            p,
                        )
                    } else {
                        Vec::new()
                    }
                });
            pane.line_marks.set(marks, cx);
        }
        self.line_marks_key = Some(key);
    }

    pub(super) fn clear_sync_marks(&mut self, cx: &mut App) {
        if self.sync_marks_key.take().is_some() {
            for side in Side::ALL {
                if let Some(marks) = self.panes[side.index()].sync_marks.take() {
                    marks.dispose(cx);
                }
            }
            self.scroll_sync.rebase_after_layout();
        }
    }

    pub(super) fn paint_sync_marks(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.revision().filter(|_| !self.rules.points.is_empty()) else {
            self.clear_sync_marks(cx);
            return;
        };
        let key = (stamp, cx.theme().mode.is_dark());
        if self.sync_marks_key == Some(key) {
            return;
        }
        let color = Palette::current(cx).teal.into();
        let line_counts = Side::ALL.map(|side| self.pane(side).editor.read(cx).text().lines_len());
        let installing = self.sync_marks_key.is_none();
        for side in Side::ALL {
            let pane = &mut self.panes[side.index()];
            let text = pane.editor.read(cx).text();
            let decorations = self
                .rules
                .points
                .iter()
                .filter_map(|point| {
                    if point.base as usize >= line_counts[0]
                        || point.target as usize >= line_counts[1]
                    {
                        return None;
                    }
                    let row = if side == Side::Left {
                        point.base
                    } else {
                        point.target
                    } as usize;
                    if row >= text.lines_len() {
                        return None;
                    }
                    let from = text.line_start_offset(row);
                    let to = if row + 1 < text.lines_len() {
                        text.line_start_offset(row + 1)
                    } else {
                        text.len()
                    };
                    Some(GutterDecoration::new(from..to).with_color(color))
                })
                .collect();
            if let Some(marks) = &pane.sync_marks {
                marks.set(decorations, cx);
            } else {
                pane.sync_marks = Some(pane.editor.update(cx, |editor, cx| {
                    editor.create_gutter_decorations_collection(decorations, cx)
                }));
            }
        }
        self.sync_marks_key = Some(key);
        if installing {
            self.scroll_sync.rebase_after_layout();
        }
    }

    pub(super) fn clear_inline(&mut self, cx: &mut App) {
        if self.inline_key.take().is_some() {
            for side in Side::ALL {
                self.pane(side).inline.clear(cx);
                self.pane(side).inline_ink.clear(cx);
            }
        }
    }

    pub(super) fn projected_inline_ranges(&self, side: Side, cx: &App) -> Vec<Range<usize>> {
        if self.display.inline_changes
            && side != Side::Result
            && self.inline_key.as_ref().is_some_and(|key| {
                self.revision() == Some(key.stamp) && key.dark == cx.theme().mode.is_dark()
            })
        {
            self.pane(side).inline.get_ranges(cx)
        } else {
            Vec::new()
        }
    }

    pub(super) fn paint_inline(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !self.visible
            || !self.display.inline_changes
            || Side::ALL
                .iter()
                .any(|&side| self.pane(side).doc.as_ref().is_none_or(fast_view))
        {
            self.clear_inline(cx);
            return;
        }
        let Some((stamp, diff)) = self
            .diff
            .as_ref()
            .filter(|(stamp, _)| self.revision() == Some(*stamp))
        else {
            self.clear_inline(cx);
            return;
        };
        let projection = self.projected_rows(cx);
        let [Some(left), Some(right)] = Side::ALL.map(|side| {
            let editor = self.pane(side).editor.read(cx);
            projection
                .as_ref()
                .and_then(|rows| self.projected_logical_rows(side, rows, editor, window))
                .or_else(|| editor.visible_row_range())
        }) else {
            self.clear_inline(cx);
            return;
        };
        let key = InlineKey {
            stamp: *stamp,
            rows: [left, right],
            dark: cx.theme().mode.is_dark(),
        };
        if self.inline_key.as_ref() == Some(&key) {
            return;
        }
        let text = Side::ALL.map(|side| &self.pane(side).committed);
        let marks = visible_inline(text, &key.rows, &diff.chunks);
        self.inline_key = Some(key);
        let p = Palette::current(cx);
        for (side, spans) in Side::ALL.into_iter().zip(marks) {
            let color = p.inline_fill(side);
            let style = gpui_kit::HighlightStyle {
                color: Some(p.inline_ink(side)),
                ..Default::default()
            };
            self.pane(side).inline_ink.set(
                spans.iter().map(|span| TextDecoration::new(span.clone(), style)).collect(),
                cx,
            );
            self.pane(side).inline.set(
                spans
                    .into_iter()
                    .map(|span| {
                        RangeDecoration::new(span)
                            .with_style(RangeDecorationStyle::Fill)
                            .with_color(color)
                    })
                    .collect(),
                cx,
            );
        }
        if projection.is_some() {
            cx.notify();
        }
    }

    pub(super) fn render_overview(
        &self,
        side: Side,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        if !self.display.overview || self.pane(side).doc.is_none() {
            return None;
        }
        let hit = self.pane(side).overview_bounds.clone();
        let prepaint_hit = hit.clone();
        let overview = self
            .overview
            .as_ref()
            .filter(|(stamp, _)| Some(*stamp) == self.comparison_revision())
            .cloned();
        let paint = overview.as_ref().map(|(_, overview)| overview.clone());
        Some(
            div()
                .id(("overview", side.index()))
                .w(px(10.))
                .h_full()
                .flex_shrink_0()
                .bg(p.inset)
                .border_l_1()
                .border_color(p.line)
                .aria_label(tr!(
                    "差异概览，点击跳到对应行",
                    "Change overview. Click to jump to a line."
                ))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        let Some((stamp, overview)) = &overview else {
                            return;
                        };
                        let bounds = hit.get();
                        if bounds.size.height <= px(0.)
                            || Some(*stamp) != this.comparison_revision()
                        {
                            return;
                        }
                        let editor = this.pane(side).editor.clone();
                        if geometry::composing(&editor, window, cx) {
                            return;
                        }
                        let fraction = (event.position.y - bounds.top()).as_f32()
                            / bounds.size.height.as_f32();
                        let row = overview.line_at(side, fraction);
                        this.panes[side.index()].cursors.mark(false);
                        editor.update(cx, |editor, cx| {
                            let offset = editor.text().line_start_offset(row);
                            geometry::center_selection(editor, offset..offset, cx);
                            editor.focus(window, cx);
                        });
                        this.active = side;
                        this.queue_frame(window, cx);
                        cx.notify();
                    }),
                )
                .child(
                    canvas(
                        move |bounds, _, _| prepaint_hit.set(bounds),
                        move |bounds, _, window, _| {
                            let Some(overview) = &paint else {
                                return;
                            };
                            let stride = bounds.size.height / BINS as f32;
                            let width = (bounds.size.width - px(2.)).max(px(0.));
                            for (bin, tone) in overview.bins[side.index()].iter().enumerate() {
                                if let Some(tone) = tone {
                                    let y = bounds.top() + stride * bin as f32;
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(bounds.left() + px(1.), y),
                                            size(
                                                width,
                                                stride.max(px(1.)).min(bounds.bottom() - y),
                                            ),
                                        ),
                                        tone.color(p),
                                    ));
                                }
                            }
                        },
                    )
                    .size_full(),
                ),
        )
    }
}

fn visible_inline(
    text: [&Rope; 2],
    rows: &[Range<usize>; 2],
    chunks: &[ChunkView],
) -> [Vec<Range<usize>>; 2] {
    let ranges = |chunk: &ChunkView| {
        [
            chunk.base_start as usize..chunk.base_end as usize,
            chunk.target_start as usize..chunk.target_end as usize,
        ]
    };
    // Scan the union of both visible chunk ranges in document order, even
    // when independent scrolling puts the right pane before the left.
    let mut windows = [0, 1].map(|side| {
        let first = chunks.partition_point(|chunk| ranges(chunk)[side].end <= rows[side].start);
        let end = chunks.partition_point(|chunk| ranges(chunk)[side].start < rows[side].end);
        first..end
    });
    windows.sort_by_key(|window| window.start);
    let [first, mut second] = windows;
    second.start = second.start.max(first.end);
    let mut marks = [Vec::new(), Vec::new()];
    let mut units = INLINE_UTF16_UNITS;
    for index in first.chain(second).filter(|&i| chunks[i].kind == "replace") {
        let ranges = ranges(&chunks[index]);
        let offsets = [0, 1].map(|side| {
            let count = ranges[side].len();
            rows[side]
                .start
                .saturating_sub(ranges[side].start)
                .min(count)
                ..rows[side].end.saturating_sub(ranges[side].start).min(count)
        });
        let wanted = offsets[0].clone().chain(
            offsets[1]
                .clone()
                .filter(|delta| !offsets[0].contains(delta)),
        );
        for delta in wanted.take(INLINE_ROWS_PER_CHUNK) {
            if units == 0 {
                return marks;
            }
            let line = [0, 1].map(|side| ranges[side].start + delta);
            // The shorter side has a display-only spacer. Never read the
            // real line following the hunk as its comparison partner.
            let start = [0, 1].map(|side| {
                if line[side] < ranges[side].end {
                    text[side].line_start_offset(line[side])
                } else {
                    text[side].len()
                }
            });
            let end = [0, 1].map(|side| {
                if line[side] >= ranges[side].end || line[side] + 1 == text[side].lines_len() {
                    text[side].len()
                } else {
                    text[side].line_start_offset(line[side] + 1) - 1
                }
            });
            let slices = [0, 1].map(|side| text[side].slice(start[side]..end[side]));
            let total = slices[0].len_utf16() + slices[1].len_utf16();
            if total > LINE_PAIR_UTF16_UNITS || total + 1 > units {
                continue;
            }
            units -= total + 1;
            let content = slices.map(|slice| slice.to_string());
            let word_marks = words(&content[0], &content[1]);
            for (side, spans) in word_marks.into_iter().enumerate() {
                if rows[side].contains(&line[side]) {
                    marks[side].extend(
                        spans
                            .into_iter()
                            .map(|span| start[side] + span.start..start[side] + span.end),
                    );
                }
            }
        }
    }
    marks
}

#[derive(Clone)]
struct Token<'a> {
    text: &'a str,
    span: Range<usize>,
    class: u8,
}

fn tokens(line: &str) -> Vec<Token<'_>> {
    let mut tokens: Vec<Token<'_>> = Vec::new();
    for (at, ch) in line.char_indices() {
        let end = at + ch.len_utf8();
        // ECMAScript \s includes FEFF and excludes NEXT LINE. Its \p{L}
        // excludes alphabetic combining marks that Rust's is_alphabetic includes.
        let class = if ch == '\u{feff}' || (ch != '\u{85}' && ch.is_whitespace()) {
            0
        } else if ch == '_' || ch.is_ascii_alphanumeric() || (!ch.is_ascii() && matches!(
            ch.general_category_group(), GeneralCategoryGroup::Letter | GeneralCategoryGroup::Number
        )) {
            1
        } else {
            2
        };
        if let Some(previous) = tokens
            .last_mut()
            .filter(|previous| previous.class == class && class != 2)
        {
            previous.span.end = end;
            previous.text = &line[previous.span.clone()];
        } else {
            tokens.push(Token {
                text: &line[at..end],
                span: at..end,
                class,
            });
        }
    }
    tokens
}

fn words(left: &str, right: &str) -> [Vec<Range<usize>>; 2] {
    let [a, b] = [left, right].map(|line| tokens(line.trim_end_matches('\n')));
    let same = |a: &Token<'_>, b: &Token<'_>| a.text == b.text;
    let prefix = a.iter().zip(&b).take_while(|(a, b)| same(a, b)).count();
    let suffix = a[prefix..]
        .iter()
        .rev()
        .zip(b[prefix..].iter().rev())
        .take_while(|(a, b)| same(a, b))
        .count();
    let (a, b) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    let mut marks: [Vec<Range<usize>>; 2] = [Vec::new(), Vec::new()];
    let mut push = |side: usize, token: &Token<'_>| {
        if token.class == 0 {
            return;
        }
        if let Some(last) = marks[side]
            .last_mut()
            .filter(|span| span.end == token.span.start)
        {
            last.end = token.span.end;
        } else {
            marks[side].push(token.span.clone());
        }
    };
    let (mut i, mut j) = (0, 0);
    if !a.is_empty() && !b.is_empty() && a.len() * b.len() <= LINE_PAIR_LCS_CELLS {
        let left: Vec<_> = a.iter().map(|token| token.text).collect();
        let right: Vec<_> = b.iter().map(|token| token.text).collect();
        for (x, y) in word_lcs::matches(&left, &right) {
            for token in &a[i..x] {
                push(0, token);
            }
            for token in &b[j..y] {
                push(1, token);
            }
            (i, j) = (x + 1, y + 1);
        }
    }
    for token in &a[i..] {
        push(0, token);
    }
    for token in &b[j..] {
        push(1, token);
    }
    marks
}

pub(super) type CurrentOverview = (ComparisonRevision, Arc<Overview>);
pub(super) type OverviewBounds = Rc<Cell<Bounds<Pixels>>>;

#[cfg(test)]
mod tests {
    use super::{
        BINS, ChunkView, Overview, Rope, Side, Tone, geometry, visible_inline, visible_line_fills,
    };
    use crate::workspace_tests::Harness;
    use gpui_kit::{TestAppContext, component::input::RopeExt, point, px};

    #[gpui_test_core::test]
    fn full_width_fills_follow_wrapped_rows_and_skip_missing_sides(cx: &mut TestAppContext) {
        let left = "start\ncommon\n";
        let right = format!("start\n{}\ncommon\n", "added 甲 😀 ".repeat(48));
        let h = Harness::open(cx, left.as_bytes(), right.as_bytes());
        let verify = |cx: &mut TestAppContext, wrapped: bool| {
            h.update(cx, |view, _, cx| {
                let (_, diff) = view.diff.as_ref().unwrap();
                assert_eq!(diff.chunks.len(), 1);
                assert_eq!(diff.chunks[0].kind, "insert");
                let fills = Side::ALL.map(|side| {
                    let editor = view.pane(side).editor.read(cx);
                    let viewport = geometry::Viewport::new(editor).unwrap();
                    let mut fills = Vec::new();
                    visible_line_fills(
                        &viewport,
                        &diff.chunks,
                        |chunk| chunk.lines(side.pair_side()),
                        |chunk| chunk.kind,
                        |bounds, tone| fills.push((bounds, tone)),
                    );
                    fills
                });
                assert!(fills[0].is_empty());
                let [(rect, Tone::Inserted)] = fills[1].as_slice() else {
                    panic!("one painted insertion")
                };
                let editor = view.pane(Side::Right).editor.read(cx);
                let viewport = editor.input_bounds();
                let start = editor.text().line_start_offset(1);
                let end = editor.text().line_start_offset(2);
                assert_eq!(rect.left(), viewport.left());
                assert_eq!(rect.right(), viewport.right());
                assert_eq!(
                    rect.top(),
                    editor
                        .range_to_bounds(&(start..start))
                        .unwrap()
                        .top()
                        .max(viewport.top())
                );
                assert_eq!(
                    rect.bottom(),
                    editor
                        .range_to_bounds(&(end..end))
                        .unwrap()
                        .top()
                        .min(viewport.bottom())
                );
                assert_eq!(rect.size.height > editor.line_height().unwrap(), wrapped);
            });
        };
        verify(cx, false);
        h.update(cx, |view, window, cx| {
            view.run_display_command(crate::ui::DisplayCommand::Wrap, window, cx)
        });
        h.resize(cx, 960., 730.);
        for _ in 0..3 {
            h.frame(cx);
        }
        verify(cx, true);
        h.update(cx, |view, _, cx| {
            view.pane(Side::Right).editor.update(cx, |editor, cx| {
                editor.set_scroll_offset(point(px(0.), px(-35.)), cx);
            });
        });
        h.frame(cx);
        verify(cx, true);

        h.update(cx, |view, window, cx| {
            view.pane(Side::Right).editor.update(cx, |editor, cx| {
                editor.set_selected_range(0..0, cx);
                editor.replace("change ", window, cx);
            });
        });
        h.update(cx, |view, _, cx| {
            assert!(
                view.render_line_fills(Side::Right, super::Palette::current(cx))
                    .is_none()
            );
        });
    }

    #[test]
    fn inline_limit_counts_utf16_units_excluding_line_breaks() {
        for (tail, expected) in [
            ("甲".repeat(3998), true),
            ("😀".repeat(1999), true),
            ("甲".repeat(3999), false),
            ("😀".repeat(2000), false),
        ] {
            let left = Rope::from(format!("A {tail}\nnext").as_str());
            let right = Rope::from(format!("B {tail}\nnext").as_str());
            let change = ChunkView {
                kind: "replace",
                base_start: 0,
                base_end: 1,
                target_start: 0,
                target_end: 1,
            };
            let marks = visible_inline([&left, &right], &[0..1, 0..1], &[change]);
            for side in marks {
                if expected {
                    assert_eq!(side, vec![0..1]);
                } else {
                    assert!(side.is_empty());
                }
            }
        }
    }

    #[test]
    fn native_word_spans_match_desktop_unicode_boundaries() {
        type Case = (String, String, Vec<[usize; 2]>, Vec<[usize; 2]>);
        let cases: Vec<Case> = serde_json::from_str(include_str!("../../../tests/fixtures/inline-unicode.json")).unwrap();
        for (left, right, left_expected, right_expected) in cases {
            let [a, b] = super::words(&left, &right);
            for (text, spans, expected) in [(&left, a, left_expected), (&right, b, right_expected)] {
                let actual: Vec<_> = spans.iter().map(|span| [
                    text[..span.start].encode_utf16().count(),
                    text[..span.end].encode_utf16().count(),
                ]).collect();
                assert_eq!(actual, expected, "{text:?}");
            }
        }
    }

    #[test]
    fn inline_lcs_limit_matches_desktop_at_the_exact_token_product() {
        for n in [500, 501] {
            let [left, right] = ["!", "?"].map(|symbol| {
                format!("{}@{}", symbol.repeat(250), symbol.repeat(n - 251))
            });
            let expected = if n == 500 { vec![0..250, 251..500] } else { vec![0..501] };
            for side in super::words(&left, &right) {
                assert_eq!(side, expected);
            }
        }
    }

    #[test]
    fn dense_visible_replacement_keeps_every_changed_word_through_the_last_row() {
        let inputs = ["旧", "新"].map(|word| {
            let row = vec![word; 140].join(" ");
            vec![row; 5].join("\n")
        });
        let text = inputs.each_ref().map(|input| Rope::from(input.as_str()));
        let chunk = ChunkView {
            kind: "replace",
            base_start: 0,
            base_end: 5,
            target_start: 0,
            target_end: 5,
        };
        let marks = visible_inline([&text[0], &text[1]], &[0..5, 0..5], &[chunk]);
        for (source, spans) in inputs.iter().zip(marks) {
            let expected: Vec<_> = source.char_indices()
                .filter(|(_, ch)| !ch.is_whitespace())
                .map(|(at, ch)| at..at + ch.len_utf8())
                .collect();
            assert_eq!(spans, expected);
        }
    }

    #[test]
    fn visible_word_row_limit_resets_for_each_replacement() {
        let mut lines = [Vec::new(), Vec::new()];
        let mut chunks = Vec::new();
        let mut expected = Vec::new();
        for count in std::iter::once(401).chain(std::iter::repeat_n(1, 162)) {
            let first = lines[0].len();
            for (side, token) in lines.iter_mut().zip(["old", "new"]) {
                side.extend(std::iter::repeat_n(token, count));
                side.push("same");
            }
            let end = first + count;
            chunks.push(ChunkView {
                kind: "replace",
                base_start: first as u32,
                base_end: end as u32,
                target_start: first as u32,
                target_end: end as u32,
            });
            expected.extend((first..end).take(400));
        }
        let count = lines[0].len();
        let docs = lines.map(|rows| Rope::from(rows.join("\n").as_str()));
        let marks = visible_inline([&docs[0], &docs[1]], &[0..count, 0..count], &chunks);
        for (doc, spans) in docs.iter().zip(marks) {
            let ranges: Vec<_> = expected.iter().map(|&row| {
                let start = doc.line_start_offset(row);
                start..doc.line_end_offset(row)
            }).collect();
            assert_eq!(spans, ranges);
        }
        // With sync off each pane can show ninety different lines of the
        // same replacement. Both views must retain the last visible word.
        let rows = [300..390, 10..100];
        let marks = visible_inline([&docs[0], &docs[1]], &rows, &chunks);
        for ((doc, visible), spans) in docs.iter().zip(rows).zip(marks) {
            let expected: Vec<_> = visible.map(|row| {
                doc.line_start_offset(row)..doc.line_end_offset(row)
            }).collect();
            assert_eq!(spans, expected);
        }
    }

    #[test]
    fn unequal_replacement_colors_text_opposite_a_spacer() {
        for extra in [0, 1] {
            let mut input = ["old\nanchor", "new\nanchor"];
            input[extra] = "edit\n你好 😀\nanchor";
            let text = input.map(Rope::from);
            let change = ChunkView {
                kind: "replace",
                base_start: 0,
                target_start: 0,
                base_end: if extra == 0 { 2 } else { 1 },
                target_end: if extra == 1 { 2 } else { 1 },
            };
            let marks = visible_inline([&text[0], &text[1]], &[1..3, 1..3], &[change]);
            let words: Vec<_> = marks[extra].iter().map(|s| &input[extra][s.clone()]).collect();
            assert_eq!(words, ["你好", "😀"]);
            assert!(marks[1 - extra].is_empty());
        }
    }

    #[test]
    fn inline_marks_are_utf8_visible_and_keep_common_words() {
        let (left, right) = (
            "same\nlet 甲 = 😀 + old;\noffscreen OLD\n",
            "same\nlet 乙 = 🐱 + new;\noffscreen NEW\n",
        );
        let text = [Rope::from(left), Rope::from(right)];
        let replace = ChunkView {
            kind: "replace",
            base_start: 1,
            base_end: 3,
            target_start: 1,
            target_end: 3,
        };
        let [a, b] = visible_inline([&text[0], &text[1]], &[1..2, 1..2], &[replace]);
        assert_eq!(
            a.iter().map(|span| &left[span.clone()]).collect::<Vec<_>>(),
            ["甲", "😀", "old"]
        );
        assert_eq!(
            b.iter()
                .map(|span| &right[span.clone()])
                .collect::<Vec<_>>(),
            ["乙", "🐱", "new"]
        );
    }

    #[test]
    fn overview_keeps_eof_and_conflict_markers_and_clamps_jumps() {
        let mut overview = Overview::new([100_000, 100_000, 100_000]);
        overview.mark(Side::Left, 100_000..100_000, Tone::Deleted);
        overview.mark(Side::Left, 99_999..100_000, Tone::Changed);
        assert_eq!(overview.bins[0][BINS - 1], Some(Tone::Deleted));
        overview.mark(Side::Left, 99_999..100_000, Tone::Conflict);
        assert_eq!(overview.bins[0][BINS - 1], Some(Tone::Conflict));
        assert_eq!(overview.line_at(Side::Left, -0.1), 0);
        assert_eq!(overview.line_at(Side::Left, 0.5), 50_000);
        assert_eq!(overview.line_at(Side::Left, 1.0), 99_999);
    }
}
