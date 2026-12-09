//! Logical lines and display-only rows between matching regions. This
//! projection never modifies a document or belongs to the undo history.

use std::{ops::Range, sync::Arc};

#[derive(Clone)]
struct Segment<const N: usize> {
    end: [usize; N],
    display_end: usize,
    pad_after: bool,
    change: Option<usize>,
}

/// Two and three panes share the same display space. Each changed block is
/// as tall as its longest side, with the excess rows after the shorter
/// side's text. Only the ends of runs are stored, even for large inserts.
#[derive(Clone)]
pub(crate) struct AlignedRows<const N: usize> {
    pub(crate) independent: bool,
    segments: Vec<Segment<N>>,
    // Each index points at the segment containing both the common display
    // bounds and every pane's native bounds (including empty insertions).
    changes: Vec<usize>,
    counts: [usize; N],
}

impl<const N: usize> AlignedRows<N> {
    pub(crate) fn new(
        counts: [usize; N],
        changes: impl IntoIterator<Item = [Range<u32>; N]>,
    ) -> Option<Self> {
        Self::with_spans(
            counts,
            changes
                .into_iter()
                .enumerate()
                .map(|(index, span)| (Some(index), span)),
        )
    }

    pub(crate) fn with_spans(
        counts: [usize; N],
        spans: impl IntoIterator<Item = (Option<usize>, [Range<u32>; N])>,
    ) -> Option<Self> {
        let mut rows = Self {
            independent: false,
            segments: Vec::new(),
            changes: Vec::new(),
            counts,
        };
        let mut previous = [0; N];
        for (change, spans) in spans {
            let begin = spans.each_ref().map(|r| r.start as usize);
            let end = spans.each_ref().map(|r| r.end as usize);
            if (0..N).any(|i| previous[i] > begin[i] || begin[i] > end[i] || end[i] > counts[i]) {
                return None;
            }
            if change.is_some_and(|index| index != rows.changes.len()) {
                return None;
            }
            rows.append(previous, begin, false, None)?;
            rows.append(begin, end, change.is_some(), change)?;
            previous = end;
        }
        rows.append(previous, counts, false, None)?;
        Some(rows)
    }

    fn append(
        &mut self,
        begin: [usize; N],
        end: [usize; N],
        pad_after: bool,
        change: Option<usize>,
    ) -> Option<()> {
        let len = (0..N).map(|i| end[i] - begin[i]).max()?;
        if len != 0 || change.is_some() {
            let start = self.len();
            let display_end = start.checked_add(len)?;
            if let Some(index) = change {
                debug_assert_eq!(index, self.changes.len());
                self.changes.push(self.segments.len());
            }
            self.segments.push(Segment {
                end,
                display_end,
                pad_after,
                change,
            });
        }
        Some(())
    }

    pub(crate) fn len(&self) -> usize {
        self.segments.last().map_or(0, |seg| seg.display_end)
    }

    pub(crate) fn display_len(&self, side: usize) -> usize {
        if self.independent {
            self.counts[side]
        } else {
            self.len()
        }
    }

    pub(crate) fn synced_top(&self, source: usize, target: usize, top: f64) -> f64 {
        if !self.independent || source == target || top <= 0. {
            return top;
        }
        let Some(common) = self.aligned_visual(source, top as usize) else {
            return self.counts[target] as f64;
        };
        let row = self
            .aligned_following_line(target, common)
            .unwrap_or(self.counts[target]);
        let fraction = if self.aligned_visual(target, row) == Some(common) {
            top.fract()
        } else {
            0.
        };
        row as f64 + fraction
    }

    pub(crate) fn line_count(&self, side: usize) -> usize {
        self.counts[side]
    }

    pub(crate) fn change(&self, index: usize) -> Option<Range<usize>> {
        self.change_in_pane(index, None)
    }

    fn segment_range(&self, index: usize, pane: Option<usize>) -> Range<usize> {
        let end = |s: &Segment<N>| pane.map_or(s.display_end, |i| s.end[i]);
        index.checked_sub(1).map_or(0, |i| end(&self.segments[i]))..end(&self.segments[index])
    }

    pub(crate) fn change_in_pane(&self, index: usize, pane: Option<usize>) -> Option<Range<usize>> {
        Some(self.segment_range(*self.changes.get(index)?, pane))
    }

