use std::sync::{Mutex, OnceLock};

use super::{
    AppState, Cow, DocumentVersion, Matcher, Range, RegexRegion, RegexScan, ScanStart,
    SearchContext, SearchControl, SearchError, SearchHit, SearchPattern, SearchResult,
    TextSnapshot, Visit, append_preview, search_snapshots,
};

const REVERSE_CHUNK: usize = 8 * 1024;
const VISIBLE_HITS: usize = 1024;
const MAX_CHECKPOINTS: usize = 512;

/// Compiled single-editor query over one immutable document revision.
/// Navigation and painting reuse the same text, including after an edit
/// when the document has not been indexed by the diff worker yet.
pub struct PaneSearch {
    pattern: SearchPattern,
    source: Source,
    checkpoints: Mutex<Vec<Option<Range<usize>>>>,
}

pub enum CurrentReplacement {
    Edit {
        plan: super::ReplacementPlan,
        next: Option<Range<usize>>,
        identical: bool,
    },
    Reveal(Range<usize>),
    Partial(Option<Range<usize>>),
    NoMatch,
}

enum Source {
    Snapshot {
        value: TextSnapshot,
        flattened: OnceLock<String>,
    },
    #[cfg(test)]
    Flat(String),
}

impl Source {
    fn capture(
        state: &AppState,
        version: DocumentVersion,
        control: &SearchControl<'_>,
    ) -> Result<Self, SearchError> {
        control.check()?;
        let snapshot = state
            .text_snapshots(&[version.id], Some(&[version.version]))
            .map_err(SearchError::Document)?
            .pop()
            .expect("one snapshot requested");
        control.check()?;
        Ok(Self::from_snapshot(snapshot))
    }

    fn from_snapshot(value: TextSnapshot) -> Self {
        Self::Snapshot {
            value,
            flattened: OnceLock::new(),
        }
    }

    fn text(&self) -> Cow<'_, str> {
        match self {
            Self::Snapshot { value, flattened } => Cow::Borrowed(
                value
                    .as_str()
                    .unwrap_or_else(|| flattened.get_or_init(|| value.text().into_owned())),
            ),
            #[cfg(test)]
            Self::Flat(text) => Cow::Borrowed(text),
        }
    }
}

/// Case-sensitive occurrences of the selected text, without interpreting it
/// as a regular expression or unescaping backslashes.
pub struct OccurrenceSearch {
    source: Source,
    origin: Range<usize>,
    whole_word: bool,
}

impl OccurrenceSearch {
    pub fn snapshot(
        state: &AppState,
        version: DocumentVersion,
        selection: Range<usize>,
        control: &SearchControl<'_>,
    ) -> Result<Option<Self>, SearchError> {
        let source = Source::capture(state, version, control)?;
        let text = source.text();
        valid_range(&text, &selection)?;
        let origin = if selection.is_empty() {
            let Some(range) = word_at(&text, selection.start, control)? else {
                return Ok(None);
            };
            range
        } else {
            selection
        };
        let whole_word = word_edges(&text, &origin) && text[origin.clone()].chars().all(word_char);
        control.check()?;
        drop(text);
        Ok(Some(Self {
            source,
            origin,
            whole_word,
        }))
    }

    pub fn origin(&self) -> Range<usize> {
        self.origin.clone()
    }

    /// None means the entire selection would exceed the limit. The caller
    /// can leave the user's original selection in place.
    pub fn all(
        &self,
        limit: usize,
        control: &SearchControl<'_>,
    ) -> Result<Option<Vec<Range<usize>>>, SearchError> {
        control.check()?;
        let text = self.source.text();
        let needle = &text[self.origin.clone()];
        let mut ranges = Vec::new();
        for (at, _) in text.match_indices(needle) {
            control.check()?;
            if ranges.len() == limit {
                return Ok(None);
            }
            ranges.push(at..at + needle.len());
        }
        control.check()?;
        Ok(Some(ranges))
    }

