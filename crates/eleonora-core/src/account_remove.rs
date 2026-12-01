//! Removing an account from Eleonora.
//!
//! An account taken out leaves the sidebar, Settings, and the download at once: its server
//! settings and saved password (IMAP / POP3), or its sign-in (Microsoft, Google), are forgotten
//! on this computer, and its number goes into `accounts-removing`. The download then removes its
//! copies in the background, `REMOVE_BATCH` messages a round (`remove_account_step`): a message
//! only in that account is purged, one also in another account only loses its places there;
//! then everything naming its folders or the account, then the account. **Nothing on the server
//! changes**: adding the account again downloads its mail again. Adding it again before the
//! removal ends calls the removal off and keeps what's still here.
//!
//! Shared mailboxes have their own list (`shared_list`), with the same purge.

use std::collections::HashSet;

use rusqlite::{OptionalExtension, params};

use crate::library::Library;
use crate::{Error, Result};

/// The accounts being removed (their ids).
pub const REMOVING: &str = "accounts-removing";

impl Library {
    /// The accounts being removed: hidden at once, removed by the download.
    pub fn accounts_removing(&self) -> Result<HashSet<i64>> {
        Ok(self.setting(REMOVING)?.and_then(|j| serde_json::from_str::<Vec<i64>>(&j).ok()).unwrap_or_default().into_iter().collect())
    }

    fn set_accounts_removing(&self, ids: &HashSet<i64>) -> Result<()> {
        let mut list: Vec<i64> = ids.iter().copied().collect();
        list.sort_unstable();
        self.set_setting(REMOVING, &serde_json::to_string(&list)?)
    }

