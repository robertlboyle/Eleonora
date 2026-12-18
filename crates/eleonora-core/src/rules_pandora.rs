//! Pandora's filters (`Filters.xml`) as rules. Pandora (pandoramail.com) is another program that
//! carries on from classic Eudora. Its file isn't documented: what's read here comes from real
//! files.
//!
//! `<filters><body><filter Incoming="1" Manual="0" Outgoing="0" MatchAll="0" Criteria="From"
//! Conjunction="0" Text="…" … MoveToMailbox="1" MailboxDestinationMove="A.mf\B.mf\B.mbc" …
//! SkipRest="1"><AdditionalCriteria><Item Criteria="«Any Header»" Conjunction="0" Text="…"/>…`
//!
//! - The filter's own criterion and each `Item` are its tests; `MatchAll="0"` = any of them.
//! - `Conjunction`: 0 contains, 1 doesn't contain, 2 contains whole word, 3 doesn't contain
//!   whole word (Pandora's default test is "Anywhere / contains whole word"); 10 with no text
//!   matches every message (its "send to my browser" filters). Others aren't known yet: a
//!   filter using one is left out and named, never guessed.
//! - A mailbox is a folder `Name.mf` holding `Name.mbc`; `In.mf\In.mbc` is In.
//! - Status: Pandora's own numbers (1900 Unread, 1901 Read, 1903 Forwarded, 1905 Redirected,
//!   1907 Replied; 1902 / 1904 / 1906 Not Forwarded / Not Redirected / Not Replied).
//!
//! Nothing is dropped silently: what can't be carried over is said in `PandoraImport::notes`.

use crate::rules::{Action, Rule, Test, Verb};
use crate::{Error, Result};
use std::collections::HashMap;

#[derive(Debug, Default, serde::Serialize)]
pub struct PandoraImport {
    pub rules: Vec<Rule>,
    /// What wasn't carried over, each with how many filters it touched.
    pub notes: Vec<String>,
}

/// Is this Pandora's Filters.xml (rather than classic Eudora's Filters.pce)?
pub fn is_pandora(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
    let t = text.trim_start_matches('\u{feff}').trim_start();
    t.starts_with('<') && t.contains("<filters")
}

/// A Pandora mailbox path ("A.mf\B.mf\B.mbc") as a folder path ("A/B"), "" for none.
pub fn pandora_folder(path: &str) -> String {
    let mut parts: Vec<&str> = path.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    if let Some(last) = parts.last() {
        if last.to_ascii_lowercase().ends_with(".mbc") {
            let name = &last[..last.len() - 4];
            let folder = parts.len().checked_sub(2).map(|i| parts[i]);
            // "B.mf\B.mbc" is the mailbox B; a .mbc of another name is a mailbox inside the folder
            if folder.is_some_and(|f| f.strip_suffix(".mf").or_else(|| f.strip_suffix(".MF")) == Some(name)) {
                parts.pop();
            } else {
                *parts.last_mut().unwrap() = name;
            }
        }
    }
    parts.iter().map(|p| p.strip_suffix(".mf").or_else(|| p.strip_suffix(".MF")).unwrap_or(p).trim()).collect::<Vec<_>>().join("/")
}

/// A Pandora criterion's name as a rule's field, None when it isn't one Eleonora can test.
fn field(criteria: &str) -> Option<String> {
    let name = criteria.trim().trim_matches(['«', '»']).trim();
    Some(match name.to_ascii_lowercase().as_str() {
        "any header" => "«Any Header»".into(),
        "any recipient" => "«Any Recipient»".into(),
        "from or any recipient" => "«From or Any Recipient»".into(),
        "body" | "raw body" => "«Body»".into(),
        "anywhere" => "«Anywhere»".into(),
        "personality" => "«Personality»".into(),
        // (tests of the message's state Eleonora has too: `rule_facts`)
        "any attachment name" | "attachment name" => crate::rule_facts::ATTACHMENT_NAME.into(),
        "mailbox name" | "mailbox" => crate::rule_facts::MAILBOX.into(),
        // what Pandora tests that isn't a header: dates, age, status, priority, label,
        // attachments, junk score, mailbox name, type, address book …
        "date" | "age" | "status" | "priority" | "label" | "attachments" | "attachment" | "junk score" | "junk" | "type" | "server status" | "size" | "online image" | "any summary field" => return None,
        _ if name.is_empty() || name.contains(char::is_whitespace) && !name.contains('-') => return None,
        _ => format!("{name}:"),
    })
}