    /// Walk past the current occurrences, wrap once, and stop at the first
    /// selected range. An identifier selected as a whole skips substrings.
    pub fn next(
        &self,
        from: usize,
        wrapped: bool,
        control: &SearchControl<'_>,
    ) -> Result<Option<(Range<usize>, bool)>, SearchError> {
        control.check()?;
        let text = self.source.text();
        let end = if wrapped {
            self.origin.start
        } else {
            text.len()
        };
        valid_range(&text, &(from..end))?;
        let needle = &text[self.origin.clone()];
        let find = |bounds: Range<usize>| {
            for (at, _) in text[bounds.clone()].match_indices(needle) {
                control.check()?;
                let start = bounds.start + at;
                let hit = start..start + needle.len();
                if !self.whole_word || word_edges(&text, &hit) {
                    return Ok(Some(hit));
                }
            }
            control.check()?;
            Ok(None)
        };
        if let Some(hit) = find(from..end)? {
            return Ok(Some((hit, wrapped)));
        }
        if wrapped {
            return Ok(None);
        }
        Ok(find(0..self.origin.start)?.map(|hit| (hit, true)))
    }
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn word_edges(text: &str, range: &Range<usize>) -> bool {
    !text[..range.start]
        .chars()
        .next_back()
        .is_some_and(word_char)
        && !text[range.end..].chars().next().is_some_and(word_char)
}

fn word_at(
    text: &str,
    at: usize,
    control: &SearchControl<'_>,
) -> Result<Option<Range<usize>>, SearchError> {
    let mut start = at;
    let mut end = at;
    for c in text[..at].chars().rev().take_while(|&c| word_char(c)) {
        let next = start - c.len_utf8();
        if start / 4096 != next / 4096 {
            control.check()?;
        }
        start = next;
    }
    for c in text[at..].chars().take_while(|&c| word_char(c)) {
        end += c.len_utf8();
        if end % 4096 < c.len_utf8() {
            control.check()?;
        }
    }
    control.check()?;
    Ok((start < end).then_some(start..end))
}

impl PaneSearch {
    // The next selection is computed on the original document, before the
    // edit can introduce new matches, change lookaround, or remove a separator.
    pub fn replace_current(
        &self,
        selection: Range<usize>,
        replacement: &str,
        control: &SearchControl<'_>,
    ) -> Result<CurrentReplacement, SearchError> {
        let text = self.text();
        valid_range(&text, &selection)?;
        let template = super::ReplacementText::new(&self.pattern, replacement)?;
        let mut insert = String::new();
        let next_match = |from: Range<usize>, expand: bool, insert: &mut String| {
            let mut scan = |start, end| {
                let mut found = None;
                self.pattern.scan_at(
                    &text,
                    ScanStart::EditorWindow(start, end),
                    expand && template.groups,
                    control,
                    |range, captures, precise| {
                        if expand && precise && range == selection {
                            if template.groups {
                                template.expand(captures, insert)?;
                            } else {
                                insert.push_str(&template.template);
                            }
                        }
                        found = Some((range, precise));
                        Ok(false)
                    },
                )?;
                Ok::<_, SearchError>(found)
            };
            let literal = match &self.pattern.matcher {
                Matcher::EditorLiteral(literal) => Some(literal),
                Matcher::Ecma(_, _) => None,
                _ => return Err(SearchError::Invalid("expected an editor query".into())),
            };
            let hit = match scan(from.end, text.len())? {
                Some(hit) => Some(hit),
                None => {
                    let mut end = from.start;
                    if let Some(literal) = literal {
                        let mut remaining = literal.query_utf16;
                        for ch in text[end..].chars() {
                            if ch.len_utf16() > remaining {
                                break;
                            }
                            remaining -= ch.len_utf16();
                            end += ch.len_utf8();
                        }
                    }
                    scan(0, end)?
                }
            };
            Ok(hit.filter(|(range, _)| literal.is_none() || *range != from))
        };
        let Some((range, precise)) =
            next_match(selection.start..selection.start, true, &mut insert)?
        else {
            return Ok(CurrentReplacement::NoMatch);
        };
        if precise && range != selection {
            return Ok(CurrentReplacement::Reveal(range));
        }
        let next = next_match(range.clone(), false, &mut insert)?.map(|(hit, _)| hit);
        if !precise {
            return Ok(CurrentReplacement::Partial(next));
        }
        let snapshot = match &self.source {
            Source::Snapshot { value, .. } => value,
            #[cfg(test)]
            Source::Flat(_) => {
                return Err(SearchError::Document(
                    "replacement requires a document snapshot".into(),
                ));
            }
        };
        let mut builder = super::ReplacementBuilder::new(snapshot, &text);
        let identical = text[range.clone()] == insert;
        builder.push(range, &insert)?;
        control.check()?;
        Ok(CurrentReplacement::Edit {
            plan: builder.finish().expect("one replacement"),
            next,
            identical,
        })
    }

