//! Mailboxes mode: one set of mailboxes on this computer for every account, as classic Eudora kept
//! them.
//!
//! - **Shown together:** the sidebar's Mailboxes section joins every account's folders of the same
//! name (In, Out, Junk, Trash, and the rest) into one, with the mailboxes of this computer's own
//! "Mailboxes" account (kind `mailboxes`); nothing has to move for that, so turning the mode off
//! shows each account's folders again, as they were. - **Filed here:** a message filed into a
//! mailbox (by hand, or by a filter: `rules` resolve a classic path to the Mailboxes account's
//! mailbox in this mode) moves into this computer's mailbox, keeping where it is on its server;
//! what happens to the server's copy is each account's choice: **kept** (the default: webmail and
//! phones still see it where it arrived) or **removed** once it's here, as classic Eudora's POP did
//! (Microsoft 365 and IMAP; Gmail keeps its own, and POP3 has its own "delete from the server"). -
//! On by default in the Classic Eudora look for a library with no accounts on servers; a library
//! that has some is asked first (the window does that, once: `asked`).

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::library::{Library, now};

const MODE: &str = "mailboxes-mode";
const SERVER_COPY: &str = "mailboxes-server-copy";
/// The kind of the account that holds this computer's own mailboxes.
pub const KIND: &str = "mailboxes";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mode {
    pub on: bool,
    /// The user was asked (or chose) once: the Classic Eudora look doesn't ask again.
    pub asked: bool,
}

/// An account's choice for the server's copy of mail filed into this computer's mailboxes.
#[derive(Clone, Debug, Serialize)]
pub struct ServerCopy {
    pub account: i64,
    pub address: String,
    pub kind: String,
    /// The server's copy is deleted once the message is filed here.
    pub remove: bool,
    /// Whether removing is possible for this kind (Microsoft 365, IMAP that Eleonora changes).
    pub can_remove: bool,
}

