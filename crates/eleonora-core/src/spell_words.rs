//! Your own spelling dictionary. Two lists, kept in the library as setting `spell-words` (so
//! they go to your other computers with the settings and into backups):
//!
//! - **words**: Add to Dictionary. A word spelled this way is right, in this case or with a
//!   first capital ("Eleonora" also passes as "ELEONORA" at a sentence start, but "eleonora" is
//!   still flagged), as a dictionary treats a proper name.
//! - **ignored**: Ignore Always. Never flagged, in any case.
//!
//! Ignore Once skips one place in one message and is never kept. The system's spell checker
//! (`spell`) finds the misspellings; these lists then take out the ones you've accepted, so they
//! work the same with Windows', the Mac's, and any language.
//!
//! Classic Eudora (7.x, Wintertree's Sentry engine) kept its user dictionary as text lexicons in
//! its folder: `uignore.tlx` (the words Add and Ignore All put there), and `UCHANGE.TLX` /
//! `usuggest.tlx` (word:replacement pairs). Each starts with a `#LID <language> <kind> <count>`
//! line; an entry is a word, or `word:replacement`, or `word<TAB>action…`. The words come in as
//! dictionary words and the pairs as Always change pairs; `AUTOCORR.TLX` is the typo list classic
//! came with ("teh:the"), brought in only when asked, and `american.tlx` / `british.tlx` are its
//! own word lists, not yours.
//!
//! - **changes**: Change Always. Check Spelling changes them by itself; typing does too while
//! setting `autocorrect` is on (unset: on, except in the Classic Eudora look).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::library::Library;
use crate::spell::Misspelling;

pub const SETTING: &str = "spell-words";

/// The most entries kept in each list (a pasted list can't grow the setting without bound).
const MAX: usize = 20_000;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SpellWords {
    pub words: Vec<String>,
    pub ignored: Vec<String>,
    /// Always change: [wrong, right] pairs (Change Always in Check Spelling; classic's
    /// UCHANGE.TLX). Check Spelling changes these by itself, and so does typing when fixing as
    /// you type is on (setting `autocorrect`).
    pub changes: Vec<[String; 2]>,
}

impl SpellWords {
    /// Whether a word the system flagged is one of yours.
    pub fn accepts(&self, word: &str) -> bool {
        let w = word.trim();
        if w.is_empty() {
            return false;
        }
        let lower = w.to_lowercase();
        if self.ignored.iter().any(|i| i.to_lowercase() == lower) {
            return true;
        }
        self.words.iter().any(|d| d == w || capitalized(d) == w || (d.to_lowercase() == lower && w.chars().all(|c| !c.is_lowercase())))
    }

    /// Sorted, trimmed, each once (case kept for words; ignored ones once in any case), and
    /// bounded.
    pub fn tidy(mut self) -> Self {
        let clean = |list: &mut Vec<String>, fold: bool| {
            let mut seen = std::collections::HashSet::new();
            list.retain_mut(|w| {
                *w = w.trim().chars().filter(|c| !c.is_control()).take(100).collect();
                !w.is_empty() && !w.contains(char::is_whitespace) && seen.insert(if fold { w.to_lowercase() } else { w.clone() })
            });
            list.sort_by_key(|w| w.to_lowercase());
            list.truncate(MAX);
        };
        clean(&mut self.words, false);
        clean(&mut self.ignored, true);
        // a pair once by its wrong word (in any capitals), neither side empty or the same
        let mut seen = std::collections::HashSet::new();
        self.changes.retain_mut(|[from, to]| {
            *from = from.trim().chars().filter(|c| !c.is_control()).take(100).collect();
            *to = to.trim().chars().filter(|c| !c.is_control()).take(200).collect();
            !from.is_empty() && !to.is_empty() && !from.contains(char::is_whitespace) && from != to && seen.insert(from.to_lowercase())
        });
        self.changes.sort_by_key(|[from, _]| from.to_lowercase());
        self.changes.truncate(MAX);
        self
    }