    pub fn snapshot(
        state: &AppState,
        version: DocumentVersion,
        pattern: SearchPattern,
        control: &SearchControl<'_>,
    ) -> Result<Self, SearchError> {
        Ok(Self {
            pattern,
            source: Source::capture(state, version, control)?,
            checkpoints: Mutex::default(),
        })
    }

    fn text(&self) -> Cow<'_, str> {
        self.source.text()
    }

    pub fn preview(&self, control: &SearchControl<'_>) -> Result<SearchResult, SearchError> {
        let mut result = SearchResult::default();
        self.preview_into(0, &mut result, control)?;
        Ok(result)
    }

    fn preview_into(
        &self,
        input: usize,
        result: &mut SearchResult,
        control: &SearchControl<'_>,
    ) -> Result<(), SearchError> {
        control.check()?;
        let text = self.text();
        let before = result.hits.len();
        append_preview(&self.pattern, &text, input, result, control)?;
        if self.uses_document_context() || self.pattern.options.context == SearchContext::AllPanes {
            let mut batch = CheckpointBatch::new(text.len());
            for hit in &result.hits[before..] {
                batch.push(&hit.range);
            }
            self.remember(batch);
        }
        Ok(())
    }

    /// A range returned by this search may cover only part of a character
    /// after normalization. Check it before proposing it for replacement.
    pub fn covers_original_scalars(
        &self,
        range: &Range<usize>,
        control: &SearchControl<'_>,
    ) -> Result<bool, SearchError> {
        control.check()?;
        if !matches!(self.pattern.matcher, Matcher::EditorLiteral(_)) {
            return Ok(true);
        }
        let mut precise = false;
        self.pattern
            .scan(&self.text(), Some(range), false, control, |_, _, whole| {
                precise = whole;
                Ok(false)
            })?;
        Ok(precise)
    }

    fn uses_document_context(&self) -> bool {
        matches!(
            self.pattern.matcher,
            Matcher::Ecma(_, RegexRegion::Document | RegexRegion::EditorMultiline)
        )
    }

    fn checkpoint_before(
        &self,
        upper: usize,
        stride: usize,
        exclude: Option<&Range<usize>>,
    ) -> Option<Range<usize>> {
        let checkpoints = self.checkpoints.lock().ok()?;
        let end = (upper / stride + 1).min(checkpoints.len());
        checkpoints[..end]
            .iter()
            .rev()
            .flatten()
            .find(|hit| hit.end <= upper && exclude != Some(hit))
            .cloned()
    }

    fn remember(&self, batch: CheckpointBatch) {
        let Some((last, _)) = batch.hits.last() else {
            return;
        };
        let Ok(mut saved) = self.checkpoints.lock() else {
            return;
        };
        if saved.len() <= *last {
            saved.resize(*last + 1, None);
        }
        for (slot, hit) in batch.hits {
            if saved[slot].as_ref().is_none_or(|old| old.end > hit.end) {
                saved[slot] = Some(hit);
            }
        }
    }

