//! Mailboxes made, renamed, moved, and deleted in Eleonora, and on the server.
//!
//! Each change is made in the library at once and queued (`pending_ops` kind `folder-change`)
//! for the server: Microsoft 365 folders are made, renamed, or moved to Deleted Items (as Outlook
//! deletes a folder) by the download's change thread; IMAP folders are made (CREATE), renamed
//! (RENAME) or renamed into the Trash. Folders of accounts with no server (classic Eudora, files)
//! change here only. The special folders (Inbox, Sent, Drafts, Deleted Items, Junk, Outbox,
//! Archive…) are never renamed or deleted, and the Online Archive is never changed.

use rusqlite::{OptionalExtension, params};
use serde_json::json;

use crate::db;
use crate::error::{Error, Result};
use crate::library::{Library, in_online_archive, now};
use crate::server_changes::{FolderStep, GIVE_UP};

pub const KIND: &str = "folder-change";

/// Top-level folders a mail server keeps for itself (by name, whatever role the server gave).
const SPECIAL: &[&str] = &[
    "inbox", "sent items", "sent", "sent messages", "drafts", "deleted items", "deleted messages", "trash", "junk email", "junk", "spam", "outbox", "out",
    "archive", "conversation history", "sync issues", "rss feeds", "rss subscriptions", "calendar", "contacts", "tasks", "notes", "journal", "online archive",
];

/// What happens to the folder on the server.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Create,
    Rename,
    /// Moved inside another folder of its account, or to its top level (the name kept).
    Move,
    /// Moved into the account's Deleted Items / Trash (as Outlook deletes a folder).
    Delete,
}

/// A queued folder change, ready for the server.
#[derive(Clone, Debug)]
pub struct FolderJob {
    pub op: i64,
    pub folder: i64,
    pub action: Action,
    /// Microsoft 365: a shared mailbox's address (None = the signed-in user's own).
    pub mailbox: Option<String>,
    /// The folder's path as it is now in Eleonora, top first, with each step's server id (or IMAP
    /// name) when known: where it's made, or where its parent is.
    pub path: Vec<FolderStep>,
    /// Its id (Microsoft 365) or name (IMAP) on the server, when it's there.
    pub server_id: Option<String>,
    /// Delete: the Trash's id / name on the server (Microsoft 365 uses its well-known name).
    pub trash: Option<String>,
}

/// What a folder change did on the server: the server ids of folders made or moved, or why not
/// ("canceled" = the download stopped meanwhile: no try).
#[derive(Debug)]
pub struct FolderDone {
    pub op: i64,
    pub ids: Vec<(i64, String)>,
    pub outcome: std::result::Result<(), String>,
}

/// Whether a folder (by its path) is one of the server's own.
pub fn special(path: &str, role: Option<&str>) -> bool {
    role.is_some() && !path.contains('/') || !path.contains('/') && SPECIAL.contains(&path.to_lowercase().as_str()) || in_online_archive(path) || path == "Online Archive"
}

/// The kinds of accounts whose folders live on a server Eleonora changes.
fn on_server(kind: &str) -> bool {
    matches!(kind, "graph" | "graph-shared" | "imap" | "gmail")
}

impl Library {
    fn folder_row(&self, folder: i64) -> Result<(i64, String, Option<String>, String)> {
        self.conn
            .query_row(
                "SELECT f.account, f.path, f.role, a.kind FROM folders f JOIN accounts a ON a.id = f.account WHERE f.id = ?1",
                params![folder],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?
            .ok_or_else(|| Error::Other("that mailbox no longer exists".into()))
    }

    /// Queues a folder change for the server (accounts with one); one waiting create covers a
    /// rename made before it reached the server.
    fn queue_folder_change(&self, account_kind: &str, folder: i64, action: Action) -> Result<()> {
        if !on_server(account_kind) {
            return Ok(());
        }
        // an account whose mail is kept local (`local_only`): the folder changes here only
        let account: i64 = self.conn.query_row("SELECT account FROM folders WHERE id = ?1", params![folder], |r| r.get(0))?;
        if self.local_only_account(account, crate::local_only::Service::Mail)? {
            return Ok(());
        }
        let has_server_id: bool = self.conn.query_row("SELECT server_id IS NOT NULL FROM folders WHERE id = ?1", params![folder], |r| r.get(0))?;
        let waiting_create: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM pending_ops WHERE kind = ?1 AND json_extract(payload, '$.folder') = ?2 AND json_extract(payload, '$.action') = 'create'",
                params![KIND, folder],
                |r| r.get(0),
            )
            .optional()?;
        match action {
            // not on the server yet: made there with its new name, or not at all
            Action::Rename | Action::Move if !has_server_id => return Ok(()),
            Action::Delete if !has_server_id => {
                if let Some(op) = waiting_create {
                    self.conn.execute("DELETE FROM pending_ops WHERE id = ?1", params![op])?;
                }
                return Ok(());
            }
            _ => {}
        }
        let name = match action {
            Action::Create => "create",
            Action::Rename => "rename",
            Action::Move => "move",
            Action::Delete => "delete",
        };
        self.conn.execute(
            "INSERT INTO pending_ops (created, kind, payload) VALUES (?1, ?2, ?3)",
            params![now(), KIND, json!({ "folder": folder, "action": name }).to_string()],
        )?;
        Ok(())
    }

