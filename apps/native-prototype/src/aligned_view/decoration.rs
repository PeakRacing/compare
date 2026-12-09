use std::ops::Range;

use gpui_kit::{
    base::text::editor_host::{InlineNode, RenderContext, TextMark},
    component::{ActiveTheme, input::Rope},
    *,
};

use crate::{
    ComparisonRevision, Side, Workspace, delta,
    display_workspace::LineFills,
    search_workspace::{ProjectedSearchMarks, search_fill},
    syntax::{PaintStamp, VisiblePaint},
    ui::Palette,
};

use super::{Fragment, Frame, Rows};

pub(super) struct Sources {
    syntax: Option<VisiblePaint>,
    pub(super) lines: Option<LineFills>,
    words: Vec<Range<usize>>,
    word_ink: Hsla,
    search: [Option<ProjectedSearchMarks>; 2],
}

impl Sources {
    pub(super) fn read(
        workspace: &Workspace,
        side: Side,
        text: &Rope,
        revision: Option<ComparisonRevision>,
        cx: &App,
    ) -> Self {
        let syntax = workspace
            .pane(side)
            .syntax_view
            .as_ref()
            .and_then(|view| view.paint(text));
        let committed = workspace.sides().iter().all(|&side| {
            let pane = workspace.pane(side);
            delta::same_snapshot(&pane.committed, pane.editor.read(cx).text())
        });
        let current = committed && workspace.comparison_revision() == revision;
        let lines = current.then(|| workspace.current_line_fills()).flatten();
        let mut words = if current {
            workspace.projected_inline_ranges(side, cx)
        } else {
            Vec::new()
        };
        words.sort_unstable_by_key(|span| span.start);
        Self {
            syntax,
            lines,
            words,
            word_ink: Palette::current(cx).inline_ink(side),
            search: committed
                .then(|| workspace.projected_search_marks(side, cx))
                .unwrap_or_default(),
        }
    }

    pub(super) fn stamp(&self) -> Option<PaintStamp> {
        self.syntax.as_ref().map(|syntax| syntax.stamp)
    }

    pub(super) fn words_within(&self, bytes: Range<usize>) -> &[Range<usize>] {
        let from = self.words.partition_point(|word| word.end <= bytes.start);
        let count = self.words[from..].partition_point(|word| word.start < bytes.end);
        &self.words[from..from + count]
    }

