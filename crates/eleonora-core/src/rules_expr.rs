//! A rule's tests written out the way searches are: `field:value` terms with AND, OR, NOT, and
//! parentheses, as deep as wanted ("(from:boss AND subject:urgent) OR (to:sales AND
//! subject:quote AND NOT from:noreply)"), read back into the rule's tests and groups.
//!
//! Terms: `field:value` contains, `field=value` is, `field^=value` starts with, `field$=value`
//! ends with, `field#=value` contains the whole word, `field~=value` matches the pattern
//! (ignoring case), `field~~value` matches it (case counts), `field>N` / `field<N`, `field:*`
//! is there at all. A value with spaces or parentheses goes in quotes. A word alone =
//! `anywhere:word`. AND binds before OR; terms side by side are AND-ed; `-term` = NOT term.

use crate::error::{Error, Result};
use crate::rule_facts as rf;
use crate::rules::{Group, Rule, Test, Verb};

/// The special fields' names in the text (the rest are header names: `from`, `x-mailer`…).
const SPECIAL: &[(&str, &str)] = &[
    ("anyheader", "«Any Header»"),
    ("recipient", "«Any Recipient»"),
    ("body", "«Body»"),
    ("personality", "«Personality»"),
    ("alias", "«Alias»"),
    ("fromorrecipient", "«From or Any Recipient»"),
    ("anywhere", "«Anywhere»"),
    ("age", rf::AGE),
    ("status", rf::STATUS),
    ("attachments", rf::ATTACHMENTS),
    ("attachmentname", rf::ATTACHMENT_NAME),
    ("mailbox", rf::MAILBOX),
    ("spamfilter", rf::SPAM_FILTER),
    ("inaddressbook", rf::ADDRESS_BOOK),
];

fn field_name(field: &str) -> String {
    if let Some((name, _)) = SPECIAL.iter().find(|(_, f)| *f == field) {
        return name.to_string();
    }
    let name = field.trim().trim_end_matches(':').to_ascii_lowercase();
    // a header named like one of the words above (a real "Status:" header), like AND / OR /
    // NOT, or with characters a name can't have here: in quotes, so it stays that header
    let plain = !name.is_empty()
        && name.chars().all(name_char)
        && !SPECIAL.iter().any(|(n, _)| *n == name)
        && !matches!(name.to_ascii_uppercase().as_str(), "AND" | "OR" | "NOT");
    if plain { name } else { format!("\"{}\"", name.replace('\\', "\\\\").replace('"', "\\\"")) }
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '@')
}

/// A header named in quotes before an operator: always that header, never a special word.
fn header_field(name: &str) -> String {
    let lower = name.trim().trim_end_matches(':').to_ascii_lowercase();
    let parts: Vec<String> = lower.split('-').map(|p| {
        let mut c = p.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
    }).collect();
    format!("{}:", parts.join("-"))
}

fn field_of(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    match SPECIAL.iter().find(|(n, _)| *n == lower) {
        Some((_, f)) => f.to_string(),
        None => {
            // a header: its usual capitals ("list-id" → "List-Id:")
            let parts: Vec<String> = lower.split('-').map(|p| {
                let mut c = p.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
            }).collect();
            format!("{}:", parts.join("-"))
        }
    }
}

fn quoted(value: &str) -> String {
    let plain = !value.is_empty()
        && !value.chars().any(|c| c.is_whitespace() || matches!(c, '(' | ')' | '"'))
        && !value.starts_with('-')
        && value != "*"
        && !matches!(value.to_ascii_uppercase().as_str(), "AND" | "OR" | "NOT");
    if plain { value.to_string() } else { format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\"")) }
}

/// One test as a term.
pub fn term(t: &Test) -> String {
    let f = field_name(&t.field);
    let v = quoted(&t.value);
    match t.verb {
        Verb::Contains => format!("{f}:{v}"),
        Verb::NotContains => format!("NOT {f}:{v}"),
        Verb::Is => format!("{f}={v}"),
        Verb::IsNot => format!("NOT {f}={v}"),
        Verb::StartsWith => format!("{f}^={v}"),
        Verb::EndsWith => format!("{f}$={v}"),
        Verb::ContainsWord => format!("{f}#={v}"),
        Verb::NotContainsWord => format!("NOT {f}#={v}"),
        Verb::Appears => format!("{f}:*"),
        Verb::NotAppears => format!("NOT {f}:*"),
        Verb::RegexIgnoreCase => format!("{f}~={v}"),
        Verb::Regex => format!("{f}~~{v}"),
        Verb::Greater => format!("{f}>{v}"),
        Verb::Less => format!("{f}<{v}"),
    }
}

