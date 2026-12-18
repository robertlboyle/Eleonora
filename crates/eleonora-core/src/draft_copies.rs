//! Drafts kept in the account's Drafts folder on its server too, so they show in Outlook, Gmail,
//! the phone, and Eleonora on other computers.
//!
//! A draft is first kept in the library, as before (`Library::save_draft`; autosave every 20 s
//! stays there only). **Save Draft** (and Save when closing) also puts a copy in the From
//! account's Drafts folder: Microsoft 365 (Graph makes a message POSTed to /messages a draft),
//! Gmail (its drafts API), IMAP (APPEND to the folder marked \Drafts, flagged \Draft). The copy's
//! place is kept in the draft (`Draft::server_copy`): saving again puts the new copy there first,
//! then deletes the old one; sending it or throwing it away deletes it. POP3 accounts, and old
//! Eudora personalities, have no Drafts folder on a server: their drafts stay here.
//!
//! The network work runs in the window, on a thread of its own (as sending does: the download
//! may be busy). A draft that can't reach its server is still saved here, and says so.
//!
//! A message in an account's Drafts folder (one written in Outlook or on the phone, or one of
//! these copies downloaded) opens for writing with **Continue Writing** (`server_copy_of`): the
//! draft then replaces that message on the server, and sending it deletes it.

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::compose::Draft;
use crate::library::Library;
use crate::{Error, Result};

/// Where a draft's copy is on its server.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerCopy {
    /// "graph", "gmail", or "imap".
    pub kind: String,
    /// The account's address: the Microsoft sign-in, the Google account, or the IMAP account.
    pub account: String,
    /// Microsoft 365: the shared mailbox it's in (None: the signed-in user's own).
    pub mailbox: Option<String>,
    /// IMAP: the Drafts folder's name as the server writes it.
    pub folder: Option<String>,
    /// The message's id (Graph, Gmail) or UID (IMAP; empty when the server couldn't say).
    pub id: String,
    /// Gmail: the draft's own id (deleting it deletes its message for good); None for a draft
    /// found in the Drafts label, which is trashed instead.
    pub draft_id: Option<String>,
}

/// A draft's copy to make on its server: everything read from the library, nothing sent yet.
pub struct DraftCopyJob {
    pub draft: i64,
    outgoing: crate::outgoing::Outgoing,
    old: Option<DraftRemoval>,
}

/// A draft's copy to delete from its server, with what reaching it needs.
pub struct DraftRemoval {
    pub copy: ServerCopy,
    imap: Option<crate::imap_sync::ImapConfig>,
}

impl Library {
    /// The copy on the server a saved draft has (None: none, or no such draft).
    pub fn draft_server_copy(&self, id: i64) -> Result<Option<ServerCopy>> {
        let payload: Option<String> = self
            .conn
            .query_row("SELECT payload FROM pending_ops WHERE id = ?1 AND kind = 'draft'", params![id], |r| r.get(0))
            .optional()?;
        Ok(payload.and_then(|p| serde_json::from_str::<serde_json::Value>(&p).ok()).and_then(|v| serde_json::from_value(v["server_copy"].clone()).ok()))
    }

    /// What putting a saved draft's copy on its server needs (None: its From has no Drafts
    /// folder on a server, such as a POP3 account).
    pub fn draft_copy_job(&self, id: i64) -> Result<Option<DraftCopyJob>> {
        let payload: Option<String> = self
            .conn
            .query_row("SELECT payload FROM pending_ops WHERE id = ?1 AND kind = 'draft'", params![id], |r| r.get(0))
            .optional()?;
        let Some(payload) = payload else { return Ok(None) };
        let draft: Draft = serde_json::from_str(&payload)?;
        if draft.from.trim().is_empty() {
            return Ok(None);
        }
        let old = draft.server_copy.clone().map(|c| self.draft_removal(c)).transpose()?;
        // (a draft on the server isn't signed or encrypted, as Outlook keeps one: only the message sent is)
        let outgoing = match self.prepare_send(Draft { sign: false, encrypt: false, ..draft }) {
            Ok(o) => o,
            // (who it's from isn't one of the accounts: nothing to keep on a server)
            Err(_) => return Ok(None),
        };
        let has_drafts = match outgoing.identity.kind.as_str() {
            "IMAP" => true,
            "Gmail" => true,
            _ => outgoing.server.is_none() && outgoing.identity.can_send,
        };
        Ok(has_drafts.then_some(DraftCopyJob { draft: id, outgoing, old }))
    }

    /// What deleting a draft's server copy needs (an IMAP account's settings).
    pub fn draft_removal(&self, copy: ServerCopy) -> Result<DraftRemoval> {
        let imap = if copy.kind == "imap" { self.imap_accounts()?.into_iter().find(|c| c.address.eq_ignore_ascii_case(&copy.account)) } else { None };
        Ok(DraftRemoval { copy, imap })
    }