    /// Move from the live selection and wrap at a document boundary. A caret
    /// can be either an ordinary position or an already-selected empty match.
    pub fn navigate(
        &self,
        selection: Range<usize>,
        selected_empty: bool,
        forward: bool,
        control: &SearchControl<'_>,
    ) -> Result<Option<Range<usize>>, SearchError> {
        control.check()?;
        let text = self.text();
        valid_range(&text, &selection)?;
        let exclude = (!selection.is_empty() || selected_empty).then_some(&selection);
        if forward {
            let hit = self.first(&text, selection.end..=text.len(), exclude, control)?;
            if hit.is_some() || selection.end == 0 {
                Ok(hit)
            } else {
                self.first(&text, 0..=selection.end, exclude, control)
            }
        } else {
            let hit = self.last(&text, 0..selection.start, exclude, control)?;
            if hit.is_some() || selection.start == text.len() {
                Ok(hit)
            } else {
                self.last(&text, selection.start..text.len(), exclude, control)
            }
        }
    }

    // The global find list follows a single, nonoverlapping scan from 0.
    // Starting inside an arbitrary match would change that sequence. A known
    // selected match or a checkpoint is a safe place from which to resume.
    fn document_hit(
        &self,
        from: Option<(usize, bool)>,
        forward: bool,
        control: &SearchControl<'_>,
    ) -> Result<Option<Range<usize>>, SearchError> {
        control.check()?;
        let text = self.text();
        let (point, selected) =
            from.unwrap_or_else(|| (if forward { 0 } else { text.len() }, false));
        valid_range(&text, &(point..point))?;
        let mut batch = CheckpointBatch::new(text.len());
        let prior = if forward && selected {
            None
        } else {
            self.checkpoint_before(point, batch.stride, None)
        };
        let start = if forward && selected {
            point
        } else {
            prior.as_ref().map_or(0, |hit| hit.end)
        };
        let mut found = if forward { None } else { prior };
        let result =
            self.pattern
                .scan_at(&text, ScanStart::At(start), false, control, |hit, _, _| {
                    if !forward && (hit.start > point || (selected && hit.start == point)) {
                        return Ok(false);
                    }
                    batch.push(&hit);
                    if !forward || hit.start >= point {
                        found = Some(hit);
                        return Ok(!forward);
                    }
                    Ok(true)
                });
        self.remember(batch);
        result?;
        Ok(found)
    }

    fn first(
        &self,
        text: &str,
        starts: std::ops::RangeInclusive<usize>,
        exclude: Option<&Range<usize>>,
        control: &SearchControl<'_>,
    ) -> Result<Option<Range<usize>>, SearchError> {
        let mut first = None;
        self.pattern.scan_at(
            text,
            ScanStart::At(*starts.start()),
            false,
            control,
            |hit, _, _| {
                if hit.start > *starts.end() {
                    return Ok(false);
                }
                if exclude != Some(&hit) {
                    first = Some(hit);
                    return Ok(false);
                }
                Ok(true)
            },
        )?;
        Ok(first)
    }

