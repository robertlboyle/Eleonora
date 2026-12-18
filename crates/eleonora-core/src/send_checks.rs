//! Checks before a message goes (Pandora's): a
//! message that says it has an attachment but has none, and wording or links that make mail look
//! like spam to the people (and the spam filters) receiving it. Each says why, and the user sends
//! anyway or goes back; nothing is ever changed or held by them. Settings ▸ Writing ▸ Before
//! sending turns each off (setting `send-checks`, synced).

use serde::{Deserialize, Serialize};

use crate::compose::Draft;
use crate::error::Result;
use crate::library::Library;

/// What's checked (both on at first).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Checks {
    pub attachment: bool,
    pub spam: bool,
}

impl Default for Checks {
    fn default() -> Self {
        Checks { attachment: true, spam: true }
    }
}

/// One thing to say before sending.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Warning {
    /// "attachment" or "spam".
    pub kind: String,
    pub title: String,
    /// Why, in plain words (each reason a line for "spam").
    pub reasons: Vec<String>,
}

/// Words that say a file comes with the message, in the languages Eleonora speaks (lowercase;
/// matched at the start of a word, so "attached" covers "attachedfile" never, "allegat" covers
/// allegato / allegati / allegata).
const ATTACH_WORDS: &[&str] = &[
    "attached", "attachment", "attaching", "i attach", "i've attached", "enclosed", "see attached",
    // Italian, French, Spanish, Portuguese, German, Dutch, Nordic, Finnish
    "allegat", "allego", "ci-joint", "ci joint", "pièce jointe", "pièces jointes", "adjunt", "anexo", "anexad", "anexei",
    "anbei", "im anhang", "angehängt", "beigefügt", "bijlage", "bijgevoegd", "vedlagt", "vedlegg", "bifoga", "bilaga",
    "vedhæft", "liitteen", "liite",
    // Polish, Czech, Slovak, Hungarian, Slovenian, Croatian, Romanian, Lithuanian, Latvian, Estonian
    "załącz", "přílo", "prílo", "mellékel", "csatol", "priponk", "prilog", "atașat", "anexă", "priedas", "prisegt",
    "pielikum", "manus",
    // Greek, Russian, Ukrainian, Bulgarian, Catalan
    "συνημμέν", "вложен", "прикреп", "приложен", "додаток", "вкладен", "adjunt",
    // Japanese, Chinese, Korean (inside words: these scripts have no spaces)
    "添付", "附件", "첨부",
];

/// Blatant spam wording (whole phrases, lowercase): only phrases ordinary business mail doesn't
/// use. "Click here", "congratulations", "free trial", "unsubscribe" and the like are left out:
/// people write them every day.
const SPAM_PHRASES: &[&str] = &[
    "act now", "buy now", "order now", "once in a lifetime", "100% free", "100% guaranteed", "risk-free offer",
    "no strings attached", "you have been selected", "you've been selected", "cash bonus", "earn money fast",
    "make money fast", "extra income", "double your money", "free money", "this is not spam", "not junk",
    "viagra", "casino", "lottery", "get paid to", "work from home", "be your own boss", "no credit check",
    "100% satisfied", "satisfaction guaranteed", "you are a winner", "you're a winner", "claim your prize",
];

/// Short-link services, which spam uses to hide where a link goes.
const SHORTENERS: &[&str] = &[
    "bit.ly", "tinyurl.com", "goo.gl", "t.co", "ow.ly", "is.gd", "buff.ly", "rebrand.ly", "cutt.ly", "shorturl.at",
    "rb.gy", "tiny.cc", "t.ly", "s.id",
];

