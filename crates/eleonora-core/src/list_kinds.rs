//! Which List-Ids are real mailing lists, judged by how each list behaves across the whole
//! library, as the best mail programs do (Gmail's Forums, Fastmail, SaneBox) rather than by one
//! message's headers. A newsletter, a store's offers, and a service's notices all carry a List-Id
//! too; what they lack is conversation:
//!
//! - **Many people write to it.** A discussion list's messages come from many senders, none of
//!   them most of the time; a newsletter's from one address (or one company's few).
//! - **People answer each other.** A share of its messages are replies ("Re:").
//! - **You took part.** You've written to it.
//!
//! Your own word wins over all of that: Mailing Lists and Subscriptions' "Is a mailing list"
//! choice (setting `list-kinds`, synced: {list id: "list" | "not"}).
//!
//! Never a list: fewer than `MIN_MESSAGES`, unless you wrote to it; mail mostly addressed to
//! you rather than to the list (newsletters and spam write to you; a list's members write to
//! the list); mail the spam filter mostly called spam.
//!
//! **The list's own address is the surest sign**: every address mail is written to (To, Cc) is
//! judged the same way, so a list that adds no List-Id at all (ListMom, Majordomo, a Google
//! Group's members writing "via" it) is found by its address. Your own addresses and domains
//! (yourself, your colleagues, your shared mailboxes) are never lists; mail that came to you
//! directly as well as to the address counts against it.
//!
//! The verdicts are worked out from the database alone (sender, subject, and List-Id of every
//! message that has one: no message is read), kept in setting `list-verdicts` (this computer;
//! worked out again when a day old), and used by the spam filter, Sort Mailing Lists Again, and
//! Mailing Lists and Subscriptions.

use std::collections::{HashMap, HashSet};

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::library::{Library, now};

/// The user's own choices: list id (lowercase) → true = a mailing list, false = not one.
pub const KINDS_SETTING: &str = "list-kinds";
const VERDICTS_SETTING: &str = "list-verdicts";
/// Below this many messages it isn't a mailing list (unless you wrote to it).
pub const MIN_MESSAGES: u64 = 20;
/// The counting's rules: verdicts kept from older rules are counted again.
const RULES: u32 = 7;
/// How far back list addresses are counted.
const ADDRESS_YEARS: i64 = 2;
const STALE: i64 = 86_400;

/// What a list's mail shows.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ListStats {
    pub messages: u64,
    /// Different senders, and the busiest one's share of the messages (0 to 1).
    pub senders: u64,
    pub top_share: f32,
    /// Messages that are replies ("Re:", "AW:", "SV:"…).
    pub replies: u64,
    /// Messages you sent to it.
    pub yours: u64,
    /// Messages addressed to you (To / Cc), not to the list.
    #[serde(default)]
    pub to_you: u64,
    /// Messages the spam filter called spam or blocked.
    #[serde(default)]
    pub spam: u64,
    /// Messages sent from this address itself (not "X via List", as Google Groups writes its
    /// members' mail): a person writes from their address; a list's address only receives.
    #[serde(default)]
    pub sends: u64,
    pub last: i64,
}

impl ListStats {
    /// Whether this is a discussion list, by how it behaves.
    pub fn verdict(&self) -> Option<bool> {
        let n = self.messages.max(1) as f32;
        // mostly spam; mostly written to you too (a person's thread you're on); or a person, who
        // writes from this address
        if self.spam as f32 / n > 0.2 || self.to_you as f32 / n > 0.5 || self.sends >= 2 {
            return Some(false);
        }
        let talk = self.replies as f32 / n >= 0.1;
        if self.messages < MIN_MESSAGES {
            return Some(false);
        }
        if self.yours > 0 && self.senders >= 3 && talk {
            return Some(true); // you write to it, and so do others, answering each other
        }
        // many voices, none dominant, people answering each other
        Some(self.senders >= 3 && self.top_share <= 0.8 && talk)
    }

