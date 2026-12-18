//! Word completion while writing (Pandora's): the longer words the user
//! writes most, read from their own sent mail (newest first, their own words only: quoted
//! originals and signatures' repeats count once per message), so typing the start of one offers
//! the rest. Nothing leaves the computer; the list is made when a message window asks and kept
//! by the window for a day.

use std::collections::HashMap;

use rusqlite::params;

use crate::error::Result;
use crate::library::Library;

/// Words shorter than this aren't worth completing.
pub const MIN_LEN: usize = 6;

impl Library {
    /// The user's own most-written words of at least `MIN_LEN` letters, most used first (at most
    /// `limit`), from their newest `messages` sent messages.
    pub fn writing_words(&self, messages: usize, limit: usize) -> Result<Vec<String>> {
        let mine = self.address_ids(&self.own_addresses()?)?;
        if mine.is_empty() {
            return Ok(Vec::new());
        }
        let list = mine.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",");
        let ids: Vec<i64> = {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT m.id FROM messages m WHERE m.id IN (SELECT message FROM message_addresses WHERE role = 0 AND address IN ({list})) ORDER BY m.date DESC LIMIT ?1"
            ))?;
            stmt.query_map(params![messages as i64], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let mut counts: HashMap<String, (u32, String)> = HashMap::new();
        for id in ids {
            let Ok(raw) = self.raw_message(id) else { continue };
            let parsed = crate::parse::parse(&raw, Default::default(), crate::library::now());
            let own = crate::send_checks::own_text(&parsed.body_text);
            let mut seen = std::collections::HashSet::new();
            for word in own.split(|c: char| !(c.is_alphabetic() || c == '\'' || c == '-')) {
                let word = word.trim_matches(['\'', '-']);
                if word.chars().count() < MIN_LEN || word.chars().count() > 30 || !seen.insert(word.to_lowercase()) {
                    continue;
                }
                let entry = counts.entry(word.to_lowercase()).or_insert((0, word.to_string()));
                entry.0 += 1;
                // (written as most often: lowercase unless it's a name)
                if word.chars().next().is_some_and(char::is_lowercase) {
                    entry.1 = word.to_string();
                }
            }
        }
        let mut words: Vec<(u32, String)> = counts.into_values().filter(|(n, _)| *n >= 2).collect();
        words.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        Ok(words.into_iter().take(limit).map(|(_, w)| w).collect())
    }
}
