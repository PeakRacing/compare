//! Resolve the language at the selection when a template mounts HTML.

use std::{
    borrow::Cow,
    ops::Range,
    sync::LazyLock,
    time::{Duration, Instant},
};

use gpui_kit::component::input::Rope;
use regex::Regex;

use super::{C_BLOCK, C_LIKE, MARKUP_BLOCK, Tokens};
use crate::structure::{HtmlCommentLanguage, html_comment_languages};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Format {
    Jinja,
    Liquid,
    Vue,
}

const HTML: Tokens = Tokens {
    line: None,
    block: Some(MARKUP_BLOCK),
};
const HASH: Tokens = Tokens {
    line: Some("#"),
    block: None,
};
static OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[\{%#]").unwrap());
static END_RAW: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{%[ \n]*endraw(?:[^a-zA-Z]|$)").unwrap());
static END_COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{%[ \n]*endcomment(?:[^a-zA-Z]|$)").unwrap());

impl Format {
    pub(super) fn for_name(name: &str) -> Option<Self> {
        let (_, ext) = name.rsplit_once('.')?;
        if ext.eq_ignore_ascii_case("vue") {
            Some(Self::Vue)
        } else if ext.eq_ignore_ascii_case("liquid") {
            Some(Self::Liquid)
        } else if ["j2", "jinja", "jinja2"]
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
        {
            Some(Self::Jinja)
        } else {
            None
        }
    }

    pub(super) fn tokens(self, text: &Rope, offsets: [usize; 2]) -> Option<[Tokens; 2]> {
        let outer = match self {
            Self::Vue => HTML,
            Self::Jinja => Tokens::default(),
            Self::Liquid => HASH,
        };
        if offsets[0] == text.len() {
            return Some([outer; 2]);
        }
        let last = offsets[1];
        if last > 8 * 1024 * 1024 {
            return None;
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        let stop = || Instant::now() >= deadline;
        // Tree-sitter can recover the open element from a prefix. Include
        // nearby delimiters without walking the suffix of a large document.
        let mut end = (last + 16 * 1024).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let prefix = text.slice(..end);
        let mut in_template = offsets.map(|at| at == text.len());
        let html = if self == Self::Vue {
            Rope::from(prefix)
        } else {
            let source: Cow<'_, str> = prefix.into();
            let mut masked = None;
            self.spans(&source, &stop, |span| {
                for (i, at) in offsets.iter().enumerate() {
                    in_template[i] |= span.contains(at);
                }
                let bytes = masked.get_or_insert_with(|| source.as_bytes().to_vec());
                // Keep byte positions and rows stable for both queries. A tag
                // containing a quote or '<' must not change the HTML parse.
                for ch in &mut bytes[span] {
                    if *ch != b'\n' {
                        *ch = b' ';
                    }
                }
            })?;
            if in_template == [true; 2] {
                return Some([outer; 2]);
            }
            match masked {
                Some(bytes) => Rope::from(String::from_utf8(bytes).ok()?),
                None => Rope::from(prefix),
            }
        };
        let regions = html_comment_languages(&html, offsets, self == Self::Vue, &stop)?;
        Some(std::array::from_fn(|i| {
            if in_template[i] {
                return outer;
            }
            match regions[i] {
                HtmlCommentLanguage::Markup => HTML,
                HtmlCommentLanguage::Script => C_LIKE,
                HtmlCommentLanguage::Style => Tokens {
                    line: None,
                    block: Some(C_BLOCK),
                },
                HtmlCommentLanguage::None => Tokens::default(),
            }
        }))
    }

    fn spans(
        self,
        source: &str,
        stop: &impl Fn() -> bool,
        mut emit: impl FnMut(Range<usize>),
    ) -> Option<()> {
        let mut next = 0;
        while let Some(open) = OPEN.find_at(source, next) {
            if stop() {
                return None;
            }
            let start = open.start();
            let delimiter = source.as_bytes()[start + 1];
            if delimiter == b'#' && self == Self::Liquid {
                // Liquid does not recognize Jinja comments. The second byte
                // is '#', so the next opener cannot overlap this one.
                next = open.end();
                continue;
            }
            let close = match delimiter {
                b'{' => b'}',
                b'%' => b'%',
                _ => b'#',
            };
            let end = tag_end(source.as_bytes(), open.end(), close, self, stop)?;
            emit(start..end);
            next = end;
            if delimiter != b'%' {
                continue;
            }
            let body = source[open.end()..end].trim_start_matches('-').trim_start();
            let keyword = body.split(|c: char| !c.is_ascii_alphabetic()).next();
            let closing = match keyword {
                Some("raw") => &*END_RAW,
                Some("comment") if self == Self::Liquid => &*END_COMMENT,
                _ => continue,
            };
            // A raw body is HTML even when it contains template delimiters.
            // Liquid's comment body belongs to Liquid until its closing tag.
            next = closing
                .find_at(source, end)
                .map_or(source.len(), |m| m.start());
            if keyword == Some("comment") {
                emit(end..next);
            }
        }
        (!stop()).then_some(())
    }
}

fn tag_end(
    bytes: &[u8],
    mut at: usize,
    close: u8,
    format: Format,
    stop: &impl Fn() -> bool,
) -> Option<usize> {
    let mut quote = None;
    let mut braces = 0usize;
    let mut line_comment = false;
    while let Some(&ch) = bytes.get(at) {
        if at % 4096 == 0 && stop() {
            return None;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else if ch == b'\\' && format == Format::Jinja {
                at += 1;
            }
        } else if braces == 0 && ch == close && bytes.get(at + 1) == Some(&b'}') {
            return Some(at + 2);
        } else if close != b'#' {
            if line_comment {
                line_comment = ch != b'\n';
            } else if ch == b'#' && format == Format::Liquid {
                line_comment = true;
            } else if matches!(ch, b'\'' | b'"') {
                quote = Some(ch);
            } else if format == Format::Jinja {
                match ch {
                    b'{' => braces += 1,
                    b'}' => braces = braces.saturating_sub(1),
                    _ => {}
                }
            }
        }
        at += 1;
    }
    Some(bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_language_matches_codemirror_at_character_boundaries() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-template-contexts.json"
        ))
        .unwrap();
        for case in cases {
            let doc = case["doc"].as_str().unwrap();
            let file = case["file"].as_str().unwrap();
            let text = Rope::from(doc);
            let format = Format::for_name(file).unwrap();
            let boundaries: Vec<(usize, String)> =
                serde_json::from_value(case["runs"].clone()).unwrap();
            let mut runs = boundaries.iter().peekable();
            let mut expected = "";
            for at in doc.char_indices().map(|(at, _)| at).chain([doc.len()]) {
                if runs.peek().is_some_and(|(start, _)| *start == at) {
                    expected = &runs.next().unwrap().1;
                }
                let [tokens, _] = format.tokens(&text, [at; 2]).unwrap();
                let actual = match (tokens.line, tokens.block) {
                    (Some("#"), None) => "hash",
                    (Some("//"), Some(C_BLOCK)) => "script",
                    (None, Some(C_BLOCK)) => "style",
                    (None, Some(MARKUP_BLOCK)) => "html",
                    (None, None) => "none",
                    _ => panic!("unrecognized comment tokens"),
                };
                assert_eq!(actual, expected, "{file} at byte {at} in {doc:?}");
            }
            assert!(runs.next().is_none());
        }
    }
}
