use super::bidi_motion::{Cursor, Motion};
use super::{
    Fragment,
    decoration::{Paint, Sources},
};
use crate::syntax::PaintStamp;
use gpui_kit::{
    base::input::{BufferPoint, DisplayPoint},
    component::input::{EditorState, RopeExt},
    *,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};
use std::{ops::Range, sync::Arc};

use crate::bidi_layout::{Affinity, Caret, Layout, LayoutSpec, Rect, TextStyle};

pub(super) fn contains_rtl(text: &str) -> bool {
    crate::bidi_presence::first(text).is_some()
}

struct RetiredTiles(async_channel::Sender<Arc<RenderImage>>);
impl Global for RetiredTiles {}

fn retirement_queue(cx: &mut App) -> async_channel::Sender<Arc<RenderImage>> {
    if let Some(queue) = cx.try_global::<RetiredTiles>() {
        return queue.0.clone();
    }
    let (sender, receiver) = async_channel::unbounded();
    cx.spawn(async move |cx| {
        while let Ok(image) = receiver.recv().await {
            cx.update(|cx| cx.drop_image(image, None));
        }
    })
    .detach();
    cx.set_global(RetiredTiles(sender.clone()));
    sender
}

#[derive(PartialEq)]
struct Appearance {
    syntax: Option<PaintStamp>,
    words: Vec<Range<usize>>,
    font: Font,
    size: Pixels,
    height: Pixels,
    tab: Pixels,
    color: Hsla,
}

pub(super) struct WrapSource {
    pub start: usize,
    text: Rc<str>,
    cuts: Rc<[usize]>,
    painted: RefCell<Option<(Appearance, Rc<Paragraph>)>>,
}

impl WrapSource {
    pub fn capture(editor: &EditorState, line: usize) -> Option<Rc<Self>> {
        let rope = editor.text();
        let start = rope.line_start_offset(line);
        let slice = rope.slice(start..rope.line_end_offset(line));
        if !slice.chunks().any(contains_rtl) {
            return None;
        }
        let text = slice.to_string();
        let map = editor.display_map();
        let first = map.buffer_pos_to_display_pos(BufferPoint::new(line, 0)).row;
        let mut cuts = Vec::new();
        for row in first + 1..map.display_row_count() {
            let next = map.display_pos_to_buffer_pos(DisplayPoint::new(row, 0));
            if next.line != line {
                break;
            }
            cuts.push(next.col);
        }
        Some(Rc::new(Self {
            start,
            text: text.into(),
            cuts: cuts.into(),
            painted: RefCell::default(),
        }))
    }

    pub fn matches(&self, bytes: &Range<usize>) -> bool {
        let Some(start) = bytes.start.checked_sub(self.start) else {
            return false;
        };
        let next = if start == 0 {
            0
        } else {
            let Ok(previous) = self.cuts.binary_search(&start) else {
                return false;
            };
            previous + 1
        };
        self.start + self.cuts.get(next).copied().unwrap_or(self.text.len()) == bytes.end
    }

    pub fn painted(
        &self,
        part: &Fragment,
        sources: &Sources,
        paint: &mut Paint,
        font: &Font,
        size: Pixels,
        height: Pixels,
        tab: Pixels,
        color: Hsla,
        cx: &App,
    ) -> Option<Rc<Paragraph>> {
        let key = Appearance {
            syntax: sources.stamp(),
            words: sources.words_within(self.start..self.start + self.text.len()).to_vec(),
            font: font.clone(),
            size,
            height,
            tab,
            color,
        };
        if let Some((_, layout)) = self
            .painted
            .borrow()
            .as_ref()
            .filter(|(old, _)| *old == key)
        {
            return Some(layout.clone());
        }
        let full = Fragment {
            bytes: self.start..self.start + self.text.len(),
            ..*part
        };
        let runs = sources.tab_runs(&full, font, color, paint, cx);
        let layout = Paragraph::prepare(
            self.text.clone(),
            self.cuts.clone(),
            &runs,
            size,
            height,
            tab,
        )?;
        if let Some((_, old)) = self.painted.borrow().as_ref() {
            layout.cursor.set(old.cursor.get());
        }
        *self.painted.borrow_mut() = Some((key, layout.clone()));
        Some(layout)
    }
}

