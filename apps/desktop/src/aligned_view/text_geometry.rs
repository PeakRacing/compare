//! Geometry shared by editor-host leaves and directly shaped lines. Both
//! variants expose positions in the original UTF-8, including literal tabs.

use std::{ops::Range, sync::Arc};

use gpui_kit::{base::text::editor_host::LeafGeometry, *};

use super::Frame;

#[derive(Clone, Copy)]
struct TabCell {
    byte: usize,
    left: Pixels,
    right: Pixels,
    shift: Pixels,
}

pub(super) struct ShapedFragment {
    line: ShapedLine,
    cells: Vec<TabCell>,
    origin: Point<Pixels>,
    line_height: Pixels,
    ordered: bool,
}

impl ShapedFragment {
    pub(super) fn new(
        mut line: ShapedLine,
        stop: Pixels,
        origin: Point<Pixels>,
        line_height: Pixels,
    ) -> Self {
        let cells = tab_cells(&line, &line.text, stop);
        let mut ordered = !cells.is_empty();
        if let Some(last) = cells.last() {
            // Replace just this shaped line's geometry. The toolkit may share
            // the original shape with another pane or the mounted editor.
            let original: &LineLayout = &line;
            let bytes = line.text.as_bytes();
            let mut before = 0;
            let mut previous = None;
            let runs = original
                .runs
                .iter()
                .filter_map(|run| {
                    let glyphs: Vec<_> = run
                        .glyphs
                        .iter()
                        .filter_map(|glyph| {
                            if bytes.get(glyph.index) == Some(&b'\t') {
                                return None;
                            }
                            if previous.is_some_and(|(index, _)| index > glyph.index) {
                                before = cells.partition_point(|cell| cell.byte < glyph.index);
                            } else {
                                while cells
                                    .get(before)
                                    .is_some_and(|cell| cell.byte < glyph.index)
                                {
                                    before += 1;
                                }
                            }
                            let mut glyph = glyph.clone();
                            if before > 0 {
                                glyph.position.x += cells[before - 1].shift;
                            }
                            ordered &= previous.is_none_or(|(index, x)| {
                                index <= glyph.index && x <= glyph.position.x
                            });
                            previous = Some((glyph.index, glyph.position.x));
                            Some(glyph)
                        })
                        .collect();
                    (!glyphs.is_empty()).then_some(ShapedRun {
                        font_id: run.font_id,
                        glyphs: ShapedGlyphs::from_vec(glyphs),
                    })
                })
                .collect();
            *line = Arc::new(LineLayout {
                font_size: original.font_size,
                width: original.width + last.shift,
                ascent: original.ascent,
                descent: original.descent,
                runs,
                len: original.len,
            });
        }
        Self {
            line,
            cells,
            origin,
            line_height,
            ordered,
        }
    }

    fn position(&self, index: usize) -> Point<Pixels> {
        let before = self.cells.partition_point(|cell| cell.byte < index);
        let x = if let Some(cell) = self.cells.get(before).filter(|cell| cell.byte == index) {
            cell.left
        } else if let Some(cell) = before.checked_sub(1).map(|i| &self.cells[i])
            && cell.byte + 1 == index
        {
            cell.right
        } else {
            self.glyph_x(index)
        };
        self.origin + point(x, px(0.))
    }

    fn index(&self, at: Point<Pixels>) -> usize {
        let x = at.x - self.origin.x;
        if x <= px(0.) {
            return 0;
        }
        if x >= self.line.width() {
            return self.line.len();
        }
        let i = self.cells.partition_point(|cell| cell.right <= x);
        if let Some(cell) = self.cells.get(i).filter(|cell| cell.left <= x) {
            return cell.byte + usize::from(x - cell.left >= (cell.right - cell.left) / 2.);
        }
        // Tab glyphs can be absent (DirectWrite), so consider the neighboring
        // tab edge along with the nearest actual glyph.
        let mut best = self.glyph_index(x);
        let mut distance = (self.position(best).x - at.x).abs();
        for index in i
            .checked_sub(1)
            .map(|i| self.cells[i].byte + 1)
            .into_iter()
            .chain(self.cells.get(i).map(|cell| cell.byte))
        {
            let next = (self.position(index).x - at.x).abs();
            if next < distance {
                best = index;
                distance = next;
            }
        }
        best
    }

