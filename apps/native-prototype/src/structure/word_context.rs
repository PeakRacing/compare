//! Resolve CodeMirror word punctuation in mixed documents. Keep at most two
//! immutable parse snapshots so alternating between panes reuses the lookup.
use super::{Grammar, Rope, html, parse, php, same_snapshot, template};
use gpui_kit::component::input::RopeExt;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use tree_sitter::Tree;

enum Document {
    Html(Tree, Vec<std::ops::Range<usize>>),
    Php(php::Template),
    Template(template::Template),
}

struct Cached {
    source: Rope,
    grammar: Grammar,
    prefix: Rope,
    document: Document,
}

static CACHE: Mutex<VecDeque<Arc<Cached>>> = Mutex::new(VecDeque::new());

/// Extra word characters from the CodeMirror language associations used by
/// the desktop editor. Alphanumeric characters and underscore are implicit.
pub(crate) fn fixed_for_extension(extension: &str) -> &'static str {
    match extension {
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "jsonld" | "pl" | "pm" => "$",
        "css" => "-",
        "r" => ".",
        "less" => "@-",
        "sass" | "scss" => "$-",
        _ => "",
    }
}

pub(crate) fn is_mixed(extension: &str) -> bool {
    matches!(
        extension,
        "html"
            | "htm"
            | "hbs"
            | "handlebars"
            | "vue"
            | "php"
            | "php3"
            | "php4"
            | "php5"
            | "php7"
            | "phtml"
            | "j2"
            | "jinja"
            | "jinja2"
            | "liquid"
    )
}

fn prefix_end(text: &Rope, at: usize) -> usize {
    let mut end = at
        .saturating_add(4096)
        .next_multiple_of(16 * 1024)
        .min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

fn cached(text: &Rope, grammar: Grammar, end: usize) -> Option<Arc<Cached>> {
    CACHE
        .lock()
        .ok()?
        .iter()
        .find(|item| {
            item.grammar == grammar && item.prefix.len() >= end && same_snapshot(&item.source, text)
        })
        .cloned()
}

pub(crate) fn needs_worker(text: &Rope, name: &str, at: usize) -> bool {
    if at < 16 * 1024 || crate::display_workspace::fast_view_size(text.len(), text.lines_len()) {
        return false;
    }
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    is_mixed(&ext.to_ascii_lowercase())
        && Grammar::for_name(name)
            .is_some_and(|grammar| cached(text, grammar, prefix_end(text, at)).is_none())
}

pub(crate) fn at(
    text: &Rope,
    name: &str,
    at: usize,
    stop: &impl Fn() -> bool,
) -> Option<&'static str> {
    let grammar = Grammar::for_name(name)?;
    let end = prefix_end(text, at);
    let item = match cached(text, grammar, end) {
        Some(item) => item,
        None => {
            let prefix = Rope::from(text.slice(..end));
            let tree = parse(grammar, &prefix, stop)?;
            let document =
                match grammar {
                    Grammar::Html | Grammar::Vue => {
                        let instructions = if grammar == Grammar::Vue {
                            html::processing_instructions(tree.root_node(), &prefix, stop)?
                        } else {
                            Vec::new()
                        };
                        Document::Html(tree, instructions)
                    }
                    Grammar::Php => {
                        Document::Php(php::Template::parse(tree.root_node(), &prefix, stop)?)
                    }
                    Grammar::Jinja | Grammar::Liquid => Document::Template(
                        template::Template::parse(tree.root_node(), &prefix, grammar, stop)?,
                    ),
                    _ => return None,
                };
            if stop() {
                return None;
            }
            let item = Arc::new(Cached {
                source: text.clone(),
                prefix,
                document,
                grammar,
            });
            let mut cache = CACHE.lock().ok()?;
            cache.retain(|old| old.grammar != grammar || !same_snapshot(&old.source, text));
            cache.truncate(1);
            cache.push_front(item.clone());
            item
        }
    };
    let root = match &item.document {
        Document::Html(tree, instructions) => {
            let i = instructions.partition_point(|span| span.end < at);
            if instructions.get(i).is_some_and(|span| span.start < at) {
                return Some("-");
            }
            tree.root_node()
        }
        Document::Php(template) => match template.html_at(at) {
            Some(root) => root,
            None => return Some("$"),
        },
        Document::Template(template) => match template.html_at(at) {
            Some(root) => root,
            None => return Some(""),
        },
    };
    let chars = html::word_chars_at(root, &item.prefix, at, grammar == Grammar::Vue, stop);
    (!stop()).then_some(chars)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_word_boundaries_match_codemirror_at_every_caret() {
        let cases: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/editor-mixed-word-context.json"
        ))
        .unwrap();
        let mut differences = Vec::new();
        for sample in cases.as_array().unwrap() {
            let source = sample["doc"].as_str().unwrap();
            let text = Rope::from(source);
            for (file, spans) in sample["cases"].as_object().unwrap() {
                let spans = spans.as_array().unwrap();
                let mut utf16 = 0;
                let mut span = 0;
                for (byte, ch) in source
                    .char_indices()
                    .chain(std::iter::once((source.len(), '\0')))
                {
                    if span + 1 < spans.len() && spans[span + 1][0].as_u64() == Some(utf16) {
                        span += 1;
                    }
                    let expected = spans[span][1].as_str();
                    let actual = at(&text, file, byte, &|| false);
                    if actual != expected {
                        differences.push(format!(
                            "{file} {utf16} {source:?} {actual:?} expected {expected:?}"
                        ));
                    }
                    utf16 += ch.len_utf16() as u64;
                }
            }
        }
        assert!(differences.is_empty(), "{}", differences.join("\n"));
    }
}