impl Library {
    /// The checks the user keeps on.
    pub fn send_checks(&self) -> Result<Checks> {
        Ok(self.setting("send-checks")?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
    }

    pub fn set_send_checks(&self, checks: &Checks) -> Result<()> {
        self.set_setting("send-checks", &serde_json::to_string(checks)?)
    }

    /// What to say before `draft` goes (empty = nothing).
    pub fn check_before_send(&self, draft: &Draft) -> Result<Vec<Warning>> {
        Ok(check(draft, &self.send_checks()?))
    }
}

/// The checks on a message, as `checks` allows.
pub fn check(draft: &Draft, checks: &Checks) -> Vec<Warning> {
    let mut out = Vec::new();
    let own_html = if draft.plain { String::new() } else { own_html(&draft.html) };
    let own_owned;
    let own = if own_html.trim().is_empty() {
        own_text(&draft.text)
    } else {
        // (the quoted original may sit above or below the reply: what's left of the HTML is
        // what the user wrote)
        own_owned = strip_tags(&own_html.replace("<br>", "\n").replace("</div>", "\n").replace("</p>", "\n"));
        own_owned.as_str()
    };
    if checks.attachment && draft.attachments.is_empty() && draft.forwarded.is_empty() && draft.redirect_of.is_none() {
        if let Some(word) = mentions_attachment(&format!("{}\n{own}", draft.subject)) {
            out.push(Warning {
                kind: "attachment".into(),
                title: "Did you mean to attach something?".into(),
                reasons: vec![format!("The message says “{word}”, but nothing is attached.")],
            });
        }
    }
    if checks.spam {
        let reasons = spam_look(&draft.subject, own, &own_html);
        if !reasons.is_empty() {
            out.push(Warning { kind: "spam".into(), title: "This may look like spam to the people receiving it".into(), reasons });
        }
    }
    out
}

/// The part of the text the user wrote: up to the original a reply or forward carries (its
/// attribution line, "> " lines, or a forwarded header block).
pub fn own_text(text: &str) -> &str {
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        let lower = t.to_lowercase();
        if t.starts_with('>')
            || lower.starts_with("-----original message")
            || lower.contains("forwarded message")
            || (lower.ends_with("wrote:") && (lower.starts_with("at ") || lower.starts_with("on ") || lower.contains(',')))
        {
            return &text[..at];
        }
        at += line.len();
    }
    text
}

/// The part of a message's HTML the user wrote: every quoted original (`<blockquote>`, nested
/// ones too) taken out, and a forwarded message's header block and what follows it cut off.
pub fn own_html(html: &str) -> String {
    let lower = html.to_lowercase();
    let mut out = String::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < html.len() {
        let rest = &lower[i..];
        if rest.starts_with("<blockquote") {
            depth += 1;
        } else if rest.starts_with("</blockquote") {
            depth = depth.saturating_sub(1);
            i += rest.find('>').map_or(rest.len(), |n| n + 1);
            continue;
        }
        let c = html[i..].chars().next().unwrap_or(' ');
        if depth == 0 {
            out.push(c);
        }
        i += c.len_utf8();
    }
    let low = out.to_lowercase();
    let cut = ["---------- forwarded message", "-----original message", "<div id=\"divrplyfwdmsg\"", "<div class=\"gmail_quote"]
        .iter()
        .filter_map(|m| low.find(m))
        .min();
    match cut {
        Some(at) => out[..at].to_string(),
        None => out,
    }
}

/// The attachment word `text` uses, as written there.
pub fn mentions_attachment(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    for w in ATTACH_WORDS {
        let mut from = 0;
        while let Some(i) = lower[from..].find(w) {
            let start = from + i;
            let cjk = w.chars().next().is_some_and(|c| c as u32 >= 0x3000);
            let word_start = start == 0 || !lower[..start].chars().next_back().is_some_and(char::is_alphanumeric);
            if cjk || word_start {
                // the whole word, as written ("Attached", "allegato")
                let end = lower[start..].char_indices().find(|&(n, c)| n >= w.len() && !c.is_alphanumeric() && c != '-').map_or(lower.len(), |(n, _)| start + n);
                return Some(text.get(start..end).unwrap_or(w).trim().to_string());
            }
            from = start + w.len();
        }
    }
    None
}

/// Why a message may look like spam (empty = it doesn't).
/// `html` is only what the user wrote (`own_html`): a reply or forward is never judged by the
/// message it quotes. A reply's subject (Re:, Fwd:…) is someone else's words too, so it's
/// judged only on a new message.
pub fn spam_look(subject: &str, text: &str, html: &str) -> Vec<String> {
    let mut reasons = Vec::new();
    let answering = {
        let s = subject.trim_start().to_lowercase();
        ["re:", "re ", "fw:", "fwd:", "aw:", "sv:", "vs:", "r:", "rif:", "tr:", "wg:", "res:", "enc:"].iter().any(|p| s.starts_with(p))
    };
    let letters: Vec<char> = subject.chars().filter(|c| c.is_alphabetic()).collect();
    if !answering && letters.len() >= 12 && letters.iter().filter(|c| c.is_uppercase()).count() * 10 >= letters.len() * 9 {
        reasons.push("The subject is in capital letters.".into());
    }
    if !answering && (subject.contains("!!!") || subject.contains("$$$")) {
        reasons.push("The subject has a row of exclamation marks or dollar signs.".into());
    }
    let own_subject = if answering { String::new() } else { subject.to_lowercase() };
    let all = format!("{own_subject} {}", text.to_lowercase());
    let found: Vec<&str> = SPAM_PHRASES.iter().copied().filter(|p| phrase_in(&all, p)).collect();
    if found.len() >= 2 || (found.len() == 1 && own_subject.contains(found[0])) {
        reasons.push(format!("It uses words spam filters watch for: {}.", found.iter().take(5).map(|p| format!("“{p}”")).collect::<Vec<_>>().join(", ")));
    }
    let links = links_in(html);
    let short: Vec<&String> = links.iter().map(|(href, _)| href).filter(|h| SHORTENERS.iter().any(|s| host_of(h).is_some_and(|host| host == *s || host.ends_with(&format!(".{s}"))))).collect();
    if !short.is_empty() {
        reasons.push(format!("It has a shortened link ({}), which hides where it goes.", host_of(short[0]).unwrap_or_default()));
    }
    if let Some((href, shown)) = links.iter().find(|(href, shown)| {
        let shown_host = host_of(shown.trim());
        shown_host.is_some() && host_of(href).is_some() && !same_site(&shown_host.unwrap(), &host_of(href).unwrap())
    }) {
        reasons.push(format!("A link shows {} but goes to {}.", shown.trim(), host_of(href).unwrap_or_default()));
    }
    let words = text.split_whitespace().count();
    if links.len() > 15 && links.len() * 10 > words {
        reasons.push(format!("It has many links ({}) for little text.", links.len()));
    }
    reasons
}