    /// Changes a folder's path (and its folders inside'): `to` = the new whole path.
    fn repath_folder(&self, account: i64, folder: i64, from: &str, to: &str, parent: Option<i64>) -> Result<()> {
        let clash: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM folders WHERE account = ?1 AND (lower(path) = lower(?2) OR lower(path) LIKE lower(?2) || '/%') AND id <> ?3 AND path <> ?4 AND path NOT LIKE ?4 || '/%')",
            params![account, to, folder, from],
            |r| r.get(0),
        )?;
        if clash {
            return Err(Error::Other(format!("there's already a mailbox called {to}")));
        }
        let name = to.rsplit('/').next().unwrap_or(to);
        self.in_transaction(|| {
            self.conn.execute("UPDATE folders SET path = ?2, name = ?3, parent = ?4 WHERE id = ?1", params![folder, to, name, parent])?;
            self.conn.execute(
                "UPDATE folders SET path = ?3 || substr(path, length(?2) + 1) WHERE account = ?1 AND path LIKE ?2 || '/%'",
                params![account, from, to],
            )?;
            Ok(())
        })
    }

    /// Makes a mailbox (`path` with "/" for levels) in an account, and queues it for the server.
    pub fn create_folder(&self, account: i64, path: &str) -> Result<i64> {
        let path = path.split('/').map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/");
        if path.is_empty() {
            return Err(Error::Other("the mailbox needs a name".into()));
        }
        if in_online_archive(&path) || path == "Online Archive" {
            return Err(Error::Other("mailboxes can't be made in the Online Archive (Eleonora never changes it)".into()));
        }
        let exists: bool = self.conn.query_row("SELECT EXISTS (SELECT 1 FROM folders WHERE account = ?1 AND lower(path) = lower(?2))", params![account, path], |r| r.get(0))?;
        if exists {
            return Err(Error::Other(format!("there's already a mailbox called {path}")));
        }
        let kind: String = self.conn.query_row("SELECT kind FROM accounts WHERE id = ?1", params![account], |r| r.get(0))?;
        let id = db::ensure_folder(&self.conn, account, &path)?;
        self.queue_folder_change(&kind, id, Action::Create)?;
        Ok(id)
    }

    /// Renames a mailbox (its last name; the folders inside go with it), here and on the server.
    pub fn rename_folder(&self, folder: i64, name: &str) -> Result<String> {
        Ok(self.rename_folder_and_rules(folder, name)?.0)
    }

    /// As `rename_folder`, and the names of the rules that pointed at it (or a folder inside
    /// it) and now point at its new path.
    pub fn rename_folder_and_rules(&self, folder: i64, name: &str) -> Result<(String, Vec<String>)> {
        let name = name.trim();
        if name.is_empty() || name.contains('/') {
            return Err(Error::Other("a mailbox's name can't be empty or hold a \"/\" (that makes levels)".into()));
        }
        let (account, path, role, kind) = self.folder_row(folder)?;
        if special(&path, role.as_deref()) {
            return Err(Error::Other(format!("{path} is one of the mail server's own folders, or in the Online Archive: it can't be renamed")));
        }
        let to = match path.rsplit_once('/') {
            Some((parent, _)) => format!("{parent}/{name}"),
            None => name.to_string(),
        };
        if to == path {
            return Ok((to, Vec::new()));
        }
        let parent: Option<i64> = self.conn.query_row("SELECT parent FROM folders WHERE id = ?1", params![folder], |r| r.get(0))?;
        self.repath_folder(account, folder, &path, &to, parent)?;
        self.queue_folder_change(&kind, folder, Action::Rename)?;
        let rules = crate::rules::retarget_rules(&self.conn, account, &path, &to)?;
        Ok((to, rules))
    }

    /// Moves a mailbox (with the folders inside) into another folder of the same account, or to
    /// the account's top level (`parent` None), here and on the server; rules pointing at it
    /// follow. Its new path and the rules changed. The server's own folders and the Online
    /// Archive are never moved, nor is anything moved into the Online Archive or into itself.
    pub fn move_folder(&self, folder: i64, parent: Option<i64>) -> Result<(String, Vec<String>)> {
        let (account, path, role, kind) = self.folder_row(folder)?;
        if special(&path, role.as_deref()) {
            return Err(Error::Other(format!("{path} is one of the mail server's own folders, or in the Online Archive: it can't be moved")));
        }
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let to = match parent {
            None => name.clone(),
            Some(p) => {
                let (to_account, to_path, _, _) = self.folder_row(p)?;
                if to_account != account {
                    return Err(Error::Other("a mailbox moves within its own account (to put its mail in another account, transfer the messages)".into()));
                }
                if to_path == path || to_path.starts_with(&format!("{path}/")) {
                    return Err(Error::Other(format!("{path} can't go inside itself")));
                }
                if in_online_archive(&to_path) || to_path == "Online Archive" {
                    return Err(Error::Other("mailboxes can't be moved into the Online Archive (Eleonora never changes it)".into()));
                }
                format!("{to_path}/{name}")
            }
        };
        if to == path {
            return Ok((to, Vec::new()));
        }
        self.repath_folder(account, folder, &path, &to, parent)?;
        self.queue_folder_change(&kind, folder, Action::Move)?;
        let rules = crate::rules::retarget_rules(&self.conn, account, &path, &to)?;
        Ok((to, rules))
    }

    /// Deletes a mailbox as Outlook does: it (with its mail and the folders inside) goes into the
    /// account's Deleted Items / Trash, here and on the server. One already in the Trash is removed
    /// only when it holds nothing (Empty Trash takes the mail). Returns its new path, or None
    /// when it was removed.
    pub fn delete_folder(&self, folder: i64) -> Result<Option<String>> {
        let (account, path, role, kind) = self.folder_row(folder)?;
        if special(&path, role.as_deref()) {
            return Err(Error::Other(format!("{path} is one of the mail server's own folders, or in the Online Archive: it can't be deleted")));
        }
        let trash = self.trash_folder(account)?;
        let trash_path: String = self.conn.query_row("SELECT path FROM folders WHERE id = ?1", params![trash], |r| r.get(0))?;
        if path == trash_path || path.starts_with(&format!("{trash_path}/")) {
            let held: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM locations l JOIN folders f ON f.id = l.folder WHERE f.account = ?1 AND (f.path = ?2 OR f.path LIKE ?2 || '/%')",
                params![account, path],
                |r| r.get(0),
            )?;
            if held > 0 {
                return Err(Error::Other(format!("{path} is already in the Trash and still holds {held} messages: Empty Trash removes them")));
            }
            // empty, in the Trash: gone here; on the server it stays in the Trash until emptied there
            self.in_transaction(|| {
                self.conn.execute(
                    "DELETE FROM pending_ops WHERE kind = ?1 AND json_extract(payload, '$.folder') IN (SELECT id FROM folders WHERE account = ?2 AND (path = ?3 OR path LIKE ?3 || '/%'))",
                    params![KIND, account, path],
                )?;
                self.conn.execute(
                    "DELETE FROM folders WHERE account = ?1 AND (path = ?2 OR path LIKE ?2 || '/%') AND id NOT IN (SELECT folder FROM server_items) AND id NOT IN (SELECT folder FROM listed_folders)",
                    params![account, path],
                )?;
                Ok(())
            })?;
            return Ok(None);
        }
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        // a name not taken in the Trash ("Projects (2)")
        let mut to = format!("{trash_path}/{name}");
        let mut n = 2;
        while self.conn.query_row("SELECT EXISTS (SELECT 1 FROM folders WHERE account = ?1 AND lower(path) = lower(?2))", params![account, to], |r| r.get::<_, bool>(0))? {
            to = format!("{trash_path}/{name} ({n})");
            n += 1;
        }
        self.repath_folder(account, folder, &path, &to, Some(trash))?;
        self.queue_folder_change(&kind, folder, Action::Delete)?;
        // (the Views leave mail in the Trash out by its folders: nothing else to do)
        Ok(Some(to))
    }

    /// Joins the mailboxes a classic import made twice under two names: "356Stuff.fol/911" (an import
    /// into an account of its own kept classic's file names, before 2.0.18) and "356Stuff/911" (one
    /// into an account kept the plain name), in accounts with no server. Each message moves into the
    /// plain-named twin (a message in both is kept once), and a classic name with no twin takes its
    /// plain name. Rules already match either spelling. (folders joined, renamed).
    pub fn join_classic_names(&self) -> Result<(usize, usize)> {
        let accounts: Vec<(i64, String)> = {
            let mut stmt = self.conn.prepare("SELECT id, kind FROM accounts")?;
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        let (mut joined, mut renamed) = (0, 0);
        for (account, kind) in accounts {
            if on_server(&kind) {
                continue;
            }
            let folders: Vec<(i64, String)> = {
                let mut stmt = self.conn.prepare("SELECT id, path FROM folders WHERE account = ?1 ORDER BY length(path), path")?;
                stmt.query_map(params![account], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
            };
            for (id, path) in folders {
                let plain = crate::import::without_classic_endings(&path);
                if plain.is_empty() || plain == path {
                    continue;
                }
                self.in_transaction(|| {
                    let twin: Option<i64> = self
                        .conn
                        .query_row("SELECT id FROM folders WHERE account = ?1 AND lower(path) = lower(?2) AND id <> ?3", params![account, plain, id], |r| r.get(0))
                        .optional()?;
                    match twin {
                        Some(twin) => {
                            // (the triggers keep each folder's counts)
                            self.conn.execute("UPDATE OR IGNORE locations SET folder = ?2 WHERE folder = ?1", params![id, twin])?;
                            self.conn.execute("DELETE FROM locations WHERE folder = ?1", params![id])?;
                            self.conn.execute("UPDATE copies SET folder = ?2 WHERE folder = ?1", params![id, twin])?;
                            self.conn.execute("UPDATE OR IGNORE server_items SET folder = ?2 WHERE folder = ?1", params![id, twin])?;
                            self.conn.execute("DELETE FROM server_items WHERE folder = ?1", params![id])?;
                            self.conn.execute("UPDATE folders SET parent = ?2 WHERE parent = ?1", params![id, twin])?;
                            for table in ["folder_counts", "sync_state", "listed_folders"] {
                                // (tables an older library may not have yet)
                                let _ = self.conn.execute(&format!("DELETE FROM {table} WHERE folder = ?1"), params![id]);
                            }
                            self.conn.execute("DELETE FROM pending_ops WHERE kind = ?1 AND json_extract(payload, '$.folder') = ?2", params![KIND, id])?;
                            self.conn.execute("DELETE FROM folders WHERE id = ?1", params![id])?;
                            joined += 1;
                        }
                        None => {
                            let parent: Option<i64> = match plain.rsplit_once('/') {
                                Some((up, _)) => self.conn.query_row("SELECT id FROM folders WHERE account = ?1 AND lower(path) = lower(?2)", params![account, up], |r| r.get(0)).optional()?,
                                None => None,
                            };
                            let name = plain.rsplit('/').next().unwrap_or(&plain).to_string();
                            self.conn.execute("UPDATE folders SET path = ?2, name = ?3, parent = ?4 WHERE id = ?1", params![id, plain, name, parent])?;
                            renamed += 1;
                        }
                    }
                    Ok(())
                })?;
            }
        }
        Ok((joined, renamed))
    }

    /// Joins mailboxes of one account whose names differ only in capitals ("Lists/Eudora-Dev" and
    /// "Lists/eudora-dev": the spam filter named one from the list's name, Auto-Sort the other from
    /// its address; the server holds them as one folder, so each message showed in both). The one
    /// known on the server (else with more mail, else the older) is kept; the other's mail moves
    /// into it (a message in both kept once), its mailboxes inside go with it (joined again when
    /// they have twins there), and waiting moves point at the one kept. Returns how many joined.
    pub fn join_case_twins(&self) -> Result<usize> {
        let mut joined = 0;
        // (a twin's children become twins once it's joined: a few rounds)
        for _ in 0..8 {
            let pairs: Vec<(i64, i64)> = {
                let mut stmt = self.conn.prepare(
                    "SELECT a.id, b.id FROM folders a JOIN folders b ON b.account = a.account AND lower(b.path) = lower(a.path) AND b.id <> a.id
                     WHERE (a.server_id IS NOT NULL) > (b.server_id IS NOT NULL)
                        OR ((a.server_id IS NOT NULL) = (b.server_id IS NOT NULL)
                            AND ((SELECT COUNT(*) FROM locations WHERE folder = a.id) > (SELECT COUNT(*) FROM locations WHERE folder = b.id)
                                 OR ((SELECT COUNT(*) FROM locations WHERE folder = a.id) = (SELECT COUNT(*) FROM locations WHERE folder = b.id) AND a.id < b.id)))
                     ORDER BY length(a.path), a.id",
                )?;
                stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
            };
            if pairs.is_empty() {
                break;
            }
            let mut gone = std::collections::HashSet::new();
            for (keep, drop) in pairs {
                if gone.contains(&keep) || gone.contains(&drop) {
                    continue;
                }
                self.in_transaction(|| self.fold_folder_into(drop, keep))?;
                gone.insert(drop);
                joined += 1;
            }
        }
        Ok(joined)
    }

    /// Moves everything of folder `from` into `into` (same account) and deletes `from`: its mail
    /// (a message in both kept once), copies, server items, waiting moves, and the mailboxes inside
    /// it, which take `into`'s path.
    fn fold_folder_into(&self, from: i64, into: i64) -> Result<()> {
        let into_path: String = self.conn.query_row("SELECT path FROM folders WHERE id = ?1", params![into], |r| r.get(0))?;
        // (the triggers keep each folder's counts)
        self.conn.execute("UPDATE OR IGNORE locations SET folder = ?2 WHERE folder = ?1", params![from, into])?;
        self.conn.execute("DELETE FROM locations WHERE folder = ?1", params![from])?;
        self.conn.execute("UPDATE copies SET folder = ?2 WHERE folder = ?1", params![from, into])?;
        self.conn.execute("UPDATE OR IGNORE server_items SET folder = ?2 WHERE folder = ?1", params![from, into])?;
        self.conn.execute("DELETE FROM server_items WHERE folder = ?1", params![from])?;
        for field in ["from", "to"] {
            self.conn.execute(
                &format!("UPDATE pending_ops SET payload = json_set(payload, '$.{field}', ?2) WHERE kind = 'move' AND json_extract(payload, '$.{field}') = ?1"),
                params![from, into],
            )?;
        }
        // the mailboxes inside it: under the one kept, joined with one there of the same name
        let children: Vec<(i64, String, String)> = {
            let mut stmt = self.conn.prepare("SELECT id, name, path FROM folders WHERE parent = ?1")?;
            stmt.query_map(params![from], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?
        };
        let account: i64 = self.conn.query_row("SELECT account FROM folders WHERE id = ?1", params![into], |r| r.get(0))?;
        for (child, name, old) in children {
            let new = format!("{into_path}/{name}");
            let twin: Option<i64> = self
                .conn
                .query_row("SELECT id FROM folders WHERE account = ?1 AND lower(path) = lower(?2) AND id <> ?3", params![account, new, child], |r| r.get(0))
                .optional()?;
            match twin {
                Some(twin) => self.fold_folder_into(child, twin)?,
                None => {
                    // it and everything inside it: the new path's start
                    let old_prefix = format!("{old}/");
                    self.conn.execute(
                        "UPDATE folders SET path = ?2 || substr(path, ?3) WHERE account = ?1 AND substr(path, 1, ?4) = ?5",
                        params![account, format!("{new}/"), old_prefix.chars().count() as i64 + 1, old_prefix.chars().count() as i64, old_prefix],
                    )?;
                    self.conn.execute("UPDATE folders SET path = ?2, parent = ?3 WHERE id = ?1", params![child, new, into])?;
                }
            }
        }
        self.conn.execute("UPDATE folders SET parent = ?2 WHERE parent = ?1", params![from, into])?;
        for table in ["folder_counts", "sync_state", "listed_folders"] {
            // (tables an older library may not have yet)
            let _ = self.conn.execute(&format!("DELETE FROM {table} WHERE folder = ?1"), params![from]);
        }
        self.conn.execute("DELETE FROM pending_ops WHERE kind = ?1 AND json_extract(payload, '$.folder') = ?2", params![KIND, from])?;
        self.conn.execute("DELETE FROM folders WHERE id = ?1", params![from])?;
        Ok(())
    }

    /// The path steps of a folder, top first, each with its server id when known.
    fn folder_steps(&self, folder: i64) -> Result<Vec<FolderStep>> {
        let (account, path): (i64, String) = self.conn.query_row("SELECT account, path FROM folders WHERE id = ?1", params![folder], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let mut steps = Vec::new();
        let mut so_far = String::new();
        for name in path.split('/') {
            if !so_far.is_empty() {
                so_far.push('/');
            }
            so_far.push_str(name);
            let (id, server_id): (i64, Option<String>) =
                self.conn.query_row("SELECT id, server_id FROM folders WHERE account = ?1 AND path = ?2", params![account, so_far], |r| Ok((r.get(0)?, r.get(1)?)))?;
            steps.push(FolderStep { folder: id, name: name.to_string(), server_id });
        }
        Ok(steps)
    }

    /// The folder changes waiting for the server, for accounts of these kinds: (account, job).
    /// `mailbox_of` says which Microsoft 365 mailbox an account is (None = leave it for another
    /// sign-in); IMAP passes every account through.
    pub fn folder_jobs(&self, kinds: &[&str], limit: usize, mailbox_of: &dyn Fn(&str, Option<String>) -> Option<Option<String>>) -> Result<Vec<(i64, FolderJob)>> {
        let ops: Vec<(i64, String)> = {
            let mut stmt = self.conn.prepare("SELECT id, payload FROM pending_ops WHERE kind = ?1 AND attempts < ?2 ORDER BY id LIMIT ?3")?;
            stmt.query_map(params![KIND, GIVE_UP, (limit * 4) as i64], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        let mut jobs = Vec::new();
        for (op, payload) in ops {
            if jobs.len() >= limit {
                break;
            }
            let v: serde_json::Value = serde_json::from_str(&payload)?;
            let action = match v["action"].as_str() {
                Some("create") => Action::Create,
                Some("rename") => Action::Rename,
                Some("move") => Action::Move,
                Some("delete") => Action::Delete,
                _ => {
                    self.conn.execute("DELETE FROM pending_ops WHERE id = ?1", params![op])?;
                    continue;
                }
            };
            let Some(folder) = v["folder"].as_i64() else { continue };
            let row: Option<(i64, String, Option<String>, Option<String>)> = self
                .conn
                .query_row(
                    "SELECT f.account, a.kind, a.address, f.server_id FROM folders f JOIN accounts a ON a.id = f.account WHERE f.id = ?1",
                    params![folder],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .optional()?;
            let Some((account, kind, address, server_id)) = row else {
                self.conn.execute("DELETE FROM pending_ops WHERE id = ?1", params![op])?; // the folder is gone
                continue;
            };
            if !kinds.contains(&kind.as_str()) {
                continue;
            }
            let Some(mailbox) = mailbox_of(&kind, address) else { continue };
            let trash = match action {
                Action::Delete if kind == "imap" => {
                    let t = self.trash_folder(account)?;
                    self.conn.query_row("SELECT server_id FROM folders WHERE id = ?1", params![t], |r| r.get(0))?
                }
                Action::Delete if kind == "gmail" => Some("TRASH".to_string()),
                Action::Delete => Some("deleteditems".to_string()),
                _ => None,
            };
            jobs.push((account, FolderJob { op, folder, action, mailbox, path: self.folder_steps(folder)?, server_id, trash }));
        }
        Ok(jobs)
    }
}

/// Makes the folder changes on Microsoft 365 (the change thread: no database here).
pub fn carry_out_graph(client: &mut crate::graph::GraphClient, jobs: &[FolderJob]) -> Vec<FolderDone> {
    let mut done = Vec::with_capacity(jobs.len());
    // (a folder moved earlier in this round may have a new id: later jobs use it)
    let mut renumbered: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for job in jobs {
        client.set_mailbox(job.mailbox.clone());
        let mut ids = Vec::new();
        let server_id = job.server_id.as_ref().map(|id| renumbered.get(id).cloned().unwrap_or_else(|| id.clone()));
        let outcome = (|| -> Result<()> {
            match (job.action, &server_id) {
                // made (or, renamed or moved before it was ever on the server, made where it is now)
                (Action::Create, _) | (Action::Rename | Action::Move, None) => {
                    let mut parent: Option<String> = None;
                    for step in &job.path {
                        let id = match &step.server_id {
                            Some(id) => id.clone(),
                            None => {
                                let id = client.ensure_folder(parent.as_deref(), &step.name)?;
                                ids.push((step.folder, id.clone()));
                                id
                            }
                        };
                        parent = Some(id);
                    }
                    Ok(())
                }
                (Action::Rename, Some(id)) => {
                    let name = job.path.last().map(|s| s.name.as_str()).unwrap_or_default();
                    client.rename_folder(id, name)
                }
                (Action::Move, Some(id)) => {
                    // into its new parent (the folders above it made there first when they aren't),
                    // or the mailbox's top ("msgfolderroot")
                    let mut parent: Option<String> = None;
                    for step in &job.path[..job.path.len().saturating_sub(1)] {
                        let pid = match &step.server_id {
                            Some(pid) => renumbered.get(pid).cloned().unwrap_or_else(|| pid.clone()),
                            None => {
                                let pid = client.ensure_folder(parent.as_deref(), &step.name)?;
                                ids.push((step.folder, pid.clone()));
                                pid
                            }
                        };
                        parent = Some(pid);
                    }
                    let new_id = client.move_folder(id, parent.as_deref().unwrap_or("msgfolderroot"))?;
                    if !new_id.is_empty() {
                        ids.push((job.folder, new_id));
                    }
                    Ok(())
                }
                (Action::Delete, Some(id)) => {
                    let to = job.trash.as_deref().unwrap_or("deleteditems");
                    let new_id = client.move_folder(id, to)?;
                    if !new_id.is_empty() {
                        ids.push((job.folder, new_id));
                    }
                    Ok(())
                }
                (Action::Delete, None) => Ok(()),
            }
        })();
        let outcome = match outcome {
            Ok(()) => Ok(()),
            // gone there already (deleted in Outlook): nothing left to do
            Err(Error::Other(e)) if job.action != Action::Create && (e.contains(" 404") || e.contains("ErrorItemNotFound")) => Ok(()),
            Err(e) => Err(e.to_string()),
        };
        let stop = matches!(&outcome, Err(e) if e == "canceled");
        if let (Some(old), Some((_, new))) = (&server_id, ids.iter().find(|(f, _)| *f == job.folder)) {
            if old != new {
                renumbered.insert(old.clone(), new.clone());
            }
        }
        done.push(FolderDone { op: job.op, ids, outcome });
        if stop {
            break;
        }
    }
    client.set_mailbox(None);
    done
}

/// Makes the folder changes on an IMAP server, in a session already open.
pub fn carry_out_imap(session: &mut crate::imap_sync::Session, delimiter: &str, jobs: &[FolderJob]) -> Vec<FolderDone> {
    use crate::imap_changes::encode_utf7;
    let mut done = Vec::with_capacity(jobs.len());
    for job in jobs {
        let mut ids = Vec::new();
        // a name under its parent's server name (the parent made first where it isn't there)
        let name_under = |session: &mut crate::imap_sync::Session, parent_steps: &[FolderStep], name: &str, ids: &mut Vec<(i64, String)>| -> Result<String> {
            let mut parent: Option<String> = None;
            for step in parent_steps {
                let id = match &step.server_id {
                    Some(id) => id.clone(),
                    None => {
                        let n = match &parent {
                            Some(p) => format!("{p}{delimiter}{}", encode_utf7(&step.name)),
                            None => encode_utf7(&step.name),
                        };
                        let _ = session.create(&n);
                        let _ = session.subscribe(&n);
                        ids.push((step.folder, n.clone()));
                        n
                    }
                };
                parent = Some(id);
            }
            Ok(match parent {
                Some(p) => format!("{p}{delimiter}{}", encode_utf7(name)),
                None => encode_utf7(name),
            })
        };
        let (parents, last) = job.path.split_at(job.path.len().saturating_sub(1));
        let name = last.first().map(|s| s.name.clone()).unwrap_or_default();
        let outcome = (|| -> Result<()> {
            match (job.action, &job.server_id) {
                (Action::Create, _) | (Action::Rename | Action::Move, None) => {
                    let full = name_under(session, parents, &name, &mut ids)?;
                    if let Err(e) = session.create(&full) {
                        let exists = session.list(Some(""), Some(&full)).map(|l| l.iter().next().is_some()).unwrap_or(false);
                        if !exists {
                            return Err(Error::Other(format!("making the folder {name}: {e}")));
                        }
                    }
                    let _ = session.subscribe(&full);
                    ids.push((job.folder, full));
                    Ok(())
                }
                (Action::Rename | Action::Move, Some(old)) => {
                    let full = name_under(session, parents, &name, &mut ids)?;
                    session.rename(old, &full).map_err(|e| Error::Other(format!("renaming the folder: {e}")))?;
                    let _ = session.subscribe(&full);
                    ids.push((job.folder, full));
                    Ok(())
                }
                (Action::Delete, Some(old)) => {
                    let trash = job.trash.clone().unwrap_or_else(|| "Trash".into());
                    let full = format!("{trash}{delimiter}{}", encode_utf7(&name));
                    session.rename(old, &full).map_err(|e| Error::Other(format!("moving the folder to the Trash: {e}")))?;
                    let _ = session.subscribe(&full);
                    ids.push((job.folder, full));
                    Ok(())
                }
                (Action::Delete, None) => Ok(()),
            }
        })();
        done.push(FolderDone { op: job.op, ids, outcome: outcome.map_err(|e| e.to_string()) });
    }
    done
}

/// Records what the folder changes did (the writer's side): folders' server ids, the changes
/// done taken off the queue, failures counted. Returns (done, failed, last error).
pub fn record(library: &Library, done: &[FolderDone]) -> Result<(u64, u64, Option<String>)> {
    let conn = &library.conn;
    let (mut ok, mut failed, mut error) = (0, 0, None);
    library.in_transaction(|| {
        for d in done {
            for (folder, id) in &d.ids {
                let (old, account, path): (Option<String>, i64, String) =
                    conn.query_row("SELECT server_id, account, path FROM folders WHERE id = ?1", params![folder], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
                conn.execute("UPDATE folders SET server_id = ?2 WHERE id = ?1", params![folder, id])?;
                // (IMAP: the folders inside were renamed with it there; their server names are the
                // old name plus the delimiter and their own, so they take the new name in front.
                // Microsoft's and Google's ids don't start with the parent's: untouched.)
                if let Some(old) = old.filter(|o| o != id && !o.is_empty()) {
                    conn.execute(
                        "UPDATE folders SET server_id = ?3 || substr(server_id, length(?2) + 1) \
                         WHERE account = ?1 AND path LIKE ?4 || '/%' AND substr(server_id, 1, length(?2)) = ?2 AND length(server_id) > length(?2) + 1",
                        params![account, old, id, path],
                    )?;
                }
            }
            match &d.outcome {
                Ok(()) => {
                    conn.execute("DELETE FROM pending_ops WHERE id = ?1", params![d.op])?;
                    ok += 1;
                }
                Err(e) if e == "canceled" => {}
                Err(e) => {
                    conn.execute("UPDATE pending_ops SET attempts = attempts + 1, last_error = ?2 WHERE id = ?1", params![d.op, e])?;
                    failed += 1;
                    error = Some(e.clone());
                }
            }
        }
        Ok(())
    })?;
    Ok((ok, failed, error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Access;
    use crate::progress::Silent;

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        library.conn.execute("INSERT INTO accounts (id, kind, address, name, created) VALUES (7, 'graph', 'me@x.com', '', 0)", []).unwrap_or_else(|_| {
            library.conn.execute("INSERT INTO accounts (id, kind, address) VALUES (7, 'graph', 'me@x.com')", []).unwrap()
        });
        (dir, library)
    }

    #[test]
    fn folders_are_made_renamed_and_deleted_here_and_queued() {
        let (_dir, l) = library();
        db::ensure_folder(&l.conn, 7, "Deleted Items").unwrap();
        let id = l.create_folder(7, "Projects/Old").unwrap();
        let ops = |l: &Library| -> Vec<String> {
            let mut stmt = l.conn.prepare("SELECT json_extract(payload, '$.action') FROM pending_ops WHERE kind = 'folder-change' ORDER BY id").unwrap();
            stmt.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        assert_eq!(ops(&l), vec!["create"]);
        // renamed before it reached the server: made there with its new name (no rename queued)
        assert_eq!(l.rename_folder(id, "Older").unwrap(), "Projects/Older");
        assert_eq!(ops(&l), vec!["create"]);
        // on the server now: a rename is queued; the folders inside go with it
        l.conn.execute("UPDATE folders SET server_id = 'S' || id", []).unwrap();
        l.conn.execute("DELETE FROM pending_ops", []).unwrap();
        let inside = l.create_folder(7, "Projects/Older/Inner").unwrap();
        l.conn.execute("DELETE FROM pending_ops", []).unwrap();
        let projects: i64 = l.conn.query_row("SELECT id FROM folders WHERE path = 'Projects'", [], |r| r.get(0)).unwrap();
        assert_eq!(l.rename_folder(projects, "Work").unwrap(), "Work");
        let inner: String = l.conn.query_row("SELECT path FROM folders WHERE id = ?1", [inside], |r| r.get(0)).unwrap();
        assert_eq!(inner, "Work/Older/Inner");
        assert_eq!(ops(&l), vec!["rename"]);
        // deleted: into Deleted Items, with what's inside
        assert_eq!(l.delete_folder(projects).unwrap().as_deref(), Some("Deleted Items/Work"));
        let inner: String = l.conn.query_row("SELECT path FROM folders WHERE id = ?1", [inside], |r| r.get(0)).unwrap();
        assert_eq!(inner, "Deleted Items/Work/Older/Inner");
        assert_eq!(ops(&l), vec!["rename", "delete"]);
        // the server's own folders and the Online Archive: never
        let inbox = l.create_folder(7, "Inbox").unwrap();
        assert!(l.rename_folder(inbox, "In").is_err() && l.delete_folder(inbox).is_err());
        assert!(l.create_folder(7, "Online Archive/X").is_err());
        assert!(l.rename_folder(id, "a/b").is_err());
    }

    #[test]
    fn mailboxes_named_alike_but_for_capitals_are_one() {
        let (_dir, l) = library();
        // looked up whatever the capitals: the spam filter's "Eudora-Dev" and Auto-Sort's "eudora-dev"
        let a = db::ensure_folder(&l.conn, 7, "Lists/Eudora-Dev").unwrap();
        assert_eq!(db::ensure_folder(&l.conn, 7, "lists/eudora-dev").unwrap(), a);
        assert_eq!(db::ensure_folder(&l.conn, 7, "LISTS/Eudora-Dev/Old").unwrap(), db::ensure_folder(&l.conn, 7, "Lists/Eudora-Dev/Old").unwrap());
        // twins made before this: joined, a message in both kept once, the one on the server kept
        let put = |n: i64, folder: i64| {
            let _ = l.conn.execute(
                "INSERT INTO messages (id, content_hash, message_id, date, date_source, from_display, subject, snippet, size, attachment_count, parse_status, pack, pack_offset, pack_len, added)
                 VALUES (?1, ?2, ?3, 1, 0, '', 's', '', 1, 0, 0, 0, 0, 0, 1)",
                params![n, format!("h{n}").into_bytes(), format!("<{n}@x>")],
            );
            l.conn.execute("INSERT INTO locations (message, folder, date) VALUES (?1, ?2, 1)", params![n, folder]).unwrap();
        };
        let lists: i64 = l.conn.query_row("SELECT id FROM folders WHERE path = 'Lists'", [], |r| r.get(0)).unwrap();
        l.conn.execute("INSERT INTO folders (account, path, name, parent) VALUES (7, 'Lists/eudora-dev', 'eudora-dev', ?1)", [lists]).unwrap();
        let b = l.conn.last_insert_rowid();
        l.conn.execute("INSERT INTO folders (account, path, name, parent) VALUES (7, 'Lists/eudora-dev/old', 'old', ?1)", [b]).unwrap();
        let b_old = l.conn.last_insert_rowid();
        l.conn.execute("INSERT INTO folders (account, path, name, parent) VALUES (7, 'Lists/eudora-dev/New', 'New', ?1)", [b]).unwrap();
        let b_new = l.conn.last_insert_rowid();
        l.conn.execute("UPDATE folders SET server_id = 'S1' WHERE id = ?1", [b]).unwrap();
        put(1, a);
        put(1, b);
        put(2, b);
        put(3, b_old);
        assert_eq!(l.join_case_twins().unwrap(), 2);
        let paths: Vec<String> = {
            let mut stmt = l.conn.prepare("SELECT path FROM folders WHERE account = 7 ORDER BY path").unwrap();
            stmt.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        // (the one on the server kept, with its spelling)
        assert_eq!(paths, vec!["Lists", "Lists/eudora-dev", "Lists/eudora-dev/New", "Lists/eudora-dev/old"]);
        let in_b: Vec<i64> = {
            let mut stmt = l.conn.prepare("SELECT message FROM locations WHERE folder = ?1 ORDER BY message").unwrap();
            stmt.query_map([b], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        assert_eq!(in_b, vec![1, 2]);
        let old_mail: i64 = l.conn.query_row("SELECT COUNT(*) FROM locations l JOIN folders f ON f.id = l.folder WHERE f.path = 'Lists/eudora-dev/old'", [], |r| r.get(0)).unwrap();
        assert_eq!(old_mail, 1);
        let new_parent: i64 = l.conn.query_row("SELECT parent FROM folders WHERE id = ?1", [b_new], |r| r.get(0)).unwrap();
        assert_eq!(new_parent, b);
        assert_eq!(l.join_case_twins().unwrap(), 0);
    }

    #[test]
    fn classic_mailboxes_imported_under_two_names_are_joined() {
        let (_dir, l) = library();
        l.conn.execute("INSERT INTO accounts (id, kind, address, name, created) VALUES (8, 'eudora', 'old@x.com', '', 0)", []).unwrap();
        let f = |p: &str| db::ensure_folder(&l.conn, 8, p).unwrap();
        let (fol, fol_911, fol_only, plain_911) = (f("356Stuff.fol"), f("356Stuff.fol/911"), f("356Stuff.fol/Only.mbx"), f("356Stuff/911"));
        let server = f("Work.fol/Projects");
        let put = |n: i64, folder: i64| {
            l.conn.execute(
                "INSERT OR IGNORE INTO messages (id, content_hash, message_id, date, date_source, from_display, subject, snippet, size, attachment_count, parse_status, pack, pack_offset, pack_len, added)
                 VALUES (?1, ?2, ?3, 1, 0, '', 's', '', 1, 0, 0, 0, 0, 0, 1)",
                params![n, format!("h{n}").into_bytes(), format!("<{n}@x>")],
            ).unwrap();
            l.conn.execute("INSERT INTO locations (message, folder, date) VALUES (?1, ?2, 1)", params![n, folder]).unwrap();
        };
        put(1, fol_911); // only under the classic name
        put(2, fol_911); // under both
        put(2, plain_911);
        put(3, fol_only);
        put(4, server);
        // a server account's folder is never touched
        let g = db::ensure_folder(&l.conn, 7, "Keep.fol").unwrap();
        assert_eq!(l.join_classic_names().unwrap(), (2, 3));
        let paths: Vec<String> = {
            let mut stmt = l.conn.prepare("SELECT path FROM folders WHERE account = 8 ORDER BY path").unwrap();
            stmt.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        assert_eq!(paths, vec!["356Stuff", "356Stuff/911", "356Stuff/Only", "Work", "Work/Projects"]);
        let in_911: i64 = l.conn.query_row("SELECT COUNT(*) FROM locations WHERE folder = ?1", [plain_911], |r| r.get(0)).unwrap();
        assert_eq!(in_911, 2, "each message once");
        let count: i64 = l.conn.query_row("SELECT messages FROM folder_counts WHERE folder = ?1", [plain_911], |r| r.get(0)).unwrap();
        assert_eq!(count, 2);
        let parent: Option<i64> = l.conn.query_row("SELECT parent FROM folders WHERE id = ?1", [fol_only], |r| r.get(0)).unwrap();
        let top: i64 = l.conn.query_row("SELECT id FROM folders WHERE account = 8 AND path = '356Stuff'", [], |r| r.get(0)).unwrap();
        assert_eq!(parent, Some(top));
        assert!(top != fol, "the classic name's folder joined the plain one");
        let kept: String = l.conn.query_row("SELECT path FROM folders WHERE id = ?1", [g], |r| r.get(0)).unwrap();
        assert_eq!(kept, "Keep.fol");
        assert_eq!(l.join_classic_names().unwrap(), (0, 0));
    }

    #[test]
    fn renaming_a_mailbox_points_the_rules_at_its_new_name() {
        use crate::rules::{Action, Rule};
        let (_dir, l) = library();
        l.create_folder(7, "Clients/Acme").unwrap();
        let rule = |name: &str, actions: Vec<Action>| Rule { name: name.into(), enabled: true, manual: true, all: true, actions, ..Default::default() };
        l.set_rules(&[
            rule("Acme", vec![Action::Transfer { account: Some("ME@x.com".into()), folder: "Clients/Acme".into() }]),
            rule("Classic", vec![Action::Copy { account: None, folder: "Clients.fol/Acme.mbx".into() }]),
            rule("Other account", vec![Action::Transfer { account: Some("else@y.com".into()), folder: "Clients/Acme".into() }]),
            rule("Elsewhere", vec![Action::Transfer { account: None, folder: "Clientele".into() }]),
        ])
        .unwrap();
        let top: i64 = l.conn.query_row("SELECT id FROM folders WHERE path = 'Clients'", [], |r| r.get(0)).unwrap();
        let (to, changed) = l.rename_folder_and_rules(top, "Customers").unwrap();
        assert_eq!(to, "Customers");
        assert_eq!(changed, vec!["Acme".to_string(), "Classic".to_string()]);
        let folders: Vec<String> = l
            .rules()
            .unwrap()
            .iter()
            .flat_map(|r| r.actions.iter().map(|a| match a { Action::Transfer { folder, .. } | Action::Copy { folder, .. } => folder.clone(), _ => String::new() }).collect::<Vec<_>>())
            .collect();
        assert_eq!(folders, vec!["Customers/Acme", "Customers/Acme", "Clients/Acme", "Clientele"]);
        // a rule for each message's own account stays while another account still has the old name
        db::ensure_folder(&l.conn, 7, "Old").unwrap();
        l.conn.execute("INSERT INTO accounts (id, kind, address, name, created) VALUES (8, 'imap', 'else@y.com', '', 0)", []).unwrap();
        db::ensure_folder(&l.conn, 8, "Old").unwrap();
        l.set_rules(&[rule("Own", vec![Action::Transfer { account: None, folder: "Old".into() }])]).unwrap();
        let old: i64 = l.conn.query_row("SELECT id FROM folders WHERE account = 7 AND path = 'Old'", [], |r| r.get(0)).unwrap();
        assert!(l.rename_folder_and_rules(old, "New").unwrap().1.is_empty());
    }

    #[test]
    fn a_mailbox_moves_inside_another_or_to_the_top_with_its_rules() {
        use crate::rules::{Action as R, Rule};
        let (_dir, l) = library();
        let acme = l.create_folder(7, "Clients/Acme/Invoices").unwrap();
        let _ = acme;
        let archive = l.create_folder(7, "Old/2019").unwrap();
        l.conn.execute("UPDATE folders SET server_id = 'S' || id", []).unwrap();
        l.conn.execute("DELETE FROM pending_ops", []).unwrap();
        l.set_rules(&[Rule { name: "Acme".into(), enabled: true, manual: true, all: true, actions: vec![R::Transfer { account: None, folder: "Clients/Acme/Invoices".into() }], ..Default::default() }])
            .unwrap();
        let id = |p: &str| -> i64 { l.conn.query_row("SELECT id FROM folders WHERE account = 7 AND path = ?1", [p], |r| r.get(0)).unwrap() };
        let path = |f: i64| -> String { l.conn.query_row("SELECT path FROM folders WHERE id = ?1", [f], |r| r.get(0)).unwrap() };
        let acme = id("Clients/Acme");
        let invoices = id("Clients/Acme/Invoices");
        // into another folder: what's inside goes along, the rule follows, a move is queued
        let (to, rules) = l.move_folder(acme, Some(archive)).unwrap();
        assert_eq!(to, "Old/2019/Acme");
        assert_eq!(path(invoices), "Old/2019/Acme/Invoices");
        assert_eq!(rules, vec!["Acme".to_string()]);
        let action: String = l.conn.query_row("SELECT json_extract(payload, '$.action') FROM pending_ops", [], |r| r.get(0)).unwrap();
        assert_eq!(action, "move");
        let parent: i64 = l.conn.query_row("SELECT parent FROM folders WHERE id = ?1", [acme], |r| r.get(0)).unwrap();
        assert_eq!(parent, archive);
        // to the top level
        assert_eq!(l.move_folder(acme, None).unwrap().0, "Acme");
        assert_eq!(path(invoices), "Acme/Invoices");
        // never into itself, into the Online Archive, into another account, or a special folder
        assert!(l.move_folder(acme, Some(invoices)).is_err());
        let inbox = l.create_folder(7, "Inbox").unwrap();
        assert!(l.move_folder(inbox, Some(archive)).is_err());
        let oa = db::ensure_folder(&l.conn, 7, "Online Archive/Stuff").unwrap();
        assert!(l.move_folder(acme, Some(oa)).is_err());
        l.conn.execute("INSERT INTO accounts (id, kind, address, name, created) VALUES (8, 'imap', 'else@y.com', '', 0)", []).unwrap();
        let other = db::ensure_folder(&l.conn, 8, "Elsewhere").unwrap();
        assert!(l.move_folder(acme, Some(other)).is_err());
        // a name taken where it goes
        l.create_folder(7, "Old/2019/Acme").unwrap();
        assert!(l.move_folder(acme, Some(archive)).is_err());
    }

    #[test]
    fn an_imap_folders_inside_follow_its_new_server_name() {
        let (_dir, l) = library();
        let top = l.create_folder(7, "Work").unwrap();
        let inner = l.create_folder(7, "Work/Notes").unwrap();
        l.conn.execute("UPDATE folders SET server_id = 'Work' WHERE id = ?1", [top]).unwrap();
        l.conn.execute("UPDATE folders SET server_id = 'Work.Notes' WHERE id = ?1", [inner]).unwrap();
        record(&l, &[FolderDone { op: 0, ids: vec![(top, "Old.Work".into())], outcome: Ok(()) }]).unwrap();
        let name: String = l.conn.query_row("SELECT server_id FROM folders WHERE id = ?1", [inner], |r| r.get(0)).unwrap();
        assert_eq!(name, "Old.Work.Notes");
    }

    #[test]
    fn an_empty_folder_in_the_trash_is_removed() {
        let (_dir, l) = library();
        let id = l.create_folder(7, "Deleted Items/Old").unwrap();
        assert_eq!(l.delete_folder(id).unwrap(), None);
        let left: bool = l.conn.query_row("SELECT EXISTS (SELECT 1 FROM folders WHERE id = ?1)", [id], |r| r.get(0)).unwrap();
        assert!(!left);
    }
}
