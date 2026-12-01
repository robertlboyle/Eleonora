//! What the troubleshooters (sending: `smtp_doctor`; receiving: `incoming_doctor`) share:
//! reaching each port in its usual encryption, then its other mode (SSL/TLS ⇄ STARTTLS), each
//! weaker encryption level from the account's own, and the name the server's certificate is
//! made out to (checked in full: an expired, untrusted, or revoked certificate is never
//! accepted); the steps said in plain words; the cap on refused sign-ins.

use std::collections::HashSet;

use serde::Serialize;

use crate::error::{Error, Result};
use crate::mailnet::TlsLevel;
use crate::smtp;

/// Refused sign-ins before the troubleshooter stops (many servers lock an account out for a
/// while after about ten).
pub const MAX_REFUSED: usize = 8;

/// How long a port may stay silent (seconds) before the troubleshooter moves on.
pub(crate) const QUICK: u64 = 10;

/// One thing tried, in plain words.
#[derive(Clone, Debug, Serialize)]
pub struct Step {
    pub what: String,
    pub ok: bool,
    pub said: String,
}

pub(crate) fn level_name(level: TlsLevel) -> &'static str {
    match level {
        TlsLevel::Strict => "Strict",
        TlsLevel::High => "High",
        TlsLevel::Compatible => "Compatible",
    }
}

pub(crate) fn security_name(security: &str) -> &'static str {
    match security {
        "tls" => "SSL/TLS",
        "starttls" => "STARTTLS",
        _ => "no encryption",
    }
}

/// A port that answered: how it's reached and what it offers.
pub(crate) struct Open {
    pub host: String,
    pub port: u16,
    pub security: String,
    pub level: TlsLevel,
    pub methods: Vec<String>,
}

/// The other way of encrypting a port: SSL/TLS from the start, or STARTTLS.
pub(crate) fn other_mode(security: &str) -> Option<&'static str> {
    match security {
        "starttls" => Some("tls"),
        "tls" => Some("starttls"),
        _ => None,
    }
}

/// Connecting failed outright (no route, refused, blocked): another mode won't help.
pub(crate) fn not_reached(e: &Error) -> bool {
    matches!(e, Error::Network(m) if m.starts_with("connecting to") || m.starts_with("finding"))
}

pub(crate) fn certificate_refused(e: &Error) -> bool {
    matches!(e, Error::Other(m) if m.contains("security certificate wasn't accepted"))
}

/// The certificate is valid, but for another name.
pub(crate) fn wrong_name(e: &Error) -> bool {
    let t = e.to_string().to_ascii_lowercase();
    certificate_refused(e)
        && ["notvalidforname", "not valid for name", "principal name", "hostname mismatch", "does not match"].iter().any(|w| t.contains(w))
}

/// A certificate refusal in plain words.
pub(crate) fn certificate_words(e: &Error) -> String {
    let t = e.to_string().to_ascii_lowercase();
    let why = if wrong_name(e) {
        "it's made out to another name"
    } else if t.contains("expired") {
        "it has expired"
    } else if t.contains("notvalidyet") || t.contains("not valid yet") {
        "it isn't valid yet (or this computer's clock is wrong)"
    } else if t.contains("revoked") {
        "it has been revoked"
    } else if t.contains("unknownissuer") || t.contains("self") || t.contains("trust") {
        "it isn't signed by an authority this computer trusts (a self-signed certificate, say)"
    } else {
        "it couldn't be checked"
    };
    format!("The server's security certificate was refused: {why}. Eleonora never sends your password over a connection it can't verify. ({e})")
}

/// Names a certificate says it's for, when the error lists them (`DnsName("server.host.com")`).
pub(crate) fn names_in_error(text: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("DnsName(\"") {
        rest = &rest[i + 9..];
        let Some(end) = rest.find('"') else { break };
        names.push(rest[..end].trim_start_matches("*.").to_string());
        rest = &rest[end..];
    }
    names
}

/// The host name in a server's greeting ("220 server123.host.com ESMTP Exim …"), when it looks
/// like one.
pub(crate) fn greeting_name(text: &str) -> Option<String> {
    let word = text.split_whitespace().next()?.trim_end_matches([',', ';']).to_ascii_lowercase();
    let looks = word.contains('.')
        && !word.starts_with('.')
        && !word.ends_with('.')
        && word.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
        && word.chars().any(|c| c.is_ascii_alphabetic())
        && word.parse::<std::net::IpAddr>().is_err();
    looks.then_some(word)
}

