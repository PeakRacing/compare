//! Search and export tools operate on immutable versioned snapshots. Results
//! are byte offsets in the same normalized UTF-8 text the editor uses.

use std::{
    borrow::Cow,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use ccmp_io::Eol;
use corvus_regex_ecma262::{CaptureLocations, Flags, MatchError, Regex as EcmaRegex};
use regex::RegexBuilder;
use unicode_segmentation::GraphemeCursor;

use crate::{AppState, DocumentVersion, EndingSnapshot, TextSnapshot, Utf8Edit};

mod editor_literal;
mod pane_search;
use editor_literal::{EditorLiteral, Visit};
pub use pane_search::{
    CurrentReplacement, OccurrenceSearch, PaneSearch, SearchOrigin, WorkspaceSearch,
};

const PREVIEW_LIMIT: usize = 5_000;
const REPLACEMENT_LIMIT: usize = 512 * 1024 * 1024;
const REGEX_ATTEMPT_LIMIT: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchContext {
    /// Workbench-wide find uses the JavaScript worker's document semantics.
    #[default]
    AllPanes,
    /// The editor panel unquotes and normalizes literals and uses multiline anchors.
    Editor,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub regex: bool,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub context: SearchContext,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SearchError {
    Invalid(String),
    Cancelled,
    Deadline,
    MatchMemory,
    TooLarge,
    PartialMatch,
    Document(String),
}

pub struct SearchControl<'a> {
    cancel: &'a AtomicBool,
    deadline: Instant,
}

impl<'a> SearchControl<'a> {
    pub fn new(cancel: &'a AtomicBool, time_limit: Duration) -> Self {
        Self {
            cancel,
            deadline: Instant::now() + time_limit,
        }
    }

    fn remaining(&self) -> Result<Duration, SearchError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(SearchError::Cancelled);
        }
        let remaining = self.deadline.saturating_duration_since(Instant::now());
        (!remaining.is_zero())
            .then_some(remaining)
            .ok_or(SearchError::Deadline)
    }

    fn check(&self) -> Result<(), SearchError> {
        self.remaining().map(|_| ())
    }
}

#[derive(Clone)]
pub struct SearchPattern {
    matcher: Matcher,
    options: SearchOptions,
    editor_word_chars: &'static str,
}

#[derive(Clone)]
enum Matcher {
    Literal {
        regex: regex::Regex,
        max_bytes: usize,
    },
    EditorLiteral(Arc<EditorLiteral>),
    Ecma(Arc<EcmaRegex>, RegexRegion),
}