    /// Records the draft's new copy. Returns false when the draft is gone meanwhile (sent, or
    /// thrown away): the caller deletes the copy just made.
    pub fn set_draft_server_copy(&self, id: i64, copy: &ServerCopy) -> Result<bool> {
        let payload: Option<String> = self
            .conn
            .query_row("SELECT payload FROM pending_ops WHERE id = ?1 AND kind = 'draft'", params![id], |r| r.get(0))
            .optional()?;
        let Some(payload) = payload else { return Ok(false) };
        let mut v: serde_json::Value = serde_json::from_str(&payload)?;
        v["server_copy"] = serde_json::to_value(copy)?;
        self.conn.execute("UPDATE pending_ops SET payload = ?2 WHERE id = ?1 AND kind = 'draft'", params![id, v.to_string()])?;
        Ok(true)
    }

    /// A message in one of an account's Drafts folders, as a draft's server copy: what
    /// Continue Writing carries, so saving replaces it there and sending deletes it.
    pub fn server_copy_of(&self, message: i64) -> Result<Option<ServerCopy>> {
        let mut stmt = self.conn.prepare(
            "SELECT a.kind, a.address, f.path, f.server_id, f.role, l.server_id FROM locations l
             JOIN folders f ON f.id = l.folder JOIN accounts a ON a.id = f.account
             WHERE l.message = ?1 AND l.server_id IS NOT NULL",
        )?;
        let rows = stmt.query_map(params![message], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, String>(5)?))
        })?;
        for row in rows {
            let (kind, address, path, folder_server, role, item) = row?;
            if !is_drafts_folder(&path, role.as_deref()) {
                continue;
            }
            let address = address.unwrap_or_default();
            let copy = match kind.as_str() {
                "graph" => ServerCopy { kind: "graph".into(), account: address, id: item, ..Default::default() },
                "graph-shared" => {
                    let signed_in = crate::graph::GraphClient::signed_in_accounts();
                    let Some(user) = signed_in.first() else { continue };
                    ServerCopy { kind: "graph".into(), account: user.clone(), mailbox: Some(address), id: item, ..Default::default() }
                }
                "gmail" => ServerCopy { kind: "gmail".into(), account: address, id: item, ..Default::default() },
                "imap" => {
                    let uid = item.rsplit(':').next().unwrap_or_default().to_string();
                    ServerCopy { kind: "imap".into(), account: address, folder: Some(folder_server.unwrap_or(path)), id: uid, ..Default::default() }
                }
                _ => continue,
            };
            return Ok(Some(copy));
        }
        Ok(None)
    }

    /// Whether a message is in one of an account's Drafts folders (for Continue Writing).
    pub fn in_drafts_folder(&self, message: i64) -> Result<bool> {
        let mut stmt = self.conn.prepare("SELECT f.path, f.role FROM locations l JOIN folders f ON f.id = l.folder WHERE l.message = ?1")?;
        let rows: Vec<(String, Option<String>)> = stmt.query_map(params![message], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows.iter().any(|(p, r)| is_drafts_folder(p, r.as_deref())))
    }
}

/// A Drafts folder: its role, or its name ("Drafts", "[Gmail]/Drafts", "INBOX.Drafts").
pub fn is_drafts_folder(path: &str, role: Option<&str>) -> bool {
    if role.is_some_and(|r| r.eq_ignore_ascii_case("drafts")) {
        return true;
    }
    let last = path.rsplit(['/', '.']).next().unwrap_or(path);
    last.eq_ignore_ascii_case("Drafts") || last.eq_ignore_ascii_case("Draft")
}

impl DraftCopyJob {
    /// Puts the draft's copy on its server, then deletes the copy it replaces. Returns the new
    /// copy and, when the old one couldn't be deleted, why (the new copy is kept either way).
    pub fn put(self) -> Result<(ServerCopy, Option<String>)> {
        let o = &self.outgoing;
        let (mime, message_id) = crate::compose::build_mime(&o.draft, &o.forwarded, chrono::Local::now())?;
        let copy = match (o.identity.kind.as_str(), &o.server) {
            ("IMAP", Some((config, _, _))) => {
                let (folder, uid) = crate::imap_sync::append_draft(config, &mime, &message_id)?;
                ServerCopy { kind: "imap".into(), account: config.address.clone(), folder: Some(folder), id: uid.map(|u| u.to_string()).unwrap_or_default(), ..Default::default() }
            }
            ("Gmail", _) => {
                // (an alias: its account's own Drafts)
                let (draft_id, id) = crate::google::GoogleClient::resume(o.identity.account())?.create_draft(&mime)?;
                ServerCopy { kind: "gmail".into(), account: o.identity.account().to_string(), id, draft_id: Some(draft_id), ..Default::default() }
            }
            (_, None) => {
                let mut client = graph_client(o.identity.account())?;
                if client.account.eq_ignore_ascii_case(o.identity.account()) {
                    let id = client.create_draft_mime(&mime)?;
                    ServerCopy { kind: "graph".into(), account: client.account.clone(), id, ..Default::default() }
                } else {
                    // a shared mailbox: its own Drafts folder
                    let mut shared = client.worker();
                    shared.set_mailbox(Some(o.identity.address.clone()));
                    let id = shared.create_draft_mime(&mime)?;
                    ServerCopy { kind: "graph".into(), account: client.account.clone(), mailbox: Some(o.identity.address.clone()), id, ..Default::default() }
                }
            }
            _ => return Err(Error::Other(format!("{} has no Drafts folder on a server", o.identity.address))),
        };
        let old_error = match &self.old {
            Some(old) if old.copy != copy => old.run().err().map(|e| e.to_string()),
            _ => None,
        };
        Ok((copy, old_error))
    }
}

