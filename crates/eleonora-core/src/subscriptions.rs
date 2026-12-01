//! Subscriptions: every legitimate mailing list, marketing and notification sender in one place,
//! and a way out of each.
//!
//! A subscription = mail carrying an unsubscribe header (List-Unsubscribe) in the last year,
//! grouped by its mailing list (List-Id) or else its sender's organization. Only senders that
//! prove who they are (DMARC or a DKIM signature) and that the spam filter and the fraud check
//! don't flag are listed: unsubscribing from spam only tells the spammer the address is read.
//!
//! Unsubscribing: the standard one-click (RFC 8058: List-Unsubscribe-Post) is done by Eleonora; a
//! web page is opened in the browser; an address gets a message the user sends. Each one is
//! remembered (setting "unsubscribed"), so mail that keeps coming is plain to see.

use std::collections::HashMap;

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::library::{Library, now};

/// How far back a subscription is looked for.
const YEAR: i64 = 365 * 86_400;

/// Newsletter and group services that send many people's lists from one domain: each sender
/// address there is a subscription of its own.
const PLATFORMS: &[&str] = &[
    "substack.com", "beehiiv.com", "ghost.io", "buttondown.email", "buttondown.com", "convertkit.com", "kit.com", "mailchi.mp", "groups.io",
    "googlegroups.com", "medium.com", "patreon.com", "tinyletter.com", "revue.email", "mailerlite.com", "flodesk.com",
];

/// How to leave one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "how", rename_all = "kebab-case")]
pub enum Way {
    /// Eleonora does it: an HTTPS POST to this address (RFC 8058).
    OneClick { url: String },
    /// The sender's unsubscribe / manage-subscription page, opened in the browser.
    Page { url: String },
    /// A message to this address (the user sends it).
    Email { address: String, subject: String },
}

#[derive(Clone, Debug, Serialize)]
pub struct Subscription {
    /// What groups it: its List-Id, else its sender's organization domain (or address).
    pub key: String,
    /// The sender's name as its newest message shows it.
    pub name: String,
    pub address: String,
    pub list_id: Option<String>,
    /// Messages in the last year, and in the last 30 days.
    pub year: u64,
    pub month: u64,
    pub first: i64,
    pub last: i64,
    /// The newest message (what the way out is read from).
    pub newest: i64,
    /// The mailbox it arrives in (its newest message's account).
    pub mailbox: String,
    /// Marketing, notification or mailing list (the spam filter's reading of its newest message).
    pub kind: String,
    pub way: Option<Way>,
    /// When the user unsubscribed (and mail since: still coming).
    pub unsubscribed: Option<i64>,
    pub since_unsubscribed: u64,
    /// A list's behavior in words ("38 people wrote 412 messages, 41% replies"), and your own
    /// choice for it (None: its behavior decides).
    pub list_stats: Option<String>,
    pub list_choice: Option<bool>,
    /// A list's own name ("Eudora-Dev", from its List-Id), and how many people wrote to it: a
    /// list is shown by its name, never by whoever wrote last.
    pub list_name: Option<String>,
    pub people: u64,
    /// The accounts its mail arrives in (address, lowercase) with (12 months, 30 days) in each, so
    /// the window can show and act on chosen accounts only.
    pub accounts: std::collections::BTreeMap<String, (u64, u64)>,
    /// Your own choice of its kind ("list", "notifications", "marketing"), when you made one.
    pub kind_choice: Option<String>,
    /// A mailing list's own address, the one its members write to (eudora-dev@…): how a list
    /// with no List-Id is found, and its row's key.
    pub list_address: Option<String>,
    /// The rule of yours that already files its mail (Auto-Sort, or one you made): such a
    /// subscription is handled, and the window leaves it out.
    pub ruled: Option<String>,
}

/// The SQL test for "this subscription's message": ?2 its key, ?3 its sender, ?4 a List-Id list,
/// ?5 a list address.
const OF_SUBSCRIPTION: &str = "CASE WHEN ?5 THEN EXISTS (SELECT 1 FROM message_addresses x JOIN addresses xa ON xa.id = x.address
                                              WHERE x.message = m.id AND x.role IN (1, 2) AND xa.address = ?2)
     WHEN ?4 THEN instr(lower(COALESCE(m.list_id, '')), ?2) > 0
     ELSE COALESCE(m.list_id, '') = '' AND (lower(COALESCE(a.address, '')) = ?3 OR lower(COALESCE(a.address, '')) LIKE '%@' || ?2 OR lower(COALESCE(a.address, '')) LIKE '%.' || ?2) END";

/// The SQL test for "written to this list address" (?2), on messages `m`.
const TO_LIST: &str = "EXISTS (SELECT 1 FROM message_addresses x JOIN addresses xa ON xa.id = x.address
                        WHERE x.message = m.id AND x.role IN (1, 2) AND xa.address = ?2)";

/// Your kinds for senders and lists: subscription key → "notifications" | "marketing". Mailing
/// lists are `list_kinds`' choice. The spam filter files their mail by it too.
pub const KINDS_SETTING: &str = "subscription-kinds";

/// What groups a message into a subscription: its List-Id, else its sender's organization domain
/// (its address on a shared domain or a newsletter platform).
pub fn key_of(list_id: Option<&str>, from: &str) -> String {
    match list_id {
        Some(l) if !l.trim().is_empty() => crate::list_kinds::key(l),
        _ => {
            let from = from.to_lowercase();
            let domain = from.rsplit('@').next().unwrap_or("");
            let org = crate::triage_decide::org_domain(domain);
            if org.is_empty() || crate::triage_decide::shared(&org) || PLATFORMS.contains(&org.as_str()) { from } else { org }
        }
    }
}