/// The name the server gives in its greeting on a port that greets before encryption.
pub(crate) fn greeting_host(host: &str, quick: u64) -> Option<String> {
    let wait = std::time::Duration::from_secs(quick);
    for port in [587, 25, 2525] {
        let Ok(mut conn) = crate::mailnet::Conn::open_within(host, port, false, crate::mailnet::Engine::Current, wait, wait) else { continue };
        let said = smtp::reply(&mut conn);
        let _ = conn.command("QUIT");
        if let Ok((220, text)) = said {
            return greeting_name(&text);
        }
    }
    None
}

/// How a port was reached.
pub(crate) struct Reached {
    pub security: String,
    pub level: TlsLevel,
    pub methods: Vec<String>,
    pub encryption: String,
}

/// Connects to a port in one mode at one encryption level, says hello, and lets go: what it
/// offers (`Reached`). An error naming "doesn't offer STARTTLS" means a plain port.
pub(crate) type Probe<'a> = dyn Fn(&str, u16, &str, TlsLevel) -> Result<Reached> + 'a;

/// Reaches a port: its usual encryption at the account's level first; if that fails, its other
/// mode; then, after a failure to agree on encryption, each weaker level with each mode that
/// failed that way. Unencrypted only when the account is set so (`allow_plain`). The error
/// given back is the usual mode's at the account's level (or a certificate's refusal).
pub(crate) fn reach(level: TlsLevel, allow_plain: bool, host: &str, port: u16, security: &str, probe: &Probe) -> std::result::Result<Reached, Error> {
    let mut first: Option<Error> = None;
    let mut no_starttls = false;
    let mut modes: Vec<&str> = std::iter::once(security).chain(other_mode(security)).collect();
    for (i, l) in level.and_weaker().iter().enumerate() {
        let mut again = Vec::new();
        for mode in &modes {
            match probe(host, port, mode, *l) {
                Ok(r) => return Ok(r),
                // (a certificate no weaker setting may accept, or a port that can't be reached)
                Err(e) if certificate_refused(&e) || (i == 0 && *mode == security && not_reached(&e)) => return Err(e),
                Err(e) => {
                    if matches!(&e, Error::Other(m) if m.contains("doesn't offer STARTTLS")) {
                        no_starttls = true;
                    }
                    if matches!(e, Error::Tls(_)) {
                        again.push(*mode);
                    }
                    first.get_or_insert(e);
                }
            }
        }
        modes = again;
        if modes.is_empty() {
            break;
        }
    }
    if no_starttls && allow_plain {
        if let Ok(r) = probe(host, port, "none", level) {
            return Ok(r);
        }
    }
    Err(first.unwrap_or_else(|| Error::Other(format!("{host} didn't answer on port {port}"))))
}

/// The ports to try and how (step 1 of each troubleshooter).
pub(crate) struct Ports<'a> {
    pub host: &'a str,
    /// (port, security), in order.
    pub ports: &'a [(u16, String)],
    pub level: TlsLevel,
    pub allow_plain: bool,
    /// Other names the server may go by, for a certificate made out to another name.
    pub other_names: &'a [String],
    pub quick: u64,
    pub probe: &'a Probe<'a>,
}