    /// In words, for the window ("38 people wrote 412 messages, 41% replies; you wrote 3").
    pub fn said(&self) -> String {
        let pct = if self.messages > 0 { (self.replies as f32 * 100.0 / self.messages as f32).round() as u32 } else { 0 };
        format!(
            "{} {} wrote {} message{}, {}% replies{}{}",
            self.senders,
            if self.senders == 1 { "sender" } else { "people" },
            self.messages,
            if self.messages == 1 { "" } else { "s" },
            pct,
            if self.yours > 0 { format!("; you wrote {}", self.yours) } else { String::new() },
            if self.to_you * 2 > self.messages {
                "; most addressed to you, not to the list".to_string()
            } else if self.sends >= 2 {
                format!("; {} sent from this address: a person, not a list", self.sends)
            } else {
                String::new()
            }
        )
    }
}

/// Every list's numbers and its verdict, as kept.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Verdicts {
    pub at: i64,
    #[serde(default)]
    pub rules: u32,
    pub lists: HashMap<String, ListStats>,
    /// The same, for each address mail is written to (lowercase), over the last two years.
    #[serde(default)]
    pub addresses: HashMap<String, ListStats>,
}

/// A List-Id as one key: what's inside <…>, lowercase ("Eudora-Dev <eudora-dev.hades.listmoms.net>"
/// and "eudora-dev.hades.listmoms.net" are one list).
pub fn key(list_id: &str) -> String {
    let v = list_id.trim();
    let inner = match (v.rfind('<'), v.rfind('>')) {
        (Some(a), Some(b)) if b > a => &v[a + 1..b],
        _ => v,
    };
    inner.trim().trim_matches(['<', '>', '"']).trim().to_lowercase()
}

fn is_reply(subject: &str) -> bool {
    let s = subject.trim_start().to_ascii_lowercase();
    // (a list's tag first: "[Eudora-Dev] Re: …")
    let s = if s.starts_with('[') { s.split_once(']').map(|(_, r)| r.trim_start().to_string()).unwrap_or(s) } else { s };
    ["re:", "re :", "aw:", "sv:", "antw:", "r:", "rif:", "vs:", "odp:"].iter().any(|p| s.starts_with(p))
}

