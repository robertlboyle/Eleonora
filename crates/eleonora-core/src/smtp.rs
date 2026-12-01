//! Sending through an SMTP server (RFC 5321) with STARTTLS (RFC 3207) or TLS from the start
//! (port 465), signing in with AUTH PLAIN or LOGIN (RFC 4954). The message goes as built; its
//! Bcc header is left out of what's sent (the recipients get it through RCPT only).

use base64::Engine as _;

use crate::error::{Error, Result};
use crate::mailnet::{Conn, Engine, TlsLevel, dot_stuffed};

pub struct SmtpSettings<'a> {
    pub host: &'a str,
    pub port: u16,
    /// "tls" (465), "starttls" (587 / 25) or "none".
    pub security: &'a str,
    /// Empty: no sign-in (a server that relays for this computer).
    pub user: &'a str,
    pub password: &'a str,
    pub level: TlsLevel,
    /// How to sign in: "plain", "login", or "" (PLAIN when the server offers it, else LOGIN).
    pub method: &'a str,
}

/// A reply: its code and its text (all lines).
pub(crate) fn reply(conn: &mut Conn) -> Result<(u16, String)> {
    let mut text = Vec::new();
    loop {
        let line = conn.line()?;
        let code = line.get(..3).and_then(|c| c.parse::<u16>().ok()).ok_or_else(|| Error::Other(format!("{} sent an odd answer: {line}", conn.host())))?;
        let more = line.as_bytes().get(3) == Some(&b'-');
        text.push(line.get(4..).unwrap_or("").to_string());
        if !more {
            return Ok((code, text.join("\n")));
        }
    }
}

pub(crate) fn expect(conn: &mut Conn, ok: &[u16], what: &str) -> Result<String> {
    let (code, text) = reply(conn)?;
    if ok.contains(&code) {
        Ok(text)
    } else {
        Err(Error::Other(format!("{} refused {what}: {code} {text}", conn.host())))
    }
}

pub(crate) fn hello(conn: &mut Conn) -> Result<String> {
    let me = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "eleonora".into()).to_lowercase();
    conn.command(&format!("EHLO {me}"))?;
    expect(conn, &[250], "the greeting (EHLO)")
}

/// Connects, says hello, secures the connection and signs in: ready for MAIL FROM.
fn session(s: &SmtpSettings) -> Result<Conn> {
    crate::mailnet::with_level(s.level, s.host, |engine| session_with(s, engine))
}

fn session_with(s: &SmtpSettings, engine: Engine) -> Result<Conn> {
    let (mut conn, caps) = connect(s.host, s.port, s.security, engine, None)?;
    if !s.user.is_empty() {
        let signed_in = sign_in(&mut conn, &caps, s.user, s.password, s.method)?;
        if signed_in.0 != 235 {
            return Err(Error::Other(format!(
                "{} refused the user name or password ({} {}). Settings ▸ Accounts ▸ Change… ▸ Troubleshoot Sending… tries the other usual user names, ports, and sign-in methods.",
                s.host, signed_in.0, signed_in.1
            )));
        }
    }
    Ok(conn)
}

/// Connects, says hello and (for "starttls") secures the connection. Returns it with what the
/// server offers (EHLO's answer after STARTTLS). `quick`: give up after these many seconds of
/// silence (the troubleshooter), else the usual waits.
pub(crate) fn connect(host: &str, port: u16, security: &str, engine: Engine, quick: Option<u64>) -> Result<(Conn, String)> {
    let tls = security == "tls";
    let mut conn = match quick {
        Some(s) => Conn::open_within(host, port, tls, engine, std::time::Duration::from_secs(s), std::time::Duration::from_secs(s * 2)),
        None => Conn::open(host, port, tls, engine),
    }?;
    expect(&mut conn, &[220], "the connection")?;
    let mut caps = hello(&mut conn)?;
    if security == "starttls" {
        if !offers_starttls(&caps) {
            return Err(Error::Other(format!("{host} doesn't offer STARTTLS on port {port}: try SSL/TLS (port 465)")));
        }
        conn.command("STARTTLS")?;
        expect(&mut conn, &[220], "a secure connection (STARTTLS)")?;
        conn.start_tls(engine)?;
        caps = hello(&mut conn)?;
    }
    Ok((conn, caps))
}