fn phrase_in(text: &str, phrase: &str) -> bool {
    text.match_indices(phrase).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + phrase.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// Each link's address and the text it shows (lowercase-insensitive scan; good enough for mail
/// the user wrote in Eleonora).
fn links_in(html: &str) -> Vec<(String, String)> {
    let lower = html.to_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = lower[from..].find("<a ") {
        let start = from + i;
        let Some(close) = lower[start..].find('>').map(|n| start + n) else { break };
        let tag = &html[start..close];
        let href = tag
            .to_lowercase()
            .find("href=")
            .and_then(|h| {
                let rest = &tag[h + 5..];
                let q = rest.chars().next()?;
                if q == '"' || q == '\'' { rest[1..].split(q).next().map(str::to_string) } else { rest.split([' ', '>']).next().map(str::to_string) }
            })
            .unwrap_or_default();
        let end = lower[close..].find("</a>").map_or(lower.len(), |n| close + n);
        let shown = strip_tags(&html[close + 1..end.max(close + 1)]);
        out.push((href, shown));
        from = end.max(close + 1);
    }
    out
}

fn strip_tags(s: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => inside = true,
            '>' => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// The host of a web address ("https://www.x.com/a" → "x.com"; "x.com/a" too).
fn host_of(s: &str) -> Option<String> {
    let s = s.trim();
    let rest = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
    if rest.contains(' ') || rest.starts_with("mailto:") {
        return None;
    }
    let host = rest.split(['/', '?', '#', ':']).next()?.to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    (host.contains('.') && host.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-')).then_some(host)
}

fn same_site(a: &str, b: &str) -> bool {
    a == b || a.ends_with(&format!(".{b}")) || b.ends_with(&format!(".{a}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(subject: &str, text: &str, html: &str) -> Draft {
        Draft { subject: subject.into(), text: text.into(), html: html.into(), ..Default::default() }
    }

    #[test]
    fn a_missing_attachment_is_noticed_but_not_in_the_quoted_original() {
        let c = Checks::default();
        let w = check(&draft("Contract", "Hi Ann,\nAttached is the contract.\n", ""), &c);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].kind, "attachment");
        assert!(w[0].reasons[0].contains("Attached"));
        // the original's words don't count
        let reply = "Thanks, got it.\n\nAt 10:00 AM 12/1/2026, Ann wrote:\n> See attached.\n";
        assert!(check(&draft("Re: Contract", reply, ""), &c).is_empty());
        // Italian; a file attached = nothing to say
        assert!(check(&draft("Fattura", "Ti mando la fattura in allegato.", ""), &c).iter().any(|w| w.kind == "attachment"));
        let mut d = draft("Contract", "Attached is the contract.", "");
        d.attachments.push(crate::compose::NewAttachment { name: "a.pdf".into(), mime: "application/pdf".into(), data: String::new() });
        assert!(check(&d, &c).is_empty());
        // "unattached" isn't the word
        assert!(mentions_attachment("an unattached garage").is_none());
        assert!(check(&draft("x", "Attached.", ""), &Checks { attachment: false, spam: true }).is_empty());
    }

    #[test]
    fn spam_looks_are_said_with_why() {
        let r = spam_look("FREE GIFT FOR YOU!!!", "Claim your prize today. Act now!", "");
        assert!(r.iter().any(|s| s.contains("capital")));
        assert!(r.iter().any(|s| s.contains("exclamation")));
        assert!(r.iter().any(|s| s.contains("act now")));
        let html = r#"<p>Our new site: <a href="https://bit.ly/x1">bit.ly/x1</a> and <a href="https://evil.example/login">www.mybank.com</a></p>"#;
        let r = spam_look("New site", "Our new site: bit.ly/x1 and www.mybank.com and more words here for the text count", html);
        assert!(r.iter().any(|s| s.contains("shortened")));
        assert!(r.iter().any(|s| s.contains("shows www.mybank.com but goes to evil.example")));
        // an ordinary note
        assert!(spam_look("Lunch Tuesday?", "Are you free for lunch on Tuesday? Let me know.", "").is_empty());
        // ordinary business words, and someone else's shouting subject in a reply
        assert!(spam_look("RE: URGENT INVOICE QUESTION!!!", "Congratulations on the launch. Click here for the free trial.", "").is_empty());
    }

    /// A short reply to a newsletter is judged on the reply only, not on the quoted original's
    /// pictures, links, and wording, whether the original is above or below it.
    #[test]
    fn a_reply_is_not_judged_by_what_it_quotes() {
        let quoted = format!(
            "<blockquote type=\"cite\"><img src=\"cid:logo\"><p>Act now! Buy now! Viagra casino lottery</p>{}<a href=\"https://bit.ly/x\">bit.ly/x</a><a href=\"https://track.example/u\">www.mybank.com</a><blockquote>older</blockquote></blockquote>",
            "<a href=\"https://news.example/a\">a</a>".repeat(30)
        );
        for html in [format!("<div>Thanks, see you then.</div><div>At 9:00 AM, Ann wrote:</div>{quoted}"), format!("<div>At 9:00 AM, Ann wrote:</div>{quoted}<div>Thanks, see you then.</div>")] {
            let d = Draft { subject: "Re: Our big sale!!!".into(), text: "Thanks, see you then.\n> Act now! Buy now!".into(), html, ..Default::default() };
            assert!(check(&d, &Checks { attachment: false, spam: true }).is_empty(), "{:?}", check(&d, &Checks { attachment: false, spam: true }));
        }
        assert_eq!(own_html("<p>Hi</p><div>---------- Forwarded message ----------<br>From: x</div><p>Buy now</p>"), "<p>Hi</p><div>");
    }

    /// The spam check over the newest 100 messages sent from a library (run by hand, read-only:
    /// `ELEONORA_TEST_LIBRARY=<folder> cargo test -p eleonora-core sent_spam_look -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn sent_spam_look() {
        let Some(dir) = std::env::var_os("ELEONORA_TEST_LIBRARY") else { return };
        let library = Library::open(std::path::Path::new(&dir), crate::library::Access::Read, &crate::Silent).unwrap();
        let own: Vec<String> = library.own_addresses().unwrap();
        let ids: Vec<i64> = {
            let marks = own.iter().map(|_| "?").collect::<Vec<_>>().join(",");
            let sql = format!(
                "SELECT m.id FROM messages m JOIN message_addresses ma ON ma.message = m.id AND ma.role = 0 JOIN addresses a ON a.id = ma.address
                 WHERE a.address IN ({marks}) ORDER BY m.date DESC LIMIT 100"
            );
            let mut stmt = library.conn.prepare(&sql).unwrap();
            stmt.query_map(rusqlite::params_from_iter(own.iter().map(|a| a.to_lowercase())), |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
        };
        let mut flagged = 0;
        for id in &ids {
            let raw = library.raw_message(*id).unwrap();
            let shown = crate::parse::display(&raw, 0);
            let p = &shown.parsed;
            let d = Draft { subject: p.subject.clone(), text: shown.text.clone(), html: shown.html.clone().unwrap_or_default(), plain: shown.html.is_none(), ..Default::default() };
            let w = check(&d, &Checks { attachment: false, spam: true });
            if !w.is_empty() {
                flagged += 1;
                println!("{id} “{}”: {:?}", p.subject, w[0].reasons);
            }
        }
        println!("{flagged} of {} sent messages would be flagged", ids.len());
    }

    #[test]
    fn send_separately_makes_one_message_per_person() {
        let d = Draft { to: "Ann <ann@x.com>, bob@y.com".into(), cc: "ANN@x.com".into(), bcc: "cy@z.com".into(), separately: true, ..Default::default() };
        let each = crate::compose::separate(&d);
        assert_eq!(each.iter().map(|d| d.to.as_str()).collect::<Vec<_>>(), ["Ann <ann@x.com>", "bob@y.com", "cy@z.com"]);
        assert!(each.iter().all(|d| d.cc.is_empty() && d.bcc.is_empty() && !d.separately));
        assert_eq!(crate::compose::separate(&Draft { separately: false, ..d.clone() }).len(), 1);
    }
}
