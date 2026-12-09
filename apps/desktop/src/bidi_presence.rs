//! Track one directional character in the committed UTF-8 document. Ordinary
//! edits translate its offset without rescanning unchanged text.
use ccmp_service::Utf8Edit;
use gpui_kit::component::input::Rope;

pub(super) fn first(text: &str) -> Option<usize> {
    use unicode_bidi::BidiClass::*;
    if text.is_ascii() {
        return None;
    }
    text.char_indices().find_map(|(byte, ch)| {
        (!ch.is_ascii()
            && matches!(
                unicode_bidi::bidi_class(ch),
                R | AL | RLE | RLO | LRE | LRO | PDF | LRI | RLI | FSI | PDI | AN
            ))
        .then_some(byte)
    })
}

pub(super) fn in_rope(text: &Rope) -> Option<usize> {
    let mut base = 0;
    for chunk in text.chunks() {
        if let Some(at) = first(chunk) {
            return Some(base + at);
        }
        base += chunk.len();
    }
    None
}

pub(super) fn update(mut at: Option<usize>, edits: &[Utf8Edit], after: &Rope) -> Option<usize> {
    let mut lost = false;
    for edit in edits {
        at = match at {
            Some(byte) if byte < edit.from => Some(byte),
            Some(byte) if byte >= edit.to => Some(edit.from + edit.insert.len() + (byte - edit.to)),
            previous => {
                lost |= previous.is_some();
                first(&edit.insert).map(|i| edit.from + i)
            }
        };
    }
    if lost && at.is_none() {
        in_rope(after)
    } else {
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bidi_presence_follows_event_order_and_relocates_removed_witness() {
        let edit = |from, to, insert: &str| Utf8Edit {
            from,
            to,
            insert: insert.into(),
        };
        let original = "aאaب";
        let moved = update(
            first(original),
            &[edit(0, 1, "甲"), edit(3, 5, "")],
            &Rope::from("甲aب"),
        );
        assert_eq!(moved, Some(4));
        assert_eq!(update(moved, &[edit(4, 6, "z")], &Rope::from("甲az")), None);
        let events = [edit(0, 0, "א"), edit(0, 2, "plain"), edit(5, 5, "\u{2067}")];
        assert_eq!(update(None, &events, &Rope::from("plain\u{2067}")), Some(5));
    }
}