    /// What a word is always changed to, in the word's own capitals ("Teh" → "The").
    pub fn change_for(&self, word: &str) -> Option<String> {
        let lower = word.to_lowercase();
        let [_, to] = self.changes.iter().find(|[from, _]| from.to_lowercase() == lower)?;
        Some(if word.chars().count() > 1 && word.chars().all(|c| !c.is_lowercase()) && word.chars().any(char::is_uppercase) {
            to.to_uppercase()
        } else if word.chars().next().is_some_and(char::is_uppercase) {
            capitalized(to)
        } else {
            to.clone()
        })
    }
}

fn capitalized(w: &str) -> String {
    let mut c = w.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// The words and pairs in classic Eudora's user lexicons in its folder.
#[derive(Clone, Debug, Default, Serialize)]
pub struct ClassicDictionary {
    pub words: Vec<String>,
    /// The user's own word:replacement pairs (UCHANGE.TLX, usuggest.tlx).
    pub pairs: Vec<[String; 2]>,
    /// The typo pairs classic came with (AUTOCORR.TLX: "teh:the"), brought in only when asked.
    pub typos: Vec<[String; 2]>,
    pub files: Vec<String>,
}

/// Reads classic Eudora's user dictionary (`u*.tlx` in its folder, any case) and its own typo
/// list (`AUTOCORR.TLX`).
pub fn read_classic(dir: &Path) -> ClassicDictionary {
    let mut out = ClassicDictionary::default();
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    let all: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    let name_of = |p: &std::path::PathBuf| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if let Some(autocorr) = all.iter().find(|p| name_of(p) == "autocorr.tlx") {
        if let Ok(bytes) = std::fs::read(autocorr) {
            if bytes.len() <= 16 * 1_048_576 {
                out.typos = crate::text_repair::from_bytes(&bytes).lines().filter_map(pair_of).collect();
            }
        }
    }
    let mut files: Vec<_> = all
        .iter()
        .filter(|p| {
            let name = name_of(p);
            name.starts_with('u') && name.ends_with(".tlx")
        })
        .cloned()
        .collect();
    files.sort();
    for path in files {
        let Ok(bytes) = std::fs::read(&path) else { continue };
        if bytes.len() > 16 * 1_048_576 {
            continue;
        }
        // (classic wrote Windows-1252)
        let text = crate::text_repair::from_bytes(&bytes);
        out.files.push(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if line.contains(':') {
                out.pairs.extend(pair_of(line));
                continue;
            }
            let word = line.split('\t').next().unwrap_or("").trim();
            if !word.is_empty() && !word.contains(char::is_whitespace) {
                out.words.push(word.to_string());
            }
        }
    }
    out
}

/// A lexicon's "wrong:right" line.
fn pair_of(line: &str) -> Option<[String; 2]> {
    let line = line.trim();
    if line.starts_with('#') {
        return None;
    }
    let (from, to) = line.split_once(':')?;
    let (from, to) = (from.trim(), to.split('\t').next().unwrap_or("").trim());
    (!from.is_empty() && !to.is_empty() && !from.contains(char::is_whitespace)).then(|| [from.to_string(), to.to_string()])
}

impl Library {
    pub fn spell_words(&self) -> Result<SpellWords> {
        Ok(self.setting(SETTING)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    /// Keeps the lists (the editor's Save), tidied.
    pub fn set_spell_words(&self, words: SpellWords) -> Result<SpellWords> {
        let words = words.tidy();
        self.set_setting(SETTING, &serde_json::to_string(&words)?)?;
        Ok(words)
    }

    /// Add to Dictionary (`ignore` false) or Ignore Always (true).
    pub fn add_spell_word(&self, word: &str, ignore: bool) -> Result<SpellWords> {
        let mut lists = self.spell_words()?;
        if ignore { &mut lists.ignored } else { &mut lists.words }.push(word.to_string());
        self.set_spell_words(lists)
    }

    /// Change Always: `from` is changed to `to` from now on (a pair already there for `from`
    /// is replaced).
    pub fn add_spell_change(&self, from: &str, to: &str) -> Result<SpellWords> {
        let mut lists = self.spell_words()?;
        let lower = from.trim().to_lowercase();
        lists.changes.retain(|[f, _]| f.to_lowercase() != lower);
        lists.changes.push([from.to_string(), to.to_string()]);
        self.set_spell_words(lists)
    }

    /// Classic Eudora's words and change pairs added to yours (`typos`: classic's own typo list
    /// too); how many words and pairs were new.
    pub fn import_classic_spelling(&self, dir: &Path, typos: bool) -> Result<(usize, usize, ClassicDictionary)> {
        let found = read_classic(dir);
        let mut lists = self.spell_words()?;
        let (words, pairs) = (lists.words.len(), lists.changes.len());
        lists.words.extend(found.words.iter().cloned());
        // (a pair already yours wins: yours first, and tidy keeps the first of each)
        lists.changes.extend(found.pairs.iter().cloned());
        if typos {
            lists.changes.extend(found.typos.iter().cloned());
        }
        let after = self.set_spell_words(lists)?;
        Ok((after.words.len().saturating_sub(words), after.changes.len().saturating_sub(pairs), found))
    }

    /// The system's misspellings without the words you've accepted.
    pub fn without_own_words(&self, found: Vec<Vec<Misspelling>>) -> Result<Vec<Vec<Misspelling>>> {
        let lists = self.spell_words()?;
        if lists.words.is_empty() && lists.ignored.is_empty() && lists.changes.is_empty() {
            return Ok(found);
        }
        // (a word on the Always change list comes back as "always": the window changes it by
        // itself)
        Ok(found
            .into_iter()
            .map(|list| {
                list.into_iter()
                    .filter(|m| m.action == "delete" || !lists.accepts(&m.word))
                    .map(|mut m| {
                        if let Some(to) = (m.action != "delete").then(|| lists.change_for(&m.word)).flatten() {
                            m.action = "always".into();
                            m.suggestions = vec![to];
                        }
                        m
                    })
                    .collect()
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn your_words_and_ignored_words_are_accepted_as_a_dictionary_would() {
        let lists = SpellWords { words: vec!["Eleonora".into(), "dialup".into()], ignored: vec!["btw".into()], ..Default::default() }.tidy();
        assert!(lists.accepts("Eleonora"));
        assert!(lists.accepts("ELEONORA"));
        assert!(!lists.accepts("eleonora"));
        assert!(lists.accepts("dialup") && lists.accepts("Dialup"));
        assert!(lists.accepts("BTW") && lists.accepts("btw"));
        assert!(!lists.accepts("teh"));
    }

    #[test]
    fn classic_eudoras_user_lexicons_are_read() {
        let dir = std::env::temp_dir().join(format!("eleonora-tlx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("uignore.tlx"), "#LID 1033 1 3\r\nantivirus\r\nbtw\r\nPlanetPDF\r\n").unwrap();
        std::fs::write(dir.join("UCHANGE.TLX"), "#LID 1033 0 1\r\nteh:the\r\n").unwrap();
        std::fs::write(dir.join("AUTOCORR.TLX"), "#LID 1033 0 1\r\nabd:and\r\nApril\r\n").unwrap();
        let found = read_classic(&dir);
        assert_eq!(found.words, vec!["antivirus", "btw", "PlanetPDF"]);
        assert_eq!(found.pairs, vec![["teh".to_string(), "the".to_string()]]);
        assert_eq!(found.typos, vec![["abd".to_string(), "and".to_string()]]);
        assert_eq!(found.files.len(), 2);
        let lists = SpellWords { changes: found.pairs, ..Default::default() }.tidy();
        assert_eq!(lists.change_for("teh").as_deref(), Some("the"));
        assert_eq!(lists.change_for("Teh").as_deref(), Some("The"));
        assert_eq!(lists.change_for("TEH").as_deref(), Some("THE"));
        assert_eq!(lists.change_for("tea"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