fn joined(all: bool, tests: &[Test], groups: &[Group]) -> String {
    let mut parts: Vec<String> = tests.iter().filter(|t| !t.unless).map(term).collect();
    for g in groups {
        let inner = joined(g.all, &g.tests, &g.groups);
        if inner.is_empty() {
            continue;
        }
        parts.push(format!("{}({inner})", if g.not { "NOT " } else { "" }));
    }
    let mut text = parts.join(if all { " AND " } else { " OR " });
    let unless: Vec<String> = tests.iter().filter(|t| t.unless).map(term).collect();
    if !unless.is_empty() {
        if !all && parts.len() > 1 {
            text = format!("({text})");
        }
        for u in unless {
            text = if text.is_empty() { format!("NOT ({u})") } else { format!("{text} AND NOT ({u})") };
        }
    }
    text
}

/// The rule's tests as text.
pub fn to_text(rule: &Rule) -> String {
    joined(rule.all, &rule.tests, &rule.groups)
}

const OPS: [&str; 9] = ["^=", "$=", "#=", "~=", "~~", ":", "=", ">", "<"];

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Open,
    Close,
    And,
    Or,
    Not,
    Term(Test),
}

fn words(text: &str) -> Result<Vec<Tok>> {
    let c: Vec<char> = text.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    let bad = |why: String| Error::Other(why);
    let read_value = |i: &mut usize| -> Result<(String, bool)> {
        if c.get(*i) == Some(&'"') {
            *i += 1;
            let mut v = String::new();
            loop {
                match c.get(*i) {
                    None => return Err(bad("a quote mark isn't closed".into())),
                    Some('\\') if *i + 1 < c.len() => {
                        v.push(c[*i + 1]);
                        *i += 2;
                    }
                    Some('"') => {
                        *i += 1;
                        return Ok((v, true));
                    }
                    Some(&ch) => {
                        v.push(ch);
                        *i += 1;
                    }
                }
            }
        }
        let start = *i;
        while *i < c.len() && !c[*i].is_whitespace() && c[*i] != ')' && c[*i] != '(' {
            *i += 1;
        }
        Ok((c[start..*i].iter().collect(), false))
    };
    while i < c.len() {
        let ch = c[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        if ch == '(' {
            out.push(Tok::Open);
            i += 1;
            continue;
        }
        if ch == ')' {
            out.push(Tok::Close);
            i += 1;
            continue;
        }
        if ch == '-' && c.get(i + 1).is_some_and(|n| !n.is_whitespace()) {
            out.push(Tok::Not);
            i += 1;
            continue;
        }
        let op_at = |i: usize| -> Option<&'static str> {
            let rest: String = c[i..c.len().min(i + 2)].iter().collect();
            OPS.into_iter().find(|o| rest.starts_with(o))
        };
        let (name, field) = if ch == '"' {
            let (v, _) = read_value(&mut i)?;
            // "name" right before an operator = that header, whatever its name
            if op_at(i).is_none() || v.trim().is_empty() {
                out.push(Tok::Term(Test { field: "«Anywhere»".into(), verb: Verb::Contains, value: v, unless: false }));
                continue;
            }
            (v.clone(), Some(header_field(&v)))
        } else {
            // a name (field or word), then maybe an operator
            let start = i;
            while i < c.len() && name_char(c[i]) {
                i += 1;
            }
            (c[start..i].iter().collect::<String>(), None)
        };
        let start = i - name.chars().count();
        let op = op_at(i).filter(|_| !name.is_empty());
        let Some(op) = op else {
            if name.is_empty() {
                return Err(bad(format!("“{ch}” can't start a test here")));
            }
            // a word on its own: its rest up to a space, then AND / OR / NOT or anywhere:word
            let mut j = i;
            while j < c.len() && !c[j].is_whitespace() && c[j] != ')' && c[j] != '(' {
                j += 1;
            }
            let word: String = c[start..j].iter().collect();
            i = j;
            out.push(match word.to_ascii_uppercase().as_str() {
                "AND" => Tok::And,
                "OR" => Tok::Or,
                "NOT" => Tok::Not,
                _ => Tok::Term(Test { field: "«Anywhere»".into(), verb: Verb::Contains, value: word, unless: false }),
            });
            continue;
        };
        i += op.len();
        let (value, was_quoted) = read_value(&mut i)?;
        let verb = match op {
            ":" if value == "*" && !was_quoted => Verb::Appears,
            ":" => Verb::Contains,
            "=" => Verb::Is,
            "^=" => Verb::StartsWith,
            "$=" => Verb::EndsWith,
            "#=" => Verb::ContainsWord,
            "~=" => Verb::RegexIgnoreCase,
            "~~" => Verb::Regex,
            ">" => Verb::Greater,
            _ => Verb::Less,
        };
        if value.is_empty() && !was_quoted && verb != Verb::Appears {
            return Err(bad(format!("“{name}{op}” needs a value after it (in quotes if it has spaces)")));
        }
        let value = if verb == Verb::Appears { String::new() } else { value };
        out.push(Tok::Term(Test { field: field.unwrap_or_else(|| field_of(&name)), verb, value, unless: false }));
    }
    Ok(out)
}

