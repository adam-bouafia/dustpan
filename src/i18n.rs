//! Translations. The English text is the key; each language is a flat JSON map from English
//! to the translation, built into the binary. Missing entries fall back to English.
//! `{0}`, `{1}` ... in a text are filled by `tr!` in order.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// (code, name in that language, translations). Codes follow the locale names in $LANG.
pub const LANGUAGES: &[(&str, &str, &str)] = &[
    ("cs", "Čeština", include_str!("../i18n/cs.json")),
    ("de", "Deutsch", include_str!("../i18n/de.json")),
    ("es", "Español", include_str!("../i18n/es.json")),
    ("fr", "Français", include_str!("../i18n/fr.json")),
    ("id", "Bahasa Indonesia", include_str!("../i18n/id.json")),
    ("it", "Italiano", include_str!("../i18n/it.json")),
    ("nl", "Nederlands", include_str!("../i18n/nl.json")),
    ("pl", "Polski", include_str!("../i18n/pl.json")),
    ("pt_BR", "Português (Brasil)", include_str!("../i18n/pt_BR.json")),
    ("ru", "Русский", include_str!("../i18n/ru.json")),
    ("sv", "Svenska", include_str!("../i18n/sv.json")),
    ("tr", "Türkçe", include_str!("../i18n/tr.json")),
    ("uk", "Українська", include_str!("../i18n/uk.json")),
    ("ja", "日本語", include_str!("../i18n/ja.json")),
    ("ko", "한국어", include_str!("../i18n/ko.json")),
    ("zh_CN", "简体中文", include_str!("../i18n/zh_CN.json")),
];

const ENGLISH: usize = usize::MAX;
static CURRENT: AtomicUsize = AtomicUsize::new(ENGLISH);
static MAPS: OnceLock<Vec<HashMap<&'static str, &'static str>>> = OnceLock::new();

fn maps() -> &'static [HashMap<&'static str, &'static str>] {
    MAPS.get_or_init(|| {
        LANGUAGES
            .iter()
            .map(|(_, _, json)| {
                let map: HashMap<String, String> = serde_json::from_str(json).unwrap_or_default();
                // Parsed once per run and kept for the whole run, so leaking gives 'static strs.
                map.into_iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (&*k.leak(), &*v.leak())).collect()
            })
            .collect()
    })
}

/// Picks the language: a code from the settings, or "" for the system language.
pub fn set(code: &str) {
    let wanted: Vec<String> = if code.is_empty() { system_languages() } else { vec![code.to_string()] };
    CURRENT.store(pick(&wanted).unwrap_or(ENGLISH), Ordering::Relaxed);
}

/// The active language code, "en" when none matched.
pub fn current() -> &'static str {
    LANGUAGES.get(CURRENT.load(Ordering::Relaxed)).map_or("en", |l| l.0)
}

/// $LANGUAGE (a colon list), then $LC_ALL, $LC_MESSAGES and $LANG, as gettext reads them.
fn system_languages() -> Vec<String> {
    let mut out: Vec<String> = std::env::var("LANGUAGE").unwrap_or_default().split(':').map(str::to_string).collect();
    out.extend(["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| std::env::var(v).ok()));
    out.into_iter().filter(|s| !s.is_empty()).collect()
}

/// "pt_BR.UTF-8@euro" matches pt_BR, then pt; the first wanted language we have wins.
fn pick(wanted: &[String]) -> Option<usize> {
    for w in wanted {
        let base = w.split(['.', '@']).next().unwrap_or("");
        if base == "C" || base == "POSIX" || base.starts_with("en") {
            return None;
        }
        let lang = base.split('_').next().unwrap_or("");
        if let Some(i) =
            LANGUAGES.iter().position(|l| l.0 == base).or_else(|| LANGUAGES.iter().position(|l| l.0.split('_').next() == Some(lang)))
        {
            return Some(i);
        }
    }
    None
}

/// The translation of `text`, or `text` itself.
pub fn t(text: &str) -> &str {
    let i = CURRENT.load(Ordering::Relaxed);
    if i == ENGLISH {
        return text;
    }
    maps().get(i).and_then(|m| m.get(text).copied()).unwrap_or(text)
}

/// Marks a text for translation where `tr!` cannot run (constants); translate it with
/// `tr!(value)` where it is shown.
#[macro_export]
macro_rules! n {
    ($text:literal) => {
        $text
    };
}

/// Translates a text and fills `{0}`, `{1}` ... with the arguments, in order.
#[macro_export]
macro_rules! tr {
    ($text:expr) => { $crate::i18n::t($text) };
    ($text:expr, $($arg:expr),+ $(,)?) => {{
        let mut out = $crate::i18n::t($text).to_string();
        let mut _n = 0usize;
        $(
            out = out.replace(&format!("{{{}}}", _n), &$arg.to_string());
            _n += 1;
        )+
        out
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_translation_parses_and_keeps_its_placeholders() {
        for (code, _, json) in LANGUAGES {
            let map: HashMap<String, String> = serde_json::from_str(json).unwrap_or_else(|e| panic!("{code}.json: {e}"));
            for (en, tx) in &map {
                if tx.is_empty() {
                    continue;
                }
                for n in 0..6 {
                    let p = format!("{{{n}}}");
                    assert_eq!(en.contains(&p), tx.contains(&p), "{code}: {p} in {en:?} -> {tx:?}");
                }
            }
        }
    }

    #[test]
    fn locale_names_are_matched() {
        let w = |s: &str| vec![s.to_string()];
        assert_eq!(pick(&w("fr_FR.UTF-8")).map(|i| LANGUAGES[i].0), Some("fr"));
        assert_eq!(pick(&w("pt_BR.UTF-8")).map(|i| LANGUAGES[i].0), Some("pt_BR"));
        assert_eq!(pick(&w("pt_PT.UTF-8")).map(|i| LANGUAGES[i].0), Some("pt_BR"));
        assert_eq!(pick(&w("zh_CN.UTF-8")).map(|i| LANGUAGES[i].0), Some("zh_CN"));
        assert_eq!(pick(&w("en_US.UTF-8")), None);
        assert_eq!(pick(&w("C.UTF-8")), None);
        assert_eq!(pick(&["xx_YY".into(), "de_AT".into()]).map(|i| LANGUAGES[i].0), Some("de"));
    }

    #[test]
    fn tr_fills_arguments_in_order() {
        assert_eq!(tr!("{0} of {1}", 3, 12), "3 of 12");
    }
}