    fn glyph_x(&self, index: usize) -> Pixels {
        if !self.ordered {
            return self.line.x_for_index(index);
        }
        let i = self
            .line
            .runs
            .partition_point(|run| run.glyphs.last().unwrap().index < index);
        self.line.runs.get(i).map_or(self.line.width(), |run| {
            let i = run.glyphs.partition_point(|glyph| glyph.index < index);
            run.glyphs[i].position.x
        })
    }

    fn glyph_index(&self, x: Pixels) -> usize {
        if !self.ordered {
            return self.line.closest_index_for_x(x).min(self.line.len());
        }
        let runs = &self.line.runs;
        let i = runs.partition_point(|run| run.glyphs.last().unwrap().position.x < x);
        let (after, before) = if let Some(run) = runs.get(i) {
            let p = run.glyphs.partition_point(|glyph| glyph.position.x < x);
            let before = if p > 0 {
                Some(&run.glyphs[p - 1])
            } else {
                i.checked_sub(1).and_then(|i| runs[i].glyphs.last())
            };
            (Some(&run.glyphs[p]), before)
        } else {
            (None, runs.last().and_then(|run| run.glyphs.last()))
        };
        let (after_byte, after_x) = after.map_or((self.line.len(), self.line.width()), |g| {
            (g.index, g.position.x)
        });
        let (before_byte, before_x) = before.map_or((0, px(0.)), |g| (g.index, g.position.x));
        if after_x - x < x - before_x {
            after_byte
        } else {
            before_byte
        }
    }