#[derive(Debug)]
enum Node {
    Test(Test),
    Not(Box<Node>),
    All(Vec<Node>),
    Any(Vec<Node>),
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }
    fn or(&mut self) -> Result<Node> {
        let mut parts = vec![self.and()?];
        while self.peek() == Some(&Tok::Or) {
            self.at += 1;
            parts.push(self.and()?);
        }
        Ok(if parts.len() == 1 { parts.pop().unwrap() } else { Node::Any(parts) })
    }
    fn and(&mut self) -> Result<Node> {
        let mut parts = vec![self.unary()?];
        loop {
            match self.peek() {
                Some(Tok::And) => {
                    self.at += 1;
                    parts.push(self.unary()?);
                }
                Some(Tok::Open) | Some(Tok::Not) | Some(Tok::Term(_)) => parts.push(self.unary()?),
                _ => break,
            }
        }
        Ok(if parts.len() == 1 { parts.pop().unwrap() } else { Node::All(parts) })
    }
    fn unary(&mut self) -> Result<Node> {
        match self.toks.get(self.at).cloned() {
            Some(Tok::Not) => {
                self.at += 1;
                Ok(Node::Not(Box::new(self.unary()?)))
            }
            Some(Tok::Open) => {
                self.at += 1;
                let inner = self.or()?;
                if self.peek() != Some(&Tok::Close) {
                    return Err(Error::Other("a parenthesis isn't closed".into()));
                }
                self.at += 1;
                Ok(inner)
            }
            Some(Tok::Term(t)) => {
                self.at += 1;
                Ok(Node::Test(t))
            }
            Some(Tok::Close) => Err(Error::Other("a “)” has no “(” before it".into())),
            Some(Tok::And) | Some(Tok::Or) => Err(Error::Other("AND / OR needs a test on each side".into())),
            None => Err(Error::Other("a test is missing at the end".into())),
        }
    }
}

fn negated(v: Verb) -> Option<Verb> {
    Some(match v {
        Verb::Contains => Verb::NotContains,
        Verb::NotContains => Verb::Contains,
        Verb::Is => Verb::IsNot,
        Verb::IsNot => Verb::Is,
        Verb::Appears => Verb::NotAppears,
        Verb::NotAppears => Verb::Appears,
        Verb::ContainsWord => Verb::NotContainsWord,
        Verb::NotContainsWord => Verb::ContainsWord,
        _ => return None,
    })
}

