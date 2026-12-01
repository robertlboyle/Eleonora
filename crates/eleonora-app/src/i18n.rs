//! The window's language.
//!
//! Each language is one file, `ui/languages/<code>.json`: `{ "code", "name" (in the language
//! itself), "english_name", "strings": { English text: its translation } }`. The files are built
//! into the program (`build.rs`); the menus are made from them here, and every page of the window
//! gets the chosen table and this computer's date style before its own scripts run (`script`,
//! read by `ui/l10n.js`). Text a file doesn't have stays English. `scripts/i18n_check.py` lists
//! what each file still lacks.
//!
//! The choice is this computer's own (`language.txt` in Eleonora's folder, never synced): a
//! language's code, or nothing for "as the computer's language", which takes the first of the
//! computer's display languages that has a file, else English.

use std::collections::HashMap;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

mod files {
    include!(concat!(env!("OUT_DIR"), "/languages.rs"));
}

#[derive(Deserialize)]
struct File {
    code: String,
    name: String,
    #[serde(default)]
    english_name: String,
    #[serde(default)]
    strings: HashMap<String, String>,
}

/// A language Eleonora can show.
#[derive(Serialize, Clone, Debug)]
pub struct Language {
    pub code: String,
    /// Its name in itself ("Deutsch").
    pub name: String,
    /// Its name in English ("German").
    pub english_name: String,
    /// How many of its texts are translated.
    pub strings: usize,
}

/// Every language with a file, English first.
pub fn languages() -> Vec<Language> {
    let mut out = vec![Language { code: "en".into(), name: "English".into(), english_name: "English".into(), strings: 0 }];
    for (code, text) in files::FILES {
        match serde_json::from_str::<File>(text) {
            Ok(f) => out.push(Language { code: f.code, name: f.name, english_name: f.english_name, strings: f.strings.len() }),
            Err(e) => eprintln!("languages/{code}.json can't be read: {e}"),
        }
    }
    out
}

fn table_of(code: &str) -> Option<HashMap<String, String>> {
    files::FILES.iter().find(|(c, _)| *c == code).and_then(|(_, text)| serde_json::from_str::<File>(text).ok()).map(|f| f.strings)
}

fn choice_file() -> Option<std::path::PathBuf> {
    eleonora_core::library::app_data_dir().map(|d| d.join("language.txt"))
}

/// The language chosen in Settings ("" = as the computer's).
pub fn chosen() -> String {
    choice_file().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// The language in use: the one chosen when it has a file, else the first of the computer's
/// display languages that has one (Norwegian Bokmål, Nynorsk and plain "no" all take "nb"), else
/// English.
pub fn active() -> String {
    let have: Vec<String> = languages().into_iter().map(|l| l.code).collect();
    let chosen = chosen();
    if !chosen.is_empty() && have.contains(&chosen) {
        return chosen;
    }
    for tag in eleonora_core::locale::ui_languages() {
        let tag = tag.to_lowercase();
        let primary = tag.split('-').next().unwrap_or("").to_string();
        let primary = if matches!(primary.as_str(), "no" | "nn") { "nb".to_string() } else { primary };
        // ("zh" is Simplified Chinese: a computer in Traditional Chinese, as Taiwan, Hong Kong, and
        // Macau write, isn't given it)
        if primary == "zh" && ["hant", "tw", "hk", "mo"].iter().any(|t| tag.split('-').skip(1).any(|p| p == *t)) {
            continue;
        }
        // (a file for the tag itself, "pt-br", before the language, "pt")
        if have.contains(&tag) {
            return tag;
        }
        if have.contains(&primary) {
            return primary;
        }
    }
    "en".into()
}

static ACTIVE: RwLock<String> = RwLock::new(String::new());

/// The table put in effect for the menus and the core's words (at start, and when the choice
/// changes).
pub fn load() -> String {
    eleonora_core::locale::set_clock(match clock().as_str() {
        "12" => Some(true),
        "24" => Some(false),
        _ => None,
    });
    eleonora_core::locale::set_date_pattern(Some(date_format()).filter(|d| !d.is_empty()));
    let code = active();
    eleonora_core::locale::set_strings(if code == "en" { None } else { table_of(&code) });
    if let Ok(mut a) = ACTIVE.write() {
        *a = code.clone();
    }
    code
}

/// Keeps a new choice ("" = as the computer's); the language now in use.
pub fn choose(code: &str) -> std::io::Result<String> {
    if let Some(p) = choice_file() {
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(p, code.trim())?;
    }
    Ok(load())
}

fn clock_file() -> Option<std::path::PathBuf> {
    eleonora_core::library::app_data_dir().map(|d| d.join("clock.txt"))
}

/// The clock chosen in Settings: "" as the computer is set, "12", or "24" (this computer's own).
pub fn clock() -> String {
    clock_file().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.trim().to_string()).filter(|s| s == "12" || s == "24").unwrap_or_default()
}