// U+2028 forces a display line break while preserving the bidi paragraph.
// The editor rope, selections and undo transactions retain original byte offsets.
pub(super) struct Paragraph {
    layout: Layout,
    text: Rc<str>,
    cuts: Rc<[usize]>,
    motion: OnceCell<Rc<Motion>>,
    cursor: Cell<Option<Cursor>>,
}

impl Paragraph {
    pub fn prepare(
        text: Rc<str>,
        cuts: Rc<[usize]>,
        runs: &[TextRun],
        font: Pixels,
        height: Pixels,
        tab: Pixels,
    ) -> Option<Rc<Self>> {
        const BREAK: &str = "\u{2028}";
        let mut display = String::with_capacity(text.len() + BREAK.len() * cuts.len());
        let mut from = 0;
        for &cut in cuts.iter() {
            if cut <= from || cut >= text.len() {
                return None;
            }
            display.push_str(text.get(from..cut)?);
            display.push_str(BREAK);
            from = cut;
        }
        display.push_str(&text[from..]);
        let display_byte = |byte| byte + BREAK.len() * cuts.partition_point(|&cut| cut <= byte);
        let mut end = 0;
        let styles: Vec<_> = runs
            .iter()
            .map(|run| {
                let start = end;
                end += run.len;
                let color = run.color.to_rgb();
                TextStyle {
                    range: display_byte(start)..display_byte(end),
                    rgba: [color.r, color.g, color.b, color.a].map(|c| (c * 255.).round() as u8),
                    bold: run.font.weight >= FontWeight::BOLD,
                    italic: run.font.style != FontStyle::Normal,
                }
            })
            .collect();
        let layout = Layout::new(
            &display,
            LayoutSpec {
                family: "Consolas",
                font_size: font.as_f32(),
                line_height: height.as_f32(),
                wrap_width: None,
                tab_width: tab.as_f32(),
                rgba: styles.first()?.rgba,
            },
            &styles,
        )?;
        if layout.lines().len() != cuts.len() + 1
            || cuts
                .iter()
                .enumerate()
                .any(|(i, &cut)| layout.lines()[i + 1].range.start != display_byte(cut))
        {
            return None;
        }
        Some(Rc::new(Self {
            layout,
            text,
            cuts,
            motion: OnceCell::new(),
            cursor: Cell::default(),
        }))
    }
}

pub(super) struct Row {
    retired: async_channel::Sender<Arc<RenderImage>>,
    pub origin: Point<Pixels>,
    len: usize,
    runs: Vec<TextRun>,
    metrics: [f32; 6],
    paragraph: Rc<Paragraph>,
    source_start: usize,
    display_start: usize,
    top: f32,
    tiles: Vec<(Rect, Arc<RenderImage>)>,
}