    pub(super) fn draw(&self, window: &mut Window, cx: &mut App) {
        let _ = self.line.paint(
            self.origin,
            self.line_height,
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

fn tab_cells(line: &LineLayout, text: &str, stop: Pixels) -> Vec<TabCell> {
    let stop = f64::from(stop.as_f32());
    if !stop.is_finite() || stop <= 0. {
        return Vec::new();
    }
    // Walk glyph boundaries once, in byte order, as the native tab ruler does.
    let mut glyphs = line.runs.iter().flat_map(|run| &run.glyphs).peekable();
    let mut x_at = |byte| {
        while glyphs.peek().is_some_and(|glyph| glyph.index < byte) {
            glyphs.next();
        }
        f64::from(
            glyphs
                .peek()
                .map_or(line.width, |glyph| glyph.position.x)
                .as_f32(),
        )
    };
    let mut shift = 0.;
    text.match_indices('\t')
        .map(|(byte, _)| {
            let left = x_at(byte) + shift;
            let right = ((left / stop).floor() + 1.) * stop;
            shift = right - x_at(byte + 1);
            TabCell {
                byte,
                left: px(left as f32),
                right: px(right as f32),
                shift: px(shift as f32),
            }
        })
        .collect()
}

#[derive(Clone, Copy)]
pub(super) enum TextGeometry<'a> {
    #[cfg(windows)]
    Bidi(&'a super::bidi_row::Row),
    Leaf(&'a LeafGeometry),
    Shaped(&'a ShapedFragment),
}

impl TextGeometry<'_> {
    pub(super) fn len(self) -> usize {
        match self {
            #[cfg(windows)]
            Self::Bidi(row) => row.text().len(),
            Self::Leaf(leaf) => leaf.len(),
            Self::Shaped(line) => line.line.len(),
        }
    }

    pub(super) fn index(self, at: Point<Pixels>) -> usize {
        match self {
            #[cfg(windows)]
            Self::Bidi(row) => row.index(at),
            Self::Leaf(leaf) => leaf.caret_for_position(at).index,
            Self::Shaped(line) => line.index(at),
        }
    }

    pub(super) fn position(self, index: usize) -> Point<Pixels> {
        match self {
            #[cfg(windows)]
            Self::Bidi(row) => row.position(index),
            Self::Leaf(leaf) => leaf.position_for_index(index),
            Self::Shaped(line) => line.position(index),
        }
    }

    pub(super) fn each_rect(self, range: Range<usize>, mut emit: impl FnMut(Bounds<Pixels>)) {
        #[cfg(windows)]
        if let Self::Bidi(row) = self {
            row.rects(range, emit);
            return;
        }
        emit(self.rect(range));
    }

    pub(super) fn rect(self, range: Range<usize>) -> Bounds<Pixels> {
        #[cfg(windows)]
        if let Self::Bidi(row) = self {
            let mut result = None;
            row.rects(range.clone(), |area| {
                result.get_or_insert(area);
            });
            return result
                .unwrap_or_else(|| Bounds::new(row.position(range.start), size(px(1.), px(1.))));
        }
        let from = self.position(range.start);
        let to = self.position(range.end);
        let height = match self {
            #[cfg(windows)]
            Self::Bidi(_) => unreachable!(),
            Self::Leaf(leaf) => leaf.caret_height(),
            Self::Shaped(line) => {
                let h = line.line.ascent + line.line.descent;
                if h > px(0.) {
                    h.min(line.line_height)
                } else {
                    line.line_height * 0.85
                }
            }
        };
        Bounds::new(
            point(from.x.min(to.x), from.y),
            size((to.x - from.x).abs().max(px(1.)), height),
        )
    }
}

pub(super) struct Whitespace {
    marks: Vec<WhitespaceCell>,
    glyphs: [ShapedLine; 2],
    line_height: Pixels,
}

struct WhitespaceCell {
    area: Bounds<Pixels>,
    tab: bool,
    #[cfg(test)]
    byte: usize,
}

impl Whitespace {
    pub(super) fn layout(
        frame: &Frame,
        font: Font,
        size: Pixels,
        color: Hsla,
        window: &Window,
    ) -> Option<Self> {
        const MARK_LIMIT: usize = 2048;
        const BYTE_LIMIT: usize = 16 * 1024;
        let bounds = frame.text_bounds;
        let mut marks = Vec::new();
        let mut budget = BYTE_LIMIT;
        for part in &frame.fragments {
            let Some(geometry) = frame.text_geometry(part) else {
                continue;
            };
            let y = frame.view.bounds.top()
                + frame.view.position(part.visual_row)
                + frame.view.line_height / 2.;
            let indices = [bounds.left(), bounds.right()]
                .map(|x| geometry.index(point(x, y)).min(part.bytes.len()));
            // Include partly clipped cells on either edge. Work only on the
            // visible part of horizontally scrolled lines.
            let mut start = part.bytes.start + indices[0].min(indices[1]).saturating_sub(4);
            let mut end = (part.bytes.start + indices[0].max(indices[1]).saturating_add(4))
                .min(part.bytes.end)
                .min(start + budget);
            while start < end && !frame.text.is_char_boundary(start) {
                start += 1;
            }
            while end > start && !frame.text.is_char_boundary(end) {
                end -= 1;
            }
            if start >= end {
                continue;
            }
            budget -= end - start;
            for (index, byte) in frame.text.slice(start..end).bytes().enumerate() {
                if byte != b' ' && byte != b'\t' {
                    continue;
                }
                let offset = start + index;
                let local = offset - part.bytes.start;
                let area = geometry.rect(local..local + 1);
                let clipped = bounds.intersect(&area);
                if clipped.size.width > px(0.) && clipped.size.height > px(0.) {
                    marks.push(WhitespaceCell {
                        area,
                        tab: byte == b'\t',
                        #[cfg(test)]
                        byte: offset,
                    });
                    if marks.len() >= MARK_LIMIT {
                        break;
                    }
                }
            }
            if budget == 0 || marks.len() >= MARK_LIMIT {
                break;
            }
        }
        if marks.is_empty() {
            return None;
        }
        let glyphs = [("·", size * 0.72), ("→", size)].map(|(text, font_size)| {
            window.text_system().shape_line(
                SharedString::new_static(text),
                font_size,
                &[TextRun {
                    len: text.len(),
                    font: font.clone(),
                    color: color.opacity(0.72),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                }],
                None,
            )
        });
        Some(Self {
            marks,
            glyphs,
            line_height: frame.view.line_height,
        })
    }

    pub(super) fn draw(&self, window: &mut Window, cx: &mut App) {
        for mark in &self.marks {
            let glyph = &self.glyphs[usize::from(mark.tab)];
            let x = ((mark.area.size.width - glyph.width()) / 2.).max(px(0.));
            let mut draw = |window: &mut Window| {
                let _ = glyph.paint(
                    mark.area.origin + point(x, px(0.)),
                    self.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            };
            if glyph.width() > mark.area.size.width {
                let bounds = Bounds::new(
                    mark.area.origin,
                    size(mark.area.size.width, self.line_height),
                );
                window.with_content_mask(Some(ContentMask { bounds }), draw);
            } else {
                draw(window);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn sample(&self) -> impl Iterator<Item = (usize, bool, Bounds<Pixels>)> + '_ {
        self.marks
            .iter()
            .map(|mark| (mark.byte, mark.tab, mark.area))
    }
}
