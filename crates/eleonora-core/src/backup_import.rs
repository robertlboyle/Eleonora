//! Import from an Eleonora backup: mail from another computer's library merged into this one,
//! which isn't a restore (a restore replaces the whole library with the backup's).
//!
//! Mail imported on one computer (classic Eudora folders, mbox files, Outlook .pst files) lives
//! only in that computer's library; servers don't carry it. A backup of that library holds it,
//! so this reads the backup and brings the accounts chosen into this library through the usual
//! import: each message once (the same bytes, or the same message by its Message-ID, is left
//! out: `ImportOptions::only_new`), into the account here with the same address (else a new
//! one), folders under the same names, with the marks it had (read, replied, priority, flagged).
//! Nothing else comes over: no settings, rules, passwords, or sign-ins.
//!
//! The backup is taken out into a folder beside the library (`extract_for_import`: its
//! database only to list it, everything but the search indexes to import), deleted afterward.

use std::path::{Path, PathBuf};

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::backup;
use crate::error::{Error, Result};
use crate::import::{ImportOptions, ImportReport};
use crate::library::Library;
use crate::progress::Progress;
use crate::sources::{Discovery, Source, SourceKind};

/// One account in the backup.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct BackupAccount {
    /// Its id in the backup's library.
    pub id: i64,
    pub kind: String,
    /// "Microsoft 365", "classic Eudora", "mailbox files"…
    pub kind_name: String,
    pub address: String,
    /// The name it was given there.
    pub label: String,
    pub messages: u64,
    pub folders: u64,
    /// Messages in its Trash, Junk, and Spam folders (left out unless asked).
    pub in_trash: u64,
    /// Mail only that computer had (imported files, classic Eudora, POP3): ticked at first.
    /// An account on a server (Microsoft 365, Gmail, IMAP) gets its mail from there anyway.
    pub suggested: bool,
    /// The account here its mail goes into ("" = a new one is made).
    pub joins: String,
}

/// What a backup holds, for choosing what to import.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct BackupLook {
    /// When it was made (unix seconds), by what, and on what ("phone" or "").
    pub created: i64,
    pub app: String,
    pub device: String,
    pub encrypted: bool,
    /// A backup of this very library: everything in it is here already (or was).
    pub same_library: bool,
    pub accounts: Vec<BackupAccount>,
    /// Space taking it out needs (its messages, database, and other files), and what's free.
    pub space_needed: u64,
    pub space_free: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct BackupImportOptions {
    /// The backup's accounts to import (their ids in it).
    pub accounts: Vec<i64>,
    /// Leave out Trash, Junk, and Spam folders.
    pub leave_out_trash: bool,
    /// Leave out mail already in this library (always on in the window).
    pub only_new: bool,
}

impl Default for BackupImportOptions {
    fn default() -> Self {
        BackupImportOptions { accounts: Vec::new(), leave_out_trash: true, only_new: true }
    }
}

/// What importing did, account by account.
#[derive(Clone, Debug, Default, Serialize)]
pub struct BackupImportReport {
    pub accounts: Vec<(String, ImportReport)>,
    /// New messages in all.
    pub imported: u64,
    /// Messages left out because the library had them (the same bytes, or by Message-ID).
    pub already_here: u64,
    pub messages: u64,
}

/// The kinds whose mail lives only in a library (nothing on a server brings it back).
fn only_here(kind: &str) -> bool {
    matches!(kind, "eudora" | "mbox" | "local" | "pop3" | "mailboxes")
}

/// Where a backup is taken out: beside the library (never in it: a backup made meanwhile would
/// take it in; never the system's temporary folder, often on a smaller drive).
fn scratch(root: &Path) -> PathBuf {
    let parent = root.parent().map(Path::to_path_buf).unwrap_or_else(std::env::temp_dir);
    parent.join(format!("Eleonora backup import {}", std::process::id()))
}