impl Row {
    pub fn prepare(
        previous: Option<Self>,
        text: &str,
        runs: Vec<TextRun>,
        wrapped: Option<(Rc<Paragraph>, usize)>,
        origin: Point<Pixels>,
        clip: Bounds<Pixels>,
        font: Pixels,
        height: Pixels,
        tab: Pixels,
        scale: f32,
        cx: &mut App,
    ) -> Option<Self> {
        let left = (clip.left() - origin.x).as_f32().max(0.);
        let right = (clip.right() - origin.x).as_f32();
        let metrics = [
            font.as_f32(),
            height.as_f32(),
            tab.as_f32(),
            scale,
            left,
            right,
        ];
        let mut previous = previous.filter(|row| row.text() == text);
        if let Some(row) = previous.as_mut()
            && row.metrics == metrics
            && row.runs == runs
            && wrapped
                .as_ref()
                .map_or(row.paragraph.cuts.is_empty(), |(p, start)| {
                    Rc::ptr_eq(&row.paragraph, p) && row.source_start == *start
                })
        {
            row.origin = origin;
            return previous;
        }
        let (paragraph, source_start) = match wrapped {
            Some(pair) => pair,
            None => {
                let old = previous
                    .as_ref()
                    .filter(|row| row.paragraph.cuts.is_empty());
                if let Some(row) = old.filter(|r| r.metrics[..3] == metrics[..3] && r.runs == runs)
                {
                    (row.paragraph.clone(), 0)
                } else {
                    let p =
                        Paragraph::prepare(text.into(), Rc::from([]), &runs, font, height, tab)?;
                    p.cursor.set(old.and_then(|r| r.paragraph.cursor.get()));
                    (p, 0)
                }
            }
        };
        let line = paragraph.cuts.partition_point(|&cut| cut <= source_start);
        let display_start = paragraph.layout.lines()[line].range.start;
        let top = paragraph.layout.lines()[line].top;
        let layout = &paragraph.layout;
        let mut tiles = Vec::new();
        let mut x = (left * scale).floor();
        let limit = (right.min(layout.width() + font.as_f32()) * scale).ceil();
        while x < limit {
            let end = (x + 2048.).min(limit);
            let raster = layout.raster(
                Rect {
                    x: x / scale,
                    y: top,
                    width: (end - x) / scale,
                    height: metrics[1],
                },
                scale,
            )?;
            let buffer = image::RgbaImage::from_raw(raster.width, raster.height, raster.bgra)?;
            tiles.push((
                raster.bounds,
                Arc::new(RenderImage::new([image::Frame::new(buffer)])),
            ));
            x = end;
        }
        Some(Self {
            retired: retirement_queue(cx),
            origin,
            len: text.len(),
            runs,
            metrics,
            paragraph,
            source_start,
            display_start,
            top,
            tiles,
        })
    }

    #[cfg(test)]
    pub fn has_ink(&self) -> bool {
        self.tiles.iter().any(|(_, image)| {
            image
                .as_bytes(0)
                .unwrap()
                .chunks_exact(4)
                .any(|pixel| pixel[3] != 0)
        })
    }

    pub fn draw(&self, window: &mut Window) {
        for (tile, image) in &self.tiles {
            let area = self.bounds(*tile);
            let _ = window.paint_image(area, area, Corners::default(), image.clone(), 0, false);
        }
    }

    fn hit(&self, at: Point<Pixels>) -> Option<Caret> {
        self.paragraph.layout.hit(crate::bidi_layout::Point {
            x: (at.x - self.origin.x).as_f32(),
            y: (at.y - self.origin.y).as_f32() + self.top,
        })
    }

    pub fn index(&self, at: Point<Pixels>) -> usize {
        self.hit(at).map_or(0, |hit| {
            hit.byte.saturating_sub(self.display_start).min(self.len)
        })
    }

    pub fn pointer_index(&self, at: Point<Pixels>) -> Option<usize> {
        let hit = self.hit(at)?;
        let local = hit.byte.saturating_sub(self.display_start).min(self.len);
        self.paragraph.cursor.set(Some(Cursor {
            byte: self.source_start + local,
            assoc: if hit.affinity == Affinity::Trailing {
                -1
            } else {
                1
            },
            level: self
                .paragraph
                .layout
                .caret_level(hit)
                .and_then(|v| u8::try_from(v).ok()),
        }));
        Some(local)
    }

    pub fn retain_cursor(&self, head: Option<usize>) {
        if self
            .paragraph
            .cursor
            .get()
            .is_some_and(|cursor| Some(cursor.byte) != head)
        {
            self.paragraph.cursor.set(None);
        }
    }

    pub fn text(&self) -> &str {
        &self.paragraph.text[self.source_start..self.source_start + self.len]
    }

    pub fn source_start(&self) -> usize {
        self.source_start
    }

    pub fn motion(&self) -> Rc<Motion> {
        let p = &self.paragraph;
        p.motion
            .get_or_init(|| Rc::new(Motion::new(&p.text)))
            .clone()
    }

