//! Classic Eudora's Alt-click in a mailbox: every message with the same value as the one clicked,
//! in the column clicked (the same subject, sender, date…), gathered next to it, each keeping its
//! place in the list's order, and all of them selected.
//!
//! As classic 7.1 did it (tocview.cpp `CTocListBox::SameItemSelect`, setting `AltClickMoveSummary`,
//! on by default): the matches above the clicked message move down to just above it, those below
//! up to just below it, so they end up together in their own order; everything else keeps its
//! order. Shift+Alt-click only selects them where they are. Subjects match without "Re:" / "Fwd:"
//! and case; senders and recipients by name (else address); dates by the day.

use crate::error::{Error, Result};
use crate::library::Library;

/// A list gathered around one message.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Gathered {
    /// The list's new order (the same messages).
    pub ids: Vec<i64>,
    /// Where the matches are now: `first` .. `first + count` (gathered), and where the message
    /// clicked is.
    pub first: usize,
    pub count: usize,
    pub anchor: usize,
    /// Where the matches were in the list's order before (for selecting them without moving).
    pub matched: Vec<usize>,
}

/// A subject as matched: without "Re:" / "Fwd:" (in any language's usual forms, as often as
/// they're there), spaces evened out, any case.
fn subject_key(s: &str) -> String {
    let mut s = s.trim();
    'prefixes: loop {
        for p in ["re:", "fw:", "fwd:", "aw:", "wg:", "sv:", "tr:", "re :", "fw :", "fwd :"] {
            if s.get(..p.len()).is_some_and(|head| head.eq_ignore_ascii_case(p)) {
                s = s[p.len()..].trim_start();
                continue 'prefixes;
            }
        }
        // "[list] Re: …" keeps the list's name: a reply to it is the same thread
        break;
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

impl Library {
    /// Gathers `order` (the list as shown, top first) around message `anchor` by the value of
    /// column `key` ("subject", "from", "to", "cc", "date", "size", "status", "priority",
    /// "attachments", "label", "list"). `utc_offset`: this computer's offset in seconds, for
    /// "date" (the same day here).
    pub fn gather(&self, order: &[i64], key: &str, anchor: i64, utc_offset: i64) -> Result<Gathered> {
        let at = order.iter().position(|&id| id == anchor).ok_or_else(|| Error::Other("that message isn't in the list any more".into()))?;
        let first_person = |role: u8| {
            format!(
                "COALESCE((SELECT CASE WHEN ma.name <> '' THEN ma.name ELSE a.address END FROM message_addresses ma JOIN addresses a ON a.id = ma.address
                  WHERE ma.message = m.id AND ma.role = {role} ORDER BY ma.position LIMIT 1), '')"
            )
        };
        let value = match key {
            "subject" => "m.subject".to_string(),
            "from" => "m.from_display".into(),
            "to" => first_person(1),
            "cc" => first_person(2),
            "date" => format!("CAST((m.date + {utc_offset}) / 86400 AS TEXT)"),
            "added" => format!("CAST((m.added + {utc_offset}) / 86400 AS TEXT)"),
            "size" => "CAST(m.size / 1024 AS TEXT)".into(),
            "attachments" => "CAST(m.attachment_count AS TEXT)".into(),
            "status" => "CAST(m.flags & 15 AS TEXT)".into(),
            "priority" => "CAST((m.flags >> 8) & 7 AS TEXT)".into(),
            "list" => "COALESCE(m.list_id, '')".into(),
            "label" => "COALESCE((SELECT group_concat(label) FROM (SELECT c.label FROM categories c WHERE c.message = m.id ORDER BY c.label)), '')".into(),
            other => return Err(Error::Other(format!("messages can't be gathered by {other}"))),
        };
        let normal = |v: &str| if key == "subject" { subject_key(v) } else { v.trim().to_lowercase() };
        // each message's value (in chunks; a list of millions takes a few seconds)
        let mut values: std::collections::HashMap<i64, String> = std::collections::HashMap::with_capacity(order.len());
        for chunk in order.chunks(500) {
            let sql = format!("SELECT m.id, {value} FROM messages m WHERE m.id IN ({})", chunk.iter().map(i64::to_string).collect::<Vec<_>>().join(","));
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default())))?;
            for row in rows {
                let (id, v) = row?;
                values.insert(id, normal(&v));
            }
        }
        let wanted = values.get(&anchor).cloned().unwrap_or_default();
        let same = |id: &i64| values.get(id).is_some_and(|v| *v == wanted);
        let matched: Vec<usize> = order.iter().enumerate().filter(|(_, id)| same(id)).map(|(i, _)| i).collect();
        // the rest above it, the matches in their order, the rest below it
        let mut ids = Vec::with_capacity(order.len());
        ids.extend(order[..at].iter().filter(|id| !same(id)));
        let first = ids.len();
        ids.extend(order.iter().filter(|id| same(id)));
        let count = ids.len() - first;
        ids.extend(order[at + 1..].iter().filter(|id| !same(id)));
        let anchor_at = first + matched.iter().position(|&i| i == at).unwrap_or(0);
        Ok(Gathered { ids, first, count, anchor: anchor_at, matched })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Access;
    use crate::progress::Silent;
    use rusqlite::params;

    #[test]
    fn same_subjects_gather_around_the_one_clicked_in_their_order() {
        let dir = tempfile::tempdir().unwrap();
        let l = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let subjects = ["Lunch", "Re: Budget", "Taxes", "budget", "Fwd: RE: Budget  ", "Lunch"];
        for (i, s) in subjects.iter().enumerate() {
            let id = i as i64 + 1;
            l.conn
                .execute(
                    "INSERT INTO messages (id, content_hash, message_id, date, date_source, from_display, subject, snippet, size, attachment_count, parse_status, pack, pack_offset, pack_len, added)
                     VALUES (?1, ?2, ?3, ?4, 0, '', ?5, '', 1, 0, 0, 0, 0, 0, 1)",
                    params![id, format!("h{id}").into_bytes(), format!("<{id}@x>"), 1_000_000 - id * 100_000, s],
                )
                .unwrap();
        }
        // the list as shown: 1 to 6; clicked on 4 ("budget")
        let order = [1, 2, 3, 4, 5, 6];
        let g = l.gather(&order, "subject", 4, 0).unwrap();
        assert_eq!(g.ids, vec![1, 3, 2, 4, 5, 6]);
        assert_eq!((g.first, g.count, g.anchor), (2, 3, 3));
        assert_eq!(g.matched, vec![1, 3, 4]);
        // by sender: all empty here, so everything matches and nothing moves
        let g = l.gather(&order, "from", 2, 0).unwrap();
        assert_eq!(g.ids, order.to_vec());
        assert!(l.gather(&order, "preview", 2, 0).is_err());
    }
}
