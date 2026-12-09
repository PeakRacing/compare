//! Diff and merge engine for CodeComparison.
//!
//! Public model:
//! - [`DiffInput`] is a normalised pair of texts (filters already applied).
//! - [`Diff`] is a list of [`Chunk`]s in *base* line coordinates.
//! - For two panes, a chunk groups a range in pane 0 with a range in pane 1.
//! - For three panes (LOCAL, MERGED, REMOTE), two [`Diff`]s are computed
//!   against the middle pane and combined by [`merge::combine`].

pub mod inline;
pub mod merge;
pub mod merge3;

use std::{
    borrow::Cow,
    ops::Range,
    sync::{Arc, Mutex, OnceLock},
};

use regex::Regex;
use serde::{Deserialize, Serialize};

/// A half-open line range `[start, end)`.
pub type LineRange = Range<u32>;

/// Diff algorithm choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Algorithm {
    /// Histogram diff (git's default since 2.39); best all-round choice.
    #[default]
    Histogram,
    /// Classic Myers diff.
    Myers,
}

/// How a chunk changes the base side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Equal,
    Insert,
    Delete,
    Replace,
    /// Only produced by a three-way combination.
    Conflict,
}

impl ChangeKind {
    pub fn is_change(self) -> bool {
        !matches!(self, ChangeKind::Equal)
    }

    /// A one-letter tag suitable for gutter/overview rendering.
    pub fn tag(self) -> char {
        match self {
            ChangeKind::Equal => '=',
            ChangeKind::Insert => '+',
            ChangeKind::Delete => '-',
            ChangeKind::Replace => '~',
            ChangeKind::Conflict => '!',
        }
    }
}

/// One aligned region between two line sequences.
///
/// For an insertion, `base.start == base.end`; the inserted lines are
/// `target`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chunk {
    pub kind: ChangeKind,
    pub base: LineRange,
    pub target: LineRange,
}

impl Chunk {
    pub fn new(kind: ChangeKind, base: LineRange, target: LineRange) -> Self {
        Self { kind, base, target }
    }

    pub fn base_len(&self) -> u32 {
        self.base.end - self.base.start
    }

    pub fn target_len(&self) -> u32 {
        self.target.end - self.target.start
    }
}

/// One side of a comparison: a text plus its precomputed line hashes.
#[derive(Debug, Clone)]
pub struct DiffSide {
    index: Arc<LineIndex>,
    line_tags: Vec<u8>,
    filtered: OnceLock<Arc<Mutex<Option<CachedFilter>>>>,
}

#[derive(Debug)]
struct LineIndex {
    text: String,
    starts: Vec<u32>,
    hashes: Vec<u64>,
}

impl LineIndex {
    fn new(text: String) -> Self {
        let mut index = Self {
            text,
            starts: Vec::with_capacity(64),
            hashes: Vec::with_capacity(64),
        };
        index.append(0..index.text.len(), true);
        index
    }

    fn append(&mut self, bytes: Range<usize>, include_final_line: bool) {
        let text = self.text.as_bytes();
        let mut start = bytes.start;
        for newline in memchr::memchr_iter(b'\n', &text[bytes.clone()]) {
            let end = bytes.start + newline;
            self.starts.push(start as u32);
            self.hashes.push(hash_line(&text[start..end]));
            start = end + 1;
        }
        if include_final_line {
            self.starts.push(start as u32);
            self.hashes.push(hash_line(&text[start..bytes.end]));
        }
    }

    fn updated(&self, text: String, prefix: usize, suffix: usize) -> Self {
        // Keep only complete lines. The first reused suffix line must start
        // after a newline inside the matching suffix.
        let prefix_rows = self
            .starts
            .partition_point(|&start| start as usize <= prefix)
            - 1;
        let suffix_rows = self
            .starts
            .partition_point(|&start| start as usize <= self.text.len() - suffix);
        let kept = prefix_rows + self.starts.len() - suffix_rows;
        if kept == 0 {
            return Self::new(text);
        }

        let new_len = text.len();
        let suffix_in_new = |old_offset: u32| new_len - (self.text.len() - old_offset as usize);
        let start = self.starts[prefix_rows] as usize;
        let end = self
            .starts
            .get(suffix_rows)
            .map_or(text.len(), |&offset| suffix_in_new(offset));
        let changed_lines = memchr::memchr_iter(b'\n', &text.as_bytes()[start..end]).count()
            + usize::from(suffix_rows == self.starts.len());
        let mut starts = Vec::with_capacity(kept + changed_lines);
        starts.extend_from_slice(&self.starts[..prefix_rows]);
        let mut hashes = Vec::with_capacity(kept + changed_lines);
        hashes.extend_from_slice(&self.hashes[..prefix_rows]);
        let mut index = Self {
            text,
            starts,
            hashes,
        };
        index.append(start..end, suffix_rows == self.starts.len());
        index.starts.extend(
            self.starts[suffix_rows..]
                .iter()
                .map(|&offset| suffix_in_new(offset) as u32),
        );
        index.hashes.extend_from_slice(&self.hashes[suffix_rows..]);
        index
    }
}

const EDGE_BLOCK: usize = 1024;

fn common_prefix(a: &[u8], b: &[u8]) -> usize {
    let (left_blocks, _) = a.as_chunks::<EDGE_BLOCK>();
    let (right_blocks, _) = b.as_chunks::<EDGE_BLOCK>();
    let blocks = left_blocks
        .iter()
        .zip(right_blocks)
        .take_while(|(left, right)| left == right)
        .count();
    let matched = blocks * EDGE_BLOCK;
    matched
        + a[matched..]
            .iter()
            .zip(&b[matched..])
            .take_while(|(l, r)| l == r)
            .count()
}

fn common_suffix(a: &[u8], b: &[u8]) -> usize {
    let blocks = a
        .rchunks_exact(EDGE_BLOCK)
        .zip(b.rchunks_exact(EDGE_BLOCK))
        .take_while(|(left, right)| left == right)
        .count();
    let matched = blocks * EDGE_BLOCK;
    matched
        + a[..a.len() - matched]
            .iter()
            .rev()
            .zip(b[..b.len() - matched].iter().rev())
            .take_while(|(l, r)| l == r)
            .count()
}

impl DiffSide {
    pub fn new(text: impl Into<String>) -> Self {
        Self::from_index(Arc::new(LineIndex::new(text.into())))
    }

    fn from_index(index: Arc<LineIndex>) -> Self {
        Self {
            index,
            line_tags: Vec::new(),
            filtered: OnceLock::new(),
        }
    }

    /// Index a new text snapshot, reusing line offsets and hashes where the
    /// original bytes still match. Per-line comparison tags belong to the
    /// previous snapshot and are supplied separately for the new version.
    pub fn reindex(&self, text: String) -> Self {
        let old = self.text().as_bytes();
        let new = text.as_bytes();
        let prefix = common_prefix(old, new);
        if prefix == old.len() && prefix == new.len() {
            return Self::from_index(self.index.clone());
        }
        let suffix = common_suffix(&old[prefix..], &new[prefix..]);
        Self::from_index(Arc::new(self.index.updated(text, prefix, suffix)))
    }

    /// Extract the text covering lines `start..end` (0-based). The trailing
    /// newline is dropped for partial ranges so the slice contains exactly
    /// `end - start` lines.
    pub fn slice_lines(&self, start: u32, end: u32) -> DiffSide {
        let (text, tags) = self.slice_text_and_tags(start, end);
        DiffSide::new(text).with_line_tags(tags.to_vec())
    }

