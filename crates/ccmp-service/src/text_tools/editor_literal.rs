//! Single-pane literal search follows CodeMirror: NFKD on the query, NFKD
//! per source scalar, and optional lowercasing after decomposition. The
//! source stream retains the byte position of each scalar; the normalized
//! document is never materialized.

use std::ops::Range;

use icu_normalizer::DecomposingNormalizer;
use regex::{Regex, RegexBuilder};

use super::{SearchControl, SearchError};

pub(super) struct EditorLiteral {
    pub(super) query_utf16: usize,
    query: Vec<char>,
    prefix: Vec<usize>,
    ascii: Option<Regex>,
    case_sensitive: bool,
}

pub(super) enum Visit {
    Reject,
    Accept,
    Stop,
}

impl EditorLiteral {
    pub(super) fn new(query: &str, case_sensitive: bool) -> Result<Self, SearchError> {
        let normalizer = DecomposingNormalizer::new_nfkd();
        let query_utf16 = query.encode_utf16().count();
        let normalized = normalizer.normalize(query);
        let query = if case_sensitive {
            normalized
        } else {
            normalized.to_lowercase().into()
        };
        let ascii = if query.is_ascii() {
            Some(
                RegexBuilder::new(&regex::escape(&query))
                    .unicode(false)
                    .size_limit(2 * 1024 * 1024)
                    .dfa_size_limit(2 * 1024 * 1024)
                    .case_insensitive(!case_sensitive)
                    .build()
                    .map_err(|error| SearchError::Invalid(error.to_string()))?,
            )
        } else {
            None
        };
        let query: Vec<_> = query.chars().collect();
        let mut prefix = vec![0; query.len()];
        for i in 1..query.len() {
            prefix[i] = advance(&query, &prefix, prefix[i - 1], query[i]);
        }
        Ok(Self {
            query_utf16,
            query,
            prefix,
            ascii,
            case_sensitive,
        })
    }

    pub(super) fn max_bytes(&self) -> usize {
        // Every source scalar consumes at least one normalized unit.
        4 * self.query.len()
    }

    pub(super) fn scan(
        &self,
        part: &str,
        base: usize,
        overlapping: bool,
        control: &SearchControl<'_>,
        mut visit: impl FnMut(Range<usize>, bool) -> Result<Visit, SearchError>,
    ) -> Result<(), SearchError> {
        control.check()?;
        if part.is_ascii() {
            if let Some(regex) = &self.ascii {
                let mut at = 0;
                while let Some(hit) = regex.find_at(part, at) {
                    control.check()?;
                    at = match visit(base + hit.start()..base + hit.end(), true)? {
                        Visit::Stop => break,
                        Visit::Accept if !overlapping => hit.end(),
                        _ => hit.start() + 1,
                    };
                }
            }
            return control.check();
        }

        let normalizer = DecomposingNormalizer::new_nfkd();
        let mut cursor = Cursor {
            literal: self,
            origin: vec![Origin::default(); self.query.len()],
            head: 0,
            matched: 0,
        };
        let mut at = 0;
        let mut next_check = 0;
        while at < part.len() {
            if at >= next_check {
                control.check()?;
                next_check = (at + 4096).min(part.len());
            }
            if cursor.matched == 0 {
                // In mixed documents a long ASCII run cannot contain a
                // candidate until the first query unit, or a non-ASCII byte
                // that might decompose to it.
                let bytes = &part.as_bytes()[at..next_check];
                let first = self.query[0];
                let skip = if !first.is_ascii() {
                    bytes.iter().position(|&byte| !byte.is_ascii())
                } else if self.case_sensitive || !first.is_ascii_alphabetic() {
                    bytes
                        .iter()
                        .position(|&byte| !byte.is_ascii() || byte == first as u8)
                } else {
                    bytes
                        .iter()
                        .position(|&byte| !byte.is_ascii() || (byte | 0x20) == first as u8)
                };
                let Some(skip) = skip else {
                    // A window with no candidate contains only ASCII bytes.
                    at = next_check;
                    continue;
                };
                at += skip;
            }
            let scalar = part[at..]
                .chars()
                .next()
                .expect("source scalar at boundary");
            let from = base + at;
            at += scalar.len_utf8();
            let to = base + at;
            let step = if scalar.is_ascii() {
                let unit = if self.case_sensitive {
                    scalar
                } else {
                    scalar.to_ascii_lowercase()
                };
                cursor.token(unit, Origin { from, first: true }, to, true, &mut visit)?
            } else {
                let mut encoded = [0; 4];
                let normalized = normalizer.normalize(scalar.encode_utf8(&mut encoded));
                if self.case_sensitive {
                    cursor.scalar(normalized.chars(), from, to, &mut visit)?
                } else if let Some(only) = normalized
                    .chars()
                    .next()
                    .filter(|only| only.len_utf8() == normalized.len())
                {
                    cursor.scalar(only.to_lowercase(), from, to, &mut visit)?
                } else {
                    cursor.scalar(normalized.to_lowercase().chars(), from, to, &mut visit)?
                }
            };
            match step {
                Visit::Stop => break,
                Visit::Accept if !overlapping => cursor.matched = 0,
                _ => {}
            }
        }
        control.check()
    }
}

fn advance(query: &[char], prefix: &[usize], mut matched: usize, unit: char) -> usize {
    while matched > 0 && query[matched] != unit {
        matched = prefix[matched - 1];
    }
    matched + usize::from(query[matched] == unit)
}

#[derive(Clone, Copy, Default)]
struct Origin {
    from: usize,
    first: bool,
}

struct Cursor<'a> {
    literal: &'a EditorLiteral,
    origin: Vec<Origin>,
    head: usize,
    matched: usize,
}

impl Cursor<'_> {
    fn scalar(
        &mut self,
        units: impl Iterator<Item = char>,
        from: usize,
        to: usize,
        visit: &mut impl FnMut(Range<usize>, bool) -> Result<Visit, SearchError>,
    ) -> Result<Visit, SearchError> {
        let mut units = units.peekable();
        let mut first = true;
        while let Some(unit) = units.next() {
            match self.token(
                unit,
                Origin { from, first },
                to,
                units.peek().is_none(),
                visit,
            )? {
                Visit::Reject => first = false,
                // The next result begins scanning at the next source scalar.
                step => return Ok(step),
            }
        }
        Ok(Visit::Reject)
    }

    fn token(
        &mut self,
        unit: char,
        origin: Origin,
        to: usize,
        last: bool,
        visit: &mut impl FnMut(Range<usize>, bool) -> Result<Visit, SearchError>,
    ) -> Result<Visit, SearchError> {
        let EditorLiteral { query, prefix, .. } = self.literal;
        if self.matched == 0 && query[0] != unit {
            return Ok(Visit::Reject);
        }
        self.origin[self.head] = origin;
        self.head += 1;
        if self.head == self.origin.len() {
            self.head = 0;
        }
        self.matched = advance(query, prefix, self.matched, unit);
        if self.matched < query.len() {
            return Ok(Visit::Reject);
        }
        self.matched = prefix[query.len() - 1];
        let start = self.origin[self.head];
        visit(start.from..to, start.first && last)
    }
}
