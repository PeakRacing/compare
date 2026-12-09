//! Toggle comments with the markers of the current source language.

use std::ops::Range;

use ccmp_service::{LineEndingEdit, Utf8Edit};
use gpui_kit::component::input::{Rope, RopeExt};

use super::line_commands::{LineEdit, Lines};
mod templates;

#[derive(Clone, Copy, Default)]
struct Tokens {
    line: Option<&'static str>,
    block: Option<(&'static str, &'static str)>,
}

const C_BLOCK: (&str, &str) = ("/*", "*/");
const MARKUP_BLOCK: (&str, &str) = ("<!--", "-->");
const ML_BLOCK: (&str, &str) = ("(*", "*)");
const C_LIKE: Tokens = Tokens {
    line: Some("//"),
    block: Some(C_BLOCK),
};

fn tokens(name: &str) -> Tokens {
    let name = name.to_ascii_lowercase();
    match name.as_str() {
        "dockerfile" | "gemfile" | "rakefile" => {
            return Tokens {
                line: Some("#"),
                block: None,
            };
        }
        "jenkinsfile" => return C_LIKE,
        "extensions.conf" => {
            return Tokens {
                line: Some(";"),
                block: Some((";--", "--;")),
            };
        }
        _ => {}
    }
    let Some(extension) =
        super::syntax::language_alias(&name).or_else(|| name.rsplit_once('.').map(|(_, ext)| ext))
    else {
        return Tokens::default();
    };
    let (line, block) = match extension {
        "c" | "h" | "ino" | "cpp" | "c++" | "cc" | "cxx" | "hpp" | "h++" | "hh" | "hxx" | "cs"
        | "d" | "dart" | "gradle" | "groovy" | "hx" | "java" | "js" | "jsx" | "mjs" | "cjs"
        | "kt" | "kts" | "less" | "go" | "mm" | "mo" | "nut" | "rs" | "sass" | "scss" | "scala"
        | "styl" | "swift" | "ts" | "tsx" | "mts" | "cts" | "ttcn" | "ttcn3" | "ttcnpp" | "v"
        | "sv" | "svh" | "ys" => return C_LIKE,
        "ps1" | "psd1" | "psm1" => (Some("#"), Some(("<#", "#>"))),
        "s" | "nsh" | "nsi" | "mscgen" | "mscin" | "msc" | "xu" | "msgenny" => {
            (Some("#"), Some(C_BLOCK))
        }
        "bzl" | "bash" | "cfg" | "coffee" | "cr" | "hxml" | "ksh" | "pl" | "pm" | "py" | "pyw"
        | "pyx" | "pxd" | "pxi" | "r" | "rb" | "rq" | "sh" | "sparql" | "tcl" | "toml" | "ttl"
        | "yaml" | "yml" => (Some("#"), None),
        "cql" | "sql" | "pls" => (Some("--"), Some(C_BLOCK)),
        "asn" | "asn1" | "e" | "elm" | "vhd" | "vhdl" => (Some("--"), None),
        "hs" => (Some("--"), Some(("{-", "-}"))),
        "lua" => (Some("--"), Some(("--[[", "]]--"))),
        "cl" | "lisp" | "el" => (Some(";;"), Some(("#|", "|#"))),
        "clj" | "cljc" | "cljx" | "cljs" | "edn" | "scm" | "ss" => (Some(";;"), None),
        "wat" | "wast" => (Some(";;"), Some(("(;", ";)"))),
        "erl" | "tex" | "ltx" | "text" => (Some("%"), None),
        "oz" => (Some("%"), Some(C_BLOCK)),
        "factor" => (Some("!"), None),
        "q" => (Some("/"), None),
        "vb" => (Some("'"), None),
        "vtl" => (Some("##"), Some(("#*", "*#"))),
        "fs" | "sml" | "fun" | "smackspec" => (Some("//"), Some(ML_BLOCK)),
        "ml" | "mli" | "mll" | "mly" | "p" | "pas" | "m" | "nb" | "wl" | "wls" => {
            (None, Some(ML_BLOCK))
        }
        "css" | "gss" | "dylan" | "dyl" | "intr" | "sas" => (None, Some(C_BLOCK)),
        "html" | "htm" | "hbs" | "handlebars" | "vue" | "xml" | "xsl" | "xsd" | "svg" | "md"
        | "markdown" | "mkd" | "php" | "j2" | "jinja" | "jinja2" | "liquid" => {
            (None, Some(MARKUP_BLOCK))
        }
        "xy" | "xquery" | "xq" | "xqm" | "xqy" => (None, Some(("(:", ":)"))),
        "jl" => (Some("#"), Some(("#=", "=#"))),
        _ => (None, None),
    };
    Tokens { line, block }
}

pub(super) fn uses_embedded_language(name: &str) -> bool {
    templates::Format::for_name(name).is_some()
        || matches!(super::syntax::language_alias(name), Some("html" | "php"))
        || name.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")
        })
}

