//! Outlook's search words (its "Advanced Query Syntax"), so a search typed the way Outlook
//! takes it works here too. They're turned into the index's own terms before searching:
//!
//! - `hasattachment:yes` / `:no` (also `hasattachments:`), `attachment:report` / `attachments:`,
//!   `filetype:pdf` / `ext:` / `filetype:document` (a kind: `FILE_KINDS`)
//! - `received:` / `sent:` / `date:` with `today`, `yesterday`, `this week`, `last week`,
//!   `this month`, `last month`, `this year`, `last year`, a year (`2021`), a day (`3/15/2024`,
//!   `2024-03-15`), a range (`1/1/2024..3/31/2024`), or `>`, `>=`, `<`, `<=` a day
//! - `size:` / `messagesize:` with Outlook's names (`tiny` … `enormous`), `>5MB`, `<100KB`,
//!   `1MB..2MB`
//! - `participants:bob` (From, To or Cc), `recipient:bob` / `recipients:bob` (To, Cc or Bcc),
//!   `sender:bob` (From, as Outlook means it: not the Sender header)
//! - `subject:`, `from:`, `to:`, `cc:`, `bcc:`, `body:` already are the index's own;
//!   `AND`, `OR`, `NOT`, `-word`, "phrases" too. `folder:` / `in:` are resolved by the library
//!   (they need its folder names). Any other `name:value` is a header (`header_index`), so
//!   `importance:high` finds the Importance header.

use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};

/// Terms of a search: whitespace-separated, a quoted part counting as one.
pub(crate) fn terms(query: &str) -> Vec<String> {
    let chars: Vec<char> = query.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        let mut quoted = false;
        while i < chars.len() && (quoted || !chars[i].is_whitespace()) {
            if chars[i] == '"' {
                quoted = !quoted;
            }
            i += 1;
        }
        out.push(chars[start..i].iter().collect());
    }
    out
}

/// Two-word date and size values Outlook takes without quotes ("received:last week").
pub(crate) const SECOND_WORDS: [&str; 5] = ["week", "month", "year", "large", "days"];

/// Rewrites Outlook's search words into the index's terms; `today` is the local date.
/// `name=value` (and `name = value`) read as `name:value`: only where what's before the `=` is a
/// name (a letter, then letters, digits, `-` or `_`), outside quotes; `>=` / `<=` in `size:>=5MB`
/// stay as they are. Ways of writing a search people use that the search engine reads otherwise:
/// `NOT(`, `AND(`, `OR(` and `)AND`… with no space read as the operator; `this+that` between two
/// words read as `this AND that` (not in addresses, header values, or quotes: `pat+tag@x.com`
/// stays); `name=value` as `name:value` (`equals_as_colons`).
pub fn normalize(query: &str) -> String {
    equals_as_colons(&plus_as_and(&operators_spaced(query)))
}

