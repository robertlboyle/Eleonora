//! The people address completion suggests, kept up by the user: everyone the
//! user writes to is added the moment a message is sent; people who only wrote to the user aren't
//! suggested until the user replies (unless chosen in Settings); a bare address typed gets the
//! person's full name; an address taken out of the list (a typo, an old address) is never
//! suggested or added again until allowed back; the list and the taken-out addresses each have an
//! editor; the mail read for the list goes back a chosen period (2 years at first).

use std::collections::BTreeSet;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::library::{Library, now};

/// The setting holding the choices (`CompletionSettings`).
pub const SETTINGS_KEY: &str = "completion";
/// Addresses taken out of the list (lowercase), never suggested or added again.
pub const BANNED_KEY: &str = "completion-banned";
/// "2" once the list has been made again under the period and the banned list.
pub const CONTACTS_SCHEME: &str = "contacts-scheme";

/// Which people completion offers (Settings ▸ Writing ▸ Address completion).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompletionSettings {
    /// People the user wrote to (replies included).
    pub sent: bool,
    /// People who wrote to the user but whom the user never wrote to.
    pub received: bool,
    /// How far back the mail is read for new people, in days (0 = all of it).
    pub days: u32,
}

impl Default for CompletionSettings {
    fn default() -> Self {
        CompletionSettings { sent: true, received: false, days: 730 }
    }
}

/// One person in the list, for its editor.
#[derive(Clone, Debug, Serialize)]
pub struct ListedPerson {
    pub address: String,
    pub name: String,
    /// Messages the user sent them, and they sent the user.
    pub sent: i64,
    pub received: i64,
    /// The latest of those (unix seconds).
    pub last: i64,
}

fn is_address_like(name: &str) -> bool {
    name.contains('@') || name.trim().is_empty()
}

impl Library {
    pub fn completion_settings(&self) -> Result<CompletionSettings> {
        let Some(json) = self.setting(SETTINGS_KEY)? else { return Ok(CompletionSettings::default()) };
        let value: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
        let mut s: CompletionSettings = serde_json::from_value(value.clone()).unwrap_or_default();
        // saved before the period existed: "people who wrote to you" was on by default then, and
        // the user's choice since is not to suggest them until replied to
        if value.get("days").is_none() {
            s.received = false;
        }
        Ok(s)
    }

    pub fn set_completion_settings(&self, s: &CompletionSettings) -> Result<()> {
        self.set_setting(SETTINGS_KEY, &serde_json::to_string(s)?)
    }