#[derive(Clone, Copy)]
enum ScanStart<'a> {
    At(usize),
    Exact(&'a Range<usize>),
    // CodeMirror creates a new editor search cursor for each half of a wrap.
    EditorWindow(usize, usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RegexRegion {
    Document,
    EditorLine,
    EditorMultiline,
}

struct CaptureView<'a> {
    source: &'a str,
    locations: &'a CaptureLocations,
}

impl SearchPattern {
    pub fn new(query: &str, options: SearchOptions) -> Result<Self, SearchError> {
        if query.is_empty() {
            return Err(SearchError::Invalid("query must not be empty".into()));
        }
        if options.regex && query.len() > 4096 {
            return Err(SearchError::Invalid(
                "regular expression exceeds 4096 UTF-8 bytes".into(),
            ));
        }
        let editor = options.context == SearchContext::Editor;
        let matcher = if options.regex {
            let flags = Flags {
                unicode: true,
                multiline: editor,
                ignore_case: !options.case_sensitive,
                ..Default::default()
            };
            let regex = EcmaRegex::with_timeout(query, flags, Some(REGEX_ATTEMPT_LIMIT))
                .map_err(|error| SearchError::Invalid(error.to_string()))?;
            let region = if !editor {
                RegexRegion::Document
            } else if editor_multiline(query) {
                RegexRegion::EditorMultiline
            } else {
                RegexRegion::EditorLine
            };
            Matcher::Ecma(Arc::new(regex), region)
        } else if editor {
            Matcher::EditorLiteral(Arc::new(EditorLiteral::new(
                &unescape(query),
                options.case_sensitive,
            )?))
        } else {
            let regex = RegexBuilder::new(&regex::escape(query))
                .case_insensitive(!options.case_sensitive)
                .size_limit(2 * 1024 * 1024)
                .dfa_size_limit(2 * 1024 * 1024)
                .build()
                .map_err(|error| SearchError::Invalid(error.to_string()))?;
            Matcher::Literal {
                regex,
                // Unicode simple case folding can change the byte width of a
                // scalar, but matches one scalar per scalar in a literal.
                max_bytes: if options.case_sensitive {
                    query.len()
                } else {
                    4 * query.chars().count()
                },
            }
        };
        Ok(Self {
            matcher,
            options,
            editor_word_chars: "",
        })
    }

    /// Additional word characters from the active editor language. Only
    /// single-pane whole-word matching uses this metadata.
    pub fn with_editor_word_chars(mut self, chars: &'static str) -> Self {
        self.editor_word_chars = chars;
        self
    }

    fn accepts(&self, text: &str, range: &Range<usize>) -> bool {
        if range.is_empty() {
            return self.options.context == SearchContext::Editor;
        }
        if !self.options.whole_word {
            return true;
        }
        if self.options.context == SearchContext::Editor {
            return editor_word_edges(text, range, self.editor_word_chars);
        }
        let is_word = |c: char| c == '_' || c.is_alphanumeric();
        let before = text[..range.start].chars().next_back().is_some_and(is_word);
        let after = text[range.end..].chars().next().is_some_and(is_word);
        let value = &text[range.clone()];
        !(before && value.starts_with(is_word) || after && value.ends_with(is_word))
    }

    /// The visitor returns false to stop after a preview or one exact match.
    fn scan(
        &self,
        text: &str,
        only: Option<&Range<usize>>,
        groups: bool,
        control: &SearchControl<'_>,
        visit: impl FnMut(Range<usize>, Option<CaptureView<'_>>, bool) -> Result<bool, SearchError>,
    ) -> Result<(), SearchError> {
        self.scan_at(
            text,
            only.map_or(ScanStart::At(0), ScanStart::Exact),
            groups,
            control,
            visit,
        )
    }

    fn scan_at(
        &self,
        text: &str,
        position: ScanStart<'_>,
        groups: bool,
        control: &SearchControl<'_>,
        mut visit: impl FnMut(Range<usize>, Option<CaptureView<'_>>, bool) -> Result<bool, SearchError>,
    ) -> Result<(), SearchError> {
        control.check()?;
        let missing = || SearchError::Document("search match no longer exists".into());
        let (start, end, only) = match position {
            ScanStart::At(start) => (start, text.len(), None),
            ScanStart::Exact(range) => (range.start, text.len(), Some(range)),
            ScanStart::EditorWindow(start, end) => (start, end, None),
        };
        if !text.is_char_boundary(start)
            || only
                .is_some_and(|range| range.start > range.end || !text.is_char_boundary(range.end))
        {
            return Err(missing());
        }

        let mut exact = false;
        let mut take = |range: Range<usize>, captures: Option<CaptureView<'_>>, precise| {
            if only.is_some_and(|only| *only != range) {
                return Err(missing());
            }
            exact = true;
            let accepted = self.accepts(text, &range);
            if accepted && !visit(range, captures, precise)? || only.is_some() {
                Ok(Visit::Stop)
            } else if accepted {
                Ok(Visit::Accept)
            } else {
                Ok(Visit::Reject)
            }
        };
        match &self.matcher {
            Matcher::Literal { regex, .. } => {
                if start == 0 && only.is_none() {
                    for hit in regex.find_iter(text) {
                        control.check()?;
                        if matches!(take(hit.range(), None, true)?, Visit::Stop) {
                            break;
                        }
                    }
                } else {
                    let mut at = start;
                    while let Some(hit) = regex.find_at(text, at) {
                        control.check()?;
                        if matches!(take(hit.range(), None, true)?, Visit::Stop) {
                            break;
                        }
                        at = hit.end();
                    }
                }
            }
            Matcher::EditorLiteral(literal) => {
                let end = only.map_or(end, |range| range.end);
                literal.scan(
                    &text[start..end],
                    start,
                    false,
                    control,
                    |range, precise| {
                        if only.is_some_and(|only| *only != range) {
                            return Ok(Visit::Reject);
                        }
                        take(range, None, precise)
                    },
                )?;
            }
            Matcher::Ecma(regex, region) => {
                let mut scan = RegexScan {
                    regex,
                    region: *region,
                    locations: groups.then(|| regex.capture_locations()),
                    exact: only.is_some(),
                    control,
                    visit: |range: Range<usize>, captures: Option<CaptureView<'_>>| {
                        Ok(!matches!(take(range, captures, true)?, Visit::Stop))
                    },
                };
                if *region == RegexRegion::EditorLine {
                    let mut base = text[..start].rfind('\n').map_or(0, |at| at + 1);
                    let mut within = start - base;
                    for line in text[base..end].split('\n') {
                        if !scan.part(line, base, within)? || only.is_some() {
                            break;
                        }
                        base += line.len() + 1;
                        within = 0;
                    }
                } else if matches!(position, ScanStart::EditorWindow(..)) {
                    scan.part(&text[start..end], start, 0)?;
                } else {
                    scan.part(text, 0, start)?;
                }
            }
        }
        control.check()?;
        if only.is_some() && !exact {
            return Err(missing());
        }
        Ok(())
    }
}

/// Compare word categories on both sides of each boundary, using the
/// original grapheme fragments (a match can start or end within one).
fn editor_word_edges(text: &str, range: &Range<usize>, extra: &str) -> bool {
    let word = |c: char| c == '_' || c.is_alphanumeric() || extra.contains(c);
    let edge = |at| {
        let mut before = GraphemeCursor::new(at, text.len(), true);
        let start = before.prev_boundary(text, 0).ok().flatten().unwrap_or(at);
        if !text[start..at].chars().any(word) {
            return true;
        }
        let mut after = GraphemeCursor::new(at, text.len(), true);
        let end = after.next_boundary(text, 0).ok().flatten().unwrap_or(at);
        !text[at..end].chars().any(word)
    };
    edge(range.start) && edge(range.end)
}

// CodeMirror searches one logical line at a time for ordinary expressions.
// Its multiline cursor is selected for these possible newline consumers.
fn editor_multiline(query: &str) -> bool {
    query.contains(['\n', '\r'])
        || query
            .as_bytes()
            .windows(2)
            .any(|pair| pair == b"[^" || pair[0] == b'\\' && b"sWDnr".contains(&pair[1]))
}

struct RegexScan<'a, 'b, F> {
    regex: &'a EcmaRegex,
    region: RegexRegion,
    locations: Option<CaptureLocations>,
    exact: bool,
    control: &'a SearchControl<'b>,
    visit: F,
}

impl<F> RegexScan<'_, '_, F>
where
    F: FnMut(Range<usize>, Option<CaptureView<'_>>) -> Result<bool, SearchError>,
{
    fn part(&mut self, source: &str, base: usize, mut start: usize) -> Result<bool, SearchError> {
        let mut last_end = None;
        while start <= source.len() {
            let remaining = self.control.remaining()?;
            let found = if let Some(locations) = &mut self.locations {
                // The compiled per-attempt timeout also caps the capture stack.
                self.regex.captures_read_at(locations, source, start)
            } else {
                self.regex
                    .find_at_within(source, start, remaining.min(REGEX_ATTEMPT_LIMIT))
            };
            self.control.check()?;
            let Some(found) = found.map_err(|error| match error {
                MatchError::Time => SearchError::Deadline,
                MatchError::Memory => SearchError::MatchMemory,
            })?
            else {
                break;
            };
            let local = found.range();
            let skip = !self.exact
                && local.is_empty()
                && match self.region {
                    RegexRegion::Document => false, // `accepts` excludes all empty document hits.
                    RegexRegion::EditorLine => last_end == Some(local.start),
                    RegexRegion::EditorMultiline => local.start == start,
                };
            if !skip {
                let groups = self
                    .locations
                    .as_ref()
                    .map(|locations| CaptureView { source, locations });
                if !(self.visit)(base + local.start..base + local.end, groups)? {
                    return Ok(false);
                }
                last_end = Some(local.end);
            }
            start = if local.is_empty() {
                let Some(next) = source[local.end..].chars().next() else {
                    break;
                };
                local.end + next.len_utf8()
            } else {
                local.end
            };
        }
        Ok(true)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub input: usize,
    pub range: Range<usize>,
}

#[derive(Debug, Default)]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    pub truncated: bool,
}

pub fn search(
    state: &AppState,
    versions: &[DocumentVersion],
    pattern: &SearchPattern,
    control: &SearchControl<'_>,
) -> Result<SearchResult, SearchError> {
    let inputs = search_snapshots(state, versions, control)?;
    let mut result = SearchResult::default();
    for (input, doc) in inputs.iter().enumerate() {
        control.check()?;
        append_preview(pattern, &doc.text(), input, &mut result, control)?;
        if result.truncated {
            break;
        }
    }
    control.check()?;
    Ok(result)
}

fn search_snapshots(
    state: &AppState,
    versions: &[DocumentVersion],
    control: &SearchControl<'_>,
) -> Result<Vec<TextSnapshot>, SearchError> {
    control.check()?;
    let ids: Vec<_> = versions.iter().map(|v| v.id).collect();
    let versions: Vec<_> = versions.iter().map(|v| v.version).collect();
    let snapshots = state
        .text_snapshots(&ids, Some(&versions))
        .map_err(SearchError::Document)?;
    control.check()?;
    Ok(snapshots)
}

fn append_preview(
    pattern: &SearchPattern,
    text: &str,
    input: usize,
    result: &mut SearchResult,
    control: &SearchControl<'_>,
) -> Result<(), SearchError> {
    pattern.scan(text, None, false, control, |range, _, _| {
        if result.hits.len() == PREVIEW_LIMIT {
            result.truncated = true;
            return Ok(false);
        }
        result.hits.push(SearchHit { input, range });
        Ok(true)
    })
}

pub struct ReplacementPlan {
    pub edit: Utf8Edit,
    pub count: usize,
    /// Packed editor replacements use one undo entry. A separate map keeps
    /// unchanged mixed line endings between disjoint matches intact.
    pub endings: Option<ReplacementEndings>,
}

pub struct ReplacementEndings {
    pub old: EndingSnapshot,
    pub new: EndingSnapshot,
    pub before: [u8; 32],
    pub after: [u8; 32],
}

pub fn text_digest<'a>(text: impl IntoIterator<Item = &'a str>) -> [u8; 32] {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for part in text {
        hasher.update(part.as_bytes());
    }
    hasher.finalize().into()
}

pub fn prepare_replacement(
    state: &AppState,
    version: DocumentVersion,
    pattern: &SearchPattern,
    replacement: &str,
    one: Option<Range<usize>>,
    control: &SearchControl<'_>,
) -> Result<Option<ReplacementPlan>, SearchError> {
    prepare_replacement_tracking(state, version, pattern, replacement, one, None, control)
}

#[derive(Clone, Copy)]
pub struct ReplacementSelection {
    pub after: [usize; 2],
    pub redo: [usize; 2],
    /// At least one precise match was visited, even if its bytes were unchanged.
    pub matched: bool,
}

impl ReplacementSelection {
    pub fn new(range: Range<usize>) -> Self {
        let ends = [range.start, range.end];
        Self {
            after: ends,
            redo: ends,
            matched: false,
        }
    }

    pub fn map_change(&mut self, original: [usize; 2], range: &Range<usize>, inserted: usize) {
        let [lo, hi] = original;
        map_replacement_point(lo, &mut self.after[0], lo != hi, range, inserted);
        map_replacement_point(hi, &mut self.after[1], false, range, inserted);
        // A history replay associates a lone caret with the text on its right.
        if lo == hi {
            map_replacement_point(lo, &mut self.redo[0], true, range, inserted);
            self.redo[1] = self.redo[0];
        } else {
            self.redo = self.after;
        }
    }
}

/// Map the original selection's byte endpoints as each exact match is visited.
/// This keeps the memory cost of selection tracking independent of match count.
pub fn prepare_replacement_tracking(
    state: &AppState,
    version: DocumentVersion,
    pattern: &SearchPattern,
    replacement: &str,
    one: Option<Range<usize>>,
    selection: Option<&mut ReplacementSelection>,
    control: &SearchControl<'_>,
) -> Result<Option<ReplacementPlan>, SearchError> {
    control.check()?;
    let mut inputs = state
        .text_snapshots(&[version.id], Some(&[version.version]))
        .map_err(SearchError::Document)?;
    let input = inputs.pop().expect("one snapshot requested");
    let text = input.text();
    let replacement = ReplacementText::new(pattern, replacement)?;
    control.check()?;
    let mut builder = ReplacementBuilder::new(&input, &text);
    let mut expanded = String::new();
    let original = selection.as_deref().map(|s| s.after);
    if let Some([from, to]) = original
        && (from > to || !text.is_char_boundary(from) || !text.is_char_boundary(to))
    {
        return Err(SearchError::Invalid("invalid selection byte range".into()));
    }
    let mut mapped = selection.as_deref().copied();
    pattern.scan(
        &text,
        one.as_ref(),
        replacement.groups,
        control,
        |range, captures, precise| {
            if !precise {
                return if one.is_some() {
                    Err(SearchError::PartialMatch)
                } else {
                    Ok(true)
                };
            }
            let value = replacement.expand(captures, &mut expanded)?;
            if let (Some(original), Some(points)) = (original, mapped.as_mut()) {
                points.matched = true;
                points.map_change(original, &range, value.len());
            }
            if value != &text[range.clone()] {
                builder.push(range, value)?;
            }
            Ok(true)
        },
    )?;
    let plan = builder.finish();
    control.check()?;
    if let (Some(points), Some(mapped)) = (selection, mapped) {
        *points = mapped;
    }
    Ok(plan)
}

fn map_replacement_point(
    at: usize,
    mapped: &mut usize,
    stick_right: bool,
    range: &Range<usize>,
    inserted: usize,
) {
    if at < range.start || at == range.start && (!range.is_empty() || !stick_right) {
        return;
    }
    if at >= range.end {
        *mapped = *mapped - range.len() + inserted;
    } else {
        *mapped -= at - range.start;
        if stick_right {
            *mapped += inserted;
        }
    }
}

struct ReplacementBuilder<'a> {
    text: &'a str,
    from: Option<usize>,
    to: usize,
    insert: String,
    count: usize,
    endings: Option<EndingBuilder<'a>>,
}

