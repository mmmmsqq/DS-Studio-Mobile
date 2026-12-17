//! UI translations (DS Studio Mobile).
//!
//! The app's own text is English; a language is a table of `English<TAB>translated` lines under `assets/i18n/`
//! (`zh.tsv`). The chosen language's map is installed into egui's translation hook, so any text passed to a widget
//! or painter is translated before it is laid out. The language is a setting (`Settings::language`, the row at the
//! top of SETTINGS): English is the source text itself; another language is added by translating the same keys into
//! `assets/i18n/<id>.tsv` and adding a line to [`LANGUAGES`].

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

/// A language the interface can be in.
pub struct Language {
    /// The id the settings keep (`Settings::language`); the TSV file's name without `.tsv`.
    pub id: &'static str,
    /// The name the language setting lists, in the language's own words (never translated).
    pub name: &'static str,
    /// Its `English<TAB>translated` lines; `None`: the app's text as written (English).
    table: Option<&'static str>,
    /// The table parsed, once.
    map: OnceLock<HashMap<&'static str, &'static str>>,
}

static ENGLISH: Language = Language {
    id: "en",
    name: "English",
    table: None,
    map: OnceLock::new(),
};

static CHINESE: Language = Language {
    id: "zh",
    name: "简体中文",
    table: Some(include_str!("../assets/i18n/zh.tsv")),
    map: OnceLock::new(),
};

/// Every language the app offers. To add one: translate [`zh.tsv`](../assets/i18n/zh.tsv)'s keys into
/// `assets/i18n/<id>.tsv` and add a line here.
pub static LANGUAGES: &[&Language] = &[&ENGLISH, &CHINESE];

/// The language the app starts in before its settings say: Chinese, as it always has.
pub const DEFAULT_LANGUAGE: &str = "zh";

/// The language the interface is in now.
static CURRENT: RwLock<&'static Language> = RwLock::new(&CHINESE);

/// The language with `id`, or `None` when the app has no such language.
pub fn language(id: &str) -> Option<&'static Language> {
    (LANGUAGES.iter()).copied().find(|l| l.id == id)
}

/// Whether `id` names a language the app has.
pub fn has_language(id: &str) -> bool {
    language(id).is_some()
}

/// The language the interface is in now.
pub fn current() -> &'static Language {
    CURRENT.read().map_or(&CHINESE, |l| *l)
}

/// Whether the interface is in language `id`: for the few texts built from parts or by a format the translation
/// table cannot hold (a duration, a date, a notice).
pub fn is(id: &str) -> bool {
    current().id == id
}

/// Switches the interface to the language `id`. `false` (the language stays) when there is no such language.
pub fn set_language(id: &str) -> bool {
    let Some(language) = language(id) else {
        return false;
    };
    match CURRENT.write() {
        Ok(mut current) => {
            *current = language;
            true
        }
        Err(_) => false,
    }
}

/// `s` translated, or `s` itself when the table has it not: for text built with `format!`, which the hook sees as
/// one whole string and cannot match.
pub fn tr(s: &str) -> String {
    eframe::egui::translate::tr(s)
}

/// Runs `f` with the translation off: text drawn inside stays as written. For plugin content — a plugin's name, its
/// panel and parameters, a preset, sample or file name — which is not the app's interface and is never translated.
pub fn untranslated<R>(f: impl FnOnce() -> R) -> R {
    eframe::egui::translate::untranslated(f)
}

/// Parses a language's `English<TAB>translated` lines, skipping blank lines and `#` comments.
fn parse(table: &'static str) -> HashMap<&'static str, &'static str> {
    let mut m = HashMap::new();
    for line in table.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((en, translated)) = line.split_once('\t') {
            m.insert(en, translated);
        }
    }
    m
}

/// The hook egui calls for every string it is about to draw: the current language's table's entry, unless it is
/// English (or the hook is suspended, [`untranslated`]).
fn lookup(s: &str) -> Option<String> {
    let language = current();
    let table = language.table?;
    (language.map.get_or_init(|| parse(table)).get(s)).map(|v| (*v).to_owned())
}

/// Installs the translator. Safe to call more than once.
pub fn init() {
    eframe::egui::translate::set_hook(lookup);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The settings' languages: English (the app's own text) and Chinese (the one table there is). The table is read
    /// directly rather than through `lookup`: the interface language is process-wide, and a test switching it would
    /// race every test drawing beside it.
    #[test]
    fn the_languages_are_english_and_chinese_and_the_chinese_table_translates() {
        assert!(has_language("en") && has_language("zh"));
        assert!(!has_language("xx"));
        let en = language("en").unwrap();
        assert_eq!(en.name, "English");
        assert!(en.table.is_none(), "English is the source text");
        let zh = language("zh").unwrap();
        assert_eq!(zh.name, "简体中文");
        let table = zh.table.expect("the Chinese table");
        let map = zh.map.get_or_init(|| parse(table));
        assert_eq!(map.get("Play").copied(), Some("播放"));
        assert_eq!(map.get("not a table key"), None);
        assert_eq!(current().id, DEFAULT_LANGUAGE, "Chinese, before a setting says otherwise");
    }
}