impl Library {
    /// Your own choices, list id → true (a list) / false (not one).
    pub fn list_kinds(&self) -> Result<HashMap<String, bool>> {
        Ok(self.setting(KINDS_SETTING)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    /// Says a list is (Some(true)) or isn't (Some(false)) a mailing list, or lets its behavior
    /// decide again (None).
    pub fn set_list_kind(&self, list_id: &str, is_list: Option<bool>) -> Result<()> {
        let mut kinds = self.list_kinds()?;
        match is_list {
            Some(v) => kinds.insert(key(list_id), v),
            None => kinds.remove(&key(list_id)),
        };
        self.set_setting(KINDS_SETTING, &serde_json::to_string(&kinds)?)
    }

    /// The lists' numbers as kept (worked out again when a day old or `fresh`).
    pub fn list_verdicts(&self, fresh: bool) -> Result<Verdicts> {
        if !fresh {
            if let Some(v) = self.cached_list_verdicts()? {
                if now() - v.at < STALE {
                    return Ok(v);
                }
            }
        }
        self.recount_lists(&|_| {})
    }

    /// The lists' numbers as last counted, however old (None: never counted by these rules).
    /// What the window and the spam filter use, so neither ever waits for a count.
    pub fn cached_list_verdicts(&self) -> Result<Option<Verdicts>> {
        Ok(self.setting(VERDICTS_SETTING)?.and_then(|j| serde_json::from_str::<Verdicts>(&j).ok()).filter(|v| v.rules == RULES))
    }

    /// Whether the kept numbers are missing or a day old.
    pub fn list_verdicts_due(&self) -> Result<bool> {
        Ok(self.cached_list_verdicts()?.is_none_or(|v| now() - v.at >= STALE))
    }

    /// Counts the lists again and keeps the numbers, saying how far it is.
    pub fn recount_lists(&self, progress: &dyn Fn(String)) -> Result<Verdicts> {
        let v = self.count_lists(progress)?;
        // (kept when this connection may write; a reader just uses what it counted)
        let _ = self.set_setting(VERDICTS_SETTING, &serde_json::to_string(&v)?);
        Ok(v)
    }

    /// Counts every list's senders, replies, and your own messages, from the database.
    fn count_lists(&self, progress: &dyn Fn(String)) -> Result<Verdicts> {
        progress("Counting mailing lists: their List-Ids".into());
        let own: HashSet<String> = self.own_addresses()?.into_iter().map(|a| a.to_lowercase()).collect();
        let mut stmt = self.conn.prepare(
            "SELECT m.list_id, COALESCE(a.address, ''), m.subject, m.date,
                    COALESCE((SELECT group_concat(lower(ta.address), ' ') FROM message_addresses tm JOIN addresses ta ON ta.id = tm.address
                              WHERE tm.message = m.id AND tm.role IN (1, 2)), ''),
                    COALESCE((SELECT category IN ('spam', 'blocked') FROM triage t WHERE t.message = m.id), 0)
             FROM messages m
             LEFT JOIN message_addresses ma ON ma.message = m.id AND ma.role = 0 AND ma.position = 0
             LEFT JOIN addresses a ON a.id = ma.address
             WHERE m.list_id IS NOT NULL AND m.list_id <> ''",
        )?;
        let mut senders: HashMap<String, HashMap<String, u64>> = HashMap::new();
        let mut lists: HashMap<String, ListStats> = HashMap::new();
        let rows = stmt.query_map(params![], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, String>(4)?, r.get::<_, bool>(5)?))
        })?;
        for row in rows {
            let (list_id, from, subject, date, recipients, spam) = row?;
            let k = key(&list_id);
            if k.is_empty() {
                continue;
            }
            let from = from.to_lowercase();
            let s = lists.entry(k.clone()).or_default();
            s.messages += 1;
            s.last = s.last.max(date);
            if is_reply(&subject) {
                s.replies += 1;
            }
            if own.contains(&from) {
                s.yours += 1;
            } else if recipients.split(' ').any(|r| own.contains(r)) {
                s.to_you += 1;
            }
            if spam {
                s.spam += 1;
            }
            *senders.entry(k).or_default().entry(from).or_default() += 1;
        }
        for (k, s) in lists.iter_mut() {
            if let Some(by) = senders.get(k) {
                s.senders = by.len() as u64;
                let top = by.values().copied().max().unwrap_or(0);
                s.top_share = if s.messages > 0 { top as f32 / s.messages as f32 } else { 0.0 };
            }
        }
        let addresses = self.count_list_addresses(&own, progress)?;
        Ok(Verdicts { at: now(), rules: RULES, lists, addresses })
    }

    /// Counts each address mail is written to: who writes to it, replies, your own posts, and how
    /// often you got the same mail directly too. Your own addresses and domains are left out.
    /// Two straight reads (each message once, then every recipient in message order), never a
    /// lookup per message.
    fn count_list_addresses(&self, own: &HashSet<String>, progress: &dyn Fn(String)) -> Result<HashMap<String, ListStats>> {
        let mut mine: HashSet<String> = own.clone();
        {
            let mut stmt = self.conn.prepare("SELECT lower(address) FROM accounts WHERE address IS NOT NULL")?;
            mine.extend(stmt.query_map([], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()));
        }
        let domains: HashSet<String> =
            own.iter().filter_map(|a| a.split('@').nth(1)).map(crate::triage_decide::org_domain).filter(|d| !d.is_empty()).collect();
        let since = now() - ADDRESS_YEARS * 365 * 86_400;
        // each message: sender, reply, date, spam
        struct Msg {
            from: String,
            /// Who wrote it: the address, or for "Ann Smith via Steering Committee" (Google Groups
            /// sends members' mail from the list's own address) the person's name.
            who: String,
            reply: bool,
            date: i64,
            spam: bool,
            via: bool,
        }
        let mut messages: HashMap<i64, Msg> = HashMap::new();
        {
            let mut stmt = self.conn.prepare(
                "SELECT m.id, COALESCE(fa.address, ''), m.subject, m.date, COALESCE(t.category IN ('spam', 'blocked'), 0), m.from_display
                 FROM messages m
                 LEFT JOIN message_addresses fm ON fm.message = m.id AND fm.role = 0 AND fm.position = 0
                 LEFT JOIN addresses fa ON fa.id = fm.address
                 LEFT JOIN triage t ON t.message = m.id
                 WHERE m.date >= ?1",
            )?;
            let rows = stmt.query_map(params![since], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?, r.get::<_, bool>(4)?, r.get::<_, Option<String>>(5)?))
            })?;
            for row in rows {
                let (id, from, subject, date, spam, display) = row?;
                let display = display.unwrap_or_default().to_lowercase();
                let via = display.contains(" via ");
                let from = from.to_lowercase();
                let who = if via { display.split(" via ").next().unwrap_or("").trim_matches(['\'', '"', ' ']).to_string() } else { from.clone() };
                messages.insert(id, Msg { from, who, reply: is_reply(&subject), date, spam, via });
                if messages.len() % 50_000 == 0 {
                    progress(format!("Counting mailing lists: reading message {} of the last two years", messages.len()));
                }
            }
        }
        let total = messages.len();
        // every recipient, message by message
        let mut stats: HashMap<String, ListStats> = HashMap::new();
        let mut senders: HashMap<String, HashMap<String, u64>> = HashMap::new();
        let mut tally = |id: i64, to: &[String]| {
            let Some(m) = messages.get(&id) else { return };
            // (written to you, or to a colleague: a thread among people, not a list)
            let direct = to.iter().any(|a| mine.contains(a) || domains.contains(&crate::triage_decide::org_domain(a.rsplit('@').next().unwrap_or(""))));
            for addr in to {
                let domain = addr.rsplit('@').next().unwrap_or("");
                if mine.contains(addr) || (*addr == m.from && !m.via) || domains.contains(&crate::triage_decide::org_domain(domain)) {
                    continue;
                }
                let s = stats.entry(addr.clone()).or_default();
                s.messages += 1;
                s.last = s.last.max(m.date);
                if m.reply {
                    s.replies += 1;
                }
                if own.contains(&m.from) {
                    s.yours += 1;
                } else if direct {
                    s.to_you += 1;
                }
                if m.spam {
                    s.spam += 1;
                }
                *senders.entry(addr.clone()).or_default().entry(m.who.clone()).or_default() += 1;
            }
        };
        {
            let mut stmt = self.conn.prepare(
                "SELECT ma.message, a.address FROM message_addresses ma JOIN addresses a ON a.id = ma.address
                 WHERE ma.role IN (1, 2) AND ma.message IN (SELECT id FROM messages WHERE date >= ?1)
                 ORDER BY ma.message",
            )?;
            let rows = stmt.query_map(params![since], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            let (mut current, mut to, mut done) = (-1i64, Vec::<String>::new(), 0usize);
            for row in rows {
                let (id, address) = row?;
                if id != current {
                    if current >= 0 {
                        tally(current, &to);
                        done += 1;
                        if done % 50_000 == 0 {
                            progress(format!("Counting mailing lists: message {done} of {total}"));
                        }
                    }
                    current = id;
                    to.clear();
                }
                to.push(address.to_lowercase());
            }
            if current >= 0 {
                tally(current, &to);
            }
        }
        // how often each address writes itself (a person) rather than only being written to
        for m in messages.values() {
            if !m.via {
                if let Some(s) = stats.get_mut(&m.from) {
                    s.sends += 1;
                }
            }
        }
        // only what could be a list is kept (the rest is people you were copied with)
        stats.retain(|_, s| s.messages >= MIN_MESSAGES || s.yours > 0);
        for (k, s) in stats.iter_mut() {
            if let Some(by) = senders.get(k) {
                s.senders = by.len() as u64;
                let top = by.values().copied().max().unwrap_or(0);
                s.top_share = if s.messages > 0 { top as f32 / s.messages as f32 } else { 0.0 };
            }
        }
        // (one only you wrote to is a person)
        stats.retain(|_, s| s.senders >= 2);
        Ok(stats)
    }
}