impl<'a> ReplacementBuilder<'a> {
    fn new(input: &'a TextSnapshot, text: &'a str) -> Self {
        Self {
            text,
            from: None,
            to: 0,
            insert: String::new(),
            count: 0,
            endings: input.endings.as_ref().map(|old| EndingBuilder {
                old,
                preferred: input.preferred,
                old_line: 0,
                new: Vec::with_capacity(old.0.len()),
                changed: false,
            }),
        }
    }

    fn push(&mut self, range: Range<usize>, replacement: &str) -> Result<(), SearchError> {
        let gap = &self.text[self.to..range.start];
        let additional =
            replacement
                .len()
                .saturating_add(if self.from.is_some() { gap.len() } else { 0 });
        if self.insert.len().saturating_add(additional) > REPLACEMENT_LIMIT {
            return Err(SearchError::TooLarge);
        }
        if self.from.is_none() {
            self.from = Some(range.start);
        } else {
            self.insert.push_str(gap);
        }
        self.to = range.end;
        self.insert.push_str(replacement);
        self.count += 1;
        if let Some(endings) = &mut self.endings {
            let lines = |text: &str| text.bytes().filter(|&b| b == b'\n').count();
            endings.copy(lines(gap));
            let removed = lines(&self.text[range]);
            let inserted = lines(replacement);
            let preserved = removed.min(inserted);
            endings.copy(preserved);
            endings.old_line += removed - preserved;
            endings
                .new
                .resize(endings.new.len() + inserted - preserved, endings.preferred);
            endings.changed |= removed != inserted;
        }
        Ok(())
    }