    fn slice_text_and_tags(&self, start: u32, end: u32) -> (&str, &[u8]) {
        let start = start as usize;
        let end = end as usize;
        let index = &self.index;
        if end <= start || start >= index.starts.len() {
            return ("", &[]);
        }
        let start_byte = index.starts[start] as usize;
        let end_byte = if end >= index.starts.len() {
            index.text.len()
        } else {
            (index.starts[end] as usize).saturating_sub(1)
        };
        (
            &index.text[start_byte..end_byte],
            self.line_tags
                .get(start..end.min(self.line_tags.len()))
                .unwrap_or_default(),
        )
    }

    pub fn text(&self) -> &str {
        &self.index.text
    }

    /// Attach a comparison tag to each logical line (zero for absent tags).
    /// Line text and editor offsets remain unchanged.
    pub fn with_line_tags(mut self, tags: Vec<u8>) -> Self {
        self.filtered.take();
        self.line_tags = tags;
        self
    }

    pub fn line_count(&self) -> u32 {
        self.index.starts.len() as u32
    }

    /// Number of lines that carry content when compared by `imara-diff`.
    ///
    /// `imara-diff` tokenises with `str::lines` semantics: an empty text has no
    /// tokens and a trailing newline does not create a final empty token. Our
    /// editor model keeps that final empty line (GTK buffer convention), so it
    /// is handled separately after the token diff.
    pub fn logical_line_count(&self) -> u32 {
        if self.text().is_empty() {
            0
        } else {
            self.line_count() - u32::from(self.text().ends_with('\n'))
        }
    }

    pub fn line(&self, index: u32) -> Option<&str> {
        let start = *self.index.starts.get(index as usize)? as usize;
        let end = match self.index.starts.get(index as usize + 1) {
            // Every start except the first is preceded by a newline; strip it.
            Some(next) => (*next as usize).saturating_sub(1),
            // The final line has no terminator, unless the text ends in one.
            None => self.text().len(),
        };
        self.text().get(start..end.max(start))
    }

    pub fn lines(&self) -> Lines<'_> {
        Lines {
            side: self,
            next: 0,
        }
    }
}

/// Zero-allocation line iterator over a [`DiffSide`].
pub struct Lines<'a> {
    side: &'a DiffSide,
    next: u32,
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        let line = self.side.line(self.next)?;
        self.next += 1;
        Some(line)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = (self.side.line_count() - self.next) as usize;
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for Lines<'_> {}

/// A range of rows in an existing index. The token count comes from the
/// source before filtering, so only a real end-of-file placeholder is extra.
#[derive(Clone, Copy)]
struct DiffSpan<'a> {
    side: &'a DiffSide,
    start: u32,
    end: u32,
    logical_end: u32,
}

impl<'a> DiffSpan<'a> {
    fn new(side: &'a DiffSide, start: u32, end: u32, logical_end: u32) -> Self {
        Self {
            side,
            start,
            end,
            logical_end: logical_end.clamp(start, end),
        }
    }

    fn full(side: &'a DiffSide, logical_end: u32) -> Self {
        Self::new(side, 0, side.line_count(), logical_end)
    }

    fn len(self) -> u32 {
        self.end - self.start
    }

    fn logical_len(self) -> u32 {
        self.logical_end - self.start
    }

    fn same_rows(self, other: Self) -> bool {
        self.logical_len() == other.logical_len()
            && self.len() == other.len()
            && self.side.index.hashes[self.start as usize..self.end as usize]
                == other.side.index.hashes[other.start as usize..other.end as usize]
            && self.side.slice_text_and_tags(self.start, self.end)
                == other.side.slice_text_and_tags(other.start, other.end)
    }

    fn nonblank(self, line: u32) -> bool {
        debug_assert!(line < self.len());
        self.side
            .line(self.start + line)
            .is_none_or(|text| !text.trim().is_empty())
    }
}

/// Fast line hash (FNV-1a 64). Collisions are resolved by byte comparison
/// before a chunk is emitted as equal, so this only affects performance.
fn hash_line(bytes: &[u8]) -> u64 {
    // FNV-1a is fast enough for short lines and has no dependency.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

/// Compute a two-way diff.
pub fn diff_pair(base: &DiffSide, target: &DiffSide, algorithm: Algorithm) -> Diff {
    imp::compute(base, target, algorithm, true)
}

/// Compute a two-way diff without the indentation heuristic (tests/benchmarks).
pub fn diff_pair_raw(base: &DiffSide, target: &DiffSide, algorithm: Algorithm) -> Diff {
    imp::compute(base, target, algorithm, false)
}

/// Options controlling how lines take part in a comparison.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffOptions {
    /// Lines that are empty or whitespace-only do not count as changes.
    pub ignore_blank_lines: bool,
    /// Regular expressions whose matches are removed before comparison.
    pub text_filters: Vec<String>,
}

impl DiffOptions {
    fn compiled_filters(&self) -> Vec<Regex> {
        self.text_filters
            .iter()
            .filter_map(|pattern| Regex::new(pattern).ok())
            .collect()
    }
}

#[derive(Debug)]
struct FilterProgram {
    patterns: Vec<String>,
    expressions: Vec<Regex>,
}

#[derive(Clone, Debug)]
struct CachedFilter {
    program: Arc<FilterProgram>,
    side: Option<Arc<DiffSide>>,
}

fn prepare_filters(sides: [&DiffSide; 2], options: &DiffOptions) -> [Option<Arc<DiffSide>>; 2] {
    if options.text_filters.is_empty() {
        for side in sides {
            if let Some(cache) = side.filtered.get()
                && let Ok(mut cache) = cache.lock()
            {
                cache.take();
            }
        }
        return [None, None];
    }
    let cached = sides.map(|side| {
        let cache = side.filtered.get()?.lock().ok()?;
        cache
            .as_ref()
            .filter(|entry| entry.program.patterns == options.text_filters)
            .cloned()
    });
    let program = cached
        .iter()
        .flatten()
        .next()
        .map(|entry| entry.program.clone())
        .unwrap_or_else(|| {
            Arc::new(FilterProgram {
                patterns: options.text_filters.clone(),
                expressions: options.compiled_filters(),
            })
        });
    // Document indexes are immutable after publication. Keep just the last
    // filter set per index and do the scan outside its lock.
    let mut cached = cached.into_iter();
    sides.map(|source| {
        if let Some(entry) = cached.next().flatten() {
            return entry.side;
        }
        let side = filtered_side(source, &program.expressions).map(Arc::new);
        if let Ok(mut cache) = source
            .filtered
            .get_or_init(|| Arc::new(Mutex::new(None)))
            .lock()
        {
            *cache = Some(CachedFilter {
                program: program.clone(),
                side: side.clone(),
            });
        }
        side
    })
}

/// Remove every match of each filter, keeping the original line separators.
fn filtered_side(side: &DiffSide, regexes: &[Regex]) -> Option<DiffSide> {
    if regexes.is_empty() {
        return None;
    }
    let text = side.text();
    let mut out: Option<String> = None;
    let mut offset = 0;
    for segment in text.split_inclusive('\n') {
        let line = segment.strip_suffix('\n').unwrap_or(segment);
        let mut filtered = Cow::Borrowed(line);
        for regex in regexes {
            if let Cow::Owned(next) = regex.replace_all(&filtered, "")
                && next.len() != filtered.len()
            {
                filtered = Cow::Owned(next);
            }
        }
        if let Cow::Owned(filtered) = filtered {
            let out = out.get_or_insert_with(|| {
                let mut out = String::with_capacity(text.len());
                out.push_str(&text[..offset]);
                out
            });
            out.push_str(&filtered);
            out.push_str(&segment[line.len()..]);
        } else if let Some(out) = &mut out {
            out.push_str(segment);
        }
        offset += segment.len();
    }
    out.map(|text| DiffSide::new(text).with_line_tags(side.line_tags.clone()))
}