/// The verdicts a sorting round uses: your choices first, then each list's behavior.
#[derive(Clone, Debug, Default)]
pub struct ListJudge {
    pub kinds: HashMap<String, bool>,
    pub verdicts: HashMap<String, bool>,
    /// List addresses judged to be lists (lowercase).
    pub addresses: HashSet<String>,
}

impl ListJudge {
    pub fn load(library: &Library) -> Result<ListJudge> {
        Ok(ListJudge::of(library.list_kinds()?, &library.cached_list_verdicts()?.unwrap_or_default()))
    }

    /// From your choices and the lists' counts.
    pub fn of(kinds: HashMap<String, bool>, all: &Verdicts) -> ListJudge {
        let verdicts = all.lists.iter().filter_map(|(k, s)| s.verdict().map(|v| (k.clone(), v))).collect();
        let addresses = all.addresses.iter().filter(|(k, s)| kinds.get(*k).copied().unwrap_or_else(|| s.verdict() == Some(true))).map(|(k, _)| k.clone()).collect();
        ListJudge { kinds, verdicts, addresses }
    }

    /// Whether mail with this List-Id is a mailing list's (None: let the headers decide).
    pub fn judge(&self, list_id: &str) -> Option<bool> {
        let k = key(list_id);
        self.kinds.get(&k).or_else(|| self.verdicts.get(&k)).copied()
    }

