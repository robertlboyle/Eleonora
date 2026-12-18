//! Grouping a message list (Pandora's): the open list's messages under
//! headings by date (Today, Yesterday, This week, Last week, Earlier this month, by month this
//! year, then by year), by sender, or by subject (Re: / Fwd: left off), each heading with its
//! count. Worked out by the library from the list's message ids, so a list of hundreds of
//! thousands groups in seconds; the window shows the headings, folded until opened.

use std::collections::HashMap;

use chrono::{Datelike, Local, TimeZone};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::library::Library;

/// One heading and its messages (newest first).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Group {
    /// What the heading says ("Today", "Ann Smith <ann@a.com>", "Budget 2027"); for dates also
    /// a key the window translates ("today", "yesterday", "this-week", "last-week",
    /// "this-month", "month:2026-10", "year:2019", "undated").
    pub label: String,
    pub key: String,
    pub ids: Vec<i64>,
}

/// "Re: Fwd: AW: Budget" → "budget" (for grouping), with its shown form.
fn subject_key(s: &str) -> (String, String) {
    let mut t = s.trim();
    loop {
        let lower = t.to_lowercase();
        let cut = ["re:", "fw:", "fwd:", "aw:", "wg:", "sv:", "vs:", "antw:", "tr:", "rif:", "r:", "re[", "rv:"]
            .iter()
            .find(|p| lower.starts_with(**p))
            .map(|p| if p.ends_with('[') { lower.find("]:").map_or(p.len(), |i| i + 2) } else { p.len() });
        match cut {
            Some(n) => t = t[n..].trim_start(),
            None => break,
        }
    }
    let shown = if t.is_empty() { "(no subject)".to_string() } else { t.to_string() };
    (t.to_lowercase(), shown)
}

/// The date heading of a message sent at `date` (unix seconds), seen at `now`, in this
/// computer's time: (key, order: smaller = newer).
fn date_key(date: i64, now: chrono::DateTime<Local>) -> (String, i64) {
    if date <= 0 {
        return ("undated".into(), i64::MAX);
    }
    let Some(d) = Local.timestamp_opt(date, 0).single() else { return ("undated".into(), i64::MAX) };
    let today = now.date_naive();
    let day = d.date_naive();
    let days = (today - day).num_days();
    let week_start = today - chrono::Duration::days(today.weekday().num_days_from_sunday() as i64);
    if days <= 0 {
        ("today".into(), 0)
    } else if days == 1 {
        ("yesterday".into(), 1)
    } else if day >= week_start {
        ("this-week".into(), 2)
    } else if day >= week_start - chrono::Duration::days(7) {
        ("last-week".into(), 3)
    } else if day.year() == today.year() && day.month() == today.month() {
        ("this-month".into(), 4)
    } else if day.year() == today.year() {
        (format!("month:{}-{:02}", day.year(), day.month()), 100 - day.month() as i64)
    } else {
        (format!("year:{}", day.year()), 10_000 - day.year() as i64)
    }
}