/// The top folders Auto-Sort files into, one per kind. Setting `auto-sort-folders`,
/// synced.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AutoSortFolders {
    pub list: String,
    pub notifications: String,
    pub marketing: String,
    /// Categories of your own beside those three: each a Kind you can give a row, and the top
    /// folder its Auto-Sort files into.
    #[serde(default)]
    pub custom: Vec<Category>,
}

/// A category of your own: its name ("Newsletters") and its top folder.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Category {
    pub name: String,
    pub folder: String,
}

impl AutoSortFolders {
    /// A kind's top folder and the name its rules start with: "list", "notifications",
    /// "marketing", or "cat:<name>" for a category of yours.
    pub fn top_for(&self, kind: &str) -> Option<(String, String)> {
        match kind {
            "list" => Some((self.list.clone(), "Mailing list".into())),
            "notifications" => Some((self.notifications.clone(), "Notifications".into())),
            "marketing" => Some((self.marketing.clone(), "Marketing".into())),
            k => {
                let name = k.strip_prefix("cat:")?;
                self.custom.iter().find(|c| c.name.eq_ignore_ascii_case(name)).map(|c| (c.folder.clone(), c.name.clone()))
            }
        }
    }
}

impl Default for AutoSortFolders {
    fn default() -> Self {
        AutoSortFolders {
            list: crate::triage_decide::LISTS_FOLDER.into(),
            notifications: crate::triage_decide::NOTIFICATIONS_FOLDER.into(),
            marketing: crate::triage_decide::MARKETING_FOLDER.into(),
            custom: Vec::new(),
        }
    }
}

const AUTO_SORT_FOLDERS: &str = "auto-sort-folders";

/// A folder name as typed, made safe: no characters a folder can't hold, "/" for levels.
fn clean_folder_name(name: &str) -> String {
    let safe: String = name.chars().map(|c| if matches!(c, '\\' | '"' | ':' | '*' | '?' | '<' | '>' | '|') { ' ' } else { c }).collect();
    safe.split('/').map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/")
}

/// A list's name from its List-Id: the words before <…>, else the id's first part.
pub fn list_name(list_id: &str) -> String {
    let v = list_id.trim();
    let shown = v.split('<').next().unwrap_or("").trim().trim_matches('"').trim();
    if !shown.is_empty() {
        return shown.to_string();
    }
    let id = crate::list_kinds::key(v);
    id.split('.').next().unwrap_or(&id).to_string()
}

/// What `unsubscribe` did, or what the window does next.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "done", rename_all = "kebab-case")]
pub enum Outcome {
    /// Eleonora unsubscribed (one-click): the sender's answer.
    Unsubscribed { status: u16 },
    /// The window opens this page in the browser.
    OpenPage { url: String },
    /// The window opens a message to this address, ready to send.
    WriteTo { address: String, subject: String },
}

/// The way out a message offers, best first: one-click, then a page, then an address.
pub fn way_out(targets: &[String], one_click: bool) -> Option<Way> {
    let https = targets.iter().find(|t| t.to_ascii_lowercase().starts_with("https://"));
    let http = targets.iter().find(|t| t.to_ascii_lowercase().starts_with("http://"));
    let mail = targets.iter().find(|t| t.to_ascii_lowercase().starts_with("mailto:"));
    match (https, http, mail) {
        (Some(url), _, _) if one_click => Some(Way::OneClick { url: url.clone() }),
        (Some(url), _, _) | (None, Some(url), _) => Some(Way::Page { url: url.clone() }),
        (None, None, Some(m)) => {
            let rest = &m[7..];
            let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
            let subject = query
                .split('&')
                .find_map(|kv| kv.strip_prefix("subject=").or_else(|| kv.strip_prefix("Subject=")))
                .map(|s| s.replace("%20", " ").replace('+', " "))
                .unwrap_or_else(|| "unsubscribe".into());
            Some(Way::Email { address: address.to_string(), subject })
        }
        _ => None,
    }
}