    pub fn set_cursor(&self, cursor: Cursor) {
        self.paragraph.cursor.set(Some(cursor));
    }

    pub fn cursor_at(&self, local: usize) -> Option<Cursor> {
        self.paragraph
            .cursor
            .get()
            .filter(|c| c.byte == self.source_start + local)
    }

    pub fn step(&self, local: usize, right: bool) -> Option<usize> {
        let p = &self.paragraph;
        let byte = self.source_start + local;
        let motion = p.motion.get_or_init(|| Rc::new(Motion::new(&p.text)));
        let cursor = p
            .cursor
            .get()
            .filter(|c| c.byte == byte)
            .unwrap_or_else(|| Cursor::at(byte, p.text.len()));
        let next = motion.step(cursor, right);
        p.cursor.set(next);
        next.map(|c| c.byte)
    }

    fn visual_caret(&self, source: usize) -> Option<(usize, i8)> {
        let p = &self.paragraph;
        let c = p.cursor.get().filter(|c| c.byte == source)?;
        if c.level.is_some() {
            Some((source, c.assoc))
        } else {
            p.motion
                .get_or_init(|| Rc::new(Motion::new(&p.text)))
                .visual_edge(c)
        }
    }

    pub fn paragraph_caret_target(&self, source: usize) -> Option<(usize, usize, i8)> {
        let (byte, assoc) = self.visual_caret(source)?;
        let cuts = &self.paragraph.cuts;
        let index = cuts.partition_point(|&cut| cut < byte || (cut == byte && assoc > 0));
        let start = index.checked_sub(1).map_or(0, |i| cuts[i]);
        Some((start, byte - start, assoc))
    }

    pub fn position(&self, byte: usize) -> Point<Pixels> {
        let source = self.source_start + byte;
        let (logical, assoc) = self
            .visual_caret(source)
            .unwrap_or((source, if byte == self.len { -1 } else { 1 }));
        let local = logical.saturating_sub(self.source_start).min(self.len);
        self.position_on_row(local, assoc)
    }

    pub fn position_on_row(&self, local: usize, assoc: i8) -> Point<Pixels> {
        let byte = self.display_start + local;
        let at = self
            .paragraph
            .layout
            .caret(Caret {
                byte,
                affinity: if assoc < 0 {
                    Affinity::Trailing
                } else {
                    Affinity::Leading
                },
            })
            .unwrap_or_default();
        self.origin + point(px(at.x), px(0.))
    }

    fn bounds(&self, rect: Rect) -> Bounds<Pixels> {
        Bounds::new(
            self.origin + point(px(rect.x), px(rect.y - self.top)),
            size(px(rect.width), px(rect.height)),
        )
    }

    pub fn rects(&self, range: Range<usize>, mut emit: impl FnMut(Bounds<Pixels>)) {
        if range.is_empty() {
            emit(Bounds::new(
                self.position(range.start),
                size(px(1.), px(self.metrics[1])),
            ));
        } else {
            for rect in self
                .paragraph
                .layout
                .rects(self.display_start + range.start..self.display_start + range.end)
            {
                emit(self.bounds(rect));
            }
        }
    }
}

impl Drop for Row {
    fn drop(&mut self) {
        for (_, image) in self.tiles.drain(..) {
            let _ = self.retired.try_send(image);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::WrapSource;
    use std::{cell::RefCell, rc::Rc};

    #[test]
    fn bidi_wrap_cache_checks_break_offsets_even_when_row_count_matches() {
        let text = "abcd שלום xyz";
        let source = WrapSource {
            start: 11,
            text: Rc::from(text),
            cuts: Rc::from([5, 13]),
            painted: RefCell::default(),
        };
        assert!(source.matches(&(11..16)));
        assert!(source.matches(&(16..24)));
        assert!(source.matches(&(24..11 + text.len())));
        // Three rows after reflow, now with "ש" on the first row.
        assert!(!source.matches(&(11..18)));
        assert!(!source.matches(&(18..24)));
        assert!(!source.matches(&(10..16)));
    }
}