/// Compute a two-way diff with Meld-style line filters applied.
pub fn diff_pair_with(
    base: &DiffSide,
    target: &DiffSide,
    algorithm: Algorithm,
    options: &DiffOptions,
) -> Diff {
    let [left, right] = prepare_filters([base, target], options);
    diff_prepared_pair(
        [
            DiffSpan::full(left.as_deref().unwrap_or(base), base.logical_line_count()),
            DiffSpan::full(
                right.as_deref().unwrap_or(target),
                target.logical_line_count(),
            ),
        ],
        algorithm,
        options.ignore_blank_lines,
    )
}

fn diff_prepared_pair(
    [base, target]: [DiffSpan<'_>; 2],
    algorithm: Algorithm,
    ignore_blank_lines: bool,
) -> Diff {
    let diff = imp::compute_spans(base, target, algorithm, true);
    if !ignore_blank_lines {
        return diff;
    }
    merge_equal_chunks(filter_difference_lines(
        diff,
        |index| base.nonblank(index),
        |index| target.nonblank(index),
    ))
}

/// A user-defined anchor that forces the two sides to stay aligned at the
/// given 0-based line numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPoint {
    pub base: u32,
    pub target: u32,
}

/// Diff two sides in independent segments separated by sync points.
pub fn diff_pair_sync(
    base: &DiffSide,
    target: &DiffSide,
    sync_points: &[SyncPoint],
    algorithm: Algorithm,
    options: &DiffOptions,
) -> Diff {
    let [filtered_base, filtered_target] = prepare_filters([base, target], options);
    let base_lines = base.line_count();
    let target_lines = target.line_count();
    let base_logical = base.logical_line_count();
    let target_logical = target.logical_line_count();
    let base_index = filtered_base.as_deref().unwrap_or(base);
    let target_index = filtered_target.as_deref().unwrap_or(target);
    let mut points: Vec<SyncPoint> = sync_points
        .iter()
        .copied()
        .filter(|point| {
            point.base > 0
                && point.target > 0
                && point.base < base_lines
                && point.target < target_lines
        })
        .collect();
    points.sort_unstable_by_key(|point| (point.base, point.target));

    let mut chunks: Vec<Chunk> = Vec::new();
    let (mut base_pos, mut target_pos) = (0u32, 0u32);
    let final_point = SyncPoint {
        base: base_lines,
        target: target_lines,
    };
    for point in points.into_iter().chain(std::iter::once(final_point)) {
        if point.base <= base_pos || point.target <= target_pos {
            continue;
        }
        let segment = diff_prepared_pair(
            [
                DiffSpan::new(base_index, base_pos, point.base, base_logical),
                DiffSpan::new(target_index, target_pos, point.target, target_logical),
            ],
            algorithm,
            options.ignore_blank_lines,
        );
        for mut chunk in segment.chunks {
            chunk.base.start += base_pos;
            chunk.base.end += base_pos;
            chunk.target.start += target_pos;
            chunk.target.end += target_pos;
            chunks.push(chunk);
        }
        base_pos = point.base;
        target_pos = point.target;
    }
    merge_equal_chunks(Diff::new(chunks))
}

fn merge_equal_chunks(mut diff: Diff) -> Diff {
    // An ignored insertion or deletion is equal for comparison, but is not a
    // 1:1 match. Keep that boundary for clients aligning physical rows.
    diff.chunks.dedup_by(|next, previous| {
        if previous.kind == ChangeKind::Equal
            && next.kind == ChangeKind::Equal
            && previous.base.len() == previous.target.len()
            && next.base.len() == next.target.len()
            && previous.base.end == next.base.start
            && previous.target.end == next.target.start
        {
            previous.base.end = next.base.end;
            previous.target.end = next.target.end;
            true
        } else {
            false
        }
    });
    diff
}

/// A full two-way diff result.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Diff {
    pub chunks: Vec<Chunk>,
    /// Number of added lines (target side).
    pub added: u32,
    /// Number of removed lines (base side).
    pub removed: u32,
}

impl Diff {
    pub fn new(chunks: Vec<Chunk>) -> Self {
        let (mut added, mut removed) = (0u32, 0u32);
        for chunk in &chunks {
            let base_len = chunk.base.end.saturating_sub(chunk.base.start);
            let target_len = chunk.target.end.saturating_sub(chunk.target.start);
            match chunk.kind {
                ChangeKind::Equal => {}
                ChangeKind::Insert => added += target_len,
                ChangeKind::Delete => removed += base_len,
                ChangeKind::Replace | ChangeKind::Conflict => {
                    added += target_len;
                    removed += base_len;
                }
            }
        }
        Self {
            chunks,
            added,
            removed,
        }
    }

    pub fn changes(&self) -> impl Iterator<Item = &Chunk> {
        self.chunks.iter().filter(|c| c.kind.is_change())
    }
}

/// Suppress whitespace-only / filtered differences by remapping.
///
/// `keep` returns true for lines that participate in the comparison. Pairs of
/// runs whose removed lines are all filtered and whose added lines are all
/// filtered collapse to `Equal` (Meld's "same when filtered" semantics).
pub fn apply_line_filter(diff: Diff, base_keep: &[bool], target_keep: &[bool]) -> Diff {
    filter_difference_lines(
        diff,
        |i| base_keep.get(i as usize).copied().unwrap_or(true),
        |i| target_keep.get(i as usize).copied().unwrap_or(true),
    )
}

fn filter_difference_lines(
    diff: Diff,
    base_keep: impl Fn(u32) -> bool,
    target_keep: impl Fn(u32) -> bool,
) -> Diff {
    let mut chunks = diff.chunks;
    for chunk in &mut chunks {
        if chunk.kind != ChangeKind::Equal
            && !chunk.base.clone().any(&base_keep)
            && !chunk.target.clone().any(&target_keep)
        {
            chunk.kind = ChangeKind::Equal;
        }
    }
    Diff::new(chunks)
}

/// Diff module internals. Wrapper kept separate so the public surface stays
/// small and the engine can be swapped.
mod imp {
    use super::{Algorithm, ChangeKind, Chunk, Diff, DiffSide, DiffSpan, LineRange};
    use imara_diff::{Algorithm as ImaraAlgorithm, Diff as ImaraDiff, InternedInput, TokenSource};
    use std::collections::HashMap;

    const MIN_SHORTCUT_ROWS: usize = 16_384;