    fn last(
        &self,
        text: &str,
        bounds: Range<usize>,
        exclude: Option<&Range<usize>>,
        control: &SearchControl<'_>,
    ) -> Result<Option<Range<usize>>, SearchError> {
        let mut last = None;
        let eligible = |hit: &Range<usize>| exclude != Some(hit) && self.pattern.accepts(text, hit);
        match &self.pattern.matcher {
            Matcher::Literal { regex, max_bytes } => {
                // Walk bounded slabs from the caret. Include enough right
                // context for matches crossing a slab boundary; advance one
                // scalar past a start so the nearest overlap is considered.
                let mut right = bounds.end;
                while right > bounds.start {
                    control.check()?;
                    let base =
                        boundary(text, right.saturating_sub(REVERSE_CHUNK)).max(bounds.start);
                    let end = boundary(text, right.saturating_add(*max_bytes).min(bounds.end));
                    let part = &text[base..end];
                    let mut from = 0;
                    while let Some(hit) = regex.find_at(part, from) {
                        control.check()?;
                        let range = base + hit.start()..base + hit.end();
                        if range.start >= right {
                            break;
                        }
                        if eligible(&range) {
                            last = Some(range);
                        }
                        from = hit.start() + part[hit.start()..].chars().next().unwrap().len_utf8();
                    }
                    if last.is_some() {
                        break;
                    }
                    right = base;
                }
            }
            Matcher::EditorLiteral(literal) => {
                let mut right = bounds.end;
                while right > bounds.start {
                    let base =
                        boundary(text, right.saturating_sub(REVERSE_CHUNK)).max(bounds.start);
                    let end = boundary(
                        text,
                        right.saturating_add(literal.max_bytes()).min(bounds.end),
                    );
                    literal.scan(&text[base..end], base, true, control, |hit, _| {
                        if hit.start >= right {
                            Ok(Visit::Stop)
                        } else if eligible(&hit) {
                            last = Some(hit);
                            Ok(Visit::Accept)
                        } else {
                            Ok(Visit::Reject)
                        }
                    })?;
                    if last.is_some() {
                        break;
                    }
                    right = base;
                }
            }
            Matcher::Ecma(regex, RegexRegion::EditorLine) => {
                // Do not slice a logical line at the caret: an end anchor
                // or lookahead still sees the real end of that line.
                let mut line_end = end_of_line(text, bounds.end);
                let mut cursor = bounds.end;
                loop {
                    let base = start_of_line(text, cursor);
                    RegexScan {
                        regex,
                        region: RegexRegion::EditorLine,
                        locations: None,
                        exact: false,
                        control,
                        visit: |hit: Range<usize>, _: Option<super::CaptureView<'_>>| {
                            if hit.end > bounds.end {
                                return Ok(false);
                            }
                            if eligible(&hit) {
                                last = Some(hit);
                            }
                            Ok(true)
                        },
                    }
                    .part(
                        &text[base..line_end],
                        base,
                        bounds.start.saturating_sub(base),
                    )?;
                    if last.is_some() || base <= bounds.start {
                        break;
                    }
                    line_end = base - 1;
                    cursor = line_end;
                }
            }
            Matcher::Ecma(_, _) => {
                // Reuse an actual nonoverlapping match from a scan that
                // started at the beginning. Never invent a start inside an
                // expression that may consume text across many lines.
                let canonical = bounds.start == 0;
                let mut batch = CheckpointBatch::new(text.len());
                if canonical {
                    last = self.checkpoint_before(bounds.end, batch.stride, exclude);
                }
                let start = last
                    .as_ref()
                    .map_or(bounds.start, |hit| after_match(text, hit));
                let result = self.pattern.scan_at(
                    text,
                    ScanStart::At(start),
                    false,
                    control,
                    |hit, _, _| {
                        if hit.end > bounds.end {
                            return Ok(false);
                        }
                        if canonical {
                            batch.push(&hit);
                        }
                        if exclude != Some(&hit) {
                            last = Some(hit);
                        }
                        Ok(true)
                    },
                );
                self.remember(batch);
                result?;
            }
        }
        control.check()?;
        Ok(last)
    }

    /// Bound decorations even for a very dense logical line.
    pub fn visible(
        &self,
        bounds: Range<usize>,
        control: &SearchControl<'_>,
    ) -> Result<Vec<Range<usize>>, SearchError> {
        control.check()?;
        let text = self.text();
        valid_range(&text, &bounds)?;
        if bounds.is_empty() {
            return Ok(Vec::new());
        }
        let mut batch = CheckpointBatch::new(text.len());
        let canonical =
            self.uses_document_context() || self.pattern.options.context == SearchContext::AllPanes;
        let (start, end) = if canonical {
            let start = self
                .checkpoint_before(bounds.start, batch.stride, None)
                .map_or(0, |hit| after_match(&text, &hit));
            (start, text.len())
        } else {
            match &self.pattern.matcher {
                Matcher::Literal { max_bytes, .. } => (
                    boundary(&text, bounds.start.saturating_sub(*max_bytes)),
                    boundary(&text, bounds.end.saturating_add(*max_bytes + 4)),
                ),
                Matcher::EditorLiteral(literal) => (
                    boundary(&text, bounds.start.saturating_sub(literal.max_bytes())),
                    boundary(&text, bounds.end.saturating_add(literal.max_bytes() + 4)),
                ),
                Matcher::Ecma(_, RegexRegion::EditorLine) => (
                    start_of_line(&text, bounds.start),
                    end_of_line(&text, bounds.end),
                ),
                Matcher::Ecma(_, _) => unreachable!("document context handled above"),
            }
        };
        let mut ranges = Vec::new();
        let result = self.pattern.scan_at(
            &text[..end],
            ScanStart::At(start),
            false,
            control,
            |hit, _, _| {
                if hit.start >= bounds.end {
                    return Ok(false);
                }
                if canonical {
                    batch.push(&hit);
                }
                if !hit.is_empty() && hit.end > bounds.start {
                    ranges.push(hit);
                }
                Ok(ranges.len() < VISIBLE_HITS)
            },
        );
        self.remember(batch);
        result?;
        Ok(ranges)
    }
}