    /// The list address a message is written to, if any (your choice first, then each
    /// address's behavior).
    pub fn list_address<'a>(&self, recipients: &'a [String]) -> Option<&'a str> {
        recipients.iter().map(String::as_str).find(|a| self.kinds.get(*a).copied().unwrap_or_else(|| self.addresses.contains(*a)))
    }

    /// Whether a message is a mailing list's: written to a list's address, else by its List-Id.
    pub fn judge_message(&self, list_id: Option<&str>, recipients: &[String]) -> Option<bool> {
        if self.list_address(recipients).is_some() {
            return Some(true);
        }
        list_id.and_then(|l| self.judge(l))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_judged_by_its_voices_and_replies() {
        let st = |messages, senders, top_share, replies, yours, to_you, spam| ListStats { messages, senders, top_share, replies, yours, to_you, spam, sends: 0, last: 0 };
        assert_eq!(st(400, 38, 0.12, 160, 0, 20, 0).verdict(), Some(true)); // a discussion list
        assert_eq!(st(120, 1, 1.0, 0, 0, 0, 0).verdict(), Some(false)); // a newsletter
        assert_eq!(st(300, 4, 0.9, 2, 0, 0, 0).verdict(), Some(false)); // a store
        assert_eq!(st(3, 2, 0.6, 1, 1, 0, 0).verdict(), Some(false)); // too few, even though you wrote to it
        assert_eq!(st(12, 6, 0.3, 4, 0, 0, 0).verdict(), Some(false)); // too few messages
        assert_eq!(st(200, 150, 0.02, 30, 0, 190, 0).verdict(), Some(false)); // rotating senders, all to you: spam
        assert_eq!(st(200, 40, 0.1, 50, 0, 0, 100).verdict(), Some(false)); // mostly spam
        assert_eq!(key("Eudora-Dev <eudora-dev.hades.listmoms.net>"), "eudora-dev.hades.listmoms.net");
        assert_eq!(key("<NANOG.nanog.org>"), "nanog.nanog.org");
        assert!(is_reply("[Eudora-Dev] Re: import"));
        // a list found by the address its members write to, with no List-Id
        let mut all = Verdicts::default();
        all.addresses.insert("eudora-dev@hades.listmoms.net".into(), st(292, 13, 0.3, 120, 4, 2, 0));
        all.addresses.insert("ann@example.com".into(), st(40, 3, 0.9, 5, 0, 38, 0)); // a person you're copied with
        let judge = ListJudge::of(HashMap::new(), &all);
        let to = |a: &str| vec!["pat@corp.example".to_string(), a.to_string()];
        assert_eq!(judge.list_address(&to("eudora-dev@hades.listmoms.net")), Some("eudora-dev@hades.listmoms.net"));
        assert_eq!(judge.judge_message(None, &to("eudora-dev@hades.listmoms.net")), Some(true));
        assert_eq!(judge.judge_message(None, &to("ann@example.com")), None);
        // a person in group threads you write to: they write from their address
        assert_eq!(ListStats { sends: 300, ..st(800, 29, 0.4, 600, 400, 100, 0) }.verdict(), Some(false));
        // many people, almost no replies: an inbox, not a discussion
        assert_eq!(st(52_000, 1446, 0.05, 500, 2, 0, 0).verdict(), Some(false));
        // your word wins
        let judge = ListJudge::of(HashMap::from([("eudora-dev@hades.listmoms.net".to_string(), false)]), &all);
        assert_eq!(judge.judge_message(None, &to("eudora-dev@hades.listmoms.net")), None);
        assert!(!is_reply("Weekly deals"));
    }
}