    /// The addresses taken out of the list (lowercase).
    pub fn completion_banned(&self) -> Result<BTreeSet<String>> {
        Ok(self.setting(BANNED_KEY)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    /// Takes an address out of the list and keeps it out: never suggested (from the mail, the
    /// Address Book, or the directory) or added again, until allowed back.
    pub fn ban_completion(&self, address: &str) -> Result<()> {
        let address = address.trim().to_lowercase();
        if !address.contains('@') {
            return Err(Error::Other("that isn't an email address".into()));
        }
        let mut banned = self.completion_banned()?;
        banned.insert(address.clone());
        self.set_setting(BANNED_KEY, &serde_json::to_string(&banned)?)?;
        self.conn.execute("DELETE FROM contacts WHERE address = ?1", params![address])?;
        Ok(())
    }

    /// Allows a taken-out address again: suggested once it's in the list (writing to it adds it).
    pub fn unban_completion(&self, address: &str) -> Result<()> {
        let mut banned = self.completion_banned()?;
        banned.remove(&address.trim().to_lowercase());
        self.set_setting(BANNED_KEY, &serde_json::to_string(&banned)?)
    }

    /// Adds a sent message's recipients to the list at once (To, Cc, Bcc fields as written),
    /// each with the name written there, else the full name known for them. Taken-out addresses
    /// and the user's own are left out. Returns how many were added or brought up to date.
    pub fn add_recipients(&self, fields: &[&str]) -> Result<usize> {
        let banned = self.completion_banned()?;
        let mine: BTreeSet<String> = self.identities().map(|v| v.into_iter().map(|i| i.address.to_lowercase()).collect()).unwrap_or_default();
        let chosen = self.chosen_names()?;
        let mut done = 0;
        for entry in fields.iter().flat_map(|f| crate::compose::split_addresses(f)) {
            let address = crate::compose::address_of(&entry).to_lowercase();
            if !address.contains('@') || banned.contains(&address) || mine.contains(&address) {
                continue;
            }
            let written = entry.rfind('<').map(|i| entry[..i].trim().trim_matches('"').trim().to_string()).unwrap_or_default();
            let name = chosen
                .get(&address)
                .cloned()
                .or_else(|| Some(written).filter(|n| !is_address_like(n)))
                .or_else(|| self.full_name(&address).ok().flatten())
                .unwrap_or_default();
            self.conn.execute(
                "INSERT INTO contacts (address, name, sent, received, last) VALUES (?1, ?2, 1, 0, ?3)
                 ON CONFLICT (address) DO UPDATE SET sent = contacts.sent + 1, last = max(contacts.last, ?3),
                   name = CASE WHEN ?2 <> '' THEN ?2 ELSE contacts.name END",
                params![address, name, now()],
            )?;
            done += 1;
        }
        Ok(done)
    }

    /// The full name known for an address: one the user gave them, else the list's, else the
    /// one they give themselves on mail they sent (a first and last name before a single word,
    /// the newest), else one used when writing to them, else the Address Book's.
    pub fn full_name(&self, address: &str) -> Result<Option<String>> {
        let address = address.trim().to_lowercase();
        if let Some(n) = self.chosen_names()?.get(&address) {
            return Ok(Some(n.clone()));
        }
        let listed: Option<String> = self.conn.query_row("SELECT name FROM contacts WHERE address = ?1", params![address], |r| r.get(0)).optional()?;
        if let Some(n) = listed.filter(|n| !is_address_like(n)) {
            return Ok(Some(n));
        }
        let from_mail: Option<String> = self
            .conn
            .query_row(
                "SELECT trim(ma.name, ' ' || char(34) || char(39)) AS n
                 FROM addresses a JOIN message_addresses ma ON ma.address = a.id JOIN messages m ON m.id = ma.message
                 WHERE a.address = ?1 AND ma.name IS NOT NULL AND trim(ma.name, ' ' || char(34) || char(39)) <> '' AND ma.name NOT LIKE '%@%'
                 ORDER BY (ma.role = 0) DESC, (instr(trim(ma.name, ' ' || char(34) || char(39)), ' ') > 0) DESC, m.date DESC
                 LIMIT 1",
                params![address],
                |r| r.get(0),
            )
            .optional()?;
        if from_mail.is_some() {
            return Ok(from_mail);
        }
        Ok(self.address_book_matches(&address, 4)?.into_iter().find(|(n, a)| a.eq_ignore_ascii_case(&address) && !is_address_like(n)).map(|(n, _)| n))
    }

    /// Full names for addresses typed bare (address → name; those with none known left out).
    pub fn full_names(&self, addresses: &[String]) -> Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        for a in addresses.iter().take(200) {
            if let Some(n) = self.full_name(a)? {
                out.push((a.clone(), n));
            }
        }
        Ok(out)
    }

    /// The list, for its editor: people whose name or address holds `query` (every one when
    /// empty), those written to most recently first; `limit` at most, and how many match.
    pub fn completion_list(&self, query: &str, limit: usize) -> Result<(Vec<ListedPerson>, u64)> {
        let q = query.trim().to_lowercase();
        let filter = "(?1 = '' OR instr(lower(name || ' ' || address), ?1) > 0)";
        let total: i64 = self.conn.query_row(&format!("SELECT COUNT(*) FROM contacts WHERE {filter}"), params![q], |r| r.get(0))?;
        let mut stmt = self.conn.prepare(&format!(
            "SELECT address, name, sent, received, last FROM contacts WHERE {filter} ORDER BY sent > 0 DESC, last DESC LIMIT ?2"
        ))?;
        let rows = stmt.query_map(params![q, limit as i64], |r| {
            Ok(ListedPerson { address: r.get(0)?, name: r.get(1)?, sent: r.get(2)?, received: r.get(3)?, last: r.get(4)? })
        })?;
        Ok((rows.collect::<rusqlite::Result<_>>()?, total as u64))
    }

    /// Adds someone to the list by hand, or changes the name it suggests for them (kept when the
    /// list is brought up to date, as a name corrected while writing is).
    pub fn set_listed_person(&self, address: &str, name: &str) -> Result<()> {
        let address = address.trim().to_lowercase();
        if !address.contains('@') {
            return Err(Error::Other("that isn't an email address".into()));
        }
        let name = name.trim().trim_matches('"').trim().to_string();
        self.unban_completion(&address)?;
        self.conn.execute(
            "INSERT INTO contacts (address, name, sent, received, last) VALUES (?1, ?2, 1, 0, ?3)
             ON CONFLICT (address) DO UPDATE SET name = ?2, sent = max(contacts.sent, 1)",
            params![address, name, now()],
        )?;
        let mut chosen = self.chosen_names()?;
        if name.is_empty() {
            chosen.remove(&address);
        } else {
            chosen.insert(address, name);
        }
        self.set_setting(crate::library::CONTACT_NAMES, &serde_json::to_string(&chosen)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipients_join_at_once_with_full_names_and_banned_ones_stay_out() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("lib"), crate::library::Access::Write, &crate::progress::Silent).unwrap();
        assert_eq!(library.completion_settings().unwrap(), CompletionSettings::default());
        // an old saved choice (no period) no longer suggests people never written to
        library.set_setting(SETTINGS_KEY, r#"{"sent":true,"received":true}"#).unwrap();
        assert!(!library.completion_settings().unwrap().received);
        // a known full name goes with a bare address; one typed with the address is kept
        library.set_listed_person("mreyes@reyeslaw.example", "Maria Reyes").unwrap();
        assert_eq!(library.full_names(&["mreyes@reyeslaw.example".into(), "nobody@x.com".into()]).unwrap(), vec![("mreyes@reyeslaw.example".to_string(), "Maria Reyes".to_string())]);
        library.conn.execute("DELETE FROM contacts", []).unwrap();
        assert_eq!(library.add_recipients(&["mreyes@reyeslaw.example, Bo Day <bo@day.com>", "", "typo@exmaple.com"]).unwrap(), 3);
        let found = |t: &str| library.complete_address(t, true, false, 10).unwrap();
        assert_eq!(found("reyes"), vec![("Maria Reyes".to_string(), "mreyes@reyeslaw.example".to_string())]);
        assert_eq!(found("day")[0].0, "Bo Day");
        // the typo taken out: never suggested again, not even when written to again
        library.ban_completion("TYPO@exmaple.com").unwrap();
        assert!(found("exmaple").is_empty());
        library.add_recipients(&["typo@exmaple.com"]).unwrap();
        assert!(found("exmaple").is_empty());
        assert!(library.completion_banned().unwrap().contains("typo@exmaple.com"));
        // allowed back, and written to: suggested again
        library.unban_completion("typo@exmaple.com").unwrap();
        library.add_recipients(&["typo@exmaple.com"]).unwrap();
        assert_eq!(found("exmaple").len(), 1);
        let (list, total) = library.completion_list("", 10).unwrap();
        assert_eq!((list.len(), total), (3, 3));
    }
}