fn date_file() -> Option<std::path::PathBuf> {
    eleonora_core::library::app_data_dir().map(|d| d.join("date-format.txt"))
}

/// The date format chosen in Settings ("" = the computer's own), this computer's own.
pub fn date_format() -> String {
    date_file().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| s.trim().to_string()).filter(|s| eleonora_core::locale::DATE_PATTERNS.contains(&s.as_str())).unwrap_or_default()
}

/// Keeps the date format chosen and puts it in effect.
pub fn choose_date_format(pattern: &str) -> std::io::Result<()> {
    if let Some(p) = date_file() {
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(p, pattern.trim())?;
    }
    load();
    Ok(())
}

/// Keeps the clock chosen ("", "12", "24") and puts it in effect.
pub fn choose_clock(clock: &str) -> std::io::Result<()> {
    if let Some(p) = clock_file() {
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(p, clock.trim())?;
    }
    load();
    Ok(())
}

static STARTED: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The language the program started in (its pages' text shown before a change stays in it until
/// the program starts again).
pub fn started() -> String {
    STARTED.get().cloned().unwrap_or_else(|| ACTIVE.read().map(|a| a.clone()).unwrap_or_default())
}

/// A menu's text in the language in use: the text as it is, else without its key letter
/// ("&File" = "File"; the translation given a key letter of its own at its start).
pub fn tr(text: &str) -> String {
    let direct = eleonora_core::locale::tr(text);
    if direct != text {
        return direct;
    }
    // ("Delete\tCtrl+D": the words before a tab; a real ampersand is "&&", looked up as "&")
    let (words, keys) = match text.split_once('\t') {
        Some((w, k)) => (w, Some(k)),
        None => (text, None),
    };
    let key_letter = words.replace("&&", "").contains('&');
    let plain = words.replace("&&", "\u{0}").replace('&', "").replace('\u{0}', "&");
    let t = eleonora_core::locale::tr(&plain);
    if t == plain {
        return text.to_string();
    }
    let mut out = t.replace('&', "&&");
    if key_letter {
        out.insert(0, '&');
    }
    if let Some(k) = keys {
        out.push('\t');
        out.push_str(k);
    }
    out
}

/// Run first in every page of the window (an initialization script): the language's table and
/// this computer's date style, as `window.ELEONORA_L10N` for `ui/l10n.js`.
pub fn script() -> String {
    let code = STARTED.get_or_init(|| { let a = ACTIVE.read().map(|a| a.clone()).unwrap_or_default(); if a.is_empty() { load() } else { a } }).clone();
    format!("window.ELEONORA_L10N = {};", data(&code))
}

/// A language's table and this computer's date style, as `l10n.js` takes them.
pub fn data(code: &str) -> serde_json::Value {
    let strings = if code == "en" { HashMap::new() } else { table_of(code).unwrap_or_default() };
    serde_json::json!({ "code": code, "strings": strings, "style": eleonora_core::locale::date_style() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_file_reads_and_names_itself() {
        for (code, text) in files::FILES {
            let f: File = serde_json::from_str(text).unwrap_or_else(|e| panic!("languages/{code}.json: {e}"));
            assert_eq!(&f.code, code, "languages/{code}.json says it is {}", f.code);
            assert!(!f.name.is_empty() && !f.english_name.is_empty(), "languages/{code}.json needs its names");
            for (en, there) in &f.strings {
                assert!(!there.trim().is_empty(), "languages/{code}.json: {en:?} has an empty translation");
                // (a placeholder kept: {0}, {n}…)
                for part in en.split('{').skip(1) {
                    if let Some(name) = part.split('}').next().filter(|n| n.len() < 12 && !n.contains(' ')) {
                        assert!(there.contains(&format!("{{{name}}}")), "languages/{code}.json: {en:?} lost {{{name}}}");
                    }
                }
            }
        }
    }

    #[test]
    fn menu_text_keeps_a_key_letter() {
        eleonora_core::locale::set_strings(Some(HashMap::from([("File".to_string(), "Datei".to_string()), ("Delete".to_string(), "Löschen".to_string())])));
        assert_eq!(tr("&File"), "&Datei");
        assert_eq!(tr("Delete\tCtrl+D"), "Löschen\tCtrl+D");
        assert_eq!(tr("Unknown"), "Unknown");
        eleonora_core::locale::set_strings(Some(HashMap::from([("Rules & Alerts".to_string(), "Regeln & Hinweise".to_string())])));
        assert_eq!(tr("&Rules && Alerts"), "&Regeln && Hinweise");
        eleonora_core::locale::set_strings(None);
    }
}