fn test(attrs: &HashMap<String, String>) -> std::result::Result<Test, String> {
    let get = |k: &str| attrs.get(k).map(String::as_str).unwrap_or("");
    let criteria = get("Criteria");
    let field = field(criteria).ok_or_else(|| format!("tests “{}”, which Eleonora's rules can't test", criteria.trim_matches(['«', '»'])))?;
    let text = get("Text").to_string();
    let verb = match get("Conjunction") {
        "0" | "" => Verb::Contains,
        "1" => Verb::NotContains,
        "2" => Verb::ContainsWord,
        "3" => Verb::NotContainsWord,
        "10" if text.is_empty() => Verb::Appears,
        other => return Err(format!("uses a kind of test Eleonora doesn't know yet (Pandora's number {other})")),
    };
    Ok(Test { field, verb, value: text, unless: false })
}

/// Reads Pandora's Filters.xml. `account`: the address whose mailboxes the filters file into
/// (None = each message's own account), as for classic Eudora's filters.
pub fn import_pandora(text: &str, account: Option<&str>) -> Result<PandoraImport> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(text.trim_start_matches('\u{feff}'));
    let attrs_of = |e: &quick_xml::events::BytesStart| -> HashMap<String, String> {
        e.attributes()
            .flatten()
            .map(|a| (a.key.local_name().as_ref().to_string(), a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.to_string()).unwrap_or_default()))
            .collect()
    };
    // each filter: its attributes and its additional criteria
    let mut filters: Vec<(HashMap<String, String>, Vec<HashMap<String, String>>)> = Vec::new();
    let mut inside = false;
    let mut seen_root = false;
    loop {
        match reader.read_event() {
            Ok(ev @ (Event::Start(_) | Event::Empty(_))) => {
                let start = matches!(ev, Event::Start(_));
                let (Event::Start(e) | Event::Empty(e)) = ev else { unreachable!() };
                let name = e.local_name();
                let name = name.as_ref();
                if name == "filters" {
                    seen_root = true;
                } else if name == "filter" {
                    filters.push((attrs_of(&e), Vec::new()));
                    inside = start;
                } else if name == "Item" && inside {
                    if let Some(f) = filters.last_mut() {
                        f.1.push(attrs_of(&e));
                    }
                }
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == "filter" => inside = false,
            Ok(Event::Eof) => break,
            Err(e) => return Err(Error::Other(format!("Pandora's Filters.xml couldn't be read: {e}"))),
            _ => {}
        }
    }
    if !seen_root {
        return Err(Error::Other("this isn't Pandora's filters file (Filters.xml)".into()));
    }
    let mut out = PandoraImport::default();
    let mut notes: Vec<(String, usize)> = Vec::new();
    let mut note = |what: String| match notes.iter_mut().find(|(w, _)| *w == what) {
        Some((_, n)) => *n += 1,
        None => notes.push((what, 1)),
    };
    let acct = account.map(str::to_string);
    'filters: for (a, items) in &filters {
        let on = |k: &str| a.get(k).is_some_and(|v| v == "1");
        let get = |k: &str| a.get(k).map(String::as_str).unwrap_or("");
        let mut rule = Rule {
            name: Some(get("Description").trim()).filter(|d| !d.is_empty()).map(str::to_string).unwrap_or_else(|| summary(get("Criteria"), get("Text"))),
            enabled: true,
            incoming: on("Incoming"),
            outgoing: on("Outgoing"),
            manual: on("Manual"),
            all: on("MatchAll"),
            ..Default::default()
        };
        for t in std::iter::once(a).chain(items.iter()) {
            match test(t) {
                Ok(t) => rule.tests.push(t),
                Err(why) => {
                    note(format!("Left out: filters that {why}"));
                    continue 'filters;
                }
            }
        }
        // actions, in the order Pandora lists them
        if on("CopyToMailbox") {
            let folder = pandora_folder(get("MailboxDestinationCopy"));
            if !folder.is_empty() {
                rule.actions.push(Action::Copy { account: acct.clone(), folder });
            }
        }
        if on("SetStatus") {
            let n: i64 = get("Status").parse().unwrap_or(-1);
            // Pandora's own numbers (its Message ▸ Change ▸ Status menu, read from Pandora.exe):
            // 1900 Unread, 1901 Read, 1902 / 1903 Not Forwarded / Forwarded, 1904 / 1905 Not
            // Redirected / Redirected, 1906 / 1907 Not Replied / Replied; below 1900 classic's
            // (0 unread, 1 read, 2 replied, 3 forwarded, 4 redirected); any other is named, never
            // guessed.
            let status = match n {
                1900 | 0 => Some("unread"),
                1901 | 1 => Some("read"),
                1903 | 3 => Some("forwarded"),
                1905 | 4 => Some("redirected"),
                1907 | 2 => Some("replied"),
                1902 => Some("not forwarded"),
                1904 => Some("not redirected"),
                1906 => Some("not replied"),
                _ => None,
            };
            match status {
                Some(s) => rule.actions.push(Action::Status { status: s.to_string() }),
                None => note(format!("Not carried over: set status {n}")),
            }
        }
        if on("SetPriority") {
            let p: i8 = get("Priority").parse().unwrap_or(3);
            rule.actions.push(Action::Priority { level: p.clamp(1, 5) });
        }
        if on("SetLabel") {
            match get("Label").parse::<u32>() {
                Ok(n) if n > 0 => rule.actions.push(Action::Label { label: n.to_string() }),
                _ => note("Not carried over: set label to None".into()),
            }
        }
        if on("MakeSubject") {
            rule.actions.push(Action::Subject { text: get("Subject").to_string() });
        }
        if on("Forward") {
            if get("ForwardToRecipients").trim().is_empty() {
                note("Not carried over: forward with no addresses".into());
            } else {
                rule.actions.push(Action::Forward { to: get("ForwardToRecipients").trim().to_string() });
            }
        }
        if on("Redirect") {
            if get("RedirectToRecipients").trim().is_empty() {
                note("Not carried over: redirect with no addresses".into());
            } else {
                rule.actions.push(Action::Redirect { to: get("RedirectToRecipients").trim().to_string() });
            }
        }
        if on("Reply") {
            note("Not carried over: reply with a Pandora stationery (write the reply in the rule)".into());
        }
        if on("ShowInfoBox") || on("ShowStrip") || on("ShowToast") || on("NotifyAsUsual") {
            rule.actions.push(Action::Notify);
        }
        if on("PlaySound") || on("SoundNewMail") {
            rule.actions.push(Action::Sound { file: if on("SoundNewMail") { String::new() } else { get("SoundFile").to_string() } });
        }
        if on("SpeakWho") || on("SpeakSubject") || on("SpeakPreview") {
            rule.actions.push(Action::Speak { who: on("SpeakWho"), subject: on("SpeakSubject") || on("SpeakPreview") });
        }
        if on("NotifyApplication") {
            note("Not carried over: run a program (Eleonora never starts programs from mail)".into());
        }
        if on("OpenMessage") || on("OpenMailbox") {
            note("Not carried over: open the message or mailbox".into());
        }
        if on("SetJunkScore") {
            note("Not carried over: set a junk score (Eleonora's spam filter scores mail itself)".into());
        }
        if on("SetPersonality") {
            note("Not carried over: set the personality".into());
        }
        if on("SetServerStatus") {
            note("Not carried over: set the server status".into());
        }
        if on("MoveToMailbox") {
            let folder = pandora_folder(get("MailboxDestinationMove"));
            if folder.is_empty() {
                note("Not carried over: move with no mailbox named".into());
            } else {
                rule.actions.push(Action::Transfer { account: acct.clone(), folder });
            }
        }
        if on("SkipRest") {
            rule.actions.push(Action::Stop);
        }
        if rule.actions.is_empty() || rule.actions == [Action::Stop] {
            note("Left out: filters that do nothing Eleonora can do".into());
            continue;
        }
        out.rules.push(rule);
    }
    out.notes = notes.into_iter().map(|(w, n)| format!("{w} ({n} {})", if n == 1 { "filter" } else { "filters" })).collect();
    Ok(out)
}