/// Kinds of file `filetype:` takes,
/// each its extensions.
pub const FILE_KINDS: [(&str, &[&str]); 12] = [
    ("document", &["pdf", "doc", "docx", "docm", "odt", "rtf", "txt", "pages", "wpd"]),
    ("spreadsheet", &["xls", "xlsx", "xlsm", "xlsb", "ods", "csv", "numbers"]),
    ("presentation", &["ppt", "pptx", "pptm", "odp", "key"]),
    ("image", &["jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "heic", "heif", "webp", "svg"]),
    ("archive", &["zip", "rar", "7z", "gz", "tgz", "tar", "bz2", "xz"]),
    ("audio", &["mp3", "wav", "m4a", "aac", "flac", "ogg", "wma", "aif", "aiff"]),
    ("video", &["mp4", "mov", "avi", "mkv", "wmv", "m4v", "webm", "mpg", "mpeg"]),
    ("calendar", &["ics", "vcs", "ical"]),
    ("contact", &["vcf", "vcard"]),
    ("email", &["eml", "msg", "mbx", "mbox"]),
    ("program", &["exe", "msi", "bat", "cmd", "com", "scr", "ps1", "vbs", "js", "jar", "dmg", "pkg", "app", "apk", "sh"]),
    ("web", &["htm", "html", "mht", "url"]),
];

/// `filetype:` as attachment-name words: an extension (`pdf`, `.docx`), a kind (`document`,
/// `image`…; plurals and a few other names too), or several with commas (`pdf,docx`). Always
/// in parentheses, so the word is matched whole (`doc` isn't `docx`).
fn file_types(value: &str) -> Option<String> {
    let mut exts: Vec<String> = Vec::new();
    for v in value.split(',').map(|v| v.trim().trim_start_matches('.').to_ascii_lowercase()).filter(|v| !v.is_empty()) {
        let kind = match v.as_str() {
            "documents" | "doc-like" | "text" => "document",
            "spreadsheets" | "sheet" | "sheets" | "excel" => "spreadsheet",
            "presentations" | "slides" | "powerpoint" => "presentation",
            "images" | "picture" | "pictures" | "photo" | "photos" => "image",
            "archives" | "compressed" => "archive",
            "invite" | "invites" | "invitation" | "calendars" => "calendar",
            "contacts" => "contact",
            "emails" | "message" | "messages" | "mail" => "email",
            "programs" | "executable" | "executables" => "program",
            other => other,
        };
        match FILE_KINDS.iter().find(|(k, _)| *k == kind) {
            Some((_, list)) => exts.extend(list.iter().map(|e| e.to_string())),
            None if v.chars().all(char::is_alphanumeric) => exts.push(v),
            None => return None,
        }
    }
    exts.dedup();
    (!exts.is_empty()).then(|| format!("({})", exts.iter().map(|e| format!("attachment:{e}")).collect::<Vec<_>>().join(" OR ")))
}

/// AND before OR, as people read a search: `roof AND ann OR paint` = `(roof AND ann) OR paint`.
/// The search engine (Tantivy) reads a level mixing them otherwise (the AND side required and the
/// OR side optional: that search found every "roof" message), so at every level of parentheses
/// holding an OR, each side of it with more than one part is put in parentheses of its own. Runs
/// on the translated search (index syntax: ranges `[a TO b]` and lists `IN [..]` kept whole).
pub fn and_before_or(query: &str) -> String {
    enum Item {
        Atom(String),
        Group(Vec<Item>),
    }
    fn parse(chars: &[char], i: &mut usize, nested: bool) -> Vec<Item> {
        let mut items = Vec::new();
        while *i < chars.len() {
            let c = chars[*i];
            if c.is_whitespace() {
                *i += 1;
            } else if c == '(' {
                *i += 1;
                items.push(Item::Group(parse(chars, i, true)));
            } else if c == ')' {
                *i += 1;
                if nested {
                    return items;
                }
                items.push(Item::Atom(")".into()));
            } else {
                let start = *i;
                let (mut quoted, mut brackets) = (false, 0usize);
                while *i < chars.len() {
                    let c = chars[*i];
                    if c == '"' {
                        quoted = !quoted;
                    } else if !quoted && (c == '[' || c == '{') {
                        brackets += 1;
                    } else if !quoted && (c == ']' || c == '}') {
                        brackets = brackets.saturating_sub(1);
                    } else if !quoted && brackets == 0 && (c.is_whitespace() || c == '(' || c == ')') {
                        break;
                    }
                    *i += 1;
                }
                items.push(Item::Atom(chars[start..*i].iter().collect()));
            }
        }
        items
    }
    fn is_word(item: &Item, w: &str) -> bool {
        matches!(item, Item::Atom(a) if a == w)
    }
    // a part that adds matches (not AND / NOT / OR, not an exclusion)
    fn positive(items: &[Item]) -> bool {
        items.iter().enumerate().any(|(j, item)| {
            let excluded = j > 0 && (is_word(&items[j - 1], "NOT") || is_word(&items[j - 1], "-"));
            !excluded
                && match item {
                    Item::Atom(a) => !["AND", "NOT", "OR", "-", "+"].contains(&a.as_str()) && !a.starts_with('-'),
                    Item::Group(_) => true,
                }
        })
    }
    fn render(items: &[Item]) -> String {
        let mut out = String::new();
        let mut glue = false;
        for item in items {
            if !out.is_empty() && !(glue && matches!(item, Item::Group(_))) {
                out.push(' ');
            }
            match item {
                Item::Atom(a) => {
                    out.push_str(a);
                    glue = a == "-" || a == "+" || a.ends_with(':');
                }
                Item::Group(g) => {
                    out.push('(');
                    out.push_str(&level(g));
                    out.push(')');
                    glue = false;
                }
            }
        }
        out
    }
    fn level(items: &[Item]) -> String {
        if !items.iter().any(|i| is_word(i, "OR")) {
            return render(items);
        }
        let mut parts = Vec::new();
        for side in items.split(|i| is_word(i, "OR")) {
            let text = render(side);
            parts.push(if side.len() > 1 && positive(side) { format!("({text})") } else { text });
        }
        parts.join(" OR ")
    }
    let chars: Vec<char> = query.chars().collect();
    let mut i = 0;
    level(&parse(&chars, &mut i, false))
}

/// A space between AND / OR / NOT and a parenthesis written against it, outside quotes.
fn operators_spaced(query: &str) -> String {
    let chars: Vec<char> = query.chars().collect();
    let mut out = String::with_capacity(query.len() + 8);
    let mut quoted = false;
    let op_before = |out: &str| ["NOT", "AND", "OR"].iter().any(|op| {
        out.ends_with(op) && out[..out.len() - op.len()].chars().last().is_none_or(|c| c.is_whitespace() || c == '(' || c == ')')
    });
    let op_after = |i: usize| ["NOT", "AND", "OR"].iter().any(|op| {
        let w: Vec<char> = op.chars().collect();
        chars.get(i..i + w.len()) == Some(&w[..]) && chars.get(i + w.len()).is_none_or(|c| c.is_whitespace() || *c == '(')
    });
    for (i, &c) in chars.iter().enumerate() {
        if c == '"' {
            quoted = !quoted;
        }
        if !quoted && c == '(' && op_before(&out) {
            out.push(' ');
        }
        out.push(c);
        if !quoted && c == ')' && op_after(i + 1) {
            out.push(' ');
        }
    }
    out
}

/// `this+that` (words joined by +) as `this AND that`, outside quotes; a term holding `@`, `:`
/// or `=` (an address, a header's value) keeps its `+`.
fn plus_as_and(query: &str) -> String {
    let mut out = String::with_capacity(query.len() + 8);
    let mut quoted = false;
    let mut term = String::new();
    let flush = |term: &mut String, out: &mut String| {
        let bare = term.trim_matches(['(', ')', '-']);
        let words: Vec<&str> = bare.split('+').collect();
        let plain = words.len() > 1
            && !term.contains(['@', ':', '='])
            && words.iter().all(|w| w.chars().next().is_some_and(char::is_alphanumeric) && w.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '*'));
        if plain {
            out.push_str(&term.replace('+', " AND "));
        } else {
            out.push_str(term);
        }
        term.clear();
    };
    for c in query.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        if c.is_whitespace() && !quoted {
            flush(&mut term, &mut out);
            out.push(c);
        } else {
            term.push(c);
        }
    }
    flush(&mut term, &mut out);
    out
}