    pub(crate) fn visible_changes(
        &self,
        visible: Range<usize>,
        pane: Option<usize>,
    ) -> Range<usize> {
        let first = self.changes.partition_point(|&index| {
            let change = self.segment_range(index, pane);
            change.end < visible.start || (change.end == visible.start && !change.is_empty())
        });
        let end = self.changes.partition_point(|&index| {
            let change = self.segment_range(index, pane);
            change.start < visible.end
                || (change.is_empty()
                    && change.start == visible.end
                    && pane.is_some_and(|side| change.start == self.counts[side]))
        });
        first..end
    }

    pub(crate) fn has_padding(&self) -> bool {
        let len = self.len();
        self.counts.iter().any(|&n| n != 0 && n < len)
    }

    pub(crate) fn logical(&self, side: usize, display: usize) -> Option<usize> {
        if self.independent {
            return (display < self.counts[side]).then_some(display);
        }
        let i = self
            .segments
            .partition_point(|seg| seg.display_end <= display);
        let seg = self.segments.get(i)?;
        let (from, starts) = self.segment_start(i);
        if seg.pad_after {
            let into = display - from;
            (into < seg.end[side] - starts[side]).then(|| starts[side] + into)
        } else {
            let line = seg.end[side].checked_sub(seg.display_end - display)?;
            (line >= starts[side]).then_some(line)
        }
    }

    /// The next editable row at or below a visual row. Used to mirror
    /// scrolling into the hidden editor when the visible top is a gap.
    pub(crate) fn following_line(&self, side: usize, display: usize) -> Option<usize> {
        if self.independent {
            return (display < self.counts[side]).then_some(display);
        }
        self.aligned_following_line(side, display)
    }

    fn aligned_following_line(&self, side: usize, display: usize) -> Option<usize> {
        let i = self
            .segments
            .partition_point(|seg| seg.display_end <= display);
        let seg = self.segments.get(i)?;
        let (from, starts) = self.segment_start(i);
        let line = if seg.pad_after {
            starts[side] + (display - from).min(seg.end[side] - starts[side])
        } else {
            seg.end[side]
                .saturating_sub(seg.display_end - display)
                .max(starts[side])
        };
        (line < self.counts[side]).then_some(line)
    }

    pub(crate) fn visual(&self, side: usize, line: usize) -> Option<usize> {
        if self.independent {
            return (line < self.counts[side]).then_some(line);
        }
        self.aligned_visual(side, line)
    }

    fn aligned_visual(&self, side: usize, line: usize) -> Option<usize> {
        let i = self.segments.partition_point(|seg| seg.end[side] <= line);
        let seg = self.segments.get(i)?;
        if seg.pad_after {
            let (from, starts) = self.segment_start(i);
            Some(from + (line - starts[side]))
        } else {
            Some(seg.display_end - (seg.end[side] - line))
        }
    }

    fn segment_start(&self, i: usize) -> (usize, [usize; N]) {
        i.checked_sub(1).map_or((0, [0; N]), |p| {
            (self.segments[p].display_end, self.segments[p].end)
        })
    }

    #[cfg(test)]
    pub(crate) fn segment_count(&self) -> usize {
        self.segments.len()
    }
}

/// Expands logical alignment groups using the native editor's line-to-wrap
/// prefix query. Only subdivide unchanged spans containing wrapped lines.
pub(crate) struct WrapExpansion<const N: usize> {
    logical: Arc<AlignedRows<N>>,
    output: AlignedRows<N>,
    next: usize,
    stack: Vec<Part<N>>,
}

struct Part<const N: usize> {
    begin: [usize; N],
    end: [usize; N],
    slots: usize,
    change: Option<usize>,
}

impl<const N: usize> WrapExpansion<N> {
    pub(crate) fn new(logical: Arc<AlignedRows<N>>, native_counts: [usize; N]) -> Self {
        Self {
            logical: logical.clone(),
            output: AlignedRows {
                independent: logical.independent,
                segments: Vec::new(),
                changes: Vec::new(),
                counts: native_counts,
            },
            next: 0,
            stack: Vec::new(),
        }
    }