    pub(super) fn changes<'a>(
        &'a self,
        rows: &'a Rows,
        side: usize,
        visible: Range<usize>,
        palette: Palette,
    ) -> impl Iterator<Item = (Range<usize>, Rgba)> + 'a {
        let pane = rows.independent.then_some(side);
        rows.visible_changes(visible, pane)
            .filter_map(move |change| {
                Some((
                    rows.change_in_pane(change, pane)?,
                    self.lines.as_ref()?.color(change, palette)?,
                ))
            })
    }

    pub(super) fn style_fragment(
        &self,
        part: &Fragment,
        node: InlineNode,
        context: &RenderContext,
        paint: &mut Paint,
        cx: &App,
    ) -> (InlineNode, RenderContext) {
        let mut marks = Vec::new();
        let mut foreground = Vec::new();
        for (span, style) in self.highlights(part, paint, cx) {
            let local = span.start - part.bytes.start..span.end - part.bytes.start;
            if let Some(color) = style.color {
                foreground.push((local.clone(), color));
            }
            let mark = TextMark {
                bold: style
                    .font_weight
                    .is_some_and(|weight| weight >= FontWeight::SEMIBOLD),
                italic: style
                    .font_style
                    .is_some_and(|style| style != FontStyle::Normal),
                strikethrough: style.strikethrough.is_some(),
                underline: style.underline.is_some(),
                highlight: style.background_color,
                ..Default::default()
            };
            if mark != TextMark::default() {
                marks.push((local, mark));
            }
        }
        let context = if foreground.is_empty() {
            context.clone()
        } else {
            context
                .clone()
                .with_foreground_ranges(part.native_row as u64, foreground)
        };
        (node.marks(marks), context)
    }

    fn highlights(
        &self,
        part: &Fragment,
        paint: &mut Paint,
        cx: &App,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let words = self.words_within(part.bytes.clone());
        let mut styles = match &self.syntax {
            Some(syntax) => syntax.styles(part.bytes.clone(), cx.theme().highlight_theme.as_ref()),
            None if !words.is_empty() => vec![(part.bytes.clone(), HighlightStyle::default())],
            None => return Vec::new(),
        };
        if !words.is_empty() {
            let ink = Some(self.word_ink);
            let mut legible = Vec::with_capacity(styles.len() + words.len());
            for (span, style) in styles {
                let mut at = span.start;
                let first = words.partition_point(|word| word.end <= at);
                for word in words[first..].iter().take_while(|w| w.start < span.end) {
                    if at < word.start {
                        legible.push((at..word.start, style));
                    }
                    let end = span.end.min(word.end);
                    legible.push((at.max(word.start)..end, HighlightStyle { color: ink, ..style }));
                    at = end;
                }
                if at < span.end {
                    legible.push((at..span.end, style));
                }
            }
            styles = legible;
        }
        #[cfg(test)]
        paint.syntax.extend(
            styles
                .iter()
                .filter_map(|(span, style)| Some((part.visual_row, span.clone(), style.color?))),
        );
        #[cfg(not(test))]
        let _ = paint;
        styles
    }

    pub(super) fn tab_runs(
        &self,
        part: &Fragment,
        font: &Font,
        color: Hsla,
        paint: &mut Paint,
        cx: &App,
    ) -> Vec<TextRun> {
        let run = |len, style: HighlightStyle| {
            let mut font = font.clone();
            if let Some(weight) = style.font_weight {
                font.weight = weight;
            }
            if let Some(face) = style.font_style {
                font.style = face;
            }
            TextRun {
                len,
                font,
                color: style.color.unwrap_or(color),
                background_color: style.background_color,
                underline: style.underline,
                strikethrough: style.strikethrough,
            }
        };
        let styles = self.highlights(part, paint, cx);
        if styles.is_empty() {
            vec![run(part.bytes.len(), HighlightStyle::default())]
        } else {
            styles
                .into_iter()
                .map(|(bytes, style)| run(bytes.len(), style))
                .collect()
        }
    }

    pub(super) fn word_rects(
        &self,
        frame: &Frame,
        text_bounds: Bounds<Pixels>,
        side: Side,
        palette: Palette,
    ) -> Vec<Tint> {
        let color = palette.inline_fill(side);
        let mut paint = Vec::new();
        for span in &self.words {
            push_span(frame, span, text_bounds, color, &mut paint);
        }
        paint
    }

    pub(super) fn search_rects(
        &self,
        frame: &Frame,
        text_bounds: Bounds<Pixels>,
        palette: Palette,
    ) -> Vec<Tint> {
        let mut paint = Vec::new();
        for marks in self.search.iter().flatten() {
            for span in marks
                .ranges
                .iter()
                .filter(|span| Some(*span) != marks.selected.as_ref())
            {
                push_span(
                    frame,
                    span,
                    text_bounds,
                    search_fill(palette.changed, false),
                    &mut paint,
                );
            }
            if let Some(span) = &marks.selected {
                push_span(
                    frame,
                    span,
                    text_bounds,
                    search_fill(palette.changed, true),
                    &mut paint,
                );
            }
        }
        paint
    }
}

fn push_span(
    frame: &Frame,
    span: &Range<usize>,
    text_bounds: Bounds<Pixels>,
    color: Hsla,
    paint: &mut Vec<Tint>,
) {
    // Only look at visible fragments whose bytes overlap this hit.
    let first = frame
        .fragments
        .partition_point(|part| part.bytes.end <= span.start);
    for part in frame.fragments[first..]
        .iter()
        .take_while(|part| part.bytes.start < span.end)
    {
        let from = span.start.max(part.bytes.start);
        let to = span.end.min(part.bytes.end);
        if from < to
            && let Some(text) = frame.text_geometry(part)
        {
            text.each_rect(from - part.bytes.start..to - part.bytes.start, |area| {
                if let Some(rect) = Tint::clipped(area, text_bounds, color) {
                    paint.push(rect);
                }
            });
        }
    }
}

#[derive(Default)]
pub(super) struct Paint {
    pub(super) active_line: Vec<Tint>,
    pub(super) lines: Vec<Tint>,
    pub(super) words: Vec<Tint>,
    pub(super) search: Vec<Tint>,
    #[cfg(test)]
    pub(super) syntax: Vec<(usize, Range<usize>, Hsla)>,
}

pub(super) struct Tint {
    pub(super) area: Bounds<Pixels>,
    pub(super) color: Hsla,
}

impl Tint {
    pub(super) fn clipped(
        area: Bounds<Pixels>,
        bounds: Bounds<Pixels>,
        color: Hsla,
    ) -> Option<Self> {
        let area = bounds.intersect(&area);
        (area.size.width > px(0.) && area.size.height > px(0.)).then_some(Self { area, color })
    }
}

impl Paint {
    pub(super) fn draw(&self, window: &mut Window) {
        for tint in self
            .active_line
            .iter()
            .chain(&self.lines)
            .chain(&self.words)
            .chain(&self.search)
        {
            window.paint_quad(fill(tint.area, tint.color));
        }
    }
}