impl Library {
    pub fn mailboxes_mode(&self) -> Result<Mode> {
        Ok(self.setting(MODE)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
    }

    /// Turns Mailboxes mode on or off (and notes that the user chose).
    pub fn set_mailboxes_mode(&self, on: bool) -> Result<Mode> {
        if on {
            self.mailboxes_account()?;
        }
        let mode = Mode { on, asked: true };
        self.set_setting(MODE, &serde_json::to_string(&mode)?)?;
        Ok(mode)
    }

    /// The account that holds this computer's own mailboxes (made once).
    pub fn mailboxes_account(&self) -> Result<i64> {
        if let Some(id) = self.conn.query_row("SELECT id FROM accounts WHERE kind = ?1 ORDER BY id LIMIT 1", params![KIND], |r| r.get(0)).optional()? {
            return Ok(id);
        }
        self.conn.execute("INSERT INTO accounts (kind, name, created) VALUES (?1, 'Mailboxes', ?2)", params![KIND, now()])?;
        Ok(self.conn.last_insert_rowid())
    }

    /// This computer's mailbox at a path (a classic one too: "Business.fol/Clients" is
    /// "Business/Clients"), made when `make` and it isn't there.
    pub fn mailbox_folder(&self, path: &str, make: bool) -> Result<Option<i64>> {
        let account = self.mailboxes_account()?;
        let plain = crate::rules::plain_folder_path(path);
        if plain.is_empty() {
            return Ok(None);
        }
        let folders: Vec<(i64, String)> = {
            let mut stmt = self.conn.prepare("SELECT id, path FROM folders WHERE account = ?1")?;
            let rows = stmt.query_map([account], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if let Some((id, _)) = folders.iter().find(|(_, p)| crate::rules::plain_folder_path(p).eq_ignore_ascii_case(&plain)) {
            return Ok(Some(*id));
        }
        if !make {
            return Ok(None);
        }
        Ok(Some(crate::db::ensure_folder(&self.conn, account, &plain)?))
    }

    /// The Mailboxes account's id, when it's been made (the window's sidebar).
    pub fn conn_mailboxes_account(&self) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT id FROM accounts WHERE kind = ?1 ORDER BY id LIMIT 1", params![KIND], |r| r.get(0)).optional()?)
    }

    /// Whether a folder is one of this computer's mailboxes.
    pub fn is_mailbox_folder(&self, folder: i64) -> Result<bool> {
        Ok(self.conn.query_row("SELECT a.kind = ?2 FROM folders f JOIN accounts a ON a.id = f.account WHERE f.id = ?1", params![folder, KIND], |r| r.get(0)).optional()?.unwrap_or(false))
    }

    /// Each server account's choice for its copy of mail filed here.
    pub fn mailboxes_server_copies(&self) -> Result<Vec<ServerCopy>> {
        let chosen: std::collections::HashMap<String, String> = self.setting(SERVER_COPY)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let writable = self.imap_writable()?;
        let mut stmt = self.conn.prepare("SELECT id, address, kind FROM accounts WHERE address IS NOT NULL AND kind IN ('graph', 'imap', 'gmail', 'pop3') ORDER BY position, id")?;
        let rows: Vec<(i64, String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows
            .into_iter()
            .map(|(account, address, kind)| {
                let can_remove = kind == "graph" || (kind == "imap" && writable.contains(&account));
                let remove = can_remove && chosen.get(&address.to_lowercase()).is_some_and(|c| c == "remove");
                ServerCopy { account, address, kind, remove, can_remove }
            })
            .collect())
    }

    pub fn set_mailboxes_server_copy(&self, address: &str, remove: bool) -> Result<()> {
        let mut chosen: std::collections::HashMap<String, String> = self.setting(SERVER_COPY)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        chosen.insert(address.to_lowercase(), if remove { "remove" } else { "keep" }.into());
        self.set_setting(SERVER_COPY, &serde_json::to_string(&chosen)?)
    }

    /// Moves messages between one of this computer's mailboxes and any folder (`move_messages`
    /// sends those moves here): each keeps its server id (it's where it is on its server); into a
    /// mailbox from an account whose server copy is to be removed, the server's copy is deleted
    /// (`pending_ops` "delete", as Empty Trash does), else nothing changes on the server.
    pub(crate) fn move_with_mailboxes(&self, ids: &[i64], from: i64, to: i64) -> Result<u64> {
        if from == to || ids.is_empty() {
            return Ok(0);
        }
        let into_mailbox = self.is_mailbox_folder(to)?;
        let (from_account, from_kind): (i64, String) =
            self.conn.query_row("SELECT a.id, a.kind FROM folders f JOIN accounts a ON a.id = f.account WHERE f.id = ?1", params![from], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let remove = into_mailbox
            && from_kind != KIND
            && !self.local_only_account(from_account, crate::local_only::Service::Mail)?
            && self.mailboxes_server_copies()?.iter().any(|c| c.account == from_account && c.remove);
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let result = (|| -> Result<u64> {
            let mut moved = 0;
            for id in ids {
                let server_id: Option<Option<String>> = self
                    .conn
                    .query_row("SELECT server_id FROM locations WHERE message = ?1 AND folder = ?2", params![id, from], |r| r.get(0))
                    .optional()?;
                let Some(server_id) = server_id else { continue };
                self.conn.execute(
                    "INSERT OR IGNORE INTO locations (message, folder, date, server_id) SELECT id, ?2, date, ?3 FROM messages WHERE id = ?1",
                    params![id, to, server_id],
                )?;
                self.conn.execute("DELETE FROM locations WHERE message = ?1 AND folder = ?2", params![id, from])?;
                if remove {
                    // every copy the server has of it in that folder (identical copies are one
                    // message here, each with its own server item)
                    let mut items: Vec<String> = {
                        let mut stmt = self.conn.prepare_cached("SELECT server_id FROM server_items WHERE folder = ?1 AND message = ?2 ORDER BY server_id")?;
                        stmt.query_map(params![from, id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
                    };
                    if let Some(s) = &server_id {
                        if !items.contains(s) {
                            items.push(s.clone());
                        }
                    }
                    for sid in items {
                        let payload = serde_json::json!({ "account": from_account, "message": id, "server_id": sid, "folder": from });
                        self.conn.execute("INSERT INTO pending_ops (created, kind, payload) VALUES (?1, 'delete', ?2)", params![now(), payload.to_string()])?;
                    }
                    self.conn.execute("DELETE FROM server_items WHERE folder = ?1 AND message = ?2", params![from, id])?;
                    self.conn.execute("UPDATE locations SET server_id = NULL WHERE message = ?1 AND folder = ?2", params![id, to])?;
                }
                moved += 1;
            }
            Ok(moved)
        })();
        match result {
            Ok(n) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(n)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    /// Whether a move touches one of this computer's mailboxes (then `move_with_mailboxes`).
    pub(crate) fn touches_mailboxes(&self, from: i64, to: i64) -> Result<bool> {
        Ok(self.is_mailbox_folder(from)? || self.is_mailbox_folder(to)?)
    }
}

/// (keeps the error type in use where only some builds need it)
#[allow(dead_code)]
fn _unused(_: Error) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Access;
    use crate::progress::Silent;

    #[test]
    fn mailboxes_hold_filed_mail_and_keep_or_remove_the_servers_copy() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        assert!(!library.mailboxes_mode().unwrap().on);
        assert!(library.set_mailboxes_mode(true).unwrap().on);
        // a Microsoft 365 account with a message in its Inbox, on the server as item "S1"
        let conn = &library.conn;
        conn.execute("INSERT INTO accounts (kind, name, address, created) VALUES ('graph', 'Work', 'me@work.com', 0)", []).unwrap();
        let account = conn.last_insert_rowid();
        let inbox = crate::db::ensure_folder(conn, account, "Inbox").unwrap();
        conn.execute(
            "INSERT INTO messages (content_hash, message_id, date, date_source, from_display, subject, snippet, size, attachment_count, parse_status, pack, pack_offset, pack_len, added)
             VALUES (x'01', 'a@b', 1, 0, 'Ann', 'Cats', '', 1, 0, 0, 0, 0, 0, 0)",
            [],
        )
        .unwrap();
        let id = conn.last_insert_rowid();
        conn.execute("INSERT INTO locations (message, folder, date, server_id) VALUES (?1, ?2, 1, 'S1')", params![id, inbox]).unwrap();
        conn.execute("INSERT INTO server_items (folder, server_id, message) VALUES (?1, 'S1', ?2)", params![inbox, id]).unwrap();

        // filed into this computer's Felines (a classic path finds it by its plain name)
        let felines = library.mailbox_folder("Felines.fol", true).unwrap().unwrap();
        assert_eq!(library.mailbox_folder("felines", false).unwrap(), Some(felines));
        assert!(library.touches_mailboxes(inbox, felines).unwrap());
        // kept on the server (the default): no server change, its server id kept
        assert_eq!(library.move_with_mailboxes(&[id], inbox, felines).unwrap(), 1);
        let deletes: i64 = conn.query_row("SELECT COUNT(*) FROM pending_ops WHERE kind = 'delete'", [], |r| r.get(0)).unwrap();
        assert_eq!(deletes, 0);
        let kept: Option<String> = conn.query_row("SELECT server_id FROM locations WHERE message = ?1 AND folder = ?2", params![id, felines], |r| r.get(0)).unwrap();
        assert_eq!(kept.as_deref(), Some("S1"));

        // back, then removed from the server once filed here
        library.move_with_mailboxes(&[id], felines, inbox).unwrap();
        library.set_mailboxes_server_copy("me@work.com", true).unwrap();
        assert!(library.mailboxes_server_copies().unwrap()[0].remove);
        library.move_with_mailboxes(&[id], inbox, felines).unwrap();
        let deletes: i64 = conn.query_row("SELECT COUNT(*) FROM pending_ops WHERE kind = 'delete'", [], |r| r.get(0)).unwrap();
        assert_eq!(deletes, 1);
        let items: i64 = conn.query_row("SELECT COUNT(*) FROM server_items WHERE message = ?1", params![id], |r| r.get(0)).unwrap();
        assert_eq!(items, 0, "not downloaded again");
    }
}
