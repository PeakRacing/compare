//! Localize application text at its call site; file names and command output remain verbatim.

use ccmp_config::native::NativeLanguage;

#[cfg(test)]
thread_local! {
    // GPUI tests run separate application contexts on parallel test threads.
    static CHINESE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(not(test))]
static CHINESE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn is_chinese() -> bool {
    #[cfg(test)]
    {
        CHINESE.get()
    }
    #[cfg(not(test))]
    {
        CHINESE.load(std::sync::atomic::Ordering::Relaxed)
    }
}

pub(crate) fn set_language(preference: NativeLanguage) {
    let chinese = match preference {
        NativeLanguage::System => system_chinese(),
        NativeLanguage::English => false,
        NativeLanguage::Chinese => true,
    };
    #[cfg(test)]
    CHINESE.set(chinese);
    #[cfg(not(test))]
    {
        CHINESE.store(chinese, std::sync::atomic::Ordering::Relaxed);
        gpui_kit::component::set_locale(if chinese { "zh-CN" } else { "en" });
    }
}

fn preferred_language<'a>(languages: impl IntoIterator<Item = &'a str>) -> bool {
    for language in languages {
        let primary = language
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or_default();
        if primary.eq_ignore_ascii_case("zh") {
            return true;
        }
        if primary.eq_ignore_ascii_case("en") {
            return false;
        }
    }
    false
}

#[cfg(windows)]
fn system_chinese() -> bool {
    use std::ptr::null_mut;
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let mut count = 0;
    let mut len = 0;
    // With a null buffer, Windows returns the character count for the list.
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, null_mut(), &mut len) }
        == 0
        || !(2..=64 * 1024).contains(&len)
    {
        return false;
    }
    let mut list = vec![0u16; len as usize];
    if unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, list.as_mut_ptr(), &mut len)
    } == 0
    {
        return false;
    }
    let list = String::from_utf16_lossy(&list);
    preferred_language(list.split('\0').take(count as usize))
}

#[cfg(not(windows))]
fn system_chinese() -> bool {
    let languages = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .map(|name| std::env::var(name).unwrap_or_default());
    preferred_language(languages.iter().flat_map(|value| value.split(':')))
}

macro_rules! tr {
    ($zh:literal, $en:literal $(,)?) => {
        if $crate::i18n::is_chinese() { $zh } else { $en }
    };
}

// Keep both templates as call-site literals so Rust checks their arguments,
// including captured identifiers, during compilation.
macro_rules! trf {
    ($zh:literal, $en:literal $(, $($arg:tt)*)?) => {
        if $crate::i18n::is_chinese() {
            format!($zh $(, $($arg)*)?)
        } else {
            format!($en $(, $($arg)*)?)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_selection_uses_the_first_supported_language() {
        assert!(preferred_language(["ja-JP", "zh-Hans-CN", "en-US"]));
        assert!(preferred_language(["zh_CN.UTF-8"]));
        assert!(!preferred_language(["en-GB", "zh-CN"]));
        assert!(!preferred_language(["de-DE", "ja-JP", "C"]));
    }
}