    /// Takes an account out of Eleonora (see the module's notes). Returns how many messages it
    /// holds here. Shared mailboxes go through `remove_shared_mailbox`.
    pub fn remove_account(&self, account: i64) -> Result<u64> {
        let (kind, address): (String, Option<String>) = self
            .conn
            .query_row("SELECT kind, address FROM accounts WHERE id = ?1", params![account], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or_else(|| Error::Other(format!("there's no account {account}")))?;
        let address = address.unwrap_or_default();
        if kind == "graph-shared" {
            return self.remove_shared_mailbox(&address);
        }
        let messages: i64 = self.conn.query_row(
            "SELECT COUNT(DISTINCT l.message) FROM locations l JOIN folders f ON f.id = l.folder WHERE f.account = ?1",
            params![account],
            |r| r.get(0),
        )?;
        // changes still waiting for its server are dropped (they'd have nowhere to go)
        if !address.is_empty() {
            let _ = self.drop_waiting_mail(&address);
        }
        // what keeps it coming back: its server settings and password, or its sign-in
        let lower = address.to_lowercase();
        // (its last check forgotten: the window says nothing more about it)
        crate::account_health::forget(&self.root, &lower);
        match kind.as_str() {
            "imap" | "pop3" => {
                self.conn.execute("DELETE FROM settings_items WHERE key = ?1", params![format!("imap-account:{lower}")])?;
                crate::graph::delete_secret(&format!("imap:{lower}"));
                crate::graph::delete_secret(&format!("smtp:{lower}"));
            }
            "graph" => crate::graph::GraphClient::sign_out(&address)?,
            "gmail" => crate::google::sign_out(&address)?,
            _ => {}
        }
        let mut removing = self.accounts_removing()?;
        removing.insert(account);
        self.set_accounts_removing(&removing)?;
        Ok(messages as u64)
    }

    /// Calls off an account's removal (it was added again): what's still here stays.
    pub fn cancel_account_removal(&self, account: i64) -> Result<()> {
        let mut removing = self.accounts_removing()?;
        if removing.remove(&account) {
            self.set_accounts_removing(&removing)?;
        }
        Ok(())
    }

    /// The download's part: up to `limit` messages of the first account being removed, then
    /// (when none are left) the account itself. Returns (its name, messages done, messages left),
    /// or None when nothing is being removed.
    pub fn remove_account_step(&self, limit: usize) -> Result<Option<(String, u64, u64)>> {
        let removing = self.accounts_removing()?;
        let Some(&account) = removing.iter().min() else { return Ok(None) };
        let name: Option<String> = self
            .conn
            .query_row("SELECT COALESCE(NULLIF(address, ''), name) FROM accounts WHERE id = ?1", params![account], |r| r.get(0))
            .optional()?;
        let Some(name) = name else {
            // (already gone)
            let mut rest = removing;
            rest.remove(&account);
            self.set_accounts_removing(&rest)?;
            return Ok(Some((format!("account {account}"), 0, 0)));
        };
        let (done, left) = self.purge_account_batch(account, limit)?;
        if left == 0 {
            let mut rest = self.accounts_removing()?;
            rest.remove(&account);
            self.set_accounts_removing(&rest)?;
        }
        Ok(Some((name, done, left)))
    }

    /// Removes up to `limit` of an account's messages from the library (a message also in
    /// another account only loses its places in this one); once none are left, everything that
    /// names its folders or the account, then the account. Returns (done, left).
    pub(crate) fn purge_account_batch(&self, account: i64, limit: usize) -> Result<(u64, u64)> {
        let folders: Vec<i64> = {
            let mut stmt = self.conn.prepare("SELECT id FROM folders WHERE account = ?1")?;
            stmt.query_map(params![account], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let list = folders.iter().map(|f| f.to_string()).collect::<Vec<_>>().join(",");
        let list = if list.is_empty() { "-1".to_string() } else { list };
        let batch: Vec<i64> = {
            let mut stmt = self.conn.prepare(&format!("SELECT DISTINCT message FROM locations WHERE folder IN ({list}) LIMIT ?1"))?;
            stmt.query_map(params![limit as i64], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let done = batch.len() as u64;
        self.in_transaction(|| {
            for &message in &batch {
                let elsewhere: bool = self.conn.query_row(
                    &format!("SELECT EXISTS (SELECT 1 FROM locations WHERE message = ?1 AND folder NOT IN ({list}))"),
                    params![message],
                    |r| r.get(0),
                )?;
                if elsewhere {
                    // (also in another account: it stays, without its places here)
                    self.conn.execute(&format!("DELETE FROM locations WHERE message = ?1 AND folder IN ({list})"), params![message])?;
                    self.conn.execute(&format!("DELETE FROM server_items WHERE message = ?1 AND folder IN ({list})"), params![message])?;
                    self.conn.execute(&format!("UPDATE copies SET folder = NULL WHERE message = ?1 AND folder IN ({list})"), params![message])?;
                } else {
                    self.purge_message(message)?;
                }
            }
            Ok(())
        })?;
        let left: i64 = self.conn.query_row(&format!("SELECT COUNT(DISTINCT message) FROM locations WHERE folder IN ({list})"), [], |r| r.get(0))?;
        if left > 0 {
            return Ok((done, left as u64));
        }
        // nothing left in it: everything else that names its folders or the account, then the account
        self.in_transaction(|| {
            let tables_with = |column: &str| -> Result<Vec<String>> {
                let mut stmt = self.conn.prepare(
                    "SELECT m.name FROM sqlite_master m JOIN pragma_table_info(m.name) p WHERE m.type = 'table' AND p.name = ?1",
                )?;
                Ok(stmt.query_map(params![column], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
            };
            for table in tables_with("folder")? {
                match table.as_str() {
                    "copies" => self.conn.execute(&format!("UPDATE copies SET folder = NULL WHERE folder IN ({list})"), [])?,
                    _ => self.conn.execute(&format!("DELETE FROM \"{table}\" WHERE folder IN ({list})"), [])?,
                };
            }
            // (events belong to calendars, which belong to the account)
            self.conn.execute("DELETE FROM events WHERE calendar IN (SELECT id FROM calendars WHERE account = ?1)", params![account])?;
            for table in tables_with("account")? {
                if table != "folders" && table != "accounts" {
                    self.conn.execute(&format!("DELETE FROM \"{table}\" WHERE account = ?1"), params![account])?;
                }
            }
            // (folders inside others first, so a parent is never left pointing nowhere)
            self.conn.execute("UPDATE folders SET parent = NULL WHERE account = ?1", params![account])?;
            self.conn.execute("DELETE FROM folders WHERE account = ?1", params![account])?;
            self.conn.execute("DELETE FROM accounts WHERE id = ?1", params![account])?;
            Ok(())
        })?;
        Ok((done, 0))
    }
}

#[cfg(test)]
mod tests {
    use crate::imap_sync::ImapConfig;
    use crate::library::{Access, Library};
    use crate::progress::Silent;
    use rusqlite::params;

    fn pop(address: &str) -> ImapConfig {
        ImapConfig { address: address.into(), protocol: "pop3".into(), server: "pop.example.com".into(), security: "tls".into(), ..Default::default() }
    }

    fn put_message(l: &Library, account: i64, n: i64) -> i64 {
        let folder = crate::db::ensure_folder(&l.conn, account, "Inbox").unwrap();
        l.conn.execute(
            "INSERT INTO messages (id, content_hash, message_id, date, date_source, from_display, subject, snippet, size, attachment_count, parse_status, pack, pack_offset, pack_len, added)
             VALUES (?1, ?2, ?3, 1, 0, '', 's', '', 1, 0, 0, 0, 0, 0, 1)",
            params![n, format!("h{n}").into_bytes(), format!("<{n}@x>")],
        ).unwrap();
        l.conn.execute("INSERT INTO locations (message, folder, date) VALUES (?1, ?2, 1)", params![n, folder]).unwrap();
        folder
    }

    #[test]
    fn a_pop3_account_is_removed_and_can_be_added_again() {
        let dir = tempfile::tempdir().unwrap();
        let l = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let id = l.save_imap_account(&pop("me@example.com"), None, None).unwrap();
        put_message(&l, id, 1);
        put_message(&l, id, 2);
        assert_eq!(l.remove_account(id).unwrap(), 2);
        // gone from the window and from the download's list at once
        assert!(l.accounts().unwrap().iter().all(|a| a.id != id));
        assert!(l.imap_accounts().unwrap().is_empty());
        // the download removes it a batch at a time
        assert_eq!(l.remove_account_step(1).unwrap().map(|(_, d, left)| (d, left)), Some((1, 1)));
        assert_eq!(l.remove_account_step(10).unwrap().map(|(_, d, left)| (d, left)), Some((1, 0)));
        assert_eq!(l.remove_account_step(10).unwrap(), None);
        let left: i64 = l.conn.query_row("SELECT COUNT(*) FROM accounts WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        // the same address again makes a new account
        let again = l.save_imap_account(&pop("me@example.com"), None, None).unwrap();
        assert!(l.accounts().unwrap().iter().any(|a| a.id == again));
    }

    #[test]
    fn a_removed_account_goes_between_checks_too() {
        // (a beta tester's removed account stayed in All Mail until the next check)
        let dir = tempfile::tempdir().unwrap();
        let l = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let id = l.save_imap_account(&pop("me@example.com"), None, None).unwrap();
        put_message(&l, id, 1);
        l.remove_account(id).unwrap();
        assert!(crate::watch::remove_taken_out(&l, &Silent) > 0);
        let left: i64 = l.conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0);
        assert!(l.accounts_removing().unwrap().is_empty());
        assert_eq!(crate::watch::remove_taken_out(&l, &Silent), 0);
    }

    #[test]
    fn adding_it_again_calls_the_removal_off() {
        let dir = tempfile::tempdir().unwrap();
        let l = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let id = l.save_imap_account(&pop("me@example.com"), None, None).unwrap();
        put_message(&l, id, 1);
        l.remove_account(id).unwrap();
        assert_eq!(l.save_imap_account(&pop("me@example.com"), None, None).unwrap(), id);
        assert!(l.accounts_removing().unwrap().is_empty());
        assert!(l.accounts().unwrap().iter().any(|a| a.id == id));
    }

    #[test]
    fn pop3_and_imap_switch_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let l = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let id = l.save_imap_account(&pop("me@example.com"), None, None).unwrap();
        put_message(&l, id, 1);
        let imap = ImapConfig { protocol: "imap".into(), ..pop("me@example.com") };
        assert_eq!(l.save_imap_account(&imap, None, None).unwrap(), id);
        let kind: String = l.conn.query_row("SELECT kind FROM accounts WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(kind, "imap");
        assert_eq!(l.imap_accounts().unwrap()[0].protocol, "imap");
        // its mail stays
        let n: i64 = l.conn.query_row("SELECT COUNT(*) FROM locations", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        assert_eq!(l.save_imap_account(&pop("me@example.com"), None, None).unwrap(), id);
        let kind: String = l.conn.query_row("SELECT kind FROM accounts WHERE id = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(kind, "pop3");
    }
}