impl Library {
    /// Every legitimate subscription with mail in the last year, the busiest first.
    pub fn subscriptions(&self) -> Result<Vec<Subscription>> {
        let Some(headers) = &self.headers else { return Ok(Vec::new()) };
        let clause = crate::header_index::Clause { name: "list-unsubscribe".into(), words: Vec::new(), negate: false };
        let since = now() - YEAR;
        // the last year's messages that have an unsubscribe link (the year's ids first: the
        // header index holds every year)
        let recent: std::collections::HashSet<u64> = {
            let mut stmt = self.conn.prepare("SELECT id FROM messages WHERE date >= ?1")?;
            stmt.query_map(params![since], |r| r.get::<_, i64>(0))?.map(|r| r.map(|i| i as u64)).collect::<rusqlite::Result<_>>()?
        };
        let mut ids: Vec<u64> = headers.matching_ids(&[clause])?.into_iter().filter(|i| recent.contains(i)).collect();
        // and every message of a mailing list (people writing to each other about a shared
        // interest), unsubscribe link or not (as last counted: the window counts again in the
        // background when they're old)
        let verdicts = self.cached_list_verdicts()?.unwrap_or_default();
        let judge = crate::list_kinds::ListJudge::of(self.list_kinds()?, &verdicts);
        {
            let mut stmt = self.conn.prepare(
                "SELECT ma.message FROM message_addresses ma JOIN addresses a ON a.id = ma.address JOIN messages m ON m.id = ma.message
                 WHERE ma.role IN (1, 2) AND a.address = ?1 AND m.date >= ?2",
            )?;
            for address in &judge.addresses {
                ids.extend(stmt.query_map(params![address, since], |r| r.get::<_, i64>(0))?.filter_map(|r| r.ok()).map(|i| i as u64));
            }
        }
        {
            let mut stmt = self.conn.prepare("SELECT id, list_id FROM messages WHERE date >= ?1 AND list_id IS NOT NULL AND list_id <> ''")?;
            let lists: Vec<(i64, String)> = stmt.query_map(params![since], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
            ids.extend(lists.into_iter().filter(|(_, l)| judge.judge(l) == Some(true)).map(|(id, _)| id as u64));
        }
        self.conn.execute_batch("CREATE TEMP TABLE IF NOT EXISTS sub_ids (id INTEGER PRIMARY KEY); DELETE FROM temp.sub_ids;")?;
        {
            let mut add = self.conn.prepare_cached("INSERT OR IGNORE INTO temp.sub_ids VALUES (?1)")?;
            self.conn.execute_batch("BEGIN")?;
            for id in &ids {
                add.execute(params![*id as i64])?;
            }
            self.conn.execute_batch("COMMIT")?;
        }
        // each message's date, sender, list, and account (shared mailboxes too: a team's list
        // such as NANOG may arrive only in noc@; the window shows them unticked at first)
        let rows: Vec<(i64, i64, String, String, Option<String>, String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT * FROM (SELECT m.id, m.date, COALESCE(a.address, ''), m.from_display, m.list_id,
                        (SELECT lower(COALESCE(ac.address, '')) FROM locations l JOIN folders f ON f.id = l.folder JOIN accounts ac ON ac.id = f.account
                          WHERE l.message = m.id ORDER BY ac.kind = 'graph-shared', l.id LIMIT 1) AS mailbox,
                        COALESCE((SELECT group_concat(lower(ta.address), ' ') FROM message_addresses tm JOIN addresses ta ON ta.id = tm.address
                                  WHERE tm.message = m.id AND tm.role IN (1, 2)), '') AS recipients
                 FROM temp.sub_ids s JOIN messages m ON m.id = s.id
                 LEFT JOIN message_addresses ma ON ma.message = m.id AND ma.role = 0 AND ma.position = 0 LEFT JOIN addresses a ON a.id = ma.address
                 WHERE m.date >= ?1) WHERE mailbox IS NOT NULL",
            )?;
            stmt.query_map(params![since], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?.collect::<rusqlite::Result<_>>()?
        };
        let own: Vec<String> = self.own_addresses()?.into_iter().map(|a| a.to_lowercase()).collect();
        let month_ago = now() - 30 * 86_400;
        let mut groups: HashMap<String, Subscription> = HashMap::new();
        for (id, date, from, display, list_id, mailbox, recipients) in rows {
            let from = from.to_lowercase();
            if from.is_empty() || own.contains(&from) {
                continue;
            }
            // a list's mail by the list's own address (whoever wrote it), else by List-Id or sender
            let recipients: Vec<String> = recipients.split(' ').filter(|a| a.contains('@')).map(str::to_string).collect();
            let list_address = judge.list_address(&recipients).map(str::to_string);
            let key = list_address.clone().unwrap_or_else(|| key_of(list_id.as_deref(), &from));
            let g = groups.entry(key.clone()).or_insert_with(|| Subscription {
                key,
                name: String::new(),
                address: String::new(),
                list_id: list_id.clone(),
                year: 0,
                month: 0,
                first: date,
                last: 0,
                newest: id,
                mailbox: String::new(),
                kind: String::new(),
                way: None,
                unsubscribed: None,
                since_unsubscribed: 0,
                list_stats: None,
                list_choice: None,
                list_name: None,
                people: 0,
                accounts: Default::default(),
                kind_choice: None,
                list_address: list_address.clone(),
                ruled: None,
            });
            g.year += 1;
            let per = g.accounts.entry(mailbox).or_default();
            per.0 += 1;
            if date >= month_ago {
                g.month += 1;
                per.1 += 1;
            }
            g.first = g.first.min(date);
            if date >= g.last {
                g.last = date;
                g.newest = id;
                g.address = from.clone();
                g.name = display.clone();
            }
        }
        let unsubscribed = self.unsubscribed()?;
        // your rules that file mail (the spam filter's own left out)
        let my_rules: Vec<crate::rules::Rule> = self.rules()?.into_iter().filter(|r| r.enabled && !r.actions.contains(&crate::rules::Action::Sort)).collect();
        let chosen_kinds = self.subscription_kinds()?;
        let stats = &verdicts.lists;
        let mut out = Vec::new();
        let mut category = self.conn.prepare_cached("SELECT category FROM triage WHERE message = ?1")?;
        // each sender's newest message read (in parallel): only the legitimate are listed, a
        // proven sender that isn't a fraud
        let checked: HashMap<i64, (bool, Option<Way>, &'static str)> = {
            use rayon::prelude::*;
            let mut locate = self.conn.prepare_cached("SELECT pack, pack_offset, pack_len FROM messages WHERE id = ?1")?;
            let places: Vec<(i64, crate::pack::Location)> =
                groups.values().filter_map(|g| locate.query_row(params![g.newest], |x| Library::location(x, 0)).ok().map(|l| (g.newest, l))).collect();
            let allowed: std::collections::HashSet<String> = {
                let mut stmt = self.conn.prepare("SELECT pattern FROM sender_rules WHERE kind = 'allow'")?;
                stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<_>>()?
            };
            let mut own_domains: Vec<String> = own.iter().filter_map(|a| a.split('@').nth(1).map(str::to_string)).collect();
            own_domains.sort();
            own_domains.dedup();
            let packs = &self.packs;
            places
                .par_iter()
                .filter_map(|(id, at)| {
                    let raw = packs.read(*at).ok()?.raw;
                    let headers = crate::header_index::read_headers(&raw);
                    let s = crate::triage::signals(&headers);
                    // a mailing list is judged by how the list behaves, never by one member's
                    // message (a list rewrites its members' mail, so their DKIM and DMARC fail)
                    let judged = s.list_id.as_deref().and_then(|l| judge.judge(l));
                    if judged == Some(true) {
                        return Some((*id, (true, way_out(&s.unsubscribe_targets, s.one_click), "Mailing list")));
                    }
                    let proven = s.dmarc.as_deref() == Some("pass") || s.dkim.as_deref() == Some("pass");
                    if !proven || s.spam_flag {
                        return Some((*id, (false, None, "")));
                    }
                    let from = s.from.to_lowercase();
                    let trusted = allowed.contains(&from) || from.rsplit_once('@').is_some_and(|(_, d)| allowed.contains(&format!("@{d}")));
                    let subject = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("Subject")).map(|(_, v)| v.clone()).unwrap_or_default();
                    let text = crate::parse::parse(&raw, crate::parse::DateHints::default(), now()).body_text;
                    let fraud = crate::phishing::warning(&s, &subject, &text, &own_domains, trusted).is_some();
                    // its kind: a mailing list only when it's a real discussion list (as the spam
                    // filter decides now: a List-Id alone is any newsletter's), a notification by
                    // a well-known sender or its subject's words, else marketing
                    let kind = if judged == Some(true) {
                        "Mailing list"
                    } else if crate::triage_known::hint(&s, &subject, true, true).is_some_and(|h| h.kind == crate::triage_known::Kind::Notification) {
                        "Notifications"
                    } else {
                        "Marketing"
                    };
                    Some((*id, (!fraud, way_out(&s.unsubscribe_targets, s.one_click), kind)))
                })
                .collect()
        };
        for mut g in groups.into_values() {
            // (a mailing list is listed whatever one member's message says)
            let (ok, way, kind) = match checked.get(&g.newest).cloned() {
                Some(c) => c,
                None if g.list_address.is_some() => (true, None, "Mailing list"),
                None => continue,
            };
            let kind = if g.list_address.is_some() { "Mailing list" } else { kind };
            if !ok && g.list_address.is_none() {
                continue;
            }
            let decided: Option<String> = category.query_row(params![g.newest], |r| r.get(0)).ok();
            let a_list = g.list_address.is_some() || kind == "Mailing list" && g.list_id.as_deref().and_then(|l| judge.judge(l)) == Some(true);
            if !a_list && matches!(decided.as_deref(), Some("spam" | "blocked")) {
                continue;
            }
            // (mail you or a filter put in Spam / Junk isn't a subscription to manage)
            let in_spam: bool = self
                .conn
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM locations l JOIN folders f ON f.id = l.folder WHERE l.message = ?1
                       AND (lower(f.path) IN ('spam', 'junk', 'junk email', 'junk e-mail', 'bulk mail')
                         OR lower(f.path) LIKE 'spam/%' OR lower(f.path) LIKE 'junk%/%' OR lower(f.path) LIKE '%/spam' OR lower(f.path) LIKE '%/junk email'))",
                    params![g.newest],
                    |r| r.get(0),
                )
                .unwrap_or(false);
            if in_spam && !a_list {
                continue;
            }
            // (a mailing list by today's test only: an older decision called any List-Id a list)
            g.kind = match (kind, decided.as_deref()) {
                ("Mailing list", _) => "Mailing list".into(),
                (_, Some("notification")) => "Notifications".into(),
                (_, Some("bulk")) => "Marketing".into(),
                (k, _) => k.into(),
            };
            g.way = way;
            if let Some(k) = chosen_kinds.get(&g.key) {
                g.kind = match k.as_str() {
                    "notifications" => "Notifications".into(),
                    "marketing" => "Marketing".into(),
                    other => other.strip_prefix("cat:").unwrap_or(other).to_string(),
                };
                g.kind_choice = Some(k.clone());
            }
            if let Some(a) = g.list_address.clone() {
                g.list_stats = verdicts.addresses.get(&a).map(|s| s.said());
                g.people = verdicts.addresses.get(&a).map(|s| s.senders).unwrap_or(0);
                g.list_name = Some(a.split('@').next().unwrap_or(&a).to_string());
                g.list_choice = judge.kinds.get(&a).copied();
                if g.list_choice == Some(true) {
                    g.kind_choice = Some("list".into());
                }
            } else if let Some(l) = &g.list_id {
                let k = crate::list_kinds::key(l);
                g.list_stats = stats.get(&k).map(|s| s.said());
                g.people = stats.get(&k).map(|s| s.senders).unwrap_or(0);
                g.list_name = Some(list_name(l));
                g.list_choice = judge.kinds.get(&k).copied();
                if g.list_choice == Some(true) {
                    g.kind_choice = Some("list".into());
                }
            }
            g.ruled = my_rules
                .iter()
                .find(|r| {
                    r.tests.iter().any(|t| {
                        let v = t.value.trim().to_lowercase();
                        !t.unless
                            && !v.is_empty()
                            && match t.field.as_str() {
                                "«Any Recipient»" | "To:" | "Cc:" => g.list_address.as_deref() == Some(v.as_str()),
                                f if f.eq_ignore_ascii_case("List-Id:") => g.list_id.as_deref().is_some_and(|l| crate::list_kinds::key(l) == crate::list_kinds::key(&v)),
                                f if f.eq_ignore_ascii_case("From:") => g.list_address.is_none() && (v == g.key || v == g.address),
                                _ => false,
                            }
                    })
                })
                .map(|r| r.name.clone());
            g.mailbox = self.message_mailbox(g.newest)?;
            if let Some(at) = unsubscribed.get(&g.key) {
                g.unsubscribed = Some(*at);
                g.since_unsubscribed = self.count_since(&g, *at)?;
            }
            out.push(g);
        }
        out.sort_by(|a, b| b.year.cmp(&a.year).then(b.last.cmp(&a.last)));
        Ok(out)
    }

    /// Messages from a subscription since a time (unsubscribed, yet still coming).
    fn count_since(&self, g: &Subscription, at: i64) -> Result<u64> {
        let n: i64 = self.conn.query_row(
            &format!("SELECT COUNT(*) FROM temp.sub_ids s JOIN messages m ON m.id = s.id
             LEFT JOIN message_addresses ma ON ma.message = m.id AND ma.role = 0 AND ma.position = 0 LEFT JOIN addresses a ON a.id = ma.address
             WHERE m.date > ?1 AND {}", OF_SUBSCRIPTION),
            params![at, g.key, g.address, g.list_id.is_some(), g.list_address.is_some()],
            |r| r.get(0),
        )?;
        Ok(n as u64)
    }

    /// Blocks a subscription: its newest message is
    /// marked Spam (the sender blacklisted, a "like this" rule for the same mailing from other
    /// addresses, the filter taught), and every message of it from the last year moves to its
    /// account's Spam folder. Returns (what was done, how many moved).
    /// `accounts`: the accounts to block it in (addresses); none = every account.
    /// `list_address`: the list's own address when it's a list found by it (blocked by a rule of
    /// yours: mail written to that address goes to Spam).
    pub fn block_subscription(&self, key: &str, address: &str, newest: i64, accounts: &[String], list_address: Option<&str>) -> Result<(Vec<String>, u64)> {
        let list_address = list_address.map(|a| a.trim().to_lowercase()).filter(|a| a.contains('@'));
        let key = key.to_lowercase();
        let address = address.to_lowercase();
        let accounts: Vec<String> = accounts.iter().map(|a| a.trim().to_lowercase()).filter(|a| !a.is_empty()).collect();
        // the mailboxes the rules apply in ("" = every one)
        let mailboxes: Vec<String> = if accounts.is_empty() { vec![String::new()] } else { accounts.clone() };
        // its messages in the user's own mailboxes, each with the folder it's in
        let list_id: Option<String> =
            self.conn.query_row("SELECT list_id FROM messages WHERE id = ?1", params![newest], |r| r.get(0)).ok().flatten().filter(|l: &String| !l.trim().is_empty());
        let items: Vec<(i64, i64)> = {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT m.id, MIN(l.folder), lower(COALESCE(ac.address, '')) FROM messages m
                 JOIN locations l ON l.message = m.id JOIN folders f ON f.id = l.folder JOIN accounts ac ON ac.id = f.account
                 LEFT JOIN message_addresses ma ON ma.message = m.id AND ma.role = 0 AND ma.position = 0 LEFT JOIN addresses a ON a.id = ma.address
                 WHERE m.date >= ?1 AND {OF_SUBSCRIPTION}
                 GROUP BY m.id",
            ))?;
            let key = list_address.clone().unwrap_or_else(|| key.clone());
            let all: Vec<(i64, i64, String)> = stmt.query_map(params![now() - YEAR, key, address, list_address.is_none() && list_id.is_some(), list_address.is_some()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
            all.into_iter().filter(|(_, _, a)| accounts.is_empty() || accounts.contains(a)).map(|(id, f, _)| (id, f)).collect()
        };
        use crate::triage_decide::{Fingerprint, LikeRule};
        let raw = self.raw_message(newest)?;
        let headers = crate::header_index::read_headers(&raw);
        let sig = crate::triage::signals(&headers);
        let subject = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("Subject")).map(|(_, v)| v.clone()).unwrap_or_default();
        // a mailing list is stopped by its List-Id (blacklisting the member whose message is
        // newest would block a person); any other sender by its address and the same mailing
        // from other addresses (as Spam does), in each chosen account
        let (keys, mut notes) = match &list_id {
            Some(l) => (Fingerprint { list_id: Some(l.to_lowercase()), ..Default::default() }, vec![format!("the mailing list {} goes to Spam", crate::list_kinds::key(&l))]),
            None => (Fingerprint::of(&sig, &subject).rule_keys(), Vec::new()),
        };
        if let Some(list) = &list_address {
            // a rule of yours at the top: mail written to the list goes to Spam
            let mut mine = self.rules()?;
            if !mine.iter().any(|r| r.name == format!("Blocked list: {list}")) {
                mine.insert(
                    0,
                    crate::rules::Rule {
                        name: format!("Blocked list: {list}"),
                        enabled: true,
                        incoming: true,
                        manual: true,
                        all: true,
                        tests: vec![crate::rules::Test { field: "«Any Recipient»".into(), verb: crate::rules::Verb::Contains, value: list.clone(), unless: false }],
                        actions: vec![crate::rules::Action::Transfer { account: None, folder: crate::triage_decide::SPAM_FOLDER.into() }, crate::rules::Action::Stop],
                        ..Default::default()
                    },
                );
                self.set_rules(&mine)?;
            }
            self.set_list_kind(list, Some(false))?;
            notes = vec![format!("mail written to {list} goes to Spam (your rule “Blocked list: {list}”)")];
        }
        let mut rules = self.like_rules()?;
        for mailbox in mailboxes.iter().filter(|_| list_address.is_none()) {
            if list_id.is_none() && !address.is_empty() {
                self.set_sender_rule_in(&address, "block", Some(&crate::triage::Action::Spam), "blocked in Mailing Lists and Subscriptions", mailbox)?;
            }
            if keys != Fingerprint::default() && !rules.iter().any(|r| r.keys == keys && (r.mailbox.is_empty() || r.mailbox == *mailbox)) {
                let id = rules.iter().map(|r| r.id).max().unwrap_or(0) + 1;
                let name = format!("Blocked {}", if list_id.is_some() { crate::list_kinds::key(list_id.as_deref().unwrap_or("")) } else { address.clone() });
                rules.push(LikeRule { id, name, keys: keys.clone(), action: crate::triage::Action::Spam, created: now(), enabled: true, mailbox: mailbox.clone() });
            }
        }
        self.set_like_rules(&rules)?;
        if list_id.is_none() {
            notes.push(format!("{address} goes to Spam"));
        }
        if let Some(account) = self.message_account(newest)? {
            if accounts.is_empty() || accounts.contains(&self.message_mailbox(newest)?) {
                self.bayes_learn(&[(newest, account)], true)?; // learned as spam
            }
        }
        let where_ = if accounts.is_empty() { "every account".to_string() } else { accounts.join(", ") };
        notes.push(format!("in {where_}"));
        let mut moved = 0;
        let mut by_folder: HashMap<i64, Vec<i64>> = HashMap::new();
        for (id, folder) in items {
            by_folder.entry(folder).or_default().push(id);
        }
        for (folder, ids) in by_folder {
            let account: i64 = self.conn.query_row("SELECT account FROM folders WHERE id = ?1", [folder], |r| r.get(0))?;
            let to = self.spam_folder(account)?;
            if to != folder {
                moved += self.move_messages(&ids, folder, to)?;
            }
            for id in &ids {
                self.conn.execute("UPDATE triage SET category = 'spam', decided = ?2 WHERE message = ?1", params![id, now()])?;
            }
        }
        Ok((notes, moved))
    }

    /// Auto-Sort: a rule of yours, "Mailing list: <name>" (List-Id contains the list's id →
    /// Transfer to Lists/<name>, Skip rest), made or changed to that folder and placed before the
    /// spam filter; and the list's mail already here, in the accounts named (none = every
    /// account), moved into that folder in its own account (sent mail, drafts, and the Trash left
    /// alone). Marks it a mailing list. Returns (the folder, how many moved, whether a rule was
    /// made rather than changed). The top folders Auto-Sort files into.
    pub fn auto_sort_folders(&self) -> Result<AutoSortFolders> {
        Ok(self.setting(AUTO_SORT_FOLDERS)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    /// Sets them (an empty one goes back to its usual name; names made safe).
    pub fn set_auto_sort_folders(&self, folders: &AutoSortFolders) -> Result<AutoSortFolders> {
        let usual = AutoSortFolders::default();
        let pick = |v: &str, d: &str| Some(clean_folder_name(v)).filter(|c| !c.is_empty()).unwrap_or_else(|| d.to_string());
        let mut custom: Vec<Category> = Vec::new();
        for c in &folders.custom {
            let name = c.name.split_whitespace().collect::<Vec<_>>().join(" ");
            if name.is_empty() || custom.iter().any(|x| x.name.eq_ignore_ascii_case(&name)) || ["mailing list", "mailing lists", "notifications", "marketing"].contains(&name.to_lowercase().as_str()) {
                continue;
            }
            let folder = pick(&c.folder, &name);
            custom.push(Category { name, folder });
        }
        let f = AutoSortFolders {
            list: pick(&folders.list, &usual.list),
            notifications: pick(&folders.notifications, &usual.notifications),
            marketing: pick(&folders.marketing, &usual.marketing),
            custom,
        };
        self.set_setting(AUTO_SORT_FOLDERS, &serde_json::to_string(&f)?)?;
        Ok(f)
    }

    /// `kind`: the category it goes in ("list" when None; "cat:<name>" for one of yours).
    pub fn auto_sort_list(&self, list_id: &str, name: &str, accounts: &[String], kind: Option<&str>) -> Result<(String, u64, bool)> {
        let kind = kind.unwrap_or("list");
        let (top, prefix) = self.auto_sort_folders()?.top_for(kind).ok_or_else(|| Error::Other(format!("there's no category {kind}")))?;
        let id = crate::list_kinds::key(list_id);
        if id.is_empty() {
            return Err(Error::Other("only a mailing list can be sorted this way".into()));
        }
        // a list found by its address (it has '@'; a List-Id never does)
        let by_address = id.contains('@');
        let field = if by_address { "«Any Recipient»" } else { "List-Id:" };
        let clean = clean_folder_name(name);
        if clean.is_empty() {
            return Err(Error::Other("give the folder a name".into()));
        }
        let folder = format!("{top}/{clean}");
        // the rule: yours for this list if there is one (its folder changed), else a new one
        let mut rules = self.rules()?;
        let mine = rules.iter().position(|r| {
            !r.actions.contains(&crate::rules::Action::Sort)
                && r.tests.iter().any(|t| t.field.eq_ignore_ascii_case(field) && !t.unless && crate::list_kinds::key(&t.value) == id)
        });
        let made = mine.is_none();
        match mine {
            Some(i) => {
                let r = &mut rules[i];
                r.enabled = true;
                r.actions.retain(|a| !matches!(a, crate::rules::Action::Transfer { .. }));
                r.actions.insert(0, crate::rules::Action::Transfer { account: None, folder: folder.clone() });
                if !r.actions.contains(&crate::rules::Action::Stop) {
                    r.actions.push(crate::rules::Action::Stop);
                }
            }
            None => {
                let rule = crate::rules::Rule {
                    name: format!("{prefix}: {clean}"),
                    enabled: true,
                    incoming: true,
                    manual: true,
                    all: true,
                    tests: vec![crate::rules::Test { field: field.into(), verb: crate::rules::Verb::Contains, value: id.clone(), unless: false }],
                    actions: vec![crate::rules::Action::Transfer { account: None, folder: folder.clone() }, crate::rules::Action::Stop],
                    ..Default::default()
                };
                let at = rules.iter().position(|r| r.actions.contains(&crate::rules::Action::Sort)).unwrap_or(rules.len());
                rules.insert(at, rule);
            }
        }
        self.set_rules(&rules)?;
        if kind == "list" {
            self.set_list_kind(list_id, Some(true))?;
        } else {
            self.set_subscription_kind(&id, Some(list_id), Some(kind))?;
        }
        // its mail already here, by the folder it's in
        let accounts: Vec<String> = accounts.iter().map(|a| a.trim().to_lowercase()).filter(|a| !a.is_empty()).collect();
        let found: Vec<(i64, i64, i64, String, String)> = {
            let mut stmt = self.conn.prepare(&format!(
                "SELECT m.id, l.folder, f.account, lower(COALESCE(ac.address, '')), f.path FROM messages m
                 JOIN locations l ON l.message = m.id JOIN folders f ON f.id = l.folder JOIN accounts ac ON ac.id = f.account
                 WHERE {} AND COALESCE(f.role, '') NOT IN ('sent', 'drafts', 'trash')",
                if by_address { TO_LIST } else { "instr(lower(COALESCE(m.list_id, '')), ?2) > 0 AND ?1 = ?1" }
            ))?;
            stmt.query_map(params![1, id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<rusqlite::Result<_>>()?
        };
        let moved = self.move_found(found, &folder, &accounts)?;
        Ok((folder, moved, made))
    }

    /// Automove to Own Folder: a rule of yours, "Notifications: <name>" (From contains the
    /// sender's address or domain → Transfer to Notifications/<name>, Skip rest), made or
    /// changed and placed before the spam filter; and the sender's mail already here, in the
    /// accounts named (none = every account), moved there in its own account (sent mail,
    /// drafts, and the Trash left alone). Marks it Notifications. `key`: the subscription's key
    /// (an address, or an organization's domain). Returns (the folder, how many moved, whether
    /// a rule was made). `kind`: "notifications" or "marketing", whose top folder it goes in.
    pub fn auto_sort_sender(&self, key: &str, name: &str, kind: &str, accounts: &[String]) -> Result<(String, u64, bool)> {
        let (top, prefix) = self.auto_sort_folders()?.top_for(kind).ok_or_else(|| Error::Other(format!("there's no category {kind}")))?;
        let key = key.trim().to_lowercase();
        if key.is_empty() {
            return Err(Error::Other("no sender to move".into()));
        }
        let clean = clean_folder_name(name);
        if clean.is_empty() {
            return Err(Error::Other("give the folder a name".into()));
        }
        let folder = format!("{top}/{clean}");
        let mut rules = self.rules()?;
        let mine = rules.iter().position(|r| {
            !r.actions.contains(&crate::rules::Action::Sort)
                && r.tests.iter().any(|t| t.field.eq_ignore_ascii_case("From:") && !t.unless && t.value.trim().eq_ignore_ascii_case(&key))
        });
        let made = mine.is_none();
        match mine {
            Some(i) => {
                let r = &mut rules[i];
                r.enabled = true;
                r.actions.retain(|a| !matches!(a, crate::rules::Action::Transfer { .. }));
                r.actions.insert(0, crate::rules::Action::Transfer { account: None, folder: folder.clone() });
                if !r.actions.contains(&crate::rules::Action::Stop) {
                    r.actions.push(crate::rules::Action::Stop);
                }
            }
            None => {
                let at = rules.iter().position(|r| r.actions.contains(&crate::rules::Action::Sort)).unwrap_or(rules.len());
                rules.insert(
                    at,
                    crate::rules::Rule {
                        name: format!("{prefix}: {clean}"),
                        enabled: true,
                        incoming: true,
                        manual: true,
                        all: true,
                        tests: vec![crate::rules::Test { field: "From:".into(), verb: crate::rules::Verb::Contains, value: key.clone(), unless: false }],
                        actions: vec![crate::rules::Action::Transfer { account: None, folder: folder.clone() }, crate::rules::Action::Stop],
                        ..Default::default()
                    },
                );
            }
        }
        self.set_rules(&rules)?;
        let mut kinds = self.subscription_kinds()?;
        kinds.insert(key.clone(), kind.into());
        self.set_setting(KINDS_SETTING, &serde_json::to_string(&kinds)?)?;
        // its mail already here: from that address, or from that domain and the ones under it
        let accounts: Vec<String> = accounts.iter().map(|a| a.trim().to_lowercase()).filter(|a| !a.is_empty()).collect();
        let found: Vec<(i64, i64, i64, String, String)> = {
            let mut stmt = self.conn.prepare(
                "SELECT m.id, l.folder, f.account, lower(COALESCE(ac.address, '')), f.path FROM messages m
                 JOIN message_addresses ma ON ma.message = m.id AND ma.role = 0 AND ma.position = 0 JOIN addresses a ON a.id = ma.address
                 JOIN locations l ON l.message = m.id JOIN folders f ON f.id = l.folder JOIN accounts ac ON ac.id = f.account
                 WHERE (a.address = ?1 OR a.address LIKE '%@' || ?1 OR a.address LIKE '%.' || ?1)
                   AND COALESCE(f.role, '') NOT IN ('sent', 'drafts', 'trash')",
            )?;
            stmt.query_map(params![key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.collect::<rusqlite::Result<_>>()?
        };
        self.move_found(found, &folder, &accounts).map(|moved| (folder, moved, made))
    }

    /// Moves what was found into `folder` of each message's own account, by the folder it's in
    /// (leaving out sent mail, the Trash, what's already there, and accounts not named).
    fn move_found(&self, found: Vec<(i64, i64, i64, String, String)>, folder: &str, accounts: &[String]) -> Result<u64> {
        let mut by_folder: HashMap<(i64, i64), Vec<i64>> = HashMap::new();
        for (message, from, account, address, path) in found {
            let lower = path.to_lowercase();
            if !accounts.is_empty() && !accounts.contains(&address) || lower == folder.to_lowercase() || crate::views::sent_folder(&path, None) || lower.contains("trash") || lower.contains("deleted items") {
                continue;
            }
            by_folder.entry((from, account)).or_default().push(message);
        }
        let mut moved = 0;
        for ((from, account), ids) in by_folder {
            let to = crate::db::ensure_folder(&self.conn, account, folder)?;
            if to != from {
                moved += self.move_messages(&ids, from, to)?;
            }
        }
        Ok(moved)
    }

    /// Your kinds for senders and lists (key → "notifications" | "marketing").
    pub fn subscription_kinds(&self) -> Result<HashMap<String, String>> {
        Ok(self.setting(KINDS_SETTING)?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    /// Says what a subscription is: "list" (a mailing list: it needs a List-Id),
    /// "notifications", "marketing", or None (judged by its mail again).
    pub fn set_subscription_kind(&self, key: &str, list_id: Option<&str>, kind: Option<&str>) -> Result<()> {
        let key = key.to_lowercase();
        let list_id = list_id.filter(|l| !l.trim().is_empty());
        let mut kinds = self.subscription_kinds()?;
        match kind {
            Some("list") => {
                let Some(l) = list_id else { return Err(Error::Other("only mail written to a list's address, or with a List-Id, can be a mailing list".into())) };
                self.set_list_kind(l, Some(true))?;
                kinds.remove(&key);
            }
            Some(k) if k == "notifications" || k == "marketing" || k.starts_with("cat:") => {
                if let Some(l) = list_id {
                    self.set_list_kind(l, Some(false))?;
                }
                kinds.insert(key, k.to_string());
            }
            None => {
                if let Some(l) = list_id {
                    self.set_list_kind(l, None)?;
                }
                kinds.remove(&key);
            }
            Some(other) => return Err(Error::Other(format!("unknown kind {other}: list, notifications, or marketing"))),
        }
        self.set_setting(KINDS_SETTING, &serde_json::to_string(&kinds)?)
    }

    /// When each subscription was left (key → unix time).
    pub fn unsubscribed(&self) -> Result<HashMap<String, i64>> {
        Ok(self.setting("unsubscribed")?.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    /// Leaves a subscription by its newest message's way out (checked again here: never for
    /// spam or a fraud). One-click is done now; a page or an address goes back to the window.
    pub fn unsubscribe(&self, key: &str, newest: i64) -> Result<Outcome> {
        let raw = self.raw_message(newest)?;
        let headers = crate::header_index::read_headers(&raw);
        let s = crate::triage::signals(&headers);
        let proven = s.dmarc.as_deref() == Some("pass") || s.dkim.as_deref() == Some("pass");
        if !proven || self.fraud_warning(&raw)?.is_some() {
            return Err(Error::Other("this sender doesn't prove who it is, or looks like a fraud: unsubscribing would only tell it your address is read. Mark it Spam instead.".into()));
        }
        let outcome = match way_out(&s.unsubscribe_targets, s.one_click) {
            None => return Err(Error::Other("its mail has no way to unsubscribe".into())),
            Some(Way::OneClick { url }) => {
                // (certificates checked by the system, as for every connection Eleonora makes)
                let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
                let agent = ureq::Agent::config_builder()
                    .tls_config(tls)
                    .http_status_as_error(false)
                    .timeout_global(Some(std::time::Duration::from_secs(30)))
                    .user_agent(concat!("Eleonora/", env!("CARGO_PKG_VERSION")))
                    .build()
                    .new_agent();
                let response = agent
                    .post(&url)
                    .header("Content-Type", "application/x-www-form-urlencoded")
                    .send("List-Unsubscribe=One-Click")
                    .map_err(|e| Error::Other(format!("the sender's unsubscribe didn't answer ({e}); try its page instead")))?;
                Outcome::Unsubscribed { status: response.status().as_u16() }
            }
            Some(Way::Page { url }) => Outcome::OpenPage { url },
            Some(Way::Email { address, subject }) => Outcome::WriteTo { address, subject },
        };
        let mut done = self.unsubscribed()?;
        done.insert(key.to_string(), now());
        self.set_setting("unsubscribed", &serde_json::to_string(&done)?)?;
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_best_way_out_is_chosen() {
        let t = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(way_out(&t(&["mailto:u@x.example", "https://x.example/u?a=1"]), true), Some(Way::OneClick { url: "https://x.example/u?a=1".into() }));
        assert_eq!(way_out(&t(&["mailto:u@x.example", "https://x.example/u"]), false), Some(Way::Page { url: "https://x.example/u".into() }));
        assert_eq!(
            way_out(&t(&["mailto:leave@lists.example?subject=unsubscribe%20me"]), false),
            Some(Way::Email { address: "leave@lists.example".into(), subject: "unsubscribe me".into() })
        );
        assert_eq!(way_out(&[], false), None);
    }
}
