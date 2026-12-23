//! Windows paragraph geometry and rasterization for the editor's bidi rows.
//! The editor keeps its original UTF-8 text and logical selection ranges.

use std::{ffi::c_void, ops::Range, ptr::NonNull};

use unicode_segmentation::UnicodeSegmentation;

pub(crate) struct LayoutSpec<'a> {
    pub family: &'a str,
    pub font_size: f32,
    pub line_height: f32,
    pub wrap_width: Option<f32>,
    pub tab_width: f32,
    pub rgba: [u8; 4],
}

pub(crate) struct TextStyle {
    pub range: Range<usize>,
    pub rgba: [u8; 4],
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Affinity {
    Leading,
    Trailing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Caret {
    pub byte: usize,
    pub affinity: Affinity,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Point {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct VisualLine {
    pub range: Range<usize>,
    pub top: f32,
    #[cfg(test)]
    pub height: f32,
}

pub(crate) struct Raster {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub bounds: Rect,
}

/// Holds one layout for the complete logical paragraph, including all soft
/// wraps. It is thread-bound to keep the D2D draw effects on one apartment.
pub(crate) struct Layout {
    raw: NonNull<c_void>,
    boundaries: Vec<(usize, u32)>,
    graphemes: Vec<usize>,
    lines: Vec<VisualLine>,
    width: f32,
    height: f32,
}

impl Layout {
    pub fn new(text: &str, spec: LayoutSpec<'_>, styles: &[TextStyle]) -> Option<Self> {
        let positive = |value: f32| value.is_finite() && value > 0.;
        if !positive(spec.font_size)
            || !positive(spec.line_height)
            || !positive(spec.tab_width)
            || spec.wrap_width.is_some_and(|width| !positive(width))
            || spec.family.is_empty()
            || spec.family.contains('\0')
        {
            return None;
        }

        let mut utf16 = Vec::new();
        let mut boundaries = Vec::new();
        for (byte, ch) in text.char_indices() {
            boundaries.push((byte, u32::try_from(utf16.len()).ok()?));
            utf16.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
        }
        let units = u32::try_from(utf16.len()).ok()?;
        boundaries.push((text.len(), units));
        let family: Vec<u16> = spec.family.encode_utf16().chain([0]).collect();
        let mut requested = Vec::new();
        for style in styles {
            let start = utf16_at(&boundaries, style.range.start)?;
            let end = utf16_at(&boundaries, style.range.end)?;
            let length = end.checked_sub(start)?;
            if length > 0 {
                requested.push(NativeStyle {
                    start,
                    length,
                    rgba: u32::from_le_bytes(style.rgba),
                    bold: u32::from(style.bold),
                    italic: u32::from(style.italic),
                });
            }
        }

        // DirectWrite copies the input strings. The adapter owns and releases
        // the returned layout, and copies the requested styles into it.
        let raw = unsafe {
            ccmp_bidi_create(
                utf16.as_ptr(),
                units,
                family.as_ptr(),
                spec.font_size,
                spec.line_height,
                spec.wrap_width.unwrap_or(0.),
                spec.tab_width,
                u32::from_le_bytes(spec.rgba),
                requested.as_ptr(),
                u32::try_from(requested.len()).ok()?,
            )
        };
        let mut layout = Self {
            raw: NonNull::new(raw)?,
            boundaries,
            graphemes: text
                .grapheme_indices(true)
                .map(|(byte, _)| byte)
                .chain([text.len()])
                .collect(),
            lines: Vec::new(),
            width: 0.,
            height: 0.,
        };
        if !unsafe { ccmp_bidi_metrics(raw, &mut layout.width, &mut layout.height) } {
            return None;
        }
        let fragments = read_output(|lines, capacity| {
            // The adapter writes up to `capacity` records into this buffer.
            unsafe { ccmp_bidi_lines(raw, lines, capacity) }
        });
        let mut start = 0;
        let mut top = 0.;
        for NativeLine { length, height } in fragments {
            let end = start + length;
            layout.lines.push(VisualLine {
                range: layout.byte_at(start)?..layout.byte_at(end)?,
                top,
                #[cfg(test)]
                height,
            });
            start = end;
            top += height;
        }
        (!layout.lines.is_empty() && start == units).then_some(layout)
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    #[cfg(test)]
    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn lines(&self) -> &[VisualLine] {
        &self.lines
    }

    pub fn caret(&self, caret: Caret) -> Option<Point> {
        let position = self.caret_metrics(caret)?;
        Some(Point {
            x: position.x,
            y: position.y,
        })
    }

    pub fn caret_level(&self, caret: Caret) -> Option<u32> {
        self.caret_metrics(caret).map(|metrics| metrics.level)
    }

    fn caret_metrics(&self, caret: Caret) -> Option<NativeCaret> {
        let mut position = utf16_at(&self.boundaries, caret.byte)?;
        let trailing = position > 0 && caret.affinity == Affinity::Trailing;
        if trailing {
            // HitTestTextPosition resolves any code unit in the predecessor's
            // cluster. The logical byte boundary stays in Rust.
            position -= 1;
        }
        let mut output = NativeCaret::default();
        unsafe { ccmp_bidi_caret(self.raw.as_ptr(), position, trailing, &mut output) }
            .then_some(output)
    }

    pub fn hit(&self, point: Point) -> Option<Caret> {
        if !point.x.is_finite() || !point.y.is_finite() {
            return None;
        }
        let mut hit = NativeHit::default();
        if !unsafe { ccmp_bidi_hit(self.raw.as_ptr(), point.x, point.y, &mut hit) } {
            return None;
        }
        let trailing = hit.trailing != 0;
        let units = if trailing {
            hit.start.checked_add(hit.length)?
        } else {
            hit.start
        };
        let scalar = self.byte_at(units)?;
        let at = self.graphemes.partition_point(|&byte| byte < scalar);
        let byte = if trailing {
            self.graphemes.get(at).copied()?
        } else if self.graphemes.get(at) == Some(&scalar) {
            scalar
        } else {
            self.graphemes[at.checked_sub(1)?]
        };
        Some(Caret {
            byte,
            affinity: if trailing {
                Affinity::Trailing
            } else {
                Affinity::Leading
            },
        })
    }

    pub fn rects(&self, range: Range<usize>) -> Vec<Rect> {
        let start = utf16_at(&self.boundaries, range.start);
        let end = utf16_at(&self.boundaries, range.end);
        match (start, end) {
            (Some(start), Some(end)) if end > start => read_output(|rects, capacity| unsafe {
                ccmp_bidi_rects(self.raw.as_ptr(), start, end - start, rects, capacity)
            }),
            _ => Vec::new(),
        }
    }

    /// Lists the caret stops belonging to one visual row. Preserve positions
    /// with the same byte offset when their affinity points to different runs.
    #[cfg(test)]
    pub fn carets_in_line(&self, index: usize) -> Vec<(Caret, Point)> {
        let Some(line) = self.lines.get(index) else {
            return Vec::new();
        };
        let start = self
            .graphemes
            .partition_point(|&byte| byte < line.range.start);
        let end = self
            .graphemes
            .partition_point(|&byte| byte <= line.range.end);
        let mut stops = Vec::new();
        for &byte in &self.graphemes[start..end] {
            for affinity in [Affinity::Leading, Affinity::Trailing] {
                let caret = Caret { byte, affinity };
                if let Some(point) = self.caret(caret)
                    && (point.y - line.top).abs() < line.height * 0.5
                {
                    stops.push((caret, point));
                }
            }
        }
        stops.sort_by(|(a, left), (b, right)| {
            left.x
                .total_cmp(&right.x)
                .then(a.byte.cmp(&b.byte))
                .then(a.affinity.cmp(&b.affinity))
        });
        stops
            .dedup_by(|(a, left), (b, right)| a.byte == b.byte && (left.x - right.x).abs() < 0.001);
        stops
    }

    /// Rasterizes a viewport tile, snapping its outer bounds to physical
    /// pixels. Callers can split larger viewports into adjacent tiles.
    pub fn raster(&self, rect: Rect, scale: f32) -> Option<Raster> {
        if !scale.is_finite()
            || scale <= 0.
            || !(scale * 96.).is_finite()
            || rect.width <= 0.
            || rect.height <= 0.
        {
            return None;
        }
        let left = (rect.x * scale).floor();
        let top = (rect.y * scale).floor();
        let right = ((rect.x + rect.width) * scale).ceil();
        let bottom = ((rect.y + rect.height) * scale).ceil();
        let width = right - left;
        let height = bottom - top;
        if !(1. ..=4096.).contains(&width) || !(1. ..=4096.).contains(&height) {
            return None;
        }
        let bounds = Rect {
            x: left / scale,
            y: top / scale,
            width: width / scale,
            height: height / scale,
        };
        let (width, height) = (width as u32, height as u32);
        let size = width * height * 4;
        let mut bgra = vec![0; size as usize];
        // The buffer has exactly one four-byte pixel per requested pixel.
        unsafe {
            ccmp_bidi_raster(
                self.raw.as_ptr(),
                bounds.x,
                bounds.y,
                scale * 96.,
                width,
                height,
                size,
                bgra.as_mut_ptr(),
            )
        }
        .then_some(Raster {
            bgra,
            width,
            height,
            bounds,
        })
    }

    fn byte_at(&self, units: u32) -> Option<usize> {
        let index = self
            .boundaries
            .binary_search_by_key(&units, |&(_, utf16)| utf16)
            .ok()?;
        Some(self.boundaries[index].0)
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        // This is the original non-null handle and has a single owner.
        unsafe { ccmp_bidi_release(self.raw.as_ptr()) };
    }
}

fn utf16_at(boundaries: &[(usize, u32)], byte: usize) -> Option<u32> {
    let index = boundaries
        .binary_search_by_key(&byte, |&(offset, _)| offset)
        .ok()?;
    Some(boundaries[index].1)
}

fn read_output<T: Default + Clone>(read: impl Fn(*mut T, u32) -> u32) -> Vec<T> {
    let count = read(std::ptr::null_mut(), 0);
    if count == 0 {
        return Vec::new();
    }
    let mut values = vec![T::default(); count as usize];
    let written = read(values.as_mut_ptr(), count);
    if written > count {
        return Vec::new();
    }
    values.truncate(written as usize);
    values
}

#[repr(C)]
struct NativeStyle {
    start: u32,
    length: u32,
    rgba: u32,
    bold: u32,
    italic: u32,
}

#[derive(Clone, Default)]
#[repr(C)]
struct NativeLine {
    length: u32,
    height: f32,
}

#[derive(Default)]
#[repr(C)]
struct NativeCaret {
    x: f32,
    y: f32,
    level: u32,
}

#[derive(Default)]
#[repr(C)]
struct NativeHit {
    start: u32,
    length: u32,
    trailing: u32,
}

#[link(name = "dwrite")]
#[link(name = "d2d1")]
#[link(name = "windowscodecs")]
#[link(name = "ole32")]
unsafe extern "C" {}

#[link(name = "ccmp_bidi_windows", kind = "static")]
unsafe extern "C" {
    fn ccmp_bidi_create(
        text: *const u16,
        units: u32,
        family: *const u16,
        font_size: f32,
        line_height: f32,
        wrap_width: f32,
        tab_width: f32,
        rgba: u32,
        styles: *const NativeStyle,
        style_count: u32,
    ) -> *mut c_void;
    fn ccmp_bidi_release(layout: *mut c_void);
    fn ccmp_bidi_metrics(layout: *mut c_void, width: *mut f32, height: *mut f32) -> bool;
    fn ccmp_bidi_lines(layout: *mut c_void, lines: *mut NativeLine, capacity: u32) -> u32;
    fn ccmp_bidi_caret(
        layout: *mut c_void,
        position: u32,
        trailing: bool,
        caret: *mut NativeCaret,
    ) -> bool;
    fn ccmp_bidi_hit(layout: *mut c_void, x: f32, y: f32, hit: *mut NativeHit) -> bool;
    fn ccmp_bidi_rects(
        layout: *mut c_void,
        start: u32,
        length: u32,
        rects: *mut Rect,
        capacity: u32,
    ) -> u32;
    fn ccmp_bidi_raster(
        layout: *mut c_void,
        x: f32,
        y: f32,
        dpi: f32,
        width: u32,
        height: u32,
        size: u32,
        pixels: *mut u8,
    ) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(wrap_width: Option<f32>) -> LayoutSpec<'static> {
        LayoutSpec {
            family: "Consolas",
            font_size: 13.,
            line_height: 18.,
            wrap_width,
            tab_width: 28.,
            rgba: [20, 40, 220, 255],
        }
    }

    fn leading(byte: usize) -> Caret {
        Caret {
            byte,
            affinity: Affinity::Leading,
        }
    }

    fn trailing(byte: usize) -> Caret {
        Caret {
            byte,
            affinity: Affinity::Trailing,
        }
    }

    #[test]
    fn bidi_provider_affinity_and_hit_follow_the_visual_rtl_run() {
        let text = "let שלום = x;";
        let layout = Layout::new(text, spec(None), &[]).unwrap();
        let rtl = text.find('ש').unwrap();
        let after_first = text.find('ל').unwrap();
        let after_second = text.find('ו').unwrap();
        let after_third = text.find('ם').unwrap();
        let x = |caret| layout.caret(caret).unwrap().x;

        assert!(layout.width() > 0. && layout.height() == 18.);
        assert_eq!(layout.lines()[0].range, 0..text.len());
        assert_eq!(layout.caret_level(leading(rtl)), Some(1));
        assert_eq!(layout.caret_level(trailing(rtl)), Some(0));
        assert!(x(leading(rtl)) > x(trailing(rtl)));
        assert!(x(leading(after_first)) > x(leading(after_second)));
        assert!(x(leading(after_second)) > x(leading(after_third)));

        let inner_left = x(trailing(after_third)) + 0.2;
        let inner_right = x(leading(after_second)) - 0.2;
        assert_eq!(
            layout.hit(Point {
                x: inner_left,
                y: 8.
            }),
            Some(trailing(after_third))
        );
        assert_eq!(
            layout.hit(Point {
                x: inner_right,
                y: 8.
            }),
            Some(leading(after_second))
        );
        let stops = layout.carets_in_line(0);
        assert!(stops.iter().any(|(caret, _)| *caret == leading(rtl)));
        assert!(stops.iter().any(|(caret, _)| *caret == trailing(rtl)));
        assert!(stops.windows(2).all(|pair| pair[0].1.x <= pair[1].1.x));

        let rects = layout.rects(1..text.find('x').unwrap());
        assert!(rects.len() >= 3);
        assert!(
            rects
                .iter()
                .all(|rect| rect.y == 0. && rect.width > 0. && rect.height > 0.)
        );
    }

    #[test]
    fn bidi_soft_break_keeps_the_preceding_strong_direction_for_digits() {
        let text = "א\u{2028}123 xyz";
        let layout = Layout::new(text, spec(None), &[]).unwrap();
        assert_eq!(layout.lines().len(), 2);
        assert_eq!(
            layout.caret_level(leading(text.find('1').unwrap())),
            Some(2)
        );
    }

    #[test]
    fn bidi_provider_wrap_and_grapheme_edges_share_one_paragraph() {
        let text = "prefix سلام سَ 👩‍💻 middle שלום suffix";
        let layout = Layout::new(text, spec(Some(64.)), &[]).unwrap();
        assert!(layout.lines().len() > 2);
        assert_eq!(layout.lines().last().unwrap().range.end, text.len());
        for (row, line) in layout.lines().iter().enumerate() {
            assert_eq!(line.top, row as f32 * 18.);
            assert_eq!(line.height, 18.);
            assert!(layout.carets_in_line(row).iter().all(|(caret, _)| {
                text.grapheme_indices(true)
                    .any(|(start, _)| start == caret.byte)
                    || caret.byte == text.len()
            }));
        }
        let emoji = text.find('👩').unwrap();
        let after_emoji = emoji + "👩‍💻".len();
        let rect = layout.rects(emoji..after_emoji)[0];
        for x in [rect.x + 0.25, rect.x + rect.width - 0.25] {
            let caret = layout.hit(Point { x, y: rect.y + 8. }).unwrap();
            assert!(caret.byte == emoji || caret.byte == after_emoji);
        }
        assert!(layout.rects(emoji + 1..after_emoji).is_empty());
    }

    #[test]
    fn bidi_provider_raster_colors_the_hit_rect_and_keeps_straight_alpha() {
        let text = "let שלום = x;";
        let range = text.find('ש').unwrap()..text.find(" =").unwrap();
        let layout = Layout::new(
            text,
            spec(None),
            &[TextStyle {
                range: range.clone(),
                rgba: [20, 220, 30, 255],
                bold: true,
                italic: false,
            }],
        )
        .unwrap();
        let rect = layout.rects(range)[0];
        let tile = Rect {
            x: 10.,
            y: 0.,
            width: 140.,
            height: 20.,
        };
        for scale in [1., 1.5] {
            let image = layout.raster(tile, scale).unwrap();
            assert_eq!(image.bounds, tile);
            assert_eq!(image.width, (140. * scale) as u32);
            assert_eq!(image.height, (20. * scale) as u32);
            let mut ink = 0;
            let mut painted = 0;
            let mut straight = false;
            for (index, pixel) in image.bgra.chunks_exact(4).enumerate() {
                let [blue, green, red, alpha] = [pixel[0], pixel[1], pixel[2], pixel[3]];
                if alpha != 0 {
                    ink += 1;
                }
                if alpha > 10 && green > blue && green > red {
                    let x = tile.x + (index % image.width as usize) as f32 / scale;
                    assert!(
                        x >= rect.x - 2. && x <= rect.x + rect.width + 2.,
                        "x={x} rect={rect:?}"
                    );
                    painted += 1;
                    straight |= green > alpha;
                }
            }
            assert!(painted > 0 && ink > painted && ink < (image.width * image.height) as usize);
            assert!(straight);
            assert_eq!(image.bgra, layout.raster(tile, scale).unwrap().bgra);
        }
    }
}
