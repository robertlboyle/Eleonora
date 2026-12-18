//! Newer messages in a conversation: when the user replies to a message, the messages sent or
//! received in the same conversation after it, so the message window can warn that they're not
//! answering the latest one.
//!
//! A conversation is followed through Message-ID, In-Reply-To, and References (`message_refs`):
//! every message naming one of its ids, and every id those name, a few rounds out. Messages only
//! in Drafts, Trash, or Junk / Spam don't count, nor do copies of the message itself.

use std::collections::HashSet;

use rusqlite::params_from_iter;
use serde::Serialize;

use crate::error::Result;
use crate::library::Library;

/// One newer message of the conversation.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ThreadMessage {
    pub id: i64,
    /// Unix seconds UTC.
    pub date: i64,
    pub from: String,
    pub subject: String,
    /// Sent by the user (from one of their own addresses).
    pub mine: bool,
}

/// How many rounds the conversation is followed out, and how many ids at most.
const ROUNDS: usize = 6;
const MAX_IDS: usize = 2_000;
/// Newer messages returned at most (the newest ones).
const MAX_SHOWN: usize = 50;

impl Library {
    /// The messages of `id`'s conversation dated after it, oldest first (at most the newest 50).
    pub fn thread_newer(&self, id: i64) -> Result<Vec<ThreadMessage>> {
        let (own_id, made, date): (String, bool, i64) =
            match self.conn.query_row("SELECT message_id, message_id_made, date FROM messages WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))) {
                Ok(row) => row,
                Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(Vec::new()),
                Err(e) => return Err(e.into()),
            };
        // (a message with no date can't be compared)
        if date <= 0 {
            return Ok(Vec::new());
        }
        let mut ids: HashSet<String> = HashSet::new();
        if !made && !own_id.is_empty() {
            ids.insert(own_id.clone());
        }
        {
            let mut stmt = self.conn.prepare_cached("SELECT ref FROM message_refs WHERE message = ?1")?;
            for r in stmt.query_map([id], |r| r.get::<_, String>(0))? {
                ids.insert(r?);
            }
        }
        ids.retain(|i| !i.is_empty());
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        // followed out: messages with those ids (and what they name), messages naming them
        let mut members: HashSet<i64> = HashSet::new();
        let mut fresh: Vec<String> = ids.iter().cloned().collect();
        for _ in 0..ROUNDS {
            if fresh.is_empty() || ids.len() > MAX_IDS {
                break;
            }
            let mut found: HashSet<i64> = HashSet::new();
            for chunk in fresh.chunks(400) {
                let marks = vec!["?"; chunk.len()].join(",");
                let sql = format!(
                    "SELECT id FROM messages WHERE message_id IN ({marks}) AND NOT message_id_made
                     UNION SELECT message FROM message_refs WHERE ref IN ({marks})"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let both = chunk.iter().chain(chunk.iter());
                for m in stmt.query_map(params_from_iter(both), |r| r.get::<_, i64>(0))? {
                    found.insert(m?);
                }
            }
            let new: Vec<i64> = found.into_iter().filter(|m| members.insert(*m)).collect();
            fresh = Vec::new();
            for chunk in new.chunks(400) {
                let marks = vec!["?"; chunk.len()].join(",");
                let sql = format!(
                    "SELECT message_id FROM messages WHERE id IN ({marks}) AND NOT message_id_made
                     UNION SELECT ref FROM message_refs WHERE message IN ({marks})"
                );
                let mut stmt = self.conn.prepare(&sql)?;
                let both = chunk.iter().chain(chunk.iter());
                for r in stmt.query_map(params_from_iter(both), |r| r.get::<_, String>(0))? {
                    let r = r?;
                    if !r.is_empty() && ids.insert(r.clone()) {
                        fresh.push(r);
                    }
                }
            }
        }
        members.remove(&id);
        if members.is_empty() {
            return Ok(Vec::new());
        }
        let own: HashSet<String> = self.own_addresses()?.into_iter().map(|a| a.to_lowercase()).collect();
        let mut out = Vec::new();
        let list: Vec<i64> = members.into_iter().collect();
        for chunk in list.chunks(400) {
            let marks = vec!["?"; chunk.len()].join(",");
            let sql = format!(
                "SELECT m.id, m.date, m.from_display, m.subject, m.message_id,
                        (SELECT a.address FROM message_addresses ma JOIN addresses a ON a.id = ma.address
                          WHERE ma.message = m.id AND ma.role = 0 ORDER BY ma.position LIMIT 1),
                        (SELECT group_concat(f.path, char(10)) FROM locations l JOIN folders f ON f.id = l.folder WHERE l.message = m.id)
                 FROM messages m WHERE m.id IN ({marks}) AND m.date > ?"
            );
            let mut stmt = self.conn.prepare(&sql)?;
            let args = chunk.iter().copied().chain(std::iter::once(date));
            let rows = stmt.query_map(params_from_iter(args), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            })?;
            for row in rows {
                let (mid, mdate, from, subject, message_id, address, folders) = row?;
                // (another copy of the message itself)
                if !made && message_id == own_id {
                    continue;
                }
                if !counts(folders.as_deref().unwrap_or("")) {
                    continue;
                }
                let mine = address.as_deref().is_some_and(|a| own.contains(&a.to_lowercase()));
                out.push(ThreadMessage { id: mid, date: mdate, from, subject, mine });
            }
        }
        out.sort_by_key(|m| (m.date, m.id));
        if out.len() > MAX_SHOWN {
            out.drain(..out.len() - MAX_SHOWN);
        }
        Ok(out)
    }
}