/// The node as a group (its tests and groups; `not` when the whole is negated).
fn group_of(node: Node) -> Group {
    match node {
        Node::Test(t) => Group { all: true, not: false, tests: vec![t], groups: vec![] },
        Node::Not(inner) => match *inner {
            Node::Test(t) if negated(t.verb).is_some() => Group { all: true, not: false, tests: vec![Test { verb: negated(t.verb).unwrap(), ..t }], groups: vec![] },
            other => {
                let mut g = group_of(other);
                g.not = !g.not;
                g
            }
        },
        node => {
            let (all, parts) = match node {
                Node::All(p) => (true, p),
                Node::Any(p) => (false, p),
                _ => unreachable!(),
            };
            let mut g = Group { all, not: false, tests: vec![], groups: vec![] };
            for part in parts {
                let child = group_of(part);
                // a single test, or the same joining without NOT: into this group itself
                if !child.not && child.groups.is_empty() && child.tests.len() == 1 {
                    g.tests.extend(child.tests);
                } else if !child.not && child.all == all {
                    g.tests.extend(child.tests);
                    g.groups.extend(child.groups);
                } else {
                    g.groups.push(child);
                }
            }
            g
        }
    }
}

/// Reads the text into the rule's tests, groups, and how they join (`all`). Empty text = no tests.
pub fn parse(text: &str) -> Result<(bool, Vec<Test>, Vec<Group>)> {
    let toks = words(text)?;
    if toks.is_empty() {
        return Ok((true, vec![], vec![]));
    }
    let mut p = Parser { toks, at: 0 };
    let node = p.or()?;
    if p.at < p.toks.len() {
        return Err(Error::Other(match p.toks[p.at] {
            Tok::Close => "a “)” has no “(” before it".into(),
            _ => "something after the end couldn't be read".into(),
        }));
    }
    let g = group_of(node);
    Ok(if g.not { (true, vec![], vec![g]) } else { (g.all, g.tests, g.groups) })
}