pub(super) fn toggle(
    text: &Rope,
    name: &str,
    selection: Range<usize>,
    block_only: bool,
) -> Option<LineEdit> {
    let lines = Lines::at(text, &selection);
    let base = tokens(name);
    if !block_only && let Some(token) = base.line {
        return toggle_lines(text, &lines, selection, token);
    }
    let (offsets, range) = if block_only {
        ([selection.start; 2], selection.clone())
    } else {
        let first = text.slice_line(lines.first);
        let from =
            (lines.start + indentation(first.chars()).0).min(text.line_end_offset(lines.first));
        ([lines.start, from], from..lines.end)
    };
    let [line_tokens, block_tokens] = if let Some(format) = templates::Format::for_name(name) {
        format.tokens(text, offsets)?
    } else if uses_embedded_language(name) {
        use super::syntax::EmbeddedWebLanguage::*;
        let mut languages = super::syntax::embedded_web_languages(name, text, offsets).ok()?;
        // Syntect may leave indentation before the first JavaScript or CSS
        // token in the outer HTML scope. A PHP opening tag itself, on the
        // other hand, starts a new language at the tag.
        if languages[0].is_none() && matches!(languages[1], Some(Script | Style)) {
            languages[0] = languages[1];
        }
        languages.map(|language| match language {
            Some(Script | Php) => C_LIKE,
            Some(Style) => Tokens {
                line: None,
                block: Some(C_BLOCK),
            },
            None => base,
        })
    } else {
        [base; 2]
    };
    if !block_only {
        if let Some(token) = line_tokens.line {
            return toggle_lines(text, &lines, selection, token);
        }
        line_tokens.block?;
    }
    toggle_block(text, range, selection, block_tokens.block?)
}

fn comment_space(ch: char) -> bool {
    ch == '\u{feff}' || (ch.is_whitespace() && ch != '\u{85}')
}

#[cfg(test)]
#[test]
fn file_associations_match_both_codemirror_commands() {
    let groups: Vec<serde_json::Value> = serde_json::from_str(include_str!(
        "../../../tests/fixtures/editor-language-defaults.json"
    ))
    .unwrap();
    let source = "abc\ndef";
    let text = Rope::from(source);
    for group in groups {
        for file in group["files"].as_array().unwrap() {
            let name = file.as_str().unwrap();
            for (block, key) in [(false, "line"), (true, "block")] {
                let mut actual = source.to_owned();
                if let Some(plan) = toggle(&text, name, 0..3, block) {
                    actual.replace_range(plan.edit.from..plan.edit.to, &plan.edit.insert);
                }
                assert_eq!(actual, group[key].as_str().unwrap(), "{name}: {key}");
            }
        }
    }
}

// All ECMAScript whitespace characters occupy one UTF-16 code unit.
fn indentation(chars: impl Iterator<Item = char>) -> (usize, usize) {
    chars
        .take_while(|&ch| comment_space(ch))
        .fold((0, 0), |(bytes, units), ch| {
            (bytes + ch.len_utf8(), units + 1)
        })
}

fn toggle_lines(
    text: &Rope,
    lines: &Lines,
    selection: Range<usize>,
    token: &str,
) -> Option<LineEdit> {
    let single = lines.first == lines.last;
    let mut min_indent = usize::MAX;
    let mut rows = Vec::new();
    let mut offset = lines.start;
    let mut add = false;
    for line in text
        .lines_at(lines.first, editor_rope::LineType::LF)
        .take(lines.last - lines.first + 1)
    {
        let has_newline = line
            .len()
            .checked_sub(1)
            .is_some_and(|last| line.is_char_boundary(last) && line.char(last) == '\n');
        let body_len = line.len() - usize::from(has_newline);
        let body = line.slice(..body_len);
        let (indent, units) = indentation(body.chars());
        if single || indent < body_len {
            min_indent = min_indent.min(units);
            let after = line.slice(indent..body_len);
            let removal = if starts_with(after.chars(), token) {
                let mut end = indent + token.len();
                if end < body_len && line.char(end) == ' ' {
                    end += 1;
                }
                Some(offset + indent..offset + end)
            } else {
                add = true;
                None
            };
            rows.push((offset, indent == units, removal));
        }
        offset += line.len();
    }
    let mut replacements = Vec::with_capacity(rows.len());
    let prefix;
    if add {
        prefix = format!("{token} ");
        replacements.extend(rows.into_iter().map(|(start, ascii, _)| {
            let at = if ascii {
                start + min_indent
            } else {
                text.utf16_to_byte_idx(text.byte_to_utf16_idx(start) + min_indent)
            };
            (at..at, prefix.as_str())
        }));
    } else {
        replacements.extend(
            rows.into_iter()
                .filter_map(|(_, _, range)| range.map(|range| (range, ""))),
        );
    }
    pack(text, selection, &replacements, add)
}

fn starts_with(mut chars: impl Iterator<Item = char>, pattern: &str) -> bool {
    pattern.chars().all(|ch| chars.next() == Some(ch))
}