/// Tries each port (`reach`; under the certificate's own name when it's made out to another),
/// says what each did, and gives back those that answered.
pub(crate) fn reach_ports(p: &Ports, say: &mut dyn FnMut(String, bool, String)) -> Vec<Open> {
    let host = p.host;
    let mut open: Vec<Open> = Vec::new();
    // (other names the server may go by, worked out the first time a certificate is for another)
    let mut names: Option<Vec<String>> = None;
    for (port, security) in p.ports {
        let what = format!("Port {port} ({})", security_name(security));
        let (reached, as_host) = match reach(p.level, p.allow_plain, host, *port, security, p.probe) {
            Err(e) if wrong_name(&e) => {
                let names = names.get_or_insert_with(|| {
                    let mut list = names_in_error(&e.to_string());
                    list.extend(greeting_host(host, p.quick));
                    list.extend(p.other_names.iter().cloned());
                    let mut seen = HashSet::new();
                    list.into_iter().filter(|n| !n.is_empty() && !n.eq_ignore_ascii_case(host) && seen.insert(n.to_lowercase())).collect()
                });
                match names.iter().find_map(|n| reach(p.level, p.allow_plain, n, *port, security, p.probe).ok().map(|r| (r, n.clone()))) {
                    Some((r, n)) => (Ok(r), n),
                    None => (Err(e), host.to_string()),
                }
            }
            other => (other, host.to_string()),
        };
        match reached {
            Ok(r) => {
                // (each method once: an IMAP server lists LOGIN both as AUTH=LOGIN and as its
                // own LOGIN command)
                let mut methods: Vec<&str> = Vec::new();
                for m in &r.methods {
                    if !methods.iter().any(|x| x.eq_ignore_ascii_case(m)) {
                        methods.push(m);
                    }
                }
                let offers = if methods.is_empty() { "offers no sign-in".to_string() } else { format!("offers sign-in by {}", methods.join(", ")) };
                let mut how = Vec::new();
                if as_host != host {
                    how.push(format!("as {as_host}: the server's certificate is made out to that name, not {host}"));
                }
                if r.security == "none" {
                    how.push("without encryption (the account is set to use none)".to_string());
                } else if r.security != *security {
                    how.push(format!("with {} from the start, not {}: this server sets the port up the other way", security_name(&r.security), security_name(security)));
                }
                if r.level != p.level {
                    how.push(match r.level {
                        TlsLevel::Compatible => "only with older encryption (Compatible): the server doesn't offer current encryption".to_string(),
                        _ => format!("only with {} encryption: the server doesn't offer TLS 1.3", level_name(r.level)),
                    });
                }
                let how = if how.is_empty() { String::new() } else { format!(", {}", how.join("; ")) };
                say(what, true, format!("Reached ({}){how}; it {offers}.", r.encryption));
                if !open.iter().any(|o| o.port == *port && o.security == r.security && o.host == as_host) {
                    open.push(Open { host: as_host, port: *port, security: r.security, level: r.level, methods: r.methods });
                }
            }
            Err(Error::Network(e)) => say(what, false, format!("No answer: your network or the server blocks this port ({e}).")),
            Err(e) if certificate_refused(&e) => say(what, false, certificate_words(&e)),
            Err(e) if security == "starttls" && e.to_string().contains("doesn't offer STARTTLS") => {
                say(what, false, "Reached, but it doesn't offer encryption (STARTTLS), so Eleonora won't send your password over it.".into())
            }
            Err(e) => say(what, false, e.to_string()),
        }
    }
    open
}

pub(crate) fn dedupe(list: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    list.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && seen.insert(s.to_lowercase())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weaker_encryption_is_tried_in_order_from_the_account_s_own() {
        assert_eq!(TlsLevel::Strict.and_weaker(), &[TlsLevel::Strict, TlsLevel::High, TlsLevel::Compatible]);
        assert_eq!(TlsLevel::High.and_weaker(), &[TlsLevel::High, TlsLevel::Compatible]);
        assert_eq!(TlsLevel::Compatible.and_weaker(), &[TlsLevel::Compatible]);
        for l in [TlsLevel::Strict, TlsLevel::High, TlsLevel::Compatible] {
            assert_eq!(TlsLevel::from_name(l.name()), l);
        }
        assert_eq!(other_mode("starttls"), Some("tls"));
        assert_eq!(other_mode("tls"), Some("starttls"));
        assert_eq!(other_mode("none"), None);
    }

    #[test]
    fn a_certificate_for_another_name_gives_the_names_to_try() {
        let e = Error::Other(
            "mail.example.com's security certificate wasn't accepted (invalid peer certificate: certificate not valid for name \"mail.example.com\"; certificate is only valid for DnsName(\"server12.host.net\") or DnsName(\"*.host.net\"))".into(),
        );
        assert!(wrong_name(&e));
        assert_eq!(names_in_error(&e.to_string()), vec!["server12.host.net", "host.net"]);
        assert!(certificate_words(&e).contains("made out to another name"));
        let old = Error::Other("x's security certificate wasn't accepted (invalid peer certificate: Expired)".into());
        assert!(!wrong_name(&old) && certificate_words(&old).contains("expired"));
        let mine = Error::Other("x's security certificate wasn't accepted (invalid peer certificate: UnknownIssuer)".into());
        assert!(certificate_words(&mine).contains("self-signed"));
        assert_eq!(greeting_name("server12.host.net ESMTP Exim 4.98 Wed, 25 Nov 2026"), Some("server12.host.net".into()));
        assert_eq!(greeting_name("ESMTP ready"), None);
        assert_eq!(greeting_name("192.0.2.4 ESMTP"), None);
    }
}
