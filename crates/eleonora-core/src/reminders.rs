//! Reminders on messages (Pandora's "Scheduled" mailbox, at a time; when it comes, Eleonora
//! brings the message back with Open, Snooze, and Done. Kept in the settings item `reminders`
//! (synced, so every computer reminds; a message is found on each by its Message-ID).

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::library::{Library, now};

const SETTING: &str = "reminders";

/// One reminder.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Reminder {
    /// Its own id (random, so two computers never give the same one).
    pub id: String,
    /// The message's Message-ID (any computer) and its id here when known.
    pub message_id: String,
    pub message: Option<i64>,
    pub subject: String,
    pub from: String,
    /// When (unix seconds).
    pub at: i64,
    pub note: String,
    /// Done (said and dismissed): kept a week, then dropped.
    pub done: bool,
    pub done_at: i64,
}

impl Library {
    fn reminders_all(&self) -> Result<Vec<Reminder>> {
        Ok(self.setting(SETTING)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
    }

    fn reminders_save(&self, list: &[Reminder]) -> Result<()> {
        self.set_setting(SETTING, &serde_json::to_string(list)?)
    }

    /// Every reminder not yet done, soonest first, each with its message's id here (None when
    /// this computer doesn't have the message).
    pub fn reminders(&self) -> Result<Vec<Reminder>> {
        let mut list: Vec<Reminder> = self.reminders_all()?.into_iter().filter(|r| !r.done).collect();
        for r in &mut list {
            r.message = self.message_by_id(&r.message_id)?;
        }
        list.sort_by_key(|r| r.at);
        Ok(list)
    }

    /// Reminders whose time has come (`now` or before).
    pub fn reminders_due(&self, at: i64) -> Result<Vec<Reminder>> {
        Ok(self.reminders()?.into_iter().filter(|r| r.at <= at).collect())
    }

    /// Remind about `message` at `at` (a message already reminded about gets the new time).
    pub fn remind(&self, message: i64, at: i64, note: &str) -> Result<Reminder> {
        let (message_id, subject, from): (String, String, String) = self
            .conn
            .query_row("SELECT message_id, subject, from_display FROM messages WHERE id = ?1", params![message], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?
            .ok_or_else(|| Error::Other("that message isn't in the library".into()))?;
        let mut list = self.reminders_all()?;
        list.retain(|r| !(r.message_id == message_id && !r.done));
        let mut random = [0u8; 12];
        getrandom::fill(&mut random).map_err(|e| Error::Other(format!("no randomness: {e}")))?;
        let id: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let r = Reminder { id, message_id, message: Some(message), subject, from, at, note: note.to_string(), done: false, done_at: 0 };
        list.push(r.clone());
        self.reminders_save(&list)?;
        Ok(r)
    }

    /// Snooze (a new time) or done.
    pub fn reminder_set(&self, id: &str, at: Option<i64>, done: bool) -> Result<()> {
        let mut list = self.reminders_all()?;
        let r = list.iter_mut().find(|r| r.id == id).ok_or_else(|| Error::Other("that reminder isn't there any more".into()))?;
        if let Some(at) = at {
            r.at = at;
        }
        if done {
            r.done = true;
            r.done_at = now();
        }
        // (done ones a week old go)
        let week_ago = now() - 7 * 86_400;
        list.retain(|r| !(r.done && r.done_at < week_ago));
        self.reminders_save(&list)
    }

    /// Takes a reminder away.
    pub fn reminder_delete(&self, id: &str) -> Result<()> {
        let mut list = self.reminders_all()?;
        list.retain(|r| r.id != id);
        self.reminders_save(&list)
    }

    fn message_by_id(&self, message_id: &str) -> Result<Option<i64>> {
        if message_id.is_empty() {
            return Ok(None);
        }
        Ok(self.conn.query_row("SELECT id FROM messages WHERE message_id = ?1 ORDER BY id LIMIT 1", params![message_id], |r| r.get(0)).optional()?)
    }
}

#[cfg(test)]
mod tests {
    use crate::library::{Access, Library, now};
    use crate::{ImportOptions, Silent, import};

    #[test]
    fn a_reminder_comes_due_snoozes_and_is_done() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let file = dir.path().join("1.eml");
        std::fs::write(&file, "From: Ann <ann@a.com>\r\nTo: me@x.com\r\nSubject: Call back\r\nMessage-ID: <1@a>\r\n\r\nPlease call.\r\n").unwrap();
        import(&mut library, &[file], &ImportOptions { destination: Some("Inbox".into()), ..Default::default() }, &Silent).unwrap();
        let id: i64 = library.conn.query_row("SELECT id FROM messages", [], |r| r.get(0)).unwrap();
        let r = library.remind(id, now() + 3600, "ask about the invoice").unwrap();
        assert!(library.reminders_due(now()).unwrap().is_empty());
        let due = library.reminders_due(now() + 3601).unwrap();
        assert_eq!((due.len(), due[0].message, due[0].subject.as_str()), (1, Some(id), "Call back"));
        library.reminder_set(&r.id, Some(now() + 7200), false).unwrap();
        assert!(library.reminders_due(now() + 3601).unwrap().is_empty(), "snoozed");
        library.reminder_set(&r.id, None, true).unwrap();
        assert!(library.reminders().unwrap().is_empty(), "done");
    }
}
