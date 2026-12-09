use std::borrow::Cow;

/// Strip a verbatim Windows prefix only when the resulting path preserves every name.
/// Other namespaces and names reinterpreted by Win32 must keep their original path.
pub fn ordinary_windows_path(verbatim: &str) -> Option<Cow<'_, str>> {
    let tail = verbatim.strip_prefix(r"\\?\")?;
    let bytes = tail.as_bytes();
    if bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1..3) == Some(b":\\")
        && tail[3..].split('\\').all(ordinary_component)
    {
        return Some(Cow::Borrowed(tail));
    }
    if let Some(unc) = tail.strip_prefix(r"UNC\")
        && unc.split('\\').all(ordinary_component)
    {
        return Some(Cow::Owned(format!(r"\\{unc}")));
    }
    None
}

fn ordinary_component(name: &str) -> bool {
    if name.ends_with(['.', ' ']) || name.bytes().any(|b| b < 32 || b"<>:\"/|?*".contains(&b)) {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end_matches(' ');
    // A DOS device name cannot have a long stem.
    if stem.len() > 7 {
        return true;
    }
    let upper = stem.to_ascii_uppercase();
    !matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$"
    ) && !["COM", "LPT"].iter().any(|prefix| {
        upper.strip_prefix(prefix).is_some_and(|n| {
            matches!(
                n,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    })
}