    fn finish(self) -> Option<ReplacementPlan> {
        let from = self.from?;
        let endings = self.endings.and_then(|mut endings| {
            if !endings.changed {
                return None;
            }
            endings
                .new
                .extend_from_slice(&endings.old.0[endings.old_line..]);
            Some(ReplacementEndings {
                old: endings.old.clone(),
                new: EndingSnapshot(Arc::new(endings.new)),
                before: text_digest([self.text]),
                after: text_digest([
                    &self.text[..from],
                    self.insert.as_str(),
                    &self.text[self.to..],
                ]),
            })
        });
        Some(ReplacementPlan {
            edit: Utf8Edit {
                from,
                to: self.to,
                insert: self.insert,
            },
            count: self.count,
            endings,
        })
    }
}

struct EndingBuilder<'a> {
    old: &'a EndingSnapshot,
    preferred: Eol,
    old_line: usize,
    new: Vec<Eol>,
    changed: bool,
}

impl EndingBuilder<'_> {
    fn copy(&mut self, count: usize) {
        let end = self.old_line + count;
        self.new.extend_from_slice(&self.old.0[self.old_line..end]);
        self.old_line = end;
    }
}

fn unescape(text: &str) -> Cow<'_, str> {
    if !text.contains('\\') {
        return Cow::Borrowed(text);
    }
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let decoded = (c == '\\')
            .then(|| match chars.peek() {
                Some('n') => Some('\n'),
                Some('r') => Some('\r'),
                Some('t') => Some('\t'),
                Some('\\') => Some('\\'),
                _ => None,
            })
            .flatten();
        if let Some(decoded) = decoded {
            chars.next();
            output.push(decoded);
        } else {
            output.push(c);
        }
    }
    Cow::Owned(output)
}

struct ReplacementText<'a> {
    template: Cow<'a, str>,
    groups: bool,
    normalize_expansion: bool,
}

impl<'a> ReplacementText<'a> {
    fn new(pattern: &SearchPattern, template: &'a str) -> Result<Self, SearchError> {
        if template.len() > REPLACEMENT_LIMIT {
            return Err(SearchError::TooLarge);
        }
        let mut template = unescape(template);
        let groups = pattern.options.regex && template.contains('$');
        let carriage_return = template.contains('\r');
        if carriage_return && !groups {
            template = template.replace("\r\n", "\n").replace('\r', "\n").into();
        }
        Ok(Self {
            template,
            groups,
            normalize_expansion: carriage_return && groups,
        })
    }

    fn expand<'b>(
        &'b self,
        captures: Option<CaptureView<'_>>,
        out: &'b mut String,
    ) -> Result<&'b str, SearchError> {
        let Some(captures) = captures else {
            return Ok(&self.template);
        };
        out.clear();
        expand_replacement(&captures, &self.template, out)?;
        // A captured LF immediately after a template CR makes one line break.
        if self.normalize_expansion {
            *out = out.replace("\r\n", "\n").replace('\r', "\n");
        }
        Ok(out)
    }
}