fn block_edges(
    text: &Rope,
    range: &Range<usize>,
    open: &str,
    close: &str,
) -> Option<[Range<usize>; 2]> {
    // Markers may surround the selection, or be included inside it. Limit the
    // whitespace search so a selection far away cannot remove a comment.
    const MARGIN: usize = 50;
    let leading = text.chars_at(range.start).reversed().take(MARGIN);
    let trailing = text.chars_at(range.end).take(MARGIN);
    let (before, before_units) = indentation(leading);
    let (after, after_units) = indentation(trailing);
    let outer_open = range.start - before;
    let outer_close = range.end + after;
    let matches_at = |at: usize, token: &str| {
        at <= text.len() && text.is_char_boundary(at) && starts_with(text.chars_at(at), token)
    };
    let margin = |ch: Option<char>| ch.filter(|&ch| comment_space(ch)).map_or(0, char::len_utf8);
    let first_space = |at| margin(text.chars_at(at).next());
    let last_space = |at| margin(text.chars_at(at).reversed().next());
    if let Some(begin) = outer_open.checked_sub(open.len())
        && before_units + open.len() <= MARGIN
        && after_units + close.len() <= MARGIN
        && matches_at(begin, open)
        && matches_at(outer_close, close)
    {
        let left_end = outer_open
            + if before > 0 {
                first_space(outer_open)
            } else {
                0
            };
        let right_start = outer_close
            - if after > 0 {
                last_space(outer_close)
            } else {
                0
            };
        return Some([begin..left_end, right_start..outer_close + close.len()]);
    }
    let selected = text.slice(range.clone());
    let units = selected.len_utf16();
    let limit = if units <= 2 * MARGIN { units } else { MARGIN };
    let (left_space, left_units) = indentation(selected.chars().take(limit));
    let (right_space, right_units) =
        indentation(selected.chars_at(selected.len()).reversed().take(limit));
    if left_units + open.len() > limit || right_units + close.len() > limit {
        return None;
    }
    let left = range.start + left_space;
    let right = range.end - right_space;
    let close_at = right.checked_sub(close.len())?;
    let open_end = left + open.len();
    if open_end > close_at || !matches_at(left, open) || !matches_at(close_at, close) {
        return None;
    }
    let left_end = open_end
        + if open_end < close_at && left_units + open.len() < limit {
            first_space(open_end)
        } else {
            0
        };
    let right_start = close_at
        - if left_end < close_at && right_units + close.len() < limit {
            last_space(close_at)
        } else {
            0
        };
    Some([left..left_end, right_start..right])
}

fn toggle_block(
    text: &Rope,
    range: Range<usize>,
    selection: Range<usize>,
    (open, close): (&str, &str),
) -> Option<LineEdit> {
    if let Some([left, right]) = block_edges(text, &range, open, close) {
        let gap_start = text.offset_to_point(left.end).row;
        let gap_end = text.offset_to_point(right.start).row;
        let removes_newline = text.offset_to_point(left.start).row != gap_start
            || gap_end != text.offset_to_point(right.end).row;
        let mut plan = pack(text, selection, &[(left, ""), (right, "")], false)?;
        if removes_newline {
            plan.endings = Some(LineEndingEdit::Copy {
                source: gap_start..gap_end,
                insert_at: 0,
            });
        }
        return Some(plan);
    }
    let left = format!("{open} ");
    let right = format!(" {close}");
    let empty = (range.is_empty() && selection.is_empty()).then_some(range.start + left.len());
    let mut plan = pack(
        text,
        selection,
        &[
            (range.start..range.start, &left),
            (range.end..range.end, &right),
        ],
        false,
    )?;
    if let Some(at) = empty {
        plan.selection = at..at;
    }
    Some(plan)
}

/// GPUI's public replacement takes one range. Pack the changed markers and
/// the original gaps into one edit so undo never stops between markers.
fn pack(
    text: &Rope,
    selection: Range<usize>,
    edits: &[(Range<usize>, &str)],
    after_cursor: bool,
) -> Option<LineEdit> {
    let from = edits.first()?.0.start;
    let to = edits.last()?.0.end;
    let mut value = String::with_capacity(to - from);
    let mut end = from;
    for (range, replacement) in edits {
        value.extend(text.slice(end..range.start).chunks());
        value.push_str(replacement);
        end = range.end;
    }
    let map = |offset: usize, after: bool| {
        let mut old_end = 0;
        let mut new_end = 0;
        for (range, replacement) in edits {
            if offset < range.start || (offset == range.start && !after) {
                break;
            }
            new_end += range.start - old_end;
            if offset < range.end {
                return new_end
                    + if after && offset > range.start {
                        replacement.len()
                    } else {
                        0
                    };
            }
            new_end += replacement.len();
            old_end = range.end;
        }
        new_end + (offset - old_end)
    };
    let start = map(selection.start, !selection.is_empty() || after_cursor);
    let end = map(selection.end, selection.is_empty() && after_cursor).max(start);
    Some(LineEdit {
        edit: Utf8Edit {
            from,
            to,
            insert: value,
        },
        selection: start..end,
        endings: None,
    })
}