/// A name for a filter Pandora left unnamed: what it looks for.
fn summary(criteria: &str, text: &str) -> String {
    let c = criteria.trim().trim_matches(['«', '»']);
    if text.trim().is_empty() { c.to_string() } else { format!("{c}: {}", text.trim()) }
}

/// Reads a filters file of either kind: Pandora's Filters.xml, else classic Eudora's Filters.pce.
pub fn import_filters(bytes: &[u8], account: Option<&str>, personas: &HashMap<String, String>) -> Result<PandoraImport> {
    if is_pandora(bytes) {
        import_pandora(&String::from_utf8_lossy(bytes), account)
    } else {
        Ok(PandoraImport { rules: crate::rules::import_classic_with(&crate::parse::decode_8bit(bytes), account, personas)?, notes: Vec::new() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<filters><head><title>Filters</title></head><body>
<filter Incoming="0" Manual="1" Outgoing="0" Description="Send HTML to a browser" MatchAll="0" Criteria="«Body»" Conjunction="10" Text="" MoveToMailbox="0" MailboxDestinationMove="In.mf\In.mbc" NotifyApplication="1" ApplicationNotifier="C:\browser.exe" SkipRest="0" Id="1">
<AdditionalCriteria/>
</filter>
<filter Incoming="1" Manual="0" Outgoing="1" Description="" MatchAll="0" Criteria="«Any Header»" Conjunction="0" Text="news.example" SetStatus="1" Status="1901" MoveToMailbox="1" MailboxDestinationMove="++ MAGAZINES.mf\+ Example Monthly.mf\+ Example Monthly.mbc" SkipRest="1" Id="2">
<AdditionalCriteria>
<Item Criteria="«Any Header»" Conjunction="0" Text="monthly.example" MatchType="1"/>
<Item Criteria="From" Conjunction="2" Text="events" MatchType="0"/>
</AdditionalCriteria>
</filter>
<filter Incoming="1" Manual="0" Outgoing="0" Description="" MatchAll="1" Criteria="Junk score" Conjunction="0" Text="5" MoveToMailbox="1" MailboxDestinationMove="Junk.mf\Junk.mbc" SkipRest="1" Id="3">
<AdditionalCriteria/>
</filter>
<filter Incoming="1" Manual="0" Outgoing="0" Description="" MatchAll="0" Criteria="From" Conjunction="7" Text="x" MoveToMailbox="1" MailboxDestinationMove="In.mf\In.mbc" SkipRest="1" Id="4">
<AdditionalCriteria/>
</filter>
</body></filters>"#;

    #[test]
    fn pandora_filters_become_rules_and_say_what_they_leave_out() {
        assert!(is_pandora(SAMPLE.as_bytes()));
        assert!(!is_pandora(b"3\r\nrule Foo\r\n"));
        let r = import_pandora(SAMPLE, None).unwrap();
        assert_eq!(r.rules.len(), 1, "{:?}", r.rules);
        let rule = &r.rules[0];
        assert_eq!(rule.name, "Any Header: news.example");
        assert!(rule.incoming && rule.outgoing && !rule.manual && !rule.all);
        assert_eq!(rule.tests.len(), 3);
        assert_eq!(rule.tests[2], Test { field: "From:".into(), verb: Verb::ContainsWord, value: "events".into(), unless: false });
        assert_eq!(
            rule.actions,
            vec![
                Action::Status { status: "read".into() },
                Action::Transfer { account: None, folder: "++ MAGAZINES/+ Example Monthly".into() },
                Action::Stop
            ]
        );
        let notes = r.notes.join("\n");
        assert!(notes.contains("run a program"), "{notes}");
        assert!(notes.contains("Junk score"), "{notes}");
        assert!(notes.contains("number 7"), "{notes}");
        assert!(notes.contains("do nothing"), "{notes}");
    }

    #[test]
    fn pandora_mailbox_paths() {
        assert_eq!(pandora_folder(r"In.mf\In.mbc"), "In");
        assert_eq!(pandora_folder(r"A.mf\B.mf\B.mbc"), "A/B");
        assert_eq!(pandora_folder(r"A.mf\Other.mbc"), "A/Other");
        assert_eq!(pandora_folder(""), "");
    }

    /// Pandora's status numbers are its own, not classic Eudora's: 1902 is Not Forwarded.
    #[test]
    fn pandora_status_numbers_are_its_own() {
        let xml = |n: u32| format!(r#"<?xml version="1.0"?><filters><filter Incoming="1" Manual="0" Outgoing="0" Description="" MatchAll="0" Criteria="Subject" Conjunction="0" Text="x" SetStatus="1" Status="{n}" Id="1"></filter></filters>"#);
        let status_of = |n: u32| {
            let got = super::import_filters(xml(n).as_bytes(), None, &std::collections::HashMap::new()).unwrap();
            got.rules.first().and_then(|r| r.actions.iter().find_map(|a| match a {
                crate::rules::Action::Status { status } => Some(status.clone()),
                _ => None,
            }))
        };
        assert_eq!(status_of(1907).as_deref(), Some("replied"));
        assert_eq!(status_of(1903).as_deref(), Some("forwarded"));
        assert_eq!(status_of(1905).as_deref(), Some("redirected"));
        assert_eq!(status_of(1901).as_deref(), Some("read"));
        assert_eq!(status_of(1902).as_deref(), Some("not forwarded"));
        assert_eq!(status_of(1906).as_deref(), Some("not replied"));
        assert_eq!(status_of(1999), None, "an unknown number is named, never guessed");
    }

}