/// The current position, or a previously selected hit from this same search.
pub enum SearchOrigin {
    Caret { input: usize, offset: usize },
    Match(SearchHit),
}

/// One cancelable full-window query. The preview is bounded; navigation and
/// visible marks can scan past it using the same versioned snapshots.
pub struct WorkspaceSearch {
    panes: Vec<PaneSearch>,
}

impl WorkspaceSearch {
    pub fn snapshot(
        state: &AppState,
        versions: &[DocumentVersion],
        pattern: SearchPattern,
        control: &SearchControl<'_>,
    ) -> Result<Self, SearchError> {
        if pattern.options.context != SearchContext::AllPanes {
            return Err(SearchError::Invalid(
                "workspace search requires document semantics".into(),
            ));
        }
        let panes = search_snapshots(state, versions, control)?
            .into_iter()
            .map(|snapshot| PaneSearch {
                pattern: pattern.clone(),
                source: Source::from_snapshot(snapshot),
                checkpoints: Mutex::default(),
            })
            .collect();
        Ok(Self { panes })
    }

    pub fn preview(&self, control: &SearchControl<'_>) -> Result<SearchResult, SearchError> {
        let mut result = SearchResult::default();
        for (input, pane) in self.panes.iter().enumerate() {
            pane.preview_into(input, &mut result, control)?;
            if result.truncated {
                break;
            }
        }
        Ok(result)
    }

    pub fn navigate(
        &self,
        origin: Option<SearchOrigin>,
        forward: bool,
        control: &SearchControl<'_>,
    ) -> Result<Option<SearchHit>, SearchError> {
        control.check()?;
        let len = self.panes.len();
        let from = origin.map(|origin| match origin {
            SearchOrigin::Caret { input, offset } => (input, offset, false),
            SearchOrigin::Match(hit) => (
                hit.input,
                if forward {
                    hit.range.end
                } else {
                    hit.range.start
                },
                true,
            ),
        });
        if let Some((input, point, selected)) = from
            && let Some(range) =
                self.pane(input)?
                    .document_hit(Some((point, selected)), forward, control)?
        {
            return Ok(Some(SearchHit { input, range }));
        }
        let first = from.map_or_else(
            || if forward { 0 } else { len.saturating_sub(1) },
            |(input, _, _)| input,
        );
        // After the current document, visit the remaining panes in direction
        // order, then wrap within the original document as the last resort.
        let offset = usize::from(from.is_some());
        for step in offset..len + offset {
            let input = if forward {
                (first + step) % len
            } else {
                (first + len - step) % len
            };
            if let Some(range) = self.pane(input)?.document_hit(None, forward, control)? {
                return Ok(Some(SearchHit { input, range }));
            }
        }
        Ok(None)
    }

    pub fn visible(
        &self,
        input: usize,
        bounds: Range<usize>,
        control: &SearchControl<'_>,
    ) -> Result<Vec<Range<usize>>, SearchError> {
        self.pane(input)?.visible(bounds, control)
    }

    fn pane(&self, input: usize) -> Result<&PaneSearch, SearchError> {
        self.panes
            .get(input)
            .ok_or_else(|| SearchError::Document("search pane no longer exists".into()))
    }
}

