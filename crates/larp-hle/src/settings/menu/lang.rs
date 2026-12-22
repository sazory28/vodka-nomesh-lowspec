//! The menu's words. Each language is a file of `key = text` lines beside
//! this one. The launcher names its own language in `LARP_OVERLAY_LANG`;
//! without it the menu speaks the one Windows is shown in. A text missing
//! from a language is given in English.

use std::collections::HashMap;
use std::sync::OnceLock;

const FILES: [(&str, &str); 13] = [
    ("en", include_str!("lang/en.txt")),
    ("es", include_str!("lang/es.txt")),
    ("pt-BR", include_str!("lang/pt-BR.txt")),
    ("fr", include_str!("lang/fr.txt")),
    ("de", include_str!("lang/de.txt")),
    ("it", include_str!("lang/it.txt")),
    ("pl", include_str!("lang/pl.txt")),
    ("tr", include_str!("lang/tr.txt")),
    ("ru", include_str!("lang/ru.txt")),
    ("ar", include_str!("lang/ar.txt")),
    ("ko", include_str!("lang/ko.txt")),
    ("zh-CN", include_str!("lang/zh-CN.txt")),
    ("zh-TW", include_str!("lang/zh-TW.txt")),
];

type Words = HashMap<&'static str, &'static str>;

fn words(text: &'static str) -> Words {
    text.lines().filter_map(|l| l.split_once(" = ")).map(|(k, v)| (k.trim(), v.trim())).collect()
}

/// The language of [`FILES`] for a locale's name (`es-MX`, `zh-Hant-TW`).
fn language(locale: &str) -> Option<&'static str> {
    let locale = locale.trim().replace('_', "-").to_ascii_lowercase();
    let mut parts = locale.split('-');
    let name = match parts.next()? {
        "zh" if parts.any(|p| matches!(p, "tw" | "hk" | "mo" | "hant")) => "zh-TW",
        "zh" => "zh-CN",
        "pt" => "pt-BR",
        name => name,
    };
    FILES.iter().map(|f| f.0).find(|f| *f == name)
}

fn windows_locale() -> Option<String> {
    use windows_sys::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
    let mut name = [0u16; 85];
    // SAFETY: the buffer and its length; the default sort order is zero.
    let n = unsafe { LCIDToLocaleName(u32::from(GetUserDefaultUILanguage()), name.as_mut_ptr(), name.len() as i32, 0) };
    (n > 1).then(|| String::from_utf16_lossy(&name[..n as usize - 1]))
}

fn chosen() -> &'static str {
    static CHOSEN: OnceLock<&'static str> = OnceLock::new();
    CHOSEN.get_or_init(|| {
        std::env::var("LARP_OVERLAY_LANG")
            .ok()
            .and_then(|l| language(&l))
            .or_else(|| windows_locale().and_then(|l| language(&l)))
            .unwrap_or("en")
    })
}

pub(super) fn rtl() -> bool {
    chosen() == "ar"
}

/// The text of `key`, if any language has it.
pub(super) fn get(key: &str) -> Option<&'static str> {
    static WORDS: OnceLock<(Words, Words)> = OnceLock::new();
    let (own, english) = WORDS.get_or_init(|| {
        let of = |name| words(FILES.iter().find(|f| f.0 == name).map_or("", |f| f.1));
        (of(chosen()), of("en"))
    });
    own.get(key).or_else(|| english.get(key)).copied()
}

pub(super) fn tr(key: &str) -> &'static str {
    let text = get(key);
    debug_assert!(text.is_some(), "no text for {key}");
    text.unwrap_or("")
}

/// The text of `key` with `value` in its place.
pub(super) fn with(key: &str, value: &str) -> String {
    tr(key).replace("{}", value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_text_with_its_place_for_a_value() {
        let english = words(FILES[0].1);
        assert!(english.len() > 200);
        for (name, text) in FILES {
            let own = words(text);
            assert_eq!(text.lines().filter(|l| !l.trim().is_empty()).count(), own.len(), "{name}: a line twice or broken");
            for (key, en) in &english {
                let text = own.get(key).unwrap_or_else(|| panic!("{name}: no {key}"));
                assert!(!text.is_empty(), "{name}: {key}");
                assert_eq!(text.contains("{}"), en.contains("{}"), "{name}: {key}");
            }
            assert_eq!(own.len(), english.len(), "{name}");
        }
    }

    #[test]
    fn locales_find_their_language() {
        for (locale, want) in [
            ("es-MX", Some("es")),
            ("pt-PT", Some("pt-BR")),
            ("zh-Hant-HK", Some("zh-TW")),
            ("zh-CN", Some("zh-CN")),
            ("en_US", Some("en")),
            ("auto", None),
            ("nl-NL", None),
        ] {
            assert_eq!(language(locale), want, "{locale}");
        }
    }
}