    #[derive(Clone, Copy)]
    struct ContentLines<'a> {
        side: &'a DiffSide,
        pos: u32,
        end: u32,
    }

    #[derive(Clone, Copy)]
    struct LineToken<'a> {
        text: &'a str,
        hash: u64,
        tag: u8,
    }

    impl PartialEq for LineToken<'_> {
        fn eq(&self, other: &Self) -> bool {
            self.tag == other.tag && self.hash == other.hash && self.text == other.text
        }
    }
    impl Eq for LineToken<'_> {}

    impl std::hash::Hash for LineToken<'_> {
        fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
            state.write_u64(self.hash);
            state.write_u8(self.tag);
        }
    }

    impl AsRef<[u8]> for LineToken<'_> {
        fn as_ref(&self) -> &[u8] {
            self.text.as_bytes()
        }
    }

    impl<'a> ContentLines<'a> {
        fn new(span: DiffSpan<'a>) -> Self {
            Self {
                side: span.side,
                pos: span.start,
                end: span.logical_end,
            }
        }
    }

    impl<'a> Iterator for ContentLines<'a> {
        type Item = LineToken<'a>;

        fn next(&mut self) -> Option<Self::Item> {
            if self.pos == self.end {
                return None;
            }
            let index = self.pos;
            self.pos += 1;
            Some(LineToken {
                text: self.side.line(index).expect("logical line"),
                hash: self.side.index.hashes[index as usize],
                tag: self
                    .side
                    .line_tags
                    .get(index as usize)
                    .copied()
                    .unwrap_or(0),
            })
        }
    }

    impl<'a> TokenSource for ContentLines<'a> {
        type Token = LineToken<'a>;
        type Tokenizer = Self;
        fn tokenize(&self) -> Self {
            *self
        }
        fn estimate_tokens(&self) -> u32 {
            self.end - self.pos
        }
    }

    fn line_keys(span: DiffSpan<'_>, rows: LineRange) -> impl Iterator<Item = (u64, u8)> + '_ {
        let start = (span.start + rows.start) as usize;
        let end = (span.start + rows.end) as usize;
        let tags = span.side.line_tags.get(start..).unwrap_or_default();
        span.side.index.hashes[start..end]
            .iter()
            .copied()
            .zip(tags.iter().copied().chain(std::iter::repeat(0)))
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum InputSide {
        Base,
        Target,
    }

    /// Prove the same-offset alignment before building the full token table.
    /// Hashes can rule out a match, but byte comparisons must confirm it.
    fn sparse_replacements(base: DiffSpan<'_>, target: DiffSpan<'_>) -> Option<Vec<Chunk>> {
        let rows = base.logical_len();
        if rows != target.logical_len() || (rows as usize) < MIN_SHORTCUT_ROWS {
            return None;
        }
        let limit = (rows / 16).min(8_192);
        let mut remaining = limit;
        let mut changes: Vec<Chunk> = Vec::new();
        for (row, (before, after)) in line_keys(base, 0..rows)
            .zip(line_keys(target, 0..rows))
            .enumerate()
        {
            if before == after {
                continue;
            }
            // Reject dense differences before allocating the changed-key table.
            remaining = remaining.checked_sub(1)?;
            let row = row as u32;
            match changes.last_mut() {
                Some(last) if last.base.end == row => {
                    last.base.end += 1;
                    last.target.end += 1;
                }
                _ => changes.push(Chunk::new(ChangeKind::Replace, row..row + 1, row..row + 1)),
            }
        }

        let mut unmatched = HashMap::with_capacity((limit - remaining) as usize * 2);
        // Most equal rows can skip the hash table lookup. A bit collision
        // only adds a lookup. The full key still decides membership.
        const WORDS: usize = 512;
        let mut possible = [0u64; WORDS];
        let bit_for = |(hash, tag): (u64, u8)| {
            let slot = (hash ^ (u64::from(tag) << 7)) as usize % (WORDS * 64);
            (slot / 64, 1u64 << (slot % 64))
        };
        for chunk in &changes {
            for (before, after) in
                line_keys(base, chunk.base.clone()).zip(line_keys(target, chunk.target.clone()))
            {
                if unmatched.insert(before, InputSide::Base) == Some(InputSide::Target)
                    || unmatched.insert(after, InputSide::Target) == Some(InputSide::Base)
                {
                    return None;
                }
                for key in [before, after] {
                    let (word, bit) = bit_for(key);
                    possible[word] |= bit;
                }
            }
        }

        let mut start = 0;
        for replaced in changes
            .iter()
            .map(|chunk| chunk.base.clone())
            .chain(std::iter::once(rows..rows))
        {
            let end = replaced.start;
            let left = base
                .side
                .slice_text_and_tags(base.start + start, base.start + end)
                .0;
            let right = target
                .side
                .slice_text_and_tags(target.start + start, target.start + end)
                .0;
            if left != right {
                return None;
            }
            // Both inputs have the same keys here. A changed key present in
            // any of these rows could match across positions.
            if !unmatched.is_empty()
                && line_keys(base, start..end).any(|key| {
                    let (word, bit) = bit_for(key);
                    possible[word] & bit != 0 && unmatched.contains_key(&key)
                })
            {
                return None;
            }
            start = replaced.end;
        }
        Some(changes)
    }

    /// For equal-length inputs, the same-offset matches form the only longest
    /// alignment if every remaining line is absent from the opposite input.
    /// Check the interned tokens (which already resolved hash collisions)
    /// before accepting it. Moved or repeated lines that could align across
    /// positions are left to the general algorithm.
    fn aligned_replacements<T>(input: &InternedInput<T>) -> Option<Vec<Chunk>> {
        let len = input.before.len();
        if len != input.after.len() || len < MIN_SHORTCUT_ROWS {
            return None;
        }
        let pairs = || input.before.iter().zip(&input.after);
        let mut presence = vec![0u8; input.interner.num_tokens() as usize];
        for (before, after) in pairs() {
            presence[before.0 as usize] |= 1;
            presence[after.0 as usize] |= 2;
        }
        let mut changes = Vec::new();
        let mut start = None;
        for (i, (before, after)) in pairs().enumerate() {
            let i = i as u32;
            if before == after {
                if let Some(from) = start.take() {
                    changes.push(Chunk::new(ChangeKind::Replace, from..i, from..i));
                }
            } else if presence[before.0 as usize] != 1 || presence[after.0 as usize] != 2 {
                return None;
            } else {
                start.get_or_insert(i);
            }
        }
        if let Some(from) = start {
            let end = len as u32;
            changes.push(Chunk::new(ChangeKind::Replace, from..end, from..end));
        }
        Some(changes)
    }

    /// When every shared token occurs once on each side and in the same
    /// order, all of them must match. The gaps between those matches are
    /// exactly the hunks; none can slide during indentation postprocessing.
    fn ordered_unique_changes<T>(input: &InternedInput<T>) -> Option<Vec<Chunk>> {
        const ABSENT: usize = usize::MAX;
        const REPEATED: usize = usize::MAX - 1;
        let mut positions = vec![ABSENT; input.interner.num_tokens() as usize];
        for (line, token) in input.before.iter().enumerate() {
            let pos = &mut positions[token.0 as usize];
            *pos = if *pos == ABSENT { line } else { REPEATED };
        }

        let (mut left, mut right) = (0, 0);
        let mut changes = Vec::new();
        for (after, token) in input.after.iter().enumerate() {
            let before = positions[token.0 as usize];
            if before == ABSENT {
                continue;
            }
            if before == REPEATED || before < left {
                return None;
            }
            if left != before || right != after {
                changes.push(change(
                    left as u32..before as u32,
                    right as u32..after as u32,
                ));
            }
            left = before + 1;
            right = after + 1;
        }
        if left != input.before.len() || right != input.after.len() {
            changes.push(change(
                left as u32..input.before.len() as u32,
                right as u32..input.after.len() as u32,
            ));
        }
        Some(changes)
    }

    fn change(before: std::ops::Range<u32>, after: std::ops::Range<u32>) -> Chunk {
        let kind = if before.is_empty() {
            ChangeKind::Insert
        } else if after.is_empty() {
            ChangeKind::Delete
        } else {
            ChangeKind::Replace
        };
        Chunk::new(kind, before, after)
    }

    fn histogram_changes<T>(input: &InternedInput<T>) -> Option<Vec<Chunk>> {
        if input.before.len() == input.after.len() {
            aligned_replacements(input)
        } else if input.before.len().min(input.after.len()) >= MIN_SHORTCUT_ROWS {
            ordered_unique_changes(input)
        } else {
            None
        }
    }

    pub fn compute(
        base: &DiffSide,
        target: &DiffSide,
        algorithm: Algorithm,
        postprocess: bool,
    ) -> Diff {
        compute_spans(
            DiffSpan::full(base, base.logical_line_count()),
            DiffSpan::full(target, target.logical_line_count()),
            algorithm,
            postprocess,
        )
    }

    pub(super) fn compute_spans(
        base: DiffSpan<'_>,
        target: DiffSpan<'_>,
        algorithm: Algorithm,
        postprocess: bool,
    ) -> Diff {
        // Prefix/suffix trimming happens naturally inside imara-diff, but an
        // explicit fast path avoids interning entirely for identical sides.
        if base.same_rows(target) {
            let chunks = vec![Chunk::new(
                ChangeKind::Equal,
                0..base.len(),
                0..target.len(),
            )];
            return Diff::new(chunks);
        }

        let mut chunks = (algorithm == Algorithm::Histogram)
            .then(|| sparse_replacements(base, target))
            .flatten()
            .unwrap_or_else(|| interned_changes(base, target, algorithm, postprocess));
        // imara-diff only returns hunks for differences, so reconstruct the
        // equal gaps so callers can render contiguous line maps.
        let base_logical = base.logical_len();
        let target_logical = target.logical_len();
        rebuild_equal_gaps(&mut chunks, base_logical, target_logical);
        append_trailing_empty_line(
            &mut chunks,
            base.len(),
            target.len(),
            base_logical,
            target_logical,
        );
        Diff::new(chunks)
    }

    fn interned_changes(
        base: DiffSpan<'_>,
        target: DiffSpan<'_>,
        algorithm: Algorithm,
        postprocess: bool,
    ) -> Vec<Chunk> {
        let input = InternedInput::new(ContentLines::new(base), ContentLines::new(target));
        let algorithm = match algorithm {
            Algorithm::Histogram => {
                if let Some(changes) = histogram_changes(&input) {
                    return changes;
                }
                ImaraAlgorithm::Histogram
            }
            Algorithm::Myers => ImaraAlgorithm::Myers,
        };
        let mut diff = ImaraDiff::compute(algorithm, &input);
        if postprocess {
            diff.postprocess_lines(&input);
        }
        diff.hunks()
            .map(|hunk| change(hunk.before, hunk.after))
            .collect()
    }

    /// `imara-diff` drops a final empty line (a trailing newline is not a
    /// token). Re-attach that line so the chunk map covers the editor buffers.
    fn append_trailing_empty_line(
        chunks: &mut Vec<Chunk>,
        base_len: u32,
        target_len: u32,
        base_logical: u32,
        target_logical: u32,
    ) {
        let base_extra = base_len - base_logical;
        let target_extra = target_len - target_logical;
        match (base_extra, target_extra) {
            (0, 0) => {}
            (1, 1) => chunks.push(Chunk::new(
                ChangeKind::Equal,
                base_logical..base_len,
                target_logical..target_len,
            )),
            (1, 0) => chunks.push(Chunk::new(
                ChangeKind::Delete,
                base_logical..base_len,
                target_logical..target_logical,
            )),
            (0, 1) => chunks.push(Chunk::new(
                ChangeKind::Insert,
                base_logical..base_logical,
                target_logical..target_len,
            )),
            _ => unreachable!("a text has at most one trailing empty line"),
        }
    }

    fn rebuild_equal_gaps(chunks: &mut Vec<Chunk>, base_len: u32, target_len: u32) {
        let mut out = Vec::with_capacity(chunks.len() * 2 + 1);
        let (mut bpos, mut tpos) = (0u32, 0u32);
        for chunk in chunks.drain(..) {
            debug_assert!(
                chunk.base.end <= base_len && chunk.target.end <= target_len,
                "imara-diff produced a range outside the token model"
            );
            if chunk.base.start > bpos || chunk.target.start > tpos {
                out.push(Chunk::new(
                    ChangeKind::Equal,
                    bpos..chunk.base.start,
                    tpos..chunk.target.start,
                ));
            }
            bpos = chunk.base.end;
            tpos = chunk.target.end;
            out.push(chunk);
        }
        if bpos < base_len || tpos < target_len {
            out.push(Chunk::new(
                ChangeKind::Equal,
                bpos..base_len,
                tpos..target_len,
            ));
        }
        *chunks = out;
    }

    #[cfg(test)]
    mod ordered_tests {
        use super::*;

        fn reference(input: &InternedInput<LineToken<'_>>, postprocess: bool) -> Vec<Chunk> {
            let mut diff = ImaraDiff::compute(ImaraAlgorithm::Histogram, input);
            if postprocess {
                diff.postprocess_lines(input);
            }
            diff.hunks().map(|h| change(h.before, h.after)).collect()
        }

        fn check_sparse_replacements(base: DiffSpan<'_>, target: DiffSpan<'_>, eligible: bool) {
            let shortcut = sparse_replacements(base, target);
            assert_eq!(shortcut.is_some(), eligible);
            let input = InternedInput::new(ContentLines::new(base), ContentLines::new(target));
            for postprocess in [false, true] {
                let mut expected = reference(&input, postprocess);
                if let Some(chunks) = &shortcut {
                    assert_eq!(chunks, &expected);
                }
                rebuild_equal_gaps(&mut expected, base.logical_len(), target.logical_len());
                append_trailing_empty_line(
                    &mut expected,
                    base.len(),
                    target.len(),
                    base.logical_len(),
                    target.logical_len(),
                );
                assert_eq!(
                    compute_spans(base, target, Algorithm::Histogram, postprocess).chunks,
                    expected
                );
            }
        }

        #[test]
        fn sparse_replacements_preserve_tags_and_shifted_span_coordinates() {
            let lines: Vec<_> = (0..17_000).map(|i| format!("行 {i} 🧪")).collect();
            let base = DiffSide::new(format!("outside\n{}\n", lines.join("\n")))
                .with_line_tags(vec![1; lines.len() + 1]);
            let base = DiffSpan::new(&base, 1, base.line_count(), base.logical_line_count());
            for variant in ["replace", "tags", "move", "repeat", "dense"] {
                let mut changed = lines.clone();
                let mut tags = vec![1; changed.len() + 1];
                match variant {
                    "replace" => {
                        changed[0] = "first".into();
                        changed[1] = "next".into();
                        changed[8_000] = "middle".into();
                        *changed.last_mut().unwrap() = "new last line".into();
                    }
                    "tags" => {
                        tags[2] = 3;
                        tags[10_002] = 2;
                    }
                    "move" => changed.swap(110, 1000),
                    "repeat" => changed[111] = changed[1000].clone(),
                    "dense" => changed[..2_000].fill("new text".into()),
                    _ => unreachable!(),
                }
                let target = DiffSide::new(format!("outside\nother\n{}", changed.join("\n")))
                    .with_line_tags(tags);
                let target =
                    DiffSpan::new(&target, 2, target.line_count(), target.logical_line_count());
                let eligible = matches!(variant, "replace" | "tags");
                check_sparse_replacements(base, target, eligible);
                check_sparse_replacements(target, base, eligible);
            }
        }

        #[test]
        fn sparse_replacements_fall_back_when_hashes_cannot_prove_a_match() {
            let mut lines: Vec<_> = (0..17_000).map(|i| format!("行 {i}")).collect();
            let mut base = DiffSide::new(lines.join("\n"));
            lines[100] = "different bytes".into();
            let mut target = DiffSide::new(lines.join("\n"));
            let hash = base.index.hashes[100];
            let changed_hash = target.index.hashes[100];
            std::sync::Arc::get_mut(&mut target.index).unwrap().hashes[100] = hash;
            let (rows, logical_rows) = (base.line_count(), base.logical_line_count());
            check_sparse_replacements(
                DiffSpan::new(&base, 0, rows, logical_rows),
                DiffSpan::new(&target, 0, rows, logical_rows),
                false,
            );

            // A different line may share the key of a replacement. This is
            // inconclusive for the shortcut and is resolved by interning.
            for side in [&mut base, &mut target] {
                std::sync::Arc::get_mut(&mut side.index).unwrap().hashes[500] = hash;
            }
            std::sync::Arc::get_mut(&mut target.index).unwrap().hashes[100] = changed_hash;
            check_sparse_replacements(
                DiffSpan::new(&base, 0, rows, logical_rows),
                DiffSpan::new(&target, 0, rows, logical_rows),
                false,
            );
        }

        #[test]
        fn ordered_shortcuts_match_histogram_even_with_line_hash_collisions() {
            // All sequences of zero through four lines, including repetitions, a
            // blank line and two different strings forced to have the same hash.
            let mut sides = Vec::new();
            for len in 0..=4 {
                for mut code in 0..3usize.pow(len) {
                    let mut text = String::new();
                    for _ in 0..len {
                        text.push_str(["", "    中", "}"][code % 3]);
                        text.push('\n');
                        code /= 3;
                    }
                    let mut side = DiffSide::new(text);
                    std::sync::Arc::get_mut(&mut side.index)
                        .unwrap()
                        .hashes
                        .fill(0);
                    sides.push(side);
                }
            }
            for left in &sides {
                for right in &sides {
                    let input = InternedInput::new(
                        ContentLines::new(DiffSpan::full(left, left.logical_line_count())),
                        ContentLines::new(DiffSpan::full(right, right.logical_line_count())),
                    );
                    if let Some(changes) = ordered_unique_changes(&input) {
                        assert_eq!(changes, reference(&input, false));
                        assert_eq!(changes, reference(&input, true));
                    }
                }
            }
        }

        #[test]
        fn unequal_large_inputs_preserve_tags_final_lines_and_ambiguous_alignments() {
            let rows: Vec<_> = (0..17_000).map(|i| format!("行 {i}")).collect();
            let left = DiffSide::new(rows.join("\n") + "\n");
            for variant in ["ordered", "moved", "duplicate"] {
                let mut right = rows.clone();
                right[0] = "首行已改".into();
                right.drain(30..32);
                right.splice(200..200, ["新增".into(), "新增".into(), "末".into()]);
                match variant {
                    "moved" => right.swap(900, 901),
                    "duplicate" => right[900] = right[901].clone(),
                    _ => {}
                }
                let mut tags = vec![0; right.len()];
                tags[234] = 2;
                let right = DiffSide::new(right.join("\n")).with_line_tags(tags);
                for (a, b) in [(&left, &right), (&right, &left)] {
                    let input = InternedInput::new(
                        ContentLines::new(DiffSpan::full(a, a.logical_line_count())),
                        ContentLines::new(DiffSpan::full(b, b.logical_line_count())),
                    );
                    assert_eq!(histogram_changes(&input).is_some(), variant == "ordered");
                    for pretty in [false, true] {
                        let mut expected = reference(&input, pretty);
                        let (ac, bc) = (a.logical_line_count(), b.logical_line_count());
                        rebuild_equal_gaps(&mut expected, ac, bc);
                        append_trailing_empty_line(
                            &mut expected,
                            a.line_count(),
                            b.line_count(),
                            ac,
                            bc,
                        );
                        assert_eq!(compute(a, b, Algorithm::Histogram, pretty).chunks, expected);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reindexed_lines_match_fresh_offsets_and_hashes() {
        let unicode = "\n甲🧪\n\nsame\n相同🙂\nend";
        let long = format!(
            "{}\n{unicode}\n{}",
            "head\n".repeat(430),
            "尾\n".repeat(440)
        );
        for text in ["", "a\n", unicode, &long] {
            let before = DiffSide::new(text);
            let edges: Vec<_> = text
                .char_indices()
                .map(|(offset, _)| offset)
                .chain([text.len()])
                .collect();
            let stride = (edges.len() / 24).max(1);
            for &from in edges.iter().step_by(stride) {
                for &to in edges
                    .iter()
                    .filter(|&&offset| offset >= from)
                    .step_by(stride)
                {
                    for insertion in ["", "🙂", "\n", "新\n段\n"] {
                        let mut text = text.to_owned();
                        text.replace_range(from..to, insertion);
                        let updated = before.reindex(text.clone());
                        let fresh = DiffSide::new(text);
                        assert_eq!(updated.text(), fresh.text());
                        assert_eq!(updated.index.starts, fresh.index.starts, "{from}..{to}");
                        assert_eq!(updated.index.hashes, fresh.index.hashes, "{from}..{to}");
                    }
                }
            }
        }
    }

    fn side(text: &str) -> DiffSide {
        DiffSide::new(text)
    }

    #[test]
    fn identical_texts_produce_one_equal_chunk() {
        let d = diff_pair(&side("a\nb\nc\n"), &side("a\nb\nc\n"), Algorithm::Histogram);
        assert_eq!(d.chunks.len(), 1);
        assert_eq!(d.chunks[0].kind, ChangeKind::Equal);
        // A trailing newline yields a final empty line, matching GTK buffers.
        assert_eq!(d.chunks[0].base, 0..4);
        assert_eq!(d.chunks[0].target, 0..4);
        assert_eq!(d.added, 0);
        assert_eq!(d.removed, 0);
    }

    #[test]
    fn histogram_matches_last_line_without_trailing_newline() {
        // Regression for line tokenisation: the trailing newline must not
        // make the last line unmatchable. Histogram finds the single-line
        // replace; Myers' pruning heuristic is allowed to be non-minimal.
        let d = diff_pair(&side("c\nc"), &side("a\nd\na\nc\nd"), Algorithm::Histogram);
        assert_eq!(d.added + d.removed, 5, "chunks: {:?}", d.chunks);
    }

    #[test]
    fn sync_points_force_alignment() {
        let d = diff_pair_sync(
            &side("x\n1\n2\n3\n"),
            &side("1\n2\n3\nx\n"),
            &[SyncPoint { base: 1, target: 1 }],
            Algorithm::Histogram,
            &DiffOptions::default(),
        );
        // The sync point pins x against 1 even though the plain diff would
        // delete x at the top and insert it at the bottom.
        assert_eq!(d.chunks[0].kind, ChangeKind::Replace);
        assert_eq!(d.chunks[0].base, 0..1);
        assert_eq!(d.chunks[0].target, 0..1);
        let mut base = 0;
        let mut target = 0;
        for chunk in &d.chunks {
            assert_eq!(chunk.base.start, base);
            assert_eq!(chunk.target.start, target);
            base = chunk.base.end;
            target = chunk.target.end;
        }
        assert_eq!(base, 5);
        assert_eq!(target, 5);
    }

    #[test]
    fn sync_points_split_insertions() {
        let d = diff_pair_sync(
            &side("a\nb\n"),
            &side("a\nX\nb\n"),
            &[SyncPoint { base: 1, target: 2 }],
            Algorithm::Histogram,
            &DiffOptions::default(),
        );
        let changes: Vec<_> = d.changes().collect();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].kind, ChangeKind::Insert);
        assert_eq!(changes[0].base, 1..1);
        assert_eq!(changes[0].target, 1..2);
    }

    #[test]
    fn sync_points_keep_the_first_monotonic_ranges_after_sorting() {
        let base = side("start\nA\nobsolete\nB\nend\n");
        let target = side("start\nchanged\nB\nadded\nend\n");
        let accepted = [
            SyncPoint { base: 1, target: 1 },
            SyncPoint { base: 3, target: 2 },
            SyncPoint { base: 4, target: 4 },
        ];
        let supplied = [
            accepted[2],
            SyncPoint { base: 2, target: 1 },
            accepted[0],
            SyncPoint { base: 0, target: 4 },
            accepted[1],
            SyncPoint { base: 1, target: 2 },
            accepted[1],
            SyncPoint { base: 4, target: 2 },
            SyncPoint {
                base: 2,
                target: u32::MAX,
            },
        ];
        for algorithm in [Algorithm::Histogram, Algorithm::Myers] {
            let options = DiffOptions::default();
            assert_eq!(
                diff_pair_sync(&base, &target, &supplied, algorithm, &options).chunks,
                diff_pair_sync(&base, &target, &accepted, algorithm, &options).chunks,
            );
        }
    }

    #[test]
    fn sync_points_keep_an_internal_blank_line_and_its_ending() {
        let base = side("head\n\ntail\n").with_line_tags(vec![1, 2, 1]);
        let eol_change = side("head\n\ntail\n").with_line_tags(vec![1, 3, 1]);
        let text_change = side("head\nbody\ntail\n").with_line_tags(vec![1, 2, 1]);
        let anchors = [
            SyncPoint { base: 1, target: 1 },
            SyncPoint { base: 2, target: 2 },
        ];
        let options = DiffOptions::default();
        let expected = [
            Chunk::new(ChangeKind::Equal, 0..1, 0..1),
            Chunk::new(ChangeKind::Replace, 1..2, 1..2),
            Chunk::new(ChangeKind::Equal, 2..4, 2..4),
        ];
        for algorithm in [Algorithm::Histogram, Algorithm::Myers] {
            for target in [&eol_change, &text_change] {
                let diff = diff_pair_sync(&base, target, &anchors, algorithm, &options);
                assert_eq!(diff.chunks, expected);
                assert_eq!((diff.added, diff.removed), (1, 1));
            }
        }
    }

    #[test]
    fn detects_single_line_replace() {
        let d = diff_pair(&side("a\nb\nc\n"), &side("a\nB\nc\n"), Algorithm::Histogram);
        let changes: Vec<_> = d.changes().collect();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].kind, ChangeKind::Replace);
        assert_eq!(changes[0].base, 1..2);
        assert_eq!(changes[0].target, 1..2);
    }

    #[test]
    fn ignore_blank_lines_collapses_blank_only_changes() {
        let options = DiffOptions {
            ignore_blank_lines: true,
            ..DiffOptions::default()
        };
        let d = diff_pair_with(
            &side("a\n\nb\n"),
            &side("a\nb\n"),
            Algorithm::Histogram,
            &options,
        );
        assert_eq!(d.changes().count(), 0, "chunks: {:?}", d.chunks);
        assert_eq!(d.added, 0);
        assert_eq!(d.removed, 0);
        assert!(
            d.chunks
                .iter()
                .any(|chunk| chunk.base == (1..2) && chunk.target == (1..1)),
            "the suppressed blank still separates the two matching runs: {:?}",
            d.chunks
        );
    }

    #[test]
    fn ignore_blank_lines_keeps_real_changes() {
        let options = DiffOptions {
            ignore_blank_lines: true,
            ..DiffOptions::default()
        };
        let d = diff_pair_with(
            &side("a\n\nb\n"),
            &side("a\nB\n\nb\n"),
            Algorithm::Histogram,
            &options,
        );
        assert_eq!(d.changes().count(), 1, "chunks: {:?}", d.chunks);
    }

    #[test]
    fn detects_insert_and_delete() {
        let ins = diff_pair(&side("a\nc\n"), &side("a\nb\nc\n"), Algorithm::Histogram);
        assert_eq!(ins.changes().count(), 1);
        let del = diff_pair(&side("a\nb\nc\n"), &side("a\nc\n"), Algorithm::Histogram);
        let change = del.changes().next().unwrap();
        assert_eq!(change.kind, ChangeKind::Delete);
        assert_eq!(change.base, 1..2);
        assert_eq!(change.target, 1..1);
    }

    #[test]
    fn line_ranges_cover_inputs() {
        let d = diff_pair(
            &side("one\ntwo\nthree\nfour\nfive\n"),
            &side("one\n2\nthree\nfour\n5\n"),
            Algorithm::Histogram,
        );
        let mut last_base = 0;
        let mut last_target = 0;
        for chunk in &d.chunks {
            assert_eq!(chunk.base.start, last_base);
            assert_eq!(chunk.target.start, last_target);
            last_base = chunk.base.end;
            last_target = chunk.target.end;
        }
        assert_eq!(last_base, 6);
        assert_eq!(last_target, 6);
    }

    #[test]
    fn empty_sides_are_handled() {
        let d = diff_pair(&side(""), &side("a\nb\n"), Algorithm::Histogram);
        assert!(d.changes().any(|c| c.kind == ChangeKind::Insert));
        let d = diff_pair(&side("a\n"), &side(""), Algorithm::Histogram);
        assert!(d.changes().any(|c| c.kind == ChangeKind::Delete));
    }

    #[test]
    fn text_filters_remove_matches() {
        let options = DiffOptions {
            ignore_blank_lines: false,
            text_filters: vec![r"\d+".to_owned()],
        };
        let d = diff_pair_with(
            &side("port: 8000\nhost: a\n"),
            &side("port: 9000\nhost: a\n"),
            Algorithm::Histogram,
            &options,
        );
        assert_eq!(d.changes().count(), 0, "chunks: {:?}", d.chunks);

        let d = diff_pair_with(
            &side("port: 8000\nhost: a\n"),
            &side("port: 9000\nhost: b\n"),
            Algorithm::Histogram,
            &options,
        );
        assert_eq!(d.changes().count(), 1, "chunks: {:?}", d.chunks);
    }

    #[test]
    fn text_filters_preserve_an_unterminated_line_when_its_content_is_removed() {
        let options = DiffOptions {
            text_filters: vec![r"^\d+$".to_owned()],
            ..Default::default()
        };
        let base = side("header\n123");
        let target = side("header\nkeep me");
        let expected = vec![Chunk::new(ChangeKind::Replace, 1..2, 1..2)];
        for algorithm in [Algorithm::Histogram, Algorithm::Myers] {
            let ordinary = diff_pair_with(&base, &target, algorithm, &options);
            assert_eq!(ordinary.changes().cloned().collect::<Vec<_>>(), expected);
            let anchored = diff_pair_sync(
                &base,
                &target,
                &[SyncPoint { base: 1, target: 1 }],
                algorithm,
                &options,
            );
            assert_eq!(anchored.changes().cloned().collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn text_filters_distinguish_an_empty_token_from_the_trailing_editor_row() {
        let options = DiffOptions {
            text_filters: vec![r"^\d+$".to_owned()],
            ..Default::default()
        };
        let base = side("head\n123");
        let target = side("head\n");
        let anchor = [SyncPoint { base: 1, target: 1 }];
        for algorithm in [Algorithm::Histogram, Algorithm::Myers] {
            let ordinary = diff_pair_with(&base, &target, algorithm, &options);
            let anchored = diff_pair_sync(&base, &target, &anchor, algorithm, &options);
            for diff in [ordinary, anchored] {
                assert!(diff.changes().any(|chunk| chunk.base.contains(&1)));
                assert_eq!((diff.added, diff.removed), (1, 1));
            }
        }
    }

    #[test]
    fn text_filters_keep_line_ending_rules() {
        let diff = diff_pair_with(
            &side("port: 8000\n").with_line_tags(vec![1]),
            &side("port: 9000\n").with_line_tags(vec![2]),
            Algorithm::Histogram,
            &DiffOptions {
                text_filters: vec![r"\d+".into()],
                ..Default::default()
            },
        );
        assert_eq!(diff.changes().next().unwrap().kind, ChangeKind::Replace);
    }

    #[test]
    fn unchanged_filter_snapshots_reuse_text_and_compiled_rules() {
        let options = DiffOptions {
            text_filters: vec![r"\d+".to_owned(), "(".to_owned()],
            ..Default::default()
        };
        let base = side("中文 123\n").with_line_tags(vec![1]);
        let target = side("中文 456\n").with_line_tags(vec![1]);
        let [base_index, target_index] =
            prepare_filters([&base, &target], &options).map(Option::unwrap);
        let edited = side("新内容 456\n").with_line_tags(vec![1]);
        let [again, edited_index] = prepare_filters([&base, &edited], &options).map(Option::unwrap);
        assert!(Arc::ptr_eq(&base_index, &again));
        assert!(!Arc::ptr_eq(&target_index, &edited_index));
        assert_eq!(edited_index.text(), "新内容 \n");
        let compiled = |side: &DiffSide| {
            let cache = side.filtered.get().unwrap().lock().unwrap();
            cache.as_ref().unwrap().program.clone()
        };
        assert!(Arc::ptr_eq(&compiled(&base), &compiled(&edited)));

        let retagged = base.clone().with_line_tags(vec![2]);
        let [original, changed] = prepare_filters([&base, &retagged], &options).map(Option::unwrap);
        assert!(Arc::ptr_eq(&base_index, &original));
        assert_eq!(changed.line_tags, [2]);

        let updated = DiffOptions {
            text_filters: vec![r"^timestamp=".to_owned()],
            ..Default::default()
        };
        assert!(
            prepare_filters([&base, &target], &updated)
                .iter()
                .all(Option::is_none)
        );
        assert!(!Arc::ptr_eq(&compiled(&base), &compiled(&edited)));
        assert!(Arc::ptr_eq(&compiled(&base), &compiled(&target)));
        prepare_filters([&base, &target], &DiffOptions::default());
        assert!(base.filtered.get().unwrap().lock().unwrap().is_none());
        assert!(target.filtered.get().unwrap().lock().unwrap().is_none());
    }

    #[test]
    fn cached_sync_filters_match_filtering_each_original_segment() {
        let fixtures = [
            (
                side("甲\n42\n\n77").with_line_tags(vec![1, 2, 3]),
                side("甲\n86\n\n尾").with_line_tags(vec![1, 3, 3]),
            ),
            (
                side("12\n\n🧪\n\n").with_line_tags(vec![2, 3, 1, 2]),
                side("\n6\n🧪\n6").with_line_tags(vec![3, 2, 1]),
            ),
        ];
        for ignore_blank_lines in [false, true] {
            let options = DiffOptions {
                ignore_blank_lines,
                text_filters: vec![r"^\d+$".to_owned()],
            };
            let regexes = options.compiled_filters();
            for (base, target) in &fixtures {
                for left in 1..base.line_count() {
                    for right in 1..target.line_count() {
                        for algorithm in [Algorithm::Histogram, Algorithm::Myers] {
                            let mut chunks = Vec::new();
                            for (a, b) in [
                                (0..left, 0..right),
                                (left..base.line_count(), right..target.line_count()),
                            ] {
                                let logical = |source: &DiffSide, range: &Range<u32>| {
                                    range
                                        .clone()
                                        .filter(|&i| i < source.logical_line_count())
                                        .count() as u32
                                };
                                let logical_lines = [logical(base, &a), logical(target, &b)];
                                let base = base.slice_lines(a.start, a.end);
                                let target = target.slice_lines(b.start, b.end);
                                let filtered = filtered_side(&base, &regexes);
                                let filtered_target = filtered_side(&target, &regexes);
                                let diff = diff_prepared_pair(
                                    [
                                        DiffSpan::full(
                                            filtered.as_ref().unwrap_or(&base),
                                            logical_lines[0],
                                        ),
                                        DiffSpan::full(
                                            filtered_target.as_ref().unwrap_or(&target),
                                            logical_lines[1],
                                        ),
                                    ],
                                    algorithm,
                                    ignore_blank_lines,
                                );
                                chunks.extend(diff.chunks.into_iter().map(|mut chunk| {
                                    chunk.base =
                                        (chunk.base.start + a.start)..(chunk.base.end + a.start);
                                    chunk.target = (chunk.target.start + b.start)
                                        ..(chunk.target.end + b.start);
                                    chunk
                                }));
                            }
                            let actual = diff_pair_sync(
                                base,
                                target,
                                &[SyncPoint {
                                    base: left,
                                    target: right,
                                }],
                                algorithm,
                                &options,
                            );
                            assert_eq!(actual.chunks, merge_equal_chunks(Diff::new(chunks)).chunks);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn large_aligned_replacements_match_myers_and_moved_lines_still_align() {
        let original: Vec<String> = (0..18_000).map(|i| format!("line {i}\n")).collect();
        let base = DiffSide::new(original.concat());
        let mut changed = original.clone();
        for i in [0, 100, 101, 17_999] {
            changed[i] = format!("replacement {i}\n");
        }
        let target = DiffSide::new(changed.concat());
        let histogram = diff_pair(&base, &target, Algorithm::Histogram);
        assert_eq!(
            histogram.chunks,
            diff_pair(&base, &target, Algorithm::Myers).chunks
        );
        assert_eq!(
            histogram
                .changes()
                .map(|chunk| chunk.base.clone())
                .collect::<Vec<_>>(),
            [0..1, 100..102, 17_999..18_000]
        );

        let mut moved = original;
        let first = moved.remove(10);
        moved.insert(90, first);
        let target = DiffSide::new(moved.concat());
        let histogram = diff_pair(&base, &target, Algorithm::Histogram);
        let changes: Vec<_> = histogram.changes().map(|chunk| chunk.kind).collect();
        assert_eq!(changes, [ChangeKind::Delete, ChangeKind::Insert]);
    }
}
