//! Rule tests about a message's state rather than its text (Pandora's): how
//! old it is, its status, its attachments and their names, the mailbox it's in, what the spam
//! filter made of it, whether its sender is in the address book. Each is a field of its own in
//! the rule editor, read from the library only when some rule tests it.

use rusqlite::{OptionalExtension, params};

use crate::error::Result;
use crate::library::{Library, now};
use crate::marks;

/// The fields (as the rule editor names them).
pub const AGE: &str = "«Age in Days»";
pub const STATUS: &str = "«Status»";
pub const ATTACHMENTS: &str = "«Attachments»";
pub const ATTACHMENT_NAME: &str = "«Attachment Name»";
pub const MAILBOX: &str = "«Mailbox»";
pub const SPAM_FILTER: &str = "«Spam Filter»";
pub const ADDRESS_BOOK: &str = "«Sender in Address Book»";

pub const FIELDS: &[&str] = &[AGE, STATUS, ATTACHMENTS, ATTACHMENT_NAME, MAILBOX, SPAM_FILTER, ADDRESS_BOOK];

/// Whether any of these rules tests one of the fields (so the library is read only then).
pub fn wanted(rules: &[crate::rules::Rule]) -> bool {
    rules.iter().any(|r| r.all_tests().any(|t| FIELDS.contains(&t.field.as_str())))
}

impl Library {
    /// The fields' values for message `id` in `folder` (a field with nothing has no entry, so
    /// "appears" is false: no attachments, a sender not in the address book).
    pub fn rule_facts(&self, id: i64, folder: i64) -> Result<Vec<(String, String)>> {
        let mut out = Vec::new();
        let Some((date, flags, attachments)): Option<(i64, i64, i64)> =
            self.conn.query_row("SELECT date, flags, attachment_count FROM messages WHERE id = ?1", params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?
        else {
            return Ok(out);
        };
        if date > 0 {
            out.push((AGE.into(), ((now() - date).max(0) / 86_400).to_string()));
        }
        let mut status = vec![if flags & marks::UNREAD != 0 { "unread" } else { "read" }];
        for (bit, word) in [(marks::REPLIED, "replied"), (marks::FORWARDED, "forwarded"), (marks::REDIRECTED, "redirected"), (marks::FLAGGED, "flagged")] {
            if flags & bit != 0 {
                status.push(word);
            }
        }
        out.push((STATUS.into(), status.join(" ")));
        if attachments > 0 {
            out.push((ATTACHMENTS.into(), attachments.to_string()));
        }
        let mut stmt = self.conn.prepare_cached("SELECT name FROM attachment_refs WHERE message = ?1")?;
        for name in stmt.query_map(params![id], |r| r.get::<_, String>(0))? {
            out.push((ATTACHMENT_NAME.into(), name?));
        }
        let path: Option<String> = self.conn.query_row("SELECT path FROM folders WHERE id = ?1", params![folder], |r| r.get(0)).optional()?;
        if let Some(path) = path {
            out.push((MAILBOX.into(), crate::library::shown_path(&path).to_string()));
        }
        let category: Option<String> = self.conn.query_row("SELECT category FROM triage WHERE message = ?1", params![id], |r| r.get(0)).optional()?;
        if let Some(c) = category {
            out.push((SPAM_FILTER.into(), c));
        }
        let from: Option<String> = self
            .conn
            .query_row("SELECT a.address FROM message_addresses m JOIN addresses a ON a.id = m.address WHERE m.message = ?1 AND m.role = 0 ORDER BY m.position LIMIT 1", params![id], |r| r.get(0))
            .optional()?;
        if let Some(from) = from {
            // (an address on any card: the cards keep it in their JSON)
            let known: bool = self.conn.query_row("SELECT EXISTS (SELECT 1 FROM cards WHERE instr(lower(card), ?1) > 0)", params![format!("\"{from}\"")], |r| r.get(0))?;
            if known {
                out.push((ADDRESS_BOOK.into(), from));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Access;
    use crate::rules::{Action, Rule, Test, Verb};
    use crate::{ImportOptions, Silent, import};

    #[test]
    fn rules_test_age_status_attachments_and_mailbox() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let file = dir.path().join("1.eml");
        let old = "Mon, 02 Jan 2023 10:00:00 +0000";
        std::fs::write(&file, format!("From: ann@a.com\r\nTo: me@x.com\r\nSubject: Old\r\nDate: {old}\r\nMessage-ID: <1@a>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nHi\r\n--b\r\nContent-Type: application/pdf; name=invoice.pdf\r\nContent-Disposition: attachment; filename=invoice.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--b--\r\n")).unwrap();
        import(&mut library, &[file], &ImportOptions { destination: Some("Inbox".into()), ..Default::default() }, &Silent).unwrap();
        let (id, folder): (i64, i64) = library.conn.query_row("SELECT message, folder FROM locations", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        let facts = library.rule_facts(id, folder).unwrap();
        let get = |f: &str| facts.iter().filter(|(k, _)| k == f).map(|(_, v)| v.clone()).collect::<Vec<_>>();
        assert!(get(AGE)[0].parse::<i64>().unwrap() > 300);
        assert_eq!(get(ATTACHMENT_NAME), ["invoice.pdf"]);
        assert_eq!(get(MAILBOX), ["Inbox"]);
        assert!(get(ADDRESS_BOOK).is_empty(), "no card has her address");
        // a rule over a year old with a PDF moves it
        let rule = Rule {
            name: "Old invoices".into(),
            enabled: true,
            incoming: false,
            outgoing: false,
            manual: true,
            all: true,
            tests: vec![
                Test { field: AGE.into(), verb: Verb::Greater, value: "365".into(), unless: false },
                Test { field: ATTACHMENT_NAME.into(), verb: Verb::EndsWith, value: ".pdf".into(), unless: false },
            ],
            actions: vec![Action::Transfer { account: None, folder: "Invoices".into() }],
            ..Default::default()
        };
        library.set_rules(&[rule]).unwrap();
        let report = library.run_rules_as(folder, None, true, true, false, &Silent).unwrap();
        assert_eq!(report.matched, 1);
    }
}