pub(crate) fn offers_starttls(caps: &str) -> bool {
    caps.lines().any(|l| l.trim().eq_ignore_ascii_case("STARTTLS"))
}

/// A refusal of the sender or a recipient that means the server wanted a sign-in it didn't get
/// (or one that doesn't cover this sender): "550 SMTP AUTH is required", "relaying denied",
/// "5.7.1", "530 authentication required", "not owned by user".
pub(crate) fn wants_sign_in(code: u16, text: &str) -> bool {
    let t = text.to_lowercase();
    code == 530
        || code == 535
        || ((500..600).contains(&code)
            && ["auth", "relay", "5.7.0", "5.7.1", "not permitted", "not allowed", "not owned", "sender address rejected", "pop before smtp", "pop-before-smtp"].iter().any(|w| t.contains(w)))
}

/// What to say after a refusal that means a missing or wrong sign-in.
fn sign_in_advice(code: u16, text: &str) -> &'static str {
    if wants_sign_in(code, text) {
        " The server wants a sign-in it didn't get, or one that doesn't cover this address: Settings ▸ Accounts ▸ Change… ▸ Troubleshoot Sending… tries the usual combinations and saves the one that works."
    } else {
        ""
    }
}

/// The sign-in methods the server offers after EHLO ("PLAIN", "LOGIN", …), upper case.
pub(crate) fn auth_methods(caps: &str) -> Vec<String> {
    caps.lines()
        .filter_map(|l| l.strip_prefix("AUTH ").or_else(|| l.strip_prefix("AUTH=")))
        .flat_map(|m| m.split_whitespace().map(str::to_uppercase))
        .fold(Vec::new(), |mut all, m| {
            if !all.contains(&m) {
                all.push(m);
            }
            all
        })
}

/// Signs in with AUTH PLAIN or LOGIN (`method`; "" = PLAIN when offered or nothing is said,
/// else LOGIN). Returns the server's last answer (235 = signed in).
pub(crate) fn sign_in(conn: &mut Conn, caps: &str, user: &str, password: &str, method: &str) -> Result<(u16, String)> {
    let offered = auth_methods(caps);
    let b64 = |t: &str| base64::engine::general_purpose::STANDARD.encode(t);
    let login = match method.to_ascii_lowercase().as_str() {
        "login" => true,
        "plain" => false,
        _ => !offered.iter().any(|m| m == "PLAIN") && offered.iter().any(|m| m == "LOGIN"),
    };
    if login {
        conn.command("AUTH LOGIN")?;
        let (code, text) = reply(conn)?;
        if code != 334 {
            return Ok((code, text));
        }
        conn.command(&b64(user))?;
        let (code, text) = reply(conn)?;
        if code != 334 {
            return Ok((code, text));
        }
        conn.command(&b64(password))?;
        reply(conn)
    } else {
        conn.command(&format!("AUTH PLAIN {}", b64(&format!("\0{user}\0{password}"))))?;
        reply(conn)
    }
}

/// Signs in and out without sending anything (the account window's Test). Returns the
/// encryption agreed.
pub fn test(s: &SmtpSettings) -> Result<String> {
    let mut conn = session(s)?;
    let security = conn.security().to_string();
    let _ = conn.command("QUIT");
    Ok(security)
}