/// Whether a message in these folders (one path a line) counts: it's somewhere other than
/// Drafts, Trash, and Junk / Spam (the Online Archive's included). In no folder at all = no.
fn counts(folders: &str) -> bool {
    folders.lines().filter(|p| !p.is_empty()).any(|path| {
        let top = path.strip_prefix("Online Archive/").unwrap_or(path);
        let first = top.split('/').next().unwrap_or(top);
        let first = first.strip_prefix("[Gmail]/").unwrap_or(first);
        !matches!(crate::search_marks::folder_kind(first), Some("drafts" | "trash" | "junk"))
            && !matches!(crate::search_marks::folder_kind(path), Some("drafts" | "trash" | "junk"))
    })
}

#[cfg(test)]
mod tests {
    use crate::library::Access;
    use crate::progress::Silent;

    #[test]
    fn a_reply_to_an_older_message_finds_the_newer_ones_in_its_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = crate::Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mail = |name: &str, date: &str, from: &str, refs: &str| {
            let path = src.join(name);
            let refs = if refs.is_empty() { String::new() } else { format!("In-Reply-To: <{}>\nReferences: {refs}\n", refs.rsplit('<').next().unwrap().trim_end_matches('>')) };
            std::fs::write(&path, format!("From: {from}\nTo: other@x.com\nSubject: Plan\nDate: {date}\nMessage-ID: <{name}@x>\n{refs}\nbody\n")).unwrap();
            path
        };
        let files = [
            mail("a", "Mon, 7 Dec 2026 09:00:00 +0000", "ann@x.com", ""),
            mail("b", "Mon, 7 Dec 2026 10:00:00 +0000", "bob@x.com", "<a@x>"),
            mail("c", "Mon, 7 Dec 2026 11:00:00 +0000", "carl@x.com", "<a@x> <b@x>"),
            // a side branch: answers a, not b
            mail("d", "Mon, 7 Dec 2026 12:00:00 +0000", "dee@x.com", "<a@x>"),
            // another conversation
            mail("z", "Mon, 7 Dec 2026 13:00:00 +0000", "zed@x.com", ""),
        ];
        let inbox = crate::ImportOptions { destination: Some("Inbox".into()), ..Default::default() };
        crate::import(&mut library, &files, &inbox, &Silent).unwrap();
        let id = |name: &str| -> i64 { library.conn.query_row("SELECT id FROM messages WHERE message_id = ?1", [format!("{name}@x")], |r| r.get(0)).unwrap() };
        let newer = |of: &str| library.thread_newer(id(of)).unwrap().into_iter().map(|m| m.id).collect::<Vec<_>>();
        // replying to b: c and the side branch d came after it, oldest first
        assert_eq!(newer("b"), vec![id("c"), id("d")]);
        assert_eq!(newer("a"), vec![id("b"), id("c"), id("d")]);
        // the newest: nothing newer
        assert!(library.thread_newer(id("d")).unwrap().is_empty());
        // a message in no conversation
        assert!(library.thread_newer(id("z")).unwrap().is_empty());
        // a newer one only in Trash doesn't count
        let account: i64 = library.conn.query_row("SELECT f.account FROM locations l JOIN folders f ON f.id = l.folder LIMIT 1", [], |r| r.get(0)).unwrap();
        let trash = crate::db::ensure_folder(&library.conn, account, "Trash").unwrap();
        library.conn.execute("UPDATE locations SET folder = ?1 WHERE message = ?2", rusqlite::params![trash, id("d")]).unwrap();
        assert_eq!(newer("b"), vec![id("c")]);
    }
}
