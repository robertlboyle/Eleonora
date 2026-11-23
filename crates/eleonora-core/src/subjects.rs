//! Editing a message's subject, as classic Eudora let you retitle a message you received so
//! it's easier to find.
//!
//! Only Eleonora's own record changes: the list, the message's heading, search, sorting, and
//! rules see the new subject, while the message's bytes keep the subject it came with (shown
//! as "Originally" under the new one), so nothing sent on from it (forward, redirect, export,
//! .eml / .msg) changes. Mail servers aren't told: Microsoft's and Google's let a program change
//! only a draft's subject. Settings ▸ Mail ▸ "Let me edit the subjects of messages" switches the
//! window's editing on (off at first); rules (Change subject) and programs work either way.

use rusqlite::params;

use crate::error::{Error, Result};
use crate::library::Library;

/// The setting that lets the window edit subjects ("on"; off unless set).
pub const SETTING: &str = "edit-subjects";

impl Library {
    /// The subject a message came with (from its own bytes).
    pub fn original_subject(&self, id: i64) -> Result<String> {
        let (raw, _) = self.raw_message_shown(id)?;
        Ok(crate::parse::parse(&raw, crate::parse::DateHints::default(), crate::library::now()).subject)
    }

    /// Gives a message a subject of the user's own (`None` or empty: the one it came with
    /// again). Returns the subject it has now. Search learns it when the download next brings
    /// the index up to date (within seconds while it runs).
    pub fn change_subject(&self, id: i64, subject: Option<&str>) -> Result<String> {
        let original = self.original_subject(id)?;
        let new = match subject.map(|s| crate::text_repair::clean(s.trim(), 4000)) {
            Some(s) if !s.is_empty() => s.chars().filter(|c| !c.is_control()).take(1000).collect(),
            _ => original,
        };
        let changed = self.conn.execute("UPDATE messages SET subject = ?2 WHERE id = ?1", params![id, new])?;
        if changed == 0 {
            return Err(Error::Other(format!("there's no message {id}")));
        }
        self.conn.execute("INSERT OR IGNORE INTO index_pending (message) VALUES (?1)", params![id])?;
        Ok(new)
    }

    /// The subject Eleonora shows for a message (its own, when the user or a rule gave it one).
    pub fn shown_subject(&self, id: i64) -> Result<Option<String>> {
        use rusqlite::OptionalExtension;
        Ok(self.conn.query_row("SELECT subject FROM messages WHERE id = ?1", params![id], |r| r.get(0)).optional()?)
    }
}

#[cfg(test)]
mod tests {
    use crate::library::{Access, Library};
    use crate::progress::Silent;
    use crate::{import, ImportOptions};

    #[test]
    fn a_subject_is_changed_and_given_back_without_touching_the_message() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let file = dir.path().join("1.eml");
        std::fs::write(&file, "From: ann@a.com\r\nTo: me@x.com\r\nSubject: Re: that thing\r\nMessage-ID: <1@a>\r\n\r\nHi\r\n").unwrap();
        import(&mut library, &[file], &ImportOptions { destination: Some("Inbox".into()), ..Default::default() }, &Silent).unwrap();
        let id: i64 = library.conn.query_row("SELECT id FROM messages", [], |r| r.get(0)).unwrap();
        let raw = library.raw_message(id).unwrap();

        assert_eq!(library.change_subject(id, Some("  Roof estimate, 2026\u{7}  ")).unwrap(), "Roof estimate, 2026");
        let view = library.message_view(id).unwrap();
        assert_eq!((view.subject.as_str(), view.original_subject.as_deref()), ("Roof estimate, 2026", Some("Re: that thing")));
        assert_eq!(library.raw_message(id).unwrap(), raw, "the message's bytes are untouched");
        let pending: i64 = library.conn.query_row("SELECT COUNT(*) FROM index_pending WHERE message = ?1", [id], |r| r.get(0)).unwrap();
        assert_eq!(pending, 1);

        assert_eq!(library.change_subject(id, None).unwrap(), "Re: that thing");
        assert_eq!(library.message_view(id).unwrap().original_subject, None);
        assert!(library.change_subject(999, Some("x")).is_err());
    }
}