/// Sends `message` from `from` to every address in `to`.
pub fn send(s: &SmtpSettings, from: &str, to: &[String], message: &[u8]) -> Result<()> {
    let mut conn = session(s)?;
    conn.command(&format!("MAIL FROM:<{from}>"))?;
    let (code, text) = reply(&mut conn)?;
    if code != 250 {
        let _ = conn.command("QUIT");
        return Err(Error::Other(format!("{} refused the sender {from}: {code} {text}.{}", s.host, sign_in_advice(code, &text))));
    }
    let mut refused = Vec::new();
    let mut advice = "";
    for address in to {
        conn.command(&format!("RCPT TO:<{address}>"))?;
        let (code, text) = reply(&mut conn)?;
        if !(250..=251).contains(&code) {
            refused.push(format!("{address} ({code} {text})"));
            if advice.is_empty() {
                advice = sign_in_advice(code, &text);
            }
        }
    }
    if refused.len() == to.len() {
        let _ = conn.command("QUIT");
        return Err(Error::Other(format!("{} refused every recipient: {}.{advice}", s.host, refused.join("; "))));
    }
    conn.command("DATA")?;
    expect(&mut conn, &[354], "the message (DATA)")?;
    conn.send(&dot_stuffed(&without_bcc(message)))?;
    conn.send(b".\r\n")?;
    expect(&mut conn, &[250], "the message")?;
    let _ = conn.command("QUIT");
    if !refused.is_empty() {
        return Err(Error::Other(format!("Sent, but {} refused: {}", s.host, refused.join("; "))));
    }
    Ok(())
}

/// The message without its Bcc header (and the header's folded lines).
pub fn without_bcc(message: &[u8]) -> Vec<u8> {
    let end = memchr::memmem::find(message, b"\r\n\r\n").map(|i| i + 2).or_else(|| memchr::memmem::find(message, b"\n\n").map(|i| i + 1)).unwrap_or(message.len());
    let (head, body) = message.split_at(end);
    let mut out = Vec::with_capacity(message.len());
    let mut skipping = false;
    for line in head.split_inclusive(|b| *b == b'\n') {
        let folded = line.first().is_some_and(|b| *b == b' ' || *b == b'\t');
        if !folded {
            skipping = line.len() >= 4 && line[..4].eq_ignore_ascii_case(b"bcc:");
        }
        if !skipping {
            out.extend_from_slice(line);
        }
    }
    out.extend_from_slice(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recipient_refused_for_want_of_a_sign_in_points_to_the_troubleshooter() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut out = stream.try_clone().unwrap();
            let _ = out.write_all(b"220 fake\r\n");
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                let answer = match line.split(':').next().unwrap_or("") {
                    l if l.starts_with("EHLO") => "250 fake",
                    "RCPT TO" => "550 5.7.1 SMTP AUTH is required",
                    "QUIT" => "221 bye",
                    _ => "250 OK",
                };
                let _ = out.write_all(format!("{answer}\r\n").as_bytes());
            }
        });
        let s = SmtpSettings { host: "127.0.0.1", port, security: "none", user: "", password: "", level: TlsLevel::High, method: "" };
        let err = send(&s, "ann@example.com", &["bob@elsewhere.net".into()], b"Subject: s\r\n\r\nhi\r\n").unwrap_err().to_string();
        assert!(err.contains("550 5.7.1 SMTP AUTH is required") && err.contains("Troubleshoot Sending"), "{err}");
        assert!(wants_sign_in(550, "5.7.1 Relaying denied") && wants_sign_in(530, "Authentication required") && !wants_sign_in(550, "5.1.1 User unknown"));
    }

    #[test]
    fn bcc_is_left_out_of_what_is_sent() {
        let m = b"From: a@x\r\nBcc: b@y,\r\n c@z\r\nTo: d@w\r\nSubject: s\r\n\r\nBcc: stays in the body\r\n";
        assert_eq!(without_bcc(m), b"From: a@x\r\nTo: d@w\r\nSubject: s\r\n\r\nBcc: stays in the body\r\n".to_vec());
    }
}