impl Library {
    /// The messages `ids` under headings `by` ("date", "from", or "subject"), headings in order
    /// (dates newest first; senders and subjects most messages first).
    pub fn group_messages(&self, ids: &[i64], by: &str) -> Result<Vec<Group>> {
        let now = Local::now();
        // (id, date, from, subject) for every id, newest first
        let mut rows: Vec<(i64, i64, String, String)> = Vec::with_capacity(ids.len());
        let mut stmt = self.conn.prepare_cached(
            "SELECT m.id, m.date, COALESCE((SELECT a.address FROM message_addresses x JOIN addresses a ON a.id = x.address WHERE x.message = m.id AND x.role = 0 ORDER BY x.position LIMIT 1), ''), COALESCE((SELECT x.name FROM message_addresses x WHERE x.message = m.id AND x.role = 0 ORDER BY x.position LIMIT 1), m.from_display), m.subject
             FROM messages m WHERE m.id IN (SELECT value FROM json_each(?1))",
        )?;
        for chunk in ids.chunks(20_000) {
            let list = serde_json::to_string(chunk)?;
            let found = stmt.query_map(params![list], |r| {
                let address: String = r.get(2)?;
                let shown: String = r.get(3)?;
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, if address.is_empty() { shown } else { format!("{shown}\u{1}{address}") }, r.get::<_, String>(4)?))
            })?;
            for f in found {
                rows.push(f?);
            }
        }
        rows.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.cmp(&a.0)));
        let mut groups: Vec<Group> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        let mut order: Vec<i64> = Vec::new();
        for (id, date, from, subject) in rows {
            let (key, label, rank) = match by {
                "from" => {
                    let (shown, address) = from.split_once('\u{1}').map(|(s, a)| (s.to_string(), a.to_lowercase())).unwrap_or((from.clone(), from.to_lowercase()));
                    let label = if shown.is_empty() || shown.eq_ignore_ascii_case(&address) { address.clone() } else { format!("{shown} <{address}>") };
                    (address, label, 0)
                }
                "subject" => {
                    let (key, shown) = subject_key(&subject);
                    (key, shown, 0)
                }
                _ => {
                    let (key, rank) = date_key(date, now);
                    (key.clone(), key, rank)
                }
            };
            let n = *at.entry(key.clone()).or_insert_with(|| {
                groups.push(Group { label, key, ids: Vec::new() });
                order.push(rank);
                groups.len() - 1
            });
            groups[n].ids.push(id);
        }
        let mut indexed: Vec<(i64, Group)> = order.into_iter().zip(groups).collect();
        if by == "from" || by == "subject" {
            indexed.sort_by(|a, b| b.1.ids.len().cmp(&a.1.ids.len()).then_with(|| a.1.label.to_lowercase().cmp(&b.1.label.to_lowercase())));
        } else {
            indexed.sort_by_key(|(rank, _)| *rank);
        }
        Ok(indexed.into_iter().map(|(_, g)| g).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Access;
    use crate::{ImportOptions, Silent, import};

    #[test]
    fn lists_group_by_sender_subject_and_date() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let mut files = Vec::new();
        for (n, from, subject, date) in [
            (1, "Ann <ann@a.com>", "Budget", "Mon, 02 Jan 2023 10:00:00 +0000"),
            (2, "Ann <ANN@a.com>", "Re: Budget", "Tue, 03 Jan 2023 10:00:00 +0000"),
            (3, "bob@b.com", "Lunch", "Wed, 04 Jan 2023 10:00:00 +0000"),
        ] {
            let f = dir.path().join(format!("{n}.eml"));
            std::fs::write(&f, format!("From: {from}\r\nTo: me@x.com\r\nSubject: {subject}\r\nDate: {date}\r\nMessage-ID: <{n}@x>\r\n\r\nhi\r\n")).unwrap();
            files.push(f);
        }
        import(&mut library, &files, &ImportOptions { destination: Some("Inbox".into()), ..Default::default() }, &Silent).unwrap();
        let ids: Vec<i64> = library.conn.prepare("SELECT id FROM messages").unwrap().query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        let by_from = library.group_messages(&ids, "from").unwrap();
        assert_eq!(by_from.iter().map(|g| (g.label.as_str(), g.ids.len())).collect::<Vec<_>>(), [("Ann <ann@a.com>", 2), ("bob@b.com", 1)]);
        let by_subject = library.group_messages(&ids, "subject").unwrap();
        assert_eq!((by_subject[0].label.as_str(), by_subject[0].ids.len()), ("Budget", 2));
        let by_date = library.group_messages(&ids, "date").unwrap();
        assert_eq!((by_date.len(), by_date[0].key.as_str()), (1, "year:2023"));
        assert_eq!(subject_key("RE: Fwd: AW: Plan").1, "Plan");
    }
}