fn expand_replacement(
    captures: &CaptureView<'_>,
    template: &str,
    out: &mut String,
) -> Result<(), SearchError> {
    fn push(out: &mut String, text: &str) -> Result<(), SearchError> {
        if out.len().saturating_add(text.len()) > REPLACEMENT_LIMIT {
            return Err(SearchError::TooLarge);
        }
        out.push_str(text);
        Ok(())
    }
    let mut remaining = template;
    while let Some(dollar) = remaining.find('$') {
        push(out, &remaining[..dollar])?;
        remaining = &remaining[dollar + 1..];
        match remaining.as_bytes().first().copied() {
            Some(b'$') => {
                push(out, "$")?;
                remaining = &remaining[1..];
            }
            Some(b'&') => {
                let (start, end) = captures.locations.get(0).expect("whole regex match");
                push(out, &captures.source[start..end])?;
                remaining = &remaining[1..];
            }
            Some(b'0'..=b'9') => {
                let mut best = None;
                let mut number = 0usize;
                for (i, digit) in remaining.bytes().take_while(u8::is_ascii_digit).enumerate() {
                    number = number
                        .saturating_mul(10)
                        .saturating_add((digit - b'0') as usize);
                    if number >= captures.locations.len() {
                        break;
                    }
                    if number > 0 {
                        best = Some((i + 1, number));
                    }
                }
                if let Some((end, group)) = best {
                    if let Some((start, end)) = captures.locations.get(group) {
                        push(out, &captures.source[start..end])?;
                    } else {
                        // CodeMirror concatenates the missing JS capture with the numeric suffix.
                        push(out, "undefined")?;
                    }
                    remaining = &remaining[end..];
                } else {
                    push(out, "$")?;
                }
            }
            _ => push(out, "$")?,
        }
    }
    push(out, remaining)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilterListFormat {
    Lines,
    Commas,
}

#[derive(Debug, PartialEq, Eq)]
pub enum FilterValidationError {
    TooLong,
    TooManyRules,
    InvalidRule { index: usize, detail: String },
}

pub fn validated_filters(
    text: &str,
    format: FilterListFormat,
) -> Result<Vec<String>, FilterValidationError> {
    if text.len() > 8192 {
        return Err(FilterValidationError::TooLong);
    }
    let comma_separated = format == FilterListFormat::Commas;
    let parts = text.split(|ch| ch == '\n' || (comma_separated && matches!(ch, ',' | '\r')));
    let mut filters = Vec::new();
    for (index, filter) in parts.enumerate() {
        let filter = if comma_separated {
            // Tauri parses these lists with JavaScript's trim().
            filter
                .trim_matches(|ch: char| ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}'))
        } else {
            filter.trim()
        };
        if filter.is_empty() {
            continue;
        }
        if filters.len() == 64 {
            return Err(FilterValidationError::TooManyRules);
        }
        RegexBuilder::new(filter)
            .size_limit(2 * 1024 * 1024)
            .build()
            .map_err(|error| FilterValidationError::InvalidRule {
                index: index + 1,
                detail: error.to_string(),
            })?;
        filters.push(filter.to_owned());
    }
    Ok(filters)
}

pub fn unified_patch(
    state: &AppState,
    ids: [u64; 2],
    versions: Option<[u64; 2]>,
    labels: [&str; 2],
    reverse: bool,
    context: usize,
) -> Result<String, String> {
    let docs = state.text_snapshots(&ids, versions.as_ref().map(|versions| &versions[..]))?;
    let order = if reverse { [1, 0] } else { [0, 1] };
    let [a, b] = order.map(|i| docs[i].text());
    let [left, right] = order.map(|i| labels[i].replace(['\r', '\n', '\t'], " "));
    Ok(similar::TextDiff::from_lines(a.as_ref(), b.as_ref())
        .unified_diff()
        .context_radius(context)
        .header(&left, &right)
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LoadTextOptions, register_files};
    use std::{fs, path::Path};

    #[test]
    fn text_filter_lists_accept_legacy_commas_and_keep_regex_commas_in_line_mode() {
        let legacy = "\u{feff} ^stamp=[0-9]+$, ,\r\n  ^\\s*# ";
        assert_eq!(
            validated_filters(legacy, FilterListFormat::Commas).unwrap(),
            [r"^stamp=[0-9]+$", r"^\s*#"],
        );
        let literal = r"^[0-9]{2,4},[甲,乙]$";
        assert_eq!(
            validated_filters(literal, FilterListFormat::Lines).unwrap(),
            [literal],
        );
        assert!(matches!(
            validated_filters(r"^valid$, [", FilterListFormat::Commas),
            Err(FilterValidationError::InvalidRule { index: 2, .. })
        ));
    }

    #[test]
    fn text_filter_lists_keep_the_existing_size_limits_in_both_modes() {
        for (format, sep) in [
            (FilterListFormat::Lines, "\n"),
            (FilterListFormat::Commas, ","),
        ] {
            let full = ["abc"; 64].join(sep);
            assert_eq!(validated_filters(&full, format).unwrap().len(), 64);
            let extra = format!("{full}{sep}extra");
            assert_eq!(
                validated_filters(&extra, format),
                Err(FilterValidationError::TooManyRules)
            );
            assert_eq!(
                validated_filters(&"甲".repeat(2731), format),
                Err(FilterValidationError::TooLong)
            );
        }
    }

    fn register(state: &AppState, path: &Path, text: &str) -> DocumentVersion {
        fs::write(path, text).unwrap();
        let [doc] = register_files(state, [path], LoadTextOptions::default(), None).unwrap();
        (&doc.meta).into()
    }

    #[test]
    fn selection_occurrences_are_literal_and_never_return_a_partial_selection() {
        let state = AppState::new();
        let dir = tempfile::tempdir().unwrap();
        let needle = r"甲🧪\n";
        let input = format!(r"{needle} / {needle} / 甲🧪\N");
        let version = register(&state, &dir.path().join("left.txt"), &input);
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(1));
        let first = 0..needle.len();
        let second = needle.len() + 3..2 * needle.len() + 3;
        let search = OccurrenceSearch::snapshot(&state, version, first.clone(), &control)
            .unwrap()
            .unwrap();
        assert_eq!(search.all(2, &control).unwrap(), Some(vec![first, second]));
        assert_eq!(search.all(1, &control).unwrap(), None);
        assert!(matches!(
            OccurrenceSearch::snapshot(&state, version, 4..5, &control),
            Err(SearchError::Document(_))
        ));
        let stale = DocumentVersion {
            version: version.version + 1,
            ..version
        };
        assert!(matches!(
            OccurrenceSearch::snapshot(&state, stale, 0..1, &control),
            Err(SearchError::Document(_))
        ));
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(search.all(2, &control), Err(SearchError::Cancelled));
    }

    #[test]
    fn next_occurrence_expands_a_unicode_word_and_wraps_past_only_whole_words() {
        let state = AppState::new();
        let dir = tempfile::tempdir().unwrap();
        let input = "中_1 中_12 中_1 中_1a 中_1";
        let version = register(&state, &dir.path().join("left.txt"), input);
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(1));
        let search = OccurrenceSearch::snapshot(&state, version, 16..16, &control)
            .unwrap()
            .unwrap();
        assert_eq!(search.origin(), 13..18);
        let (last, wrapped) = search.next(18, false, &control).unwrap().unwrap();
        assert_eq!(&input[last.clone()], "中_1");
        assert_eq!(last.end, input.len());
        assert!(!wrapped);
        let (first, wrapped) = search.next(last.end, wrapped, &control).unwrap().unwrap();
        assert_eq!(first, 0..5);
        assert!(wrapped);
        assert_eq!(search.next(first.end, wrapped, &control).unwrap(), None);
    }

    #[test]
    fn pasted_long_literal_matches_and_replaces_in_both_search_scopes() {
        let needle = "函数(🧪)+".repeat(512);
        let lower = format!("{needle}end");
        let upper = format!("{needle}END");
        let source = format!("甲{lower}\n乙{upper}");
        let state = AppState::new();
        let dir = tempfile::tempdir().unwrap();
        let version = register(&state, &dir.path().join("code.txt"), &source);
        let cancel = AtomicBool::new(false);
        for context in [SearchContext::Editor, SearchContext::AllPanes] {
            for case_sensitive in [true, false] {
                let control = SearchControl::new(&cancel, Duration::from_secs(5));
                let pattern = SearchPattern::new(
                    &lower,
                    SearchOptions {
                        context,
                        case_sensitive,
                        ..Default::default()
                    },
                )
                .unwrap();
                let hits = search(&state, &[version], &pattern, &control).unwrap().hits;
                let first = "甲".len().."甲".len() + lower.len();
                let last = source.len() - upper.len()..source.len();
                let expected = if case_sensitive {
                    vec![first]
                } else {
                    vec![first, last]
                };
                assert_eq!(
                    hits.iter().map(|hit| hit.range.clone()).collect::<Vec<_>>(),
                    expected
                );
                let plan = prepare_replacement(&state, version, &pattern, "X", None, &control)
                    .unwrap()
                    .unwrap();
                let mut changed = source.clone();
                changed.replace_range(plan.edit.from..plan.edit.to, &plan.edit.insert);
                assert_eq!(
                    changed,
                    if case_sensitive {
                        format!("甲X\n乙{upper}")
                    } else {
                        "甲X\n乙X".into()
                    }
                );
            }
        }
    }

    #[test]
    fn editor_literal_ranges_and_precision_match_codemirror_fixtures() {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Sample {
            name: String,
            pattern: String,
            text: String,
            #[serde(default)]
            case_sensitive: bool,
            #[serde(default)]
            whole_word: bool,
            expected: Vec<(usize, usize, bool)>,
        }
        let samples: Vec<Sample> =
            serde_json::from_str(include_str!("../tests/fixtures/search-literal.json")).unwrap();
        let cancel = AtomicBool::new(false);
        for sample in samples {
            let control = SearchControl::new(&cancel, Duration::from_secs(1));
            let pattern = SearchPattern::new(
                &sample.pattern,
                SearchOptions {
                    context: SearchContext::Editor,
                    case_sensitive: sample.case_sensitive,
                    whole_word: sample.whole_word,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut actual = Vec::new();
            pattern
                .scan(&sample.text, None, false, &control, |range, _, precise| {
                    actual.push((range.start, range.end, precise));
                    Ok(true)
                })
                .unwrap();
            assert_eq!(actual, sample.expected, "{}", sample.name);
        }
    }

    #[test]
    fn partial_compatibility_matches_do_not_replace_source_scalars() {
        let state = AppState::new();
        let dir = tempfile::tempdir().unwrap();
        let text = "ﬃ / ＦＩ / fi";
        let version = register(&state, &dir.path().join("left.txt"), text);
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(1));
        let editor = SearchPattern::new(
            "fi",
            SearchOptions {
                context: SearchContext::Editor,
                ..Default::default()
            },
        )
        .unwrap();
        let preview = search(&state, &[version], &editor, &control).unwrap();
        assert_eq!(
            preview
                .hits
                .iter()
                .map(|hit| &text[hit.range.clone()])
                .collect::<Vec<_>>(),
            ["ﬃ", "ＦＩ", "fi"]
        );
        assert!(matches!(
            prepare_replacement(&state, version, &editor, "完成", Some(0..3), &control),
            Err(SearchError::PartialMatch)
        ));
        let plan = prepare_replacement(&state, version, &editor, "完成", None, &control)
            .unwrap()
            .unwrap();
        assert_eq!(plan.count, 2);
        let mut changed = text.to_owned();
        changed.replace_range(plan.edit.from..plan.edit.to, &plan.edit.insert);
        assert_eq!(changed, "ﬃ / 完成 / 完成");

        let all = SearchPattern::new("fi", SearchOptions::default()).unwrap();
        let preview = search(&state, &[version], &all, &control).unwrap();
        assert_eq!(preview.hits.len(), 1);
        assert_eq!(&text[preview.hits[0].range.clone()], "fi");
    }

    #[test]
    fn ecmascript_match_ranges_agree_with_tauri_worker_and_editor_fixtures() {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Sample {
            name: String,
            pattern: String,
            text: String,
            scope: Option<String>,
            case_sensitive: Option<bool>,
            #[serde(default)]
            whole_word: bool,
            expected: Option<Vec<[usize; 2]>>,
        }
        let samples: Vec<Sample> =
            serde_json::from_str(include_str!("../tests/fixtures/search-regex.json")).unwrap();
        let cancel = AtomicBool::new(false);
        for sample in samples {
            let pattern = SearchPattern::new(
                &sample.pattern,
                SearchOptions {
                    regex: true,
                    case_sensitive: sample.case_sensitive.unwrap_or(true),
                    whole_word: sample.whole_word,
                    context: if sample.scope.as_deref() == Some("editor") {
                        SearchContext::Editor
                    } else {
                        SearchContext::AllPanes
                    },
                },
            );
            let Some(expected) = sample.expected else {
                assert!(
                    matches!(pattern, Err(SearchError::Invalid(_))),
                    "{}",
                    sample.name
                );
                continue;
            };
            let control = SearchControl::new(&cancel, Duration::from_secs(1));
            let mut actual = Vec::new();
            pattern
                .unwrap()
                .scan(&sample.text, None, false, &control, |range, _, _| {
                    actual.push([range.start, range.end]);
                    Ok(true)
                })
                .unwrap();
            assert_eq!(actual, expected, "{}", sample.name);
        }
    }

    #[test]
    fn replacing_one_backreference_keeps_lookbehind_context_and_capture_offsets() {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("lookbehind.txt");
        let state = AppState::new();
        let original = "🧪前缀甲甲/🧪\r\n前缀乙乙/🧪\n保留";
        let doc = register(&state, &path, original);
        let pattern = SearchPattern::new(
            r"(?<=前缀)([甲乙])\1(?=/🧪)",
            SearchOptions {
                regex: true,
                context: SearchContext::Editor,
                ..Default::default()
            },
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(1));
        let matches = search(&state, &[doc], &pattern, &control).unwrap();
        assert_eq!(matches.hits.len(), 2);
        let second = matches.hits[1].range.clone();
        let plan = prepare_replacement(
            &state,
            doc,
            &pattern,
            "$1-$&-$$-$9",
            Some(second.clone()),
            &control,
        )
        .unwrap()
        .unwrap();
        assert_eq!(plan.edit.from..plan.edit.to, second);
        assert_eq!(plan.edit.insert, "乙-乙乙-$-$9");
        assert!(matches!(
            prepare_replacement(&state, doc, &pattern, "", Some(1..4), &control),
            Err(SearchError::Document(_))
        ));
        state
            .apply_utf8_edits(doc.id, doc.version, &[plan.edit])
            .unwrap();
        state.save(doc.id, None, false).unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "🧪前缀甲甲/🧪\r\n前缀乙-乙乙-$-$9/🧪\n保留"
        );
    }

    #[test]
    fn expensive_regex_is_bounded_and_never_returns_a_partial_replacement() {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("costly.txt");
        let state = AppState::new();
        // The first line matches. The second can backtrack through many
        // partitions of "a" before discovering the final mismatch.
        let text = format!("aa\n{}!", "a".repeat(60));
        let doc = register(&state, &path, &text);
        let pattern = SearchPattern::new(
            r"^(a|aa)+\1$",
            SearchOptions {
                regex: true,
                context: SearchContext::Editor,
                ..Default::default()
            },
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(5));
        let mut hits = 0;
        let start = Instant::now();
        let result = pattern.scan(&text, None, false, &control, |_, _, _| {
            hits += 1;
            Ok(true)
        });
        assert_eq!(hits, 1);
        assert!(matches!(
            result,
            Err(SearchError::Deadline | SearchError::MatchMemory)
        ));
        assert!(start.elapsed() < Duration::from_secs(2));
        let control = SearchControl::new(&cancel, Duration::from_secs(5));
        assert!(matches!(
            prepare_replacement(&state, doc, &pattern, "[$1]", None, &control),
            Err(SearchError::Deadline | SearchError::MatchMemory)
        ));
        assert_eq!(state.text(doc.id).unwrap(), text);
        assert_eq!(fs::read_to_string(path).unwrap(), text);
    }

    #[test]
    fn canceled_advanced_scan_stops_before_the_next_match() {
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(1));
        let pattern = SearchPattern::new(
            r"(?<=第)(\d)-\1",
            SearchOptions {
                regex: true,
                ..Default::default()
            },
        )
        .unwrap();
        let mut hits = 0;
        let output = pattern.scan("第1-1 第2-2", None, false, &control, |_, _, _| {
            hits += 1;
            cancel.store(true, Ordering::Relaxed);
            Ok(true)
        });
        assert_eq!(output, Err(SearchError::Cancelled));
        assert_eq!(hits, 1);
    }

    #[test]
    fn workspace_search_pages_and_navigates_past_a_dense_first_pane() {
        let state = AppState::new();
        let files = tempfile::tempdir().unwrap();
        let row = "甲🧪\n";
        let count = 6_100;
        let left = register(&state, &files.path().join("left"), &row.repeat(count));
        let mid = register(&state, &files.path().join("middle"), "无匹配\n");
        let right = register(&state, &files.path().join("right"), "🧪\n丁🧪\n");
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(3));
        let pattern = SearchPattern::new("🧪", SearchOptions::default()).unwrap();
        let versions = [left, mid, right];
        let workspace =
            WorkspaceSearch::snapshot(&state, &versions, pattern.clone(), &control).unwrap();
        let hits = workspace.preview(&control).unwrap();
        assert_eq!(hits.hits.len(), PREVIEW_LIMIT);
        assert!(hits.truncated);
        assert_eq!(
            hits.hits,
            search(&state, &versions, &pattern, &control).unwrap().hits
        );

        let tail = count * row.len();
        let last_left = SearchHit {
            input: 0,
            range: tail - 5..tail - 1,
        };
        let first_right = SearchHit {
            input: 2,
            range: 0..4,
        };
        let last_right = SearchHit {
            input: 2,
            range: 8..12,
        };
        let next = |hit: &SearchHit, forward| {
            workspace
                .navigate(Some(SearchOrigin::Match(hit.clone())), forward, &control)
                .unwrap()
        };
        assert_eq!(
            workspace
                .navigate(
                    Some(SearchOrigin::Caret {
                        input: 0,
                        offset: last_left.range.start
                    }),
                    true,
                    &control
                )
                .unwrap(),
            Some(last_left.clone())
        );
        assert_eq!(next(&last_left, true), Some(first_right.clone()));
        assert_eq!(next(&first_right, false), Some(last_left.clone()));
        assert_eq!(
            next(&last_right, true),
            Some(SearchHit {
                input: 0,
                range: 3..7
            })
        );
        assert_eq!(
            workspace.navigate(None, false, &control).unwrap(),
            Some(last_right)
        );
        assert_eq!(workspace.visible(2, 5..13, &control).unwrap(), vec![8..12]);
        assert_eq!(
            workspace
                .visible(0, tail - row.len()..tail, &control)
                .unwrap(),
            vec![last_left.range]
        );
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(
            workspace.navigate(None, false, &control),
            Err(SearchError::Cancelled)
        ));
    }

    #[test]
    fn workspace_search_resumes_the_original_nonoverlapping_regex_sequence() {
        let state = AppState::new();
        let dir = tempfile::tempdir().unwrap();
        let left = register(&state, &dir.path().join("left"), "ababa\n");
        let right = register(&state, &dir.path().join("right"), "甲aba\n");
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(3));
        let pattern = SearchPattern::new(
            "(?=b)|aba",
            SearchOptions {
                regex: true,
                ..Default::default()
            },
        )
        .unwrap();
        let workspace =
            WorkspaceSearch::snapshot(&state, &[left, right], pattern, &control).unwrap();
        let a = SearchHit {
            input: 0,
            range: 0..3,
        };
        let b = SearchHit {
            input: 1,
            range: 3..6,
        };
        assert_eq!(
            workspace.preview(&control).unwrap().hits,
            [a.clone(), b.clone()]
        );
        // Starting the scanner at 2 would invent a second hit on the left.
        let inside = || {
            Some(SearchOrigin::Caret {
                input: 0,
                offset: 2,
            })
        };
        assert_eq!(
            workspace.navigate(inside(), true, &control).unwrap(),
            Some(b)
        );
        assert_eq!(
            workspace.navigate(inside(), false, &control).unwrap(),
            Some(a)
        );
        assert_eq!(workspace.visible(0, 2..5, &control).unwrap(), vec![0..3]);
    }

    #[test]
    fn searches_unicode_in_document_order_and_rejects_cancelled_or_stale_snapshots() {
        let state = AppState::new();
        let files = tempfile::tempdir().unwrap();
        let a = register(&state, &files.path().join("a"), "🧪alpha α\r\nα1\r\nα\r\n");
        let b = register(&state, &files.path().join("b"), "Α 中文\n");
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(5));
        let pattern = SearchPattern::new(
            "α",
            SearchOptions {
                whole_word: true,
                ..Default::default()
            },
        )
        .unwrap();
        let result = search(&state, &[a, b], &pattern, &control).unwrap();
        assert_eq!(
            result.hits,
            [
                SearchHit {
                    input: 0,
                    range: 10..12
                },
                SearchHit {
                    input: 0,
                    range: 17..19
                },
                SearchHit {
                    input: 1,
                    range: 0..2
                }
            ]
        );
        state
            .apply_utf8_edits(
                a.id,
                a.version,
                &[Utf8Edit {
                    from: 0,
                    to: 0,
                    insert: "已编辑".into(),
                }],
            )
            .unwrap();
        assert!(matches!(
            search(&state, &[a, b], &pattern, &control),
            Err(SearchError::Document(_))
        ));
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(
            search(&state, &[b], &pattern, &control),
            Err(SearchError::Cancelled)
        ));
    }

    #[test]
    fn replace_all_keeps_untouched_mixed_line_endings_and_expands_groups() {
        let files = tempfile::tempdir().unwrap();
        let path = files.path().join("mix.txt");
        let state = AppState::new();
        let doc = register(&state, &path, "甲1\r\n中间\n乙2\r尾\r\n");
        let pattern = SearchPattern::new(
            "([甲乙])(\\d)\\n",
            SearchOptions {
                regex: true,
                ..Default::default()
            },
        )
        .unwrap();
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(5));
        let plan = prepare_replacement(&state, doc, &pattern, "$2$1 $$", None, &control)
            .unwrap()
            .unwrap();
        assert_eq!(plan.count, 2);
        state
            .apply_utf8_edits_with_endings(doc, &[plan.edit], plan.endings.unwrap().new)
            .unwrap();
        state.save(doc.id, None, false).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "1甲 $中间\n2乙 $尾\r\n");
    }

    #[test]
    fn patch_checks_versions_and_cannot_overwrite_an_open_input() {
        let files = tempfile::tempdir().unwrap();
        let left = files.path().join("a.txt");
        let right = files.path().join("b.txt");
        let out = files.path().join("sample.patch");
        let state = AppState::new();
        let [a, b] = [
            register(&state, &left, "共同行\n左"),
            register(&state, &right, "共同行\n右"),
        ];
        let patch = unified_patch(
            &state,
            [a.id, b.id],
            Some([a.version, b.version]),
            ["a.txt", "b.txt"],
            true,
            3,
        )
        .unwrap();
        assert!(patch.starts_with("--- b.txt\n+++ a.txt\n"));
        assert!(patch.contains("-右\n\\ No newline at end of file\n+左"));
        assert!(state.write_export(&left, patch.as_bytes()).is_err());
        assert_eq!(fs::read_to_string(&left).unwrap(), "共同行\n左");
        state.write_export(&out, patch.as_bytes()).unwrap();
        assert_eq!(fs::read_to_string(out).unwrap(), patch);
        assert!(
            unified_patch(
                &state,
                [a.id, b.id],
                Some([a.version + 1, b.version]),
                ["a", "b"],
                false,
                3
            )
            .is_err()
        );
    }

    #[test]
    fn replacement_is_not_limited_to_the_preview_matches() {
        let files = tempfile::tempdir().unwrap();
        let state = AppState::new();
        let doc = register(
            &state,
            &files.path().join("many.txt"),
            &"a\n".repeat(PREVIEW_LIMIT + 3),
        );
        let pattern = SearchPattern::new("a", SearchOptions::default()).unwrap();
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(5));
        let hits = search(&state, &[doc], &pattern, &control).unwrap();
        assert_eq!(hits.hits.len(), PREVIEW_LIMIT);
        assert!(hits.truncated);
        let plan = prepare_replacement(&state, doc, &pattern, "b", None, &control)
            .unwrap()
            .unwrap();
        assert_eq!(plan.count, PREVIEW_LIMIT + 3);
        state
            .apply_utf8_edits(doc.id, doc.version, &[plan.edit])
            .unwrap();
        assert_eq!(state.text(doc.id).unwrap(), "b\n".repeat(PREVIEW_LIMIT + 3));
    }
}