struct CheckpointBatch {
    stride: usize,
    hits: Vec<(usize, Range<usize>)>,
}

impl CheckpointBatch {
    fn new(bytes: usize) -> Self {
        Self {
            stride: bytes.div_ceil(MAX_CHECKPOINTS - 1).max(REVERSE_CHUNK),
            hits: Vec::new(),
        }
    }

    fn push(&mut self, hit: &Range<usize>) {
        let slot = hit.end / self.stride;
        if self
            .hits
            .last()
            .is_none_or(|(previous, _)| *previous != slot)
        {
            self.hits.push((slot, hit.clone()));
        }
    }
}

fn after_match(text: &str, hit: &Range<usize>) -> usize {
    if hit.is_empty() {
        hit.end + text[hit.end..].chars().next().map_or(0, char::len_utf8)
    } else {
        hit.end
    }
}

fn valid_range(text: &str, bounds: &Range<usize>) -> Result<(), SearchError> {
    if bounds.start <= bounds.end
        && text.is_char_boundary(bounds.start)
        && text.is_char_boundary(bounds.end)
    {
        Ok(())
    } else {
        Err(SearchError::Document(
            "search position no longer exists".into(),
        ))
    }
}

fn boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn start_of_line(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |newline| newline + 1)
}

fn end_of_line(text: &str, at: usize) -> usize {
    text[at..]
        .find('\n')
        .map_or(text.len(), |newline| at + newline)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text_tools::{SearchContext, SearchOptions};
    use std::{
        sync::atomic::{AtomicBool, Ordering},
        time::Duration,
    };

    fn pane(text: impl Into<String>, query: &str, regex: bool, case_sensitive: bool) -> PaneSearch {
        PaneSearch {
            pattern: SearchPattern::new(
                query,
                SearchOptions {
                    regex,
                    case_sensitive,
                    context: SearchContext::Editor,
                    ..Default::default()
                },
            )
            .unwrap(),
            source: Source::Flat(text.into()),
            checkpoints: Mutex::default(),
        }
    }

    #[test]
    fn whole_document_navigation_and_visible_marks_continue_past_preview() {
        let row = "甲🧪\n";
        let count = 6_100;
        let pane = pane(row.repeat(count), "🧪", false, true);
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(3));
        let preview = pane.preview(&control).unwrap();
        assert_eq!(preview.hits.len(), 5000);
        assert!(preview.truncated);
        let hit = |i| i * row.len() + 3..i * row.len() + 7;
        let last = hit(count - 1);
        assert_eq!(
            pane.navigate(last.start..last.start, false, true, &control)
                .unwrap(),
            Some(last.clone())
        );
        assert_eq!(
            pane.navigate(last.clone(), false, true, &control).unwrap(),
            Some(hit(0))
        );
        assert_eq!(
            pane.navigate(hit(0), false, false, &control).unwrap(),
            Some(last.clone())
        );
        assert_eq!(
            pane.navigate(last, false, false, &control).unwrap(),
            Some(hit(count - 2))
        );
        assert_eq!(
            pane.visible((count - 3) * row.len()..count * row.len(), &control)
                .unwrap(),
            (count - 3..count).map(hit).collect::<Vec<_>>()
        );
        cancel.store(true, Ordering::Relaxed);
        assert!(matches!(
            pane.navigate(0..0, false, true, &control),
            Err(SearchError::Cancelled)
        ));
    }

    #[test]
    fn backwards_literal_considers_overlap_and_unicode_across_slab_edges() {
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(3));
        let overlap = pane("ababa", "aba", false, true);
        assert_eq!(
            overlap.navigate(5..5, false, false, &control).unwrap(),
            Some(2..5)
        );

        let word = "K温";
        let prefix = "🧪";
        let text = format!("{prefix}{word}{}", "x".repeat(REVERSE_CHUNK - 3));
        let end = text.len();
        let unicode = pane(text, "k温", false, false);
        assert_eq!(
            unicode.navigate(end..end, false, false, &control).unwrap(),
            Some(prefix.len()..prefix.len() + word.len())
        );
        assert!(matches!(
            unicode.navigate(1..1, false, true, &control),
            Err(SearchError::Document(_))
        ));

        let start = 4095;
        let text = format!("{}Ａｂ", "x".repeat(start));
        let across_window = pane(text, "ab", false, false);
        assert_eq!(
            across_window.navigate(0..0, false, true, &control).unwrap(),
            Some(start..start + "Ａｂ".len())
        );
    }

    #[test]
    fn regex_navigation_progresses_past_empty_matches_and_keeps_lookaround_context() {
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(3));
        let lines = pane("🧪\n甲\n", "^", true, true);
        assert_eq!(
            lines.navigate(0..0, false, true, &control).unwrap(),
            Some(0..0)
        );
        assert_eq!(
            lines.navigate(0..0, true, true, &control).unwrap(),
            Some(5..5)
        );
        assert_eq!(
            lines.navigate(5..5, true, false, &control).unwrap(),
            Some(0..0)
        );
        assert_eq!(
            lines.navigate(0..0, true, false, &control).unwrap(),
            Some(9..9)
        );

        let text = "tag\n🧪 end\nbad\n🧪 end\ntag\n🧪 end";
        let pattern = pane(text, r"(?<=tag\n)🧪(?=\s+end)", true, true);
        let last = text.rfind('🧪').unwrap();
        assert_eq!(
            pattern
                .navigate(text.len()..text.len(), false, false, &control)
                .unwrap(),
            Some(last..last + 4)
        );
        assert_eq!(
            pattern
                .navigate(last..last + 4, false, false, &control)
                .unwrap(),
            Some(4..8)
        );
        assert_eq!(
            pattern.visible(last..text.len(), &control).unwrap(),
            std::slice::from_ref(&(last..last + 4))
        );
    }

    #[test]
    fn dense_visible_line_keeps_a_bounded_number_of_marks() {
        let pane = pane("x".repeat(8_192), "x", false, true);
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(3));
        let visible = pane.visible(6000..8192, &control).unwrap();
        assert_eq!(visible.len(), VISIBLE_HITS);
        assert_eq!(visible[0], 6000..6001);
        assert_eq!(
            pane.navigate(8192..8192, false, false, &control).unwrap(),
            Some(8191..8192)
        );
    }

    #[test]
    fn multiline_checkpoints_resume_the_same_sequence_and_keep_spanning_matches() {
        let cancel = AtomicBool::new(false);
        let control = SearchControl::new(&cancel, Duration::from_secs(3));
        let row = "tag\n🧪 end\n";
        let count = 7_000;
        let end = row.len() * count;
        let dense = pane(row.repeat(count), r"(?<=tag\n)🧪(?=\s+end)", true, true);
        let hit = |i| i * row.len() + 4..i * row.len() + 8;
        assert_eq!(
            dense.navigate(end..end, false, false, &control).unwrap(),
            Some(hit(count - 1))
        );
        let stride = CheckpointBatch::new(end).stride;
        let tail = dense.checkpoint_before(end, stride, None).unwrap();
        assert!(end - tail.end <= stride + row.len());
        assert!(dense.checkpoints.lock().unwrap().len() <= MAX_CHECKPOINTS);
        assert_eq!(
            dense.navigate(hit(6_210), false, false, &control).unwrap(),
            Some(hit(6_209))
        );
        assert_eq!(
            dense
                .visible(6_210 * row.len()..6_213 * row.len(), &control)
                .unwrap(),
            [hit(6_210), hit(6_211), hit(6_212)]
        );

        let long = format!("tag\n{}tail\n", "中\n".repeat(3_000));
        let end = long.len();
        let multiline = pane(long, r"tag[\s\S]*?tail", true, true);
        assert_eq!(
            multiline
                .navigate(end..end, false, false, &control)
                .unwrap(),
            Some(0..end - 1)
        );
        assert_eq!(
            multiline.visible(8000..8100, &control).unwrap(),
            std::slice::from_ref(&(0..end - 1))
        );
    }
}