/// The Microsoft sign-in that reaches `address` (its own, else the default one, for a shared
/// mailbox it opens).
fn graph_client(address: &str) -> Result<crate::graph::GraphClient> {
    let signed_in = crate::graph::GraphClient::signed_in_accounts();
    let which = signed_in.iter().find(|a| a.eq_ignore_ascii_case(address)).map(String::as_str);
    crate::graph::GraphClient::resume_best(which, crate::graph::ALL_SCOPES)
}

impl DraftRemoval {
    /// Deletes the copy from its server (it was replaced, sent, or thrown away). One already
    /// gone counts as deleted.
    pub fn run(&self) -> Result<()> {
    let copy = &self.copy;
    let gone = |e: &Error| {
        let t = e.to_string();
        t.contains("404") || t.contains("ErrorItemNotFound") || t.contains("not found") || t.contains("Not Found")
    };
    let done = match copy.kind.as_str() {
        "graph" => {
            if copy.id.is_empty() {
                return Ok(());
            }
            let mut client = graph_client(&copy.account)?;
            match &copy.mailbox {
                Some(mailbox) => {
                    let mut shared = client.worker();
                    shared.set_mailbox(Some(mailbox.clone()));
                    shared.delete_message(&copy.id)
                }
                None => client.delete_message(&copy.id),
            }
        }
        "gmail" => {
            let mut client = crate::google::GoogleClient::resume(&copy.account)?;
            match &copy.draft_id {
                Some(d) => client.delete_draft(d),
                None if !copy.id.is_empty() => client.trash(&copy.id),
                None => Ok(()),
            }
        }
        "imap" => {
            let (Some(folder), Ok(uid)) = (&copy.folder, copy.id.parse::<u32>()) else { return Ok(()) };
            let config = self.imap.as_ref().ok_or_else(|| Error::Other(format!("{} has no settings on this computer any more", copy.account)))?;
            crate::imap_sync::delete_draft(config, folder, uid)
        }
        _ => Ok(()),
    };
    match done {
        Err(e) if gone(&e) => Ok(()),
        other => other,
    }
}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Access;
    use crate::progress::Silent;

    #[test]
    fn drafts_folders_are_known_by_role_or_name() {
        assert!(is_drafts_folder("Drafts", None));
        assert!(is_drafts_folder("[Gmail]/Drafts", None));
        assert!(is_drafts_folder("INBOX.Drafts", None));
        assert!(is_drafts_folder("Brouillons", Some("drafts")));
        assert!(!is_drafts_folder("Projects/Drafting", None));
    }

    #[test]
    fn saving_again_keeps_the_server_copy_and_deleting_returns_it() {
        let dir = tempfile::tempdir().unwrap();
        let l = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let draft = serde_json::json!({ "from": "me@x.com", "subject": "one" }).to_string();
        let id = l.save_draft(None, &draft).unwrap();
        assert_eq!(l.draft_server_copy(id).unwrap(), None);
        let copy = ServerCopy { kind: "graph".into(), account: "me@x.com".into(), id: "AAA".into(), ..Default::default() };
        assert!(l.set_draft_server_copy(id, &copy).unwrap());
        // the window saves again without knowing the copy: it stays recorded
        let again = serde_json::json!({ "from": "me@x.com", "subject": "two" }).to_string();
        assert_eq!(l.save_draft(Some(id), &again).unwrap(), id);
        assert_eq!(l.draft_server_copy(id).unwrap(), Some(copy.clone()));
        let (_, _, payload) = l.drafts().unwrap().remove(0);
        assert!(payload.contains("\"two\""));
        assert_eq!(l.delete_draft(id).unwrap(), Some(copy.clone()));
        // a draft gone meanwhile: the copy just made isn't recorded
        assert!(!l.set_draft_server_copy(id, &copy).unwrap());
    }
}
