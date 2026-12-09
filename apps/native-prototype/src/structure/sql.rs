use super::{Command, Selection, enclosing, token_motion};
use tree_sitter::{Language, Node};
use tree_sitter_language::LanguageFn;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Dialect {
    Standard,
    Cassandra,
    PlSql,
}

impl Dialect {
    pub(super) fn language(self) -> Language {
        unsafe extern "C" {
            fn tree_sitter_ccmp_sql() -> *const ();
            fn tree_sitter_ccmp_cql() -> *const ();
            fn tree_sitter_ccmp_pls() -> *const ();
        }
        // Each entry is the language function from the generated SQL parser.
        unsafe {
            LanguageFn::from_raw(match self {
                Self::Standard => tree_sitter_ccmp_sql,
                Self::Cassandra => tree_sitter_ccmp_cql,
                Self::PlSql => tree_sitter_ccmp_pls,
            })
            .into()
        }
    }
}

pub(super) fn step(
    root: Node<'_>,
    length: usize,
    selection: Selection,
    command: Command,
    stop: &impl Fn() -> bool,
) -> Selection {
    if command == Command::Parent {
        return enclosing(root, &selection.range(), stop)
            .map(Selection::forward)
            .unwrap_or(selection);
    }
    // SQL mode walks into the next token, including the individual brackets.
    // Its delimiters have no language-level bracket matching annotation.
    token_motion(
        root,
        selection,
        command,
        stop,
        |_| true,
        |_, _| None,
        |node| {
            if node == root {
                0..length
            } else {
                node.byte_range()
            }
        },
    )
}