/// Deletes the folder a backup was taken out into, however the import ends.
struct Gone(PathBuf);
impl Drop for Gone {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An account of this library for a backup's account: the same address (a shared mailbox's
/// only when it's one there too), or, with no address, the same kind ("imported files").
fn joins(library: &Library, kind: &str, address: &str) -> Result<Option<(i64, String)>> {
    let row = if address.is_empty() {
        library.conn.query_row(
            "SELECT id, COALESCE(NULLIF(label, ''), NULLIF(address, ''), name, '') FROM accounts WHERE kind = ?1 ORDER BY id LIMIT 1",
            params![kind],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
    } else {
        library.conn.query_row(
            "SELECT id, address FROM accounts WHERE address = ?1 COLLATE NOCASE AND ((kind = 'graph-shared') = (?2 = 'graph-shared'))
             ORDER BY (kind = ?2) DESC, id LIMIT 1",
            params![address, kind],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
        )
    };
    match row {
        Ok(found) => Ok(Some(found)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// The backup's accounts, read from its database (in `root`).
fn accounts_in(library: &Library, root: &Path) -> Result<Vec<BackupAccount>> {
    let conn = rusqlite::Connection::open_with_flags(crate::library::database_file(root), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let label = if has_column(&conn, "accounts", "label") { "COALESCE(label, '')" } else { "''" };
    let mut stmt = conn.prepare(&format!("SELECT id, kind, COALESCE(address, ''), {label} FROM accounts ORDER BY position, id"))?;
    let rows: Vec<(i64, String, String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut out = Vec::new();
    for (id, kind, address, label) in rows {
        let mut folders = 0u64;
        let (mut messages, mut in_trash) = (0u64, 0u64);
        let mut f = conn.prepare("SELECT f.path, COUNT(l.message) FROM folders f LEFT JOIN locations l ON l.folder = f.id WHERE f.account = ?1 GROUP BY f.id")?;
        for row in f.query_map(params![id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (path, n) = row?;
            folders += 1;
            messages += n as u64;
            if crate::detach::place_of_folder(&path) != crate::detach::Place::Normal {
                in_trash += n as u64;
            }
        }
        if messages == 0 {
            continue;
        }
        let joins = joins(library, &kind, &address)?.map(|(_, name)| name).unwrap_or_default();
        out.push(BackupAccount {
            id,
            kind_name: crate::db::kind_name(&kind).to_string(),
            suggested: only_here(&kind),
            kind,
            address,
            label,
            messages,
            folders,
            in_trash,
            joins,
        });
    }
    Ok(out)
}

fn has_column(conn: &rusqlite::Connection, table: &str, column: &str) -> bool {
    conn.prepare(&format!("SELECT {column} FROM {table} LIMIT 0")).is_ok()
}

/// What `backup` holds: its accounts (each with how much mail and where it would go here),
/// read from its database alone.
pub fn look(library: &Library, backup: &Path, password: Option<&str>, progress: &dyn Progress) -> Result<BackupLook> {
    let (header, _) = backup::describe(backup)?;
    backup::check_password(&header, password)?;
    let dir = scratch(&library.root);
    let _ = std::fs::remove_dir_all(&dir);
    let _gone = Gone(dir.clone());
    progress.report(0, 0, &format!("Reading the backup's list of mail ({})…", crate::backup::gb(header.sizes.database)));
    backup::extract_for_import(backup, &dir, password, true, progress)?;
    let own_id: String = library.conn.query_row("SELECT value FROM meta WHERE key = 'library_id'", [], |r| r.get(0)).unwrap_or_default();
    let accounts = accounts_in(library, &dir)?;
    let parent = dir.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok(BackupLook {
        created: header.created,
        app: header.app.clone(),
        device: header.device.clone(),
        encrypted: header.encrypted,
        same_library: !own_id.is_empty() && own_id == header.library,
        accounts,
        space_needed: header.sizes.messages + header.sizes.database + header.sizes.other,
        space_free: crate::phone_sync::free_space(&parent),
    })
}

/// Imports the accounts chosen from `backup` into this library (see the module's notes).
pub fn import_backup(library: &mut Library, backup: &Path, password: Option<&str>, options: &BackupImportOptions, progress: &dyn Progress) -> Result<BackupImportReport> {
    if options.accounts.is_empty() {
        return Err(Error::Other("choose the accounts to import from the backup".into()));
    }
    let (header, _) = backup::describe(backup)?;
    backup::check_password(&header, password)?;
    let dir = scratch(&library.root);
    let _ = std::fs::remove_dir_all(&dir);
    let parent = dir.parent().map(Path::to_path_buf).unwrap_or_default();
    let needed = header.sizes.messages + header.sizes.database + header.sizes.other;
    if let Some(free) = crate::phone_sync::free_space(&parent) {
        if free < needed + (1 << 30) {
            return Err(Error::Other(format!(
                "reading the backup needs {} free beside the library ({}), and there's {}: make room and try again",
                crate::backup::gb(needed + (1 << 30)),
                parent.display(),
                crate::backup::gb(free)
            )));
        }
    }
    let _gone = Gone(dir.clone());
    backup::extract_for_import(backup, &dir, password, false, progress)?;
    let accounts = accounts_in(library, &dir)?;
    let conn = rusqlite::Connection::open_with_flags(crate::library::database_file(&dir), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut report = BackupImportReport::default();
    let chosen: Vec<&BackupAccount> = accounts.iter().filter(|a| options.accounts.contains(&a.id)).collect();
    for (n, account) in chosen.iter().enumerate() {
        if progress.canceled() {
            return Err(Error::Canceled);
        }
        let name = if account.address.is_empty() { account.kind_name.clone() } else { account.address.clone() };
        progress.report(0, 0, &format!("Importing account {} of {}: {name}", n + 1, chosen.len()));
        // its folders with mail, each a mailbox of the import
        let mut sources = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT f.id, f.path, COUNT(l.message), COALESCE(SUM(m.size), 0) FROM folders f JOIN locations l ON l.folder = f.id
             JOIN messages m ON m.id = l.message WHERE f.account = ?1 GROUP BY f.id ORDER BY f.path",
        )?;
        for row in stmt.query_map(params![account.id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, i64>(3)?)))? {
            let (folder, path, items, bytes) = row?;
            if options.leave_out_trash && crate::detach::place_of_folder(&path) != crate::detach::Place::Normal {
                continue;
            }
            sources.push(Source { kind: SourceKind::Library { folder, items: items as u64, bytes: bytes as u64 }, folder: path, files: vec![dir.clone()] });
        }
        if sources.is_empty() {
            continue;
        }
        let into = joins(library, &account.kind, &account.address)?.map(|(id, _)| id);
        let import_options = ImportOptions {
            destination: Some(String::new()),
            account: (into.is_none() && !account.address.is_empty()).then(|| account.address.clone()),
            merge_account: Some(true),
            only: Some(sources.iter().map(|s| s.folder.clone()).collect()),
            into_account: into,
            only_new: options.only_new,
            ..Default::default()
        };
        let r = crate::import::import_found(library, &[backup.to_path_buf()], Discovery { sources, skipped: Vec::new() }, &import_options, progress)?;
        report.imported += r.counts.imported;
        report.already_here += r.counts.seen.saturating_sub(r.counts.imported);
        report.messages += r.counts.seen;
        let canceled = r.canceled;
        report.accounts.push((name, r));
        if canceled {
            break;
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Access;
    use crate::progress::Silent;

    /// Mail imported on one computer comes into another's library from a backup: what the other
    /// has already is left out, the rest comes in with its marks, and nothing else changes.
    #[test]
    fn a_backup_s_imported_mail_merges_into_another_library() {
        let dir = tempfile::tempdir().unwrap();
        let first = backup::tests_support::library(&dir.path().join("a"));
        {
            let library = Library::open(&first, Access::Write, &Silent).unwrap();
            library.conn.execute("UPDATE messages SET flags = ?1 WHERE message_id = '7@b.com'", params![crate::marks::UNREAD | crate::marks::FLAGGED]).unwrap();
            library.close(&Silent).unwrap();
        }
        let dest = dir.path().join("out").join("first.eudora-backup");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        let options = backup::BackupOptions { dest: dest.clone(), password: Some("correct horse".into()), ..Default::default() };
        backup::back_up(&first, &options, &Silent).unwrap();

        // the other computer's library, with five of the same messages already
        let src = dir.path().join("b-src");
        std::fs::create_dir_all(&src).unwrap();
        let mut files = Vec::new();
        for n in 1..=5 {
            let body: String = (0..2000).map(|i| char::from(b'a' + ((i * n) % 26) as u8)).collect();
            let p = src.join(format!("{n}.eml"));
            std::fs::write(&p, format!("From: a@b.com\r\nSubject: m{n}\r\nMessage-ID: <{n}@b.com>\r\n\r\n{body}\r\n")).unwrap();
            files.push(p);
        }
        let mut library = Library::open(&dir.path().join("b").join("lib"), Access::Write, &Silent).unwrap();
        crate::import(&mut library, &files, &crate::ImportOptions::default(), &Silent).unwrap();

        assert!(look(&library, &dest, Some("wrong password"), &Silent).is_err());
        let seen = look(&library, &dest, Some("correct horse"), &Silent).unwrap();
        assert!(!seen.same_library);
        assert_eq!(seen.accounts.len(), 1);
        let account = &seen.accounts[0];
        assert_eq!((account.messages, account.suggested), (30, true));
        assert!(!account.joins.is_empty(), "the imported-files account here takes it");

        let report = import_backup(&mut library, &dest, Some("correct horse"), &BackupImportOptions { accounts: vec![account.id], ..Default::default() }, &Silent).unwrap();
        assert_eq!((report.messages, report.imported, report.already_here), (30, 25, 5));
        let count: i64 = library.conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 30, "each message once");
        let flags: i64 = library.conn.query_row("SELECT flags FROM messages WHERE message_id = '7@b.com'", [], |r| r.get(0)).unwrap();
        assert_eq!(flags & (crate::marks::UNREAD | crate::marks::FLAGGED), crate::marks::UNREAD | crate::marks::FLAGGED);
        // nothing else came over (the first library's look), and the folder it was read into is gone
        assert!(library.setting("ui:skin").unwrap().is_none());
        assert!(!scratch(&library.root).exists());
        // again: nothing new
        let again = import_backup(&mut library, &dest, Some("correct horse"), &BackupImportOptions { accounts: vec![account.id], ..Default::default() }, &Silent).unwrap();
        assert_eq!(again.imported, 0);
    }
}