/// Puts the text's tests into the rule (its actions stay).
pub fn apply(rule: &mut Rule, text: &str) -> Result<()> {
    let (all, tests, groups) = parse(text)?;
    rule.all = all;
    rule.tests = tests;
    rule.groups = groups;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::{Action, Facts};

    fn facts(from: &str, to: &str, subject: &str) -> Facts {
        Facts {
            headers: vec![("from".into(), from.into()), ("to".into(), to.into()), ("subject".into(), subject.into())],
            recipients: vec![to.into()],
            body: String::new(),
            personality: String::new(),
            alias: String::new(),
            extra: vec![],
        }
    }

    #[test]
    fn nested_groups_and_otherwise() {
        let mut rule = Rule { name: "x".into(), enabled: true, manual: true, actions: vec![Action::Notify], otherwise: vec![Action::Junk], ..Default::default() };
        apply(&mut rule, r#"(from:boss AND subject:urgent) OR (to:sales subject:quote NOT from:noreply)"#).unwrap();
        assert!(!rule.all && rule.tests.is_empty() && rule.groups.len() == 2);
        assert!(rule.matches(&facts("The Boss <boss@x.com>", "me@x.com", "URGENT: call")));
        assert!(!rule.matches(&facts("The Boss <boss@x.com>", "me@x.com", "lunch")));
        assert!(rule.matches(&facts("ann@y.com", "sales@x.com", "Quote please")));
        assert!(!rule.matches(&facts("noreply@y.com", "sales@x.com", "Your quote")));
        assert_eq!(rule.outcome(&facts("noreply@y.com", "sales@x.com", "Your quote")), &[Action::Junk]);
        assert_eq!(rule.outcome(&facts("ann@y.com", "sales@x.com", "Quote")), &[Action::Notify]);
        // written out and read back: the same tests
        let text = to_text(&rule);
        assert_eq!(text, "(from:boss AND subject:urgent) OR (to:sales AND subject:quote AND NOT from:noreply)");
        let mut again = rule.clone();
        apply(&mut again, &text).unwrap();
        assert_eq!((again.all, &again.tests, &again.groups), (rule.all, &rule.tests, &rule.groups));
    }

    #[test]
    fn operators_quotes_not_groups_and_errors() {
        let (all, tests, groups) = parse(r#"subject="Re: hi" from^=ann list-id:* -x-spam:yes size>5 subject~="^inv(oice)?""#).unwrap();
        assert!(all && groups.is_empty());
        let verbs: Vec<Verb> = tests.iter().map(|t| t.verb).collect();
        assert_eq!(verbs, vec![Verb::Is, Verb::StartsWith, Verb::Appears, Verb::NotContains, Verb::Greater, Verb::RegexIgnoreCase]);
        assert_eq!(tests[0].value, "Re: hi");
        assert_eq!(tests[2].field, "List-Id:");
        assert_eq!(tests[5].value, "^inv(oice)?");
        // NOT before a group: a group that counts when it doesn't match
        let (_, _, g) = parse("from:a AND NOT (subject:b OR subject:c)").unwrap();
        assert!(g[0].not && !g[0].all && g[0].tests.len() == 2);
        // a word alone searches everywhere
        let (_, t, _) = parse("invoice").unwrap();
        assert_eq!(t[0].field, "«Anywhere»");
        for bad in ["(from:a", "from:a)", "from: AND x", "from:a OR", "subject:\"open"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        // classic "unless" tests write out as AND NOT
        let r = Rule { all: false, tests: vec![
            Test { field: "From:".into(), verb: Verb::Contains, value: "a".into(), unless: false },
            Test { field: "From:".into(), verb: Verb::Contains, value: "b".into(), unless: false },
            Test { field: "Subject:".into(), verb: Verb::Contains, value: "c d".into(), unless: true },
        ], ..Default::default() };
        assert_eq!(to_text(&r), "(from:a OR from:b) AND NOT (subject:\"c d\")");
        let mut back = r.clone();
        apply(&mut back, &to_text(&r)).unwrap();
        for (subject, want) in [("x", true), ("c d", false)] {
            let f = facts("a@x", "me", subject);
            assert_eq!(back.matches(&f), want);
            assert_eq!(r.matches(&f), want);
        }
    }

    #[test]
    fn any_custom_header_works_in_rules_and_their_text() {
        let raw = b"From: a@x.example\r\nX-Acme-Ticket: TCK-1042\r\nX-Spam-Score:\r\n 7.5\r\nStatus: RO\r\nX-Note: =?utf-8?B?Q2Fmw6k=?=\r\nX-Tag: one\r\nx-tag: two\r\nSubject: s\r\n\r\nbody\r\n";
        let f = Facts::of(raw, "");
        let t = |field: &str, verb: Verb, value: &str| Test { field: field.into(), verb, value: value.into(), unless: false };
        // any header by name, with or without its colon, in any capitals; folded, encoded, repeated
        assert!(t("X-Acme-Ticket:", Verb::StartsWith, "tck-").matches(&f));
        assert!(t("x-acme-ticket", Verb::Contains, "1042").matches(&f));
        assert!(t("X-Spam-Score:", Verb::Greater, "5").matches(&f));
        assert!(t("X-Note:", Verb::Is, "Café").matches(&f));
        assert!(t("X-Tag:", Verb::Is, "two").matches(&f));
        assert!(t("X-Missing:", Verb::NotAppears, "").matches(&f));
        assert!(t("Status:", Verb::Is, "RO").matches(&f));
        // as text: a plain name, and a header named like a special word stays that header
        let mut rule = Rule { all: true, tests: vec![t("X-Acme-Ticket:", Verb::Contains, "TCK"), t("Status:", Verb::Is, "RO"), t("X-Odd+Name:", Verb::Appears, "")], ..Default::default() };
        let text = to_text(&rule);
        assert_eq!(text, r#"x-acme-ticket:TCK AND "status"=RO AND "x-odd+name":*"#);
        let (all, tests, groups) = parse(&text).unwrap();
        assert!(all && groups.is_empty());
        assert_eq!(tests.iter().map(|t| t.field.as_str()).collect::<Vec<_>>(), ["X-Acme-Ticket:", "Status:", "X-Odd+name:"]);
        rule.tests = tests;
        assert!(!rule.matches(&f), "X-Odd+Name isn't there");
        rule.tests.pop();
        assert!(rule.matches(&f));
        // «Status» is still the message's state, and a quoted phrase alone still means anywhere
        assert_eq!(parse("status:unread").unwrap().1[0].field, crate::rule_facts::STATUS);
        assert_eq!(parse(r#""hello there""#).unwrap().1[0].field, "«Anywhere»");
        assert_eq!(crate::header_index::header_names_of(raw), ["From", "X-Acme-Ticket", "X-Spam-Score", "Status", "X-Note", "X-Tag", "Subject"]);
    }
}