pub fn equals_as_colons(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    let mut quoted = false;
    let chars: Vec<char> = query.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            quoted = !quoted;
        }
        if c == '=' && !quoted {
            let kept = out.trim_end().len();
            let name: String = out[..kept].chars().rev().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect::<Vec<_>>().into_iter().rev().collect();
            let name = name.trim_start_matches('-');
            let before = out[..kept - name.len()].chars().last();
            let after = chars[i + 1..].iter().position(|c| !c.is_whitespace()).map(|n| chars[i + 1 + n]);
            if name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && before.is_none_or(|b| b.is_whitespace() || b == '(' || b == '-')
                && after.is_some_and(|a| a != '=' && a != ')')
            {
                out.truncate(kept);
                out.push(':');
                i += 1;
                while i < chars.len() && chars[i].is_whitespace() {
                    i += 1;
                }
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

pub fn translate(query: &str, today: NaiveDate) -> String {
    let words = terms(query);
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < words.len() {
        let whole = &words[i];
        i += 1;
        // a group's parentheses written against it ("(received:today", "filetype:pdf)") stay
        // around what it becomes
        let opens = whole.len() - whole.trim_start_matches('(').len();
        let mut closes = if whole.ends_with('"') { 0 } else { whole.len() - whole.trim_end_matches(')').len() };
        if opens + closes >= whole.len() {
            out.push(whole.clone());
            continue;
        }
        let term = &whole[opens..whole.len() - closes].to_string();
        let (neg, body) = match term.strip_prefix('-') {
            Some(b) if b.contains(':') => ("-", b),
            _ => ("", term.as_str()),
        };
        let Some((key, value)) = body.split_once(':') else {
            out.push(whole.clone());
            continue;
        };
        let key = key.to_ascii_lowercase();
        let mut value = value.trim_matches('"').to_string();
        // "received:last week", "size:very large": the next word belongs to it
        let two_words = matches!(key.as_str(), "received" | "sent" | "date" | "size" | "messagesize")
            && matches!(value.to_ascii_lowercase().as_str(), "this" | "last" | "very")
            && closes == 0
            && words.get(i).is_some_and(|w| SECOND_WORDS.contains(&w.trim_end_matches(')').to_ascii_lowercase().as_str()));
        if two_words {
            let second = words[i].trim_end_matches(')');
            closes = words[i].len() - second.len();
            value = format!("{value} {second}");
            i += 1;
        }
        let rewritten = match key.as_str() {
            // (Gmail's has:attachment too)
            "hasattachment" | "hasattachments" | "has" if key != "has" || value.to_ascii_lowercase().starts_with("attachment") => {
                let yes = key == "has" || !matches!(value.to_ascii_lowercase().as_str(), "no" | "false" | "0");
                let with = yes == neg.is_empty();
                Some(format!("{}attachments:[1 TO 1000000]", if with { "" } else { "-" }))
            }
            "attachment" | "attachments" | "attachmentname" | "filename" => Some(format!("{neg}attachment:{}", quote(&value))),
            "filetype" | "ext" | "extension" | "attachmenttype" => file_types(&value).map(|t| format!("{neg}{t}")),
            "received" | "sent" | "date" => date_range(&value, today).map(|(a, b)| format!("{neg}date:[{a} TO {b}}}")),
            "size" | "messagesize" => size_range(&value).map(|(a, b)| format!("{neg}size:[{a} TO {b}]")),
            "participants" => Some(format!("{neg}(from:{v} OR to:{v} OR cc:{v})", v = quote(&value))),
            "recipients" | "recipient" => Some(format!("{neg}(to:{v} OR cc:{v} OR bcc:{v})", v = quote(&value))),
            // (Outlook's sender: is who it's from; the Sender header is `header:` territory)
            "sender" | "author" => Some(format!("{neg}from:{}", quote(&value))),
            "title" => Some(format!("{neg}subject:{}", quote(&value))),
            _ => None,
        };
        out.push(match rewritten {
            Some(r) => format!("{}{r}{}", "(".repeat(opens), ")".repeat(closes)),
            None if two_words => format!("{}{term} {}", "(".repeat(opens), &words[i - 1]),
            None => whole.clone(),
        });
    }
    // Outlook's AND / NOT: every word is required already, and NOT x is -x here
    let mut joined: Vec<String> = Vec::new();
    let mut not = false;
    for term in out {
        match term.as_str() {
            "AND" => continue,
            "NOT" => not = !not,
            _ if not => {
                not = false;
                joined.push(match term.strip_prefix('-') {
                    Some(positive) => positive.to_string(),
                    None => format!("-{term}"),
                });
            }
            _ => joined.push(term),
        }
    }
    joined.join(" ")
}

fn quote(value: &str) -> String {
    if value.contains(char::is_whitespace) { format!("\"{value}\"") } else { value.to_string() }
}

/// A local day's start as the index's dates (UTC, RFC 3339).
fn day_start(d: NaiveDate) -> String {
    let local = Local.from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap()).earliest().unwrap_or_else(|| Local.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap()));
    local.with_timezone(&chrono::Utc).format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn parse_day(text: &str) -> Option<NaiveDate> {
    let t = text.trim();
    for f in ["%Y-%m-%d", "%m/%d/%Y", "%m/%d/%y", "%Y/%m/%d"] {
        if let Ok(d) = NaiveDate::parse_from_str(t, f) {
            return Some(d);
        }
    }
    None
}

/// A date value as [from, to) local days, in the index's terms.
pub(crate) fn date_range(value: &str, today: NaiveDate) -> Option<(String, String)> {
    let v = value.trim().to_ascii_lowercase();
    let week_start = today - Duration::days(today.weekday().num_days_from_sunday() as i64);
    let month_start = today.with_day(1)?;
    let (a, b) = match v.as_str() {
        "today" => (today, today + Duration::days(1)),
        "yesterday" => (today - Duration::days(1), today),
        "this week" => (week_start, week_start + Duration::days(7)),
        "last week" => (week_start - Duration::days(7), week_start),
        "this month" => (month_start, add_months(month_start, 1)?),
        "last month" => (add_months(month_start, -1)?, month_start),
        "this year" => (NaiveDate::from_ymd_opt(today.year(), 1, 1)?, NaiveDate::from_ymd_opt(today.year() + 1, 1, 1)?),
        "last year" => (NaiveDate::from_ymd_opt(today.year() - 1, 1, 1)?, NaiveDate::from_ymd_opt(today.year(), 1, 1)?),
        _ => {
            if let Some((x, y)) = v.split_once("..") {
                (parse_day(x)?, parse_day(y)? + Duration::days(1))
            } else if let Some(x) = v.strip_prefix(">=") {
                (parse_day(x)?, NaiveDate::from_ymd_opt(2200, 1, 1)?)
            } else if let Some(x) = v.strip_prefix('>') {
                (parse_day(x)? + Duration::days(1), NaiveDate::from_ymd_opt(2200, 1, 1)?)
            } else if let Some(x) = v.strip_prefix("<=") {
                (NaiveDate::from_ymd_opt(1970, 1, 1)?, parse_day(x)? + Duration::days(1))
            } else if let Some(x) = v.strip_prefix('<') {
                (NaiveDate::from_ymd_opt(1970, 1, 1)?, parse_day(x)?)
            } else if v.len() == 4 && v.chars().all(|c| c.is_ascii_digit()) {
                let y: i32 = v.parse().ok()?;
                (NaiveDate::from_ymd_opt(y, 1, 1)?, NaiveDate::from_ymd_opt(y + 1, 1, 1)?)
            } else {
                let d = parse_day(&v)?;
                (d, d + Duration::days(1))
            }
        }
    };
    Some((day_start(a), day_start(b)))
}

fn add_months(d: NaiveDate, months: i32) -> Option<NaiveDate> {
    let total = d.year() * 12 + d.month0() as i32 + months;
    NaiveDate::from_ymd_opt(total.div_euclid(12), total.rem_euclid(12) as u32 + 1, 1)
}

fn bytes(text: &str) -> Option<u64> {
    let t = text.trim().to_ascii_lowercase().replace(' ', "");
    let (number, unit) = t.split_at(t.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(t.len()));
    let n: f64 = number.parse().ok()?;
    let scale = match unit {
        "" | "b" | "bytes" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => 1024.0 * 1024.0,
        "g" | "gb" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some((n * scale) as u64)
}

/// A size value as an inclusive byte range (Outlook's names: tiny < 10 KB, small 10-25 KB,
/// medium 25-100 KB, large 100-500 KB, very large 500 KB-1 MB, huge 1-5 MB, enormous > 5 MB).
pub(crate) fn size_range(value: &str) -> Option<(u64, u64)> {
    const K: u64 = 1024;
    const MAX: u64 = 1 << 40;
    let v = value.trim().to_ascii_lowercase();
    Some(match v.as_str() {
        "tiny" => (0, 10 * K - 1),
        "small" => (10 * K, 25 * K - 1),
        "medium" => (25 * K, 100 * K - 1),
        "large" => (100 * K, 500 * K - 1),
        "very large" | "verylarge" => (500 * K, K * K - 1),
        "huge" => (K * K, 5 * K * K - 1),
        "enormous" => (5 * K * K, MAX),
        _ => {
            if let Some((a, b)) = v.split_once("..") {
                (bytes(a)?, bytes(b)?)
            } else if let Some(x) = v.strip_prefix(">=") {
                (bytes(x)?, MAX)
            } else if let Some(x) = v.strip_prefix('>') {
                (bytes(x)? + 1, MAX)
            } else if let Some(x) = v.strip_prefix("<=") {
                (0, bytes(x)?)
            } else if let Some(x) = v.strip_prefix('<') {
                (0, bytes(x)?.saturating_sub(1))
            } else {
                return None;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_ways_people_write_searches_are_read() {
        assert_eq!(
            normalize(r#"((this+that) AND NOT(something+somethingelse)) OR subject="roofing contract""#),
            r#"((this AND that) AND NOT (something AND somethingelse)) OR subject:"roofing contract""#
        );
        assert_eq!(normalize("(a)OR(b) NOTE(x)"), "(a) OR (b) NOTE(x)");
        assert_eq!(normalize(r#"from:pat+tag@x.com "c+d" 1+1=2 c++"#), r#"from:pat+tag@x.com "c+d" 1+1=2 c++"#);
    }

    #[test]
    fn and_is_read_before_or() {
        assert_eq!(and_before_or("roof AND ann OR paint"), "(roof AND ann) OR paint");
        assert_eq!(and_before_or("paint OR roof bob"), "paint OR (roof bob)");
        assert_eq!(and_before_or("a OR b"), "a OR b");
        assert_eq!(and_before_or("a b -c"), "a b -c");
        assert_eq!(and_before_or("x (a b OR c) -(d OR e f)"), "x ((a b) OR c) -(d OR (e f))");
        assert_eq!(and_before_or(r#"subject:"a OR b" c OR date:[2001-01-01T00:00:00Z TO 2002-01-01T00:00:00Z] d"#), r#"(subject:"a OR b" c) OR (date:[2001-01-01T00:00:00Z TO 2002-01-01T00:00:00Z] d)"#);
        assert_eq!(and_before_or("a OR NOT b"), "a OR NOT b", "an exclusion alone is left as it was");
        assert_eq!(and_before_or("(id: IN [1 2 3]) OR a b"), "(id: IN [1 2 3]) OR (a b)");
    }

    #[test]
    fn equals_reads_as_a_colon() {
        assert_eq!(equals_as_colons("x-whatever-ext-header=something"), "x-whatever-ext-header:something");
        assert_eq!(equals_as_colons("(from = ann OR -x-mailer=outlook) roof"), "(from:ann OR -x-mailer:outlook) roof");
        assert_eq!(equals_as_colons("size:>=5MB \"a=b\" 2+2=4"), "size:>=5MB \"a=b\" 2+2=4");
    }

    use super::*;

    fn t(q: &str) -> String {
        translate(q, NaiveDate::from_ymd_opt(2026, 10, 9).unwrap()) // a Friday
    }

    #[test]
    fn outlook_words_become_index_terms() {
        assert_eq!(t("invoice hasattachment:yes"), "invoice attachments:[1 TO 1000000]");
        assert_eq!(t("hasattachments:no"), "-attachments:[1 TO 1000000]");
        assert_eq!(t("subject:\"budget 2026\" from:bob"), "subject:\"budget 2026\" from:bob");
        assert_eq!(t("attachments:report"), "attachment:report");
        assert_eq!(t("filetype:pdf"), "(attachment:pdf)");
        assert_eq!(t("(filetype:pdf OR received:last week) x"), "((attachment:pdf) OR date:[".to_string() + &t("received:last week")[6..] + ") x");
        assert_eq!(t("(subject:roof) (from:ann)"), "(subject:roof) (from:ann)");
        assert_eq!(t("ext:.DOCX,xlsx"), "(attachment:docx OR attachment:xlsx)");
        assert_eq!(t("-filetype:presentation"), "-(attachment:ppt OR attachment:pptx OR attachment:pptm OR attachment:odp OR attachment:key)");
        assert!(t("filetype:images").starts_with("(attachment:jpg OR"));
        assert_eq!(t("participants:ann"), "(from:ann OR to:ann OR cc:ann)");
        assert_eq!(t("recipient:bob@x.com"), "(to:bob@x.com OR cc:bob@x.com OR bcc:bob@x.com)");
        assert_eq!(t("sender:\"Ann Smith\" -sender:spam"), "from:\"Ann Smith\" -from:spam");
        assert_eq!(t("from:ann to:bob"), "from:ann to:bob", "the index's own fields stay");
        assert_eq!(t("recipients:\"Ann Smith\""), "(to:\"Ann Smith\" OR cc:\"Ann Smith\" OR bcc:\"Ann Smith\")");
        assert_eq!(t("size:large"), "size:[102400 TO 511999]");
        assert_eq!(t("messagesize:>5MB"), format!("size:[5242881 TO {}]", 1u64 << 40));
        assert_eq!(t("size:very large"), "size:[512000 TO 1048575]");
        assert_eq!(t("importance:high OR spam"), "importance:high OR spam");
        assert_eq!(t("budget AND NOT draft"), "budget -draft");
        assert_eq!(t("NOT hasattachment:yes"), "attachments:[1 TO 1000000]".replace("attachments", "-attachments"));
    }

    #[test]
    fn dates_are_local_days() {
        let day = |d: &str| day_start(NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap());
        assert_eq!(t("received:today"), format!("date:[{} TO {}}}", day("2026-10-09"), day("2026-10-10")));
        assert_eq!(t("received:last week"), format!("date:[{} TO {}}}", day("2026-09-27"), day("2026-10-04")));
        assert_eq!(t("sent:this month"), format!("date:[{} TO {}}}", day("2026-10-01"), day("2026-11-01")));
        assert_eq!(t("received:2021"), format!("date:[{} TO {}}}", day("2021-01-01"), day("2022-01-01")));
        assert_eq!(t("received:3/15/2024..3/20/2024"), format!("date:[{} TO {}}}", day("2024-03-15"), day("2024-03-21")));
        assert_eq!(t("received:>=2024-01-01"), format!("date:[{} TO {}}}", day("2024-01-01"), day("2200-01-01")));
        assert_eq!(t("received:someday"), "received:someday", "not a date: left alone");
    }
}