    /// A bound on span checks lets the UI finish dense plans across frames.
    pub(crate) fn advance(
        &mut self,
        steps: usize,
        prefix: impl Fn(usize, usize) -> Option<usize>,
    ) -> Option<bool> {
        for _ in 0..steps {
            let part = if let Some(part) = self.stack.pop() {
                part
            } else {
                let Some(seg) = self.logical.segments.get(self.next) else {
                    return Some(true);
                };
                let (from, begin) = self.logical.segment_start(self.next);
                self.next += 1;
                Part {
                    begin,
                    end: seg.end,
                    slots: seg.display_end - from,
                    change: seg.change,
                }
            };
            let mut actual_start = [0; N];
            let mut actual_end = [0; N];
            let mut has_wraps = false;
            for i in 0..N {
                actual_start[i] = prefix(i, part.begin[i])?;
                actual_end[i] = if part.begin[i] == part.end[i] {
                    actual_start[i]
                } else {
                    prefix(i, part.end[i])?
                };
                if actual_start[i] > actual_end[i] || actual_end[i] > self.output.counts[i] {
                    return None;
                }
                has_wraps |= actual_end[i] - actual_start[i] != part.end[i] - part.begin[i];
            }
            if part.change.is_some() || part.slots <= 1 || !has_wraps {
                self.output.append(
                    actual_start,
                    actual_end,
                    part.change.is_some() || part.slots == 1,
                    part.change,
                )?;
            } else {
                let mid = part.slots / 2;
                let split = std::array::from_fn(|i| {
                    let padding = part.slots - (part.end[i] - part.begin[i]);
                    part.begin[i] + mid.saturating_sub(padding)
                });
                self.stack.push(Part {
                    begin: split,
                    end: part.end,
                    slots: part.slots - mid,
                    change: None,
                });
                self.stack.push(Part {
                    begin: part.begin,
                    end: split,
                    slots: mid,
                    change: None,
                });
            }
        }
        Some(self.next == self.logical.segments.len() && self.stack.is_empty())
    }

    pub(crate) fn finish(self) -> AlignedRows<N> {
        debug_assert!(self.stack.is_empty() && self.next == self.logical.segments.len());
        self.output
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{AlignedRows, Arc, WrapExpansion};

    #[test]
    fn wrapped_matching_rows_pad_at_the_end_and_changed_groups_keep_their_index() {
        let logical = AlignedRows::new([5, 6], [[2..2, 2..3]]).unwrap();
        let mut expansion = WrapExpansion::new(Arc::new(logical), [6, 10]);
        let prefix = [[0, 1, 2, 4, 5, 6, 6], [0, 3, 4, 6, 7, 9, 10]];
        assert_eq!(
            expansion.advance(1, |side, line| Some(prefix[side][line])),
            Some(false)
        );
        while !expansion
            .advance(2, |side, line| Some(prefix[side][line]))
            .unwrap()
        {}
        let rows = expansion.finish();
        assert_eq!(rows.visual(0, 0), Some(0));
        assert_eq!(rows.visual(1, 0), Some(0));
        assert_eq!(rows.logical(0, 1), None);
        assert_eq!(rows.following_line(0, 2), Some(1));
        assert_eq!(rows.change(0), Some(4..6));
        assert_eq!(rows.change_in_pane(0, Some(0)), Some(2..2));
        assert_eq!(rows.change_in_pane(0, Some(1)), Some(4..6));
        assert_eq!(rows.visible_changes(2..3, Some(0)), 0..1);
        assert_eq!(rows.visible_changes(3..4, Some(0)), 1..1);
        assert_eq!(rows.visual(0, 2), rows.visual(1, 6));
        assert_eq!(rows.visual(0, 4), rows.visual(1, 7));
        assert_eq!(rows.visual(0, 5), rows.visual(1, 9));
        assert_eq!(rows.len(), 11);
    }

    #[test]
    fn isolated_wrap_in_a_hundred_thousand_equal_lines_keeps_a_sparse_plan() {
        let n = 100_000;
        let at = 95_123;
        let logical = Arc::new(AlignedRows::new([n, n], []).unwrap());
        let mut expansion = WrapExpansion::new(logical, [n, n + 2]);
        let queries = Cell::new(0);
        assert_eq!(
            expansion.advance(128, |side, line| {
                queries.set(queries.get() + 1);
                Some(line + 2 * usize::from(side == 1 && line > at))
            }),
            Some(true)
        );
        let rows = expansion.finish();
        assert_eq!(rows.visual(0, at), rows.visual(1, at));
        assert_eq!(rows.logical(0, at + 1), None);
        assert_eq!(rows.visual(0, at + 1), rows.visual(1, at + 3));
        assert!(queries.get() < 160 && rows.segment_count() < 30);
    }
}
