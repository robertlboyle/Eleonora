//! Troubleshoot Receiving: Troubleshoot Sending's tries for an IMAP or POP3 account's incoming
//! server. It says in plain words what each try did, and **saves what works at once** and
//! checks mail with it, as sending's does.
//!
//! In order:
//! 1. each port: the one saved, then the protocol's usual ones (IMAP 993 SSL/TLS and 143
//!    STARTTLS; POP3 995 SSL/TLS and 110 STARTTLS): the greeting (a server of the other protocol
//!    on the port is said plainly), its encryption, and the sign-ins it offers. As for sending
//!    (`doctor::reach_ports`): a port whose usual encryption fails is tried in its other mode,
//!    then with weaker encryption, and under the name its certificate is made out to;
//! 2. on each port that answered: the user names (the one saved, the full address, the part
//!    before the @) with the passwords this computer keeps (the incoming one, then the one for
//!    sending), signing in exactly as the download does (`Connection::open`); once in, the
//!    Inbox's message count is read (EXAMINE: read-only; POP3: STAT) to show mail can come in.
//!
//! **Nothing on the server is changed**: no message is read, marked, moved, or deleted.
//! Passwords come from the credential store and are never shown, logged, or sent unencrypted
//! (unless the account is set so). A user name and password the server refused aren't tried
//! again on another port, and it stops after `MAX_REFUSED` refusals so the server doesn't lock
//! the account out.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

pub use crate::doctor::{MAX_REFUSED, Step};
use crate::doctor::{Open, Ports, Reached, dedupe, level_name, reach_ports, security_name};
use crate::error::{Error, Result};
use crate::imap_sync::{Connection, ImapConfig};
use crate::mailnet::{Conn, Engine, TlsLevel};

/// Settings that worked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// The server's name it worked with (another name when the certificate is for that one).
    pub server: String,
    pub port: u16,
    /// "tls", "starttls", or "none".
    pub security: String,
    /// The encryption level it worked with ("strict", "high", "compatible").
    pub tls_level: String,
    /// The user name it signed in with.
    pub user: String,
    /// Which saved password worked: "incoming" or "outgoing".
    pub password: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub address: String,
    /// "IMAP" or "POP3".
    pub protocol: String,
    pub server: String,
    pub steps: Vec<Step>,
    pub found: Option<Found>,
    /// What worked is what's saved already.
    pub same_as_saved: bool,
    /// What worked was saved for the account (`Library::keep_incoming_found`).
    pub saved: bool,
    /// What it all means, in plain words.
    pub summary: String,
}

/// How long a port may stay silent (seconds) before the troubleshooter moves on.
const QUICK: u64 = crate::doctor::QUICK;

/// Everything the troubleshooter tries with (tests point it at a server on this computer).
pub(crate) struct Plan<'a> {
    pub host: String,
    pub pop3: bool,
    /// (port, security), in order.
    pub ports: Vec<(u16, String)>,
    pub users: Vec<String>,
    /// ("incoming" | "outgoing", the password).
    pub passwords: Vec<(&'static str, String)>,
    pub level: TlsLevel,
    pub allow_plain: bool,
    pub other_names: Vec<String>,
    pub quick: u64,
    /// Signs in on a port as a user with a password, as the download does; says what it found.
    pub sign_in: Box<dyn Fn(&Open, &str, &str) -> Result<String> + 'a>,
}

fn protocol_name(pop3: bool) -> &'static str {
    if pop3 { "POP3" } else { "IMAP" }
}

/// An IMAP server's capabilities (`tag CAPABILITY`), upper case.
fn imap_capabilities(conn: &mut Conn, tag: &str) -> Result<Vec<String>> {
    conn.command(&format!("{tag} CAPABILITY"))?;
    let mut caps = Vec::new();
    loop {
        let line = conn.line()?;
        if let Some(rest) = line.strip_prefix("* CAPABILITY") {
            caps.extend(rest.split_whitespace().map(|w| w.to_ascii_uppercase()));
        } else if let Some(answer) = line.strip_prefix(&format!("{tag} ")) {
            if !answer.to_ascii_uppercase().starts_with("OK") {
                return Err(Error::Other(format!("{} refused CAPABILITY: {answer}", conn.host())));
            }
            return Ok(caps);
        }
    }
}

/// The first line on an IMAP port: "* OK" (or PREAUTH); a POP3 server's "+OK" is said plainly.
fn imap_greeting(line: &str, host: &str, port: u16) -> Result<()> {
    if line.starts_with("* OK") || line.starts_with("* PREAUTH") {
        Ok(())
    } else if line.starts_with("+OK") {
        Err(Error::Other(format!("port {port} on {host} is a POP3 server, not IMAP: IMAP is usually port 993 (SSL/TLS) or 143 (STARTTLS)")))
    } else {
        Err(Error::Other(format!("{host} didn't greet as an IMAP server: {line}")))
    }
}

/// Connects to an IMAP port, says hello (STARTTLS when asked), and lets go.
fn probe_imap(host: &str, port: u16, security: &str, level: TlsLevel, quick: u64) -> Result<Reached> {
    crate::mailnet::with_level(level, host, |engine: Engine| {
        let wait = std::time::Duration::from_secs(quick);
        let mut conn = Conn::open_within(host, port, security == "tls", engine, wait, wait * 2)?;
        imap_greeting(&conn.line()?, host, port)?;
        let mut caps = imap_capabilities(&mut conn, "a1")?;
        if security == "starttls" {
            if !caps.iter().any(|c| c == "STARTTLS") {
                let _ = conn.command("a9 LOGOUT");
                return Err(Error::Other(format!("{host} doesn't offer STARTTLS on port {port}")));
            }
            conn.command("a2 STARTTLS")?;
            loop {
                let line = conn.line()?;
                if let Some(answer) = line.strip_prefix("a2 ") {
                    if !answer.to_ascii_uppercase().starts_with("OK") {
                        return Err(Error::Other(format!("{host} doesn't offer STARTTLS on port {port} ({answer})")));
                    }
                    break;
                }
            }
            conn.start_tls(engine)?;
            caps = imap_capabilities(&mut conn, "a3")?;
        }
        let encryption = conn.security().to_string();
        let _ = conn.command("a9 LOGOUT");
        // (Eleonora signs in by LOGIN; a server that disables it over this connection takes none)
        let mut methods = Vec::new();
        if !caps.iter().any(|c| c == "LOGINDISABLED") {
            methods.push("LOGIN".to_string());
        }
        methods.extend(caps.iter().filter_map(|c| c.strip_prefix("AUTH=")).map(str::to_string));
        Ok(Reached { security: security.to_string(), level, methods, encryption })
    })
}

/// A POP3 answer line: "+OK …", else the refusal.
fn pop_ok(conn: &mut Conn, what: &str) -> Result<String> {
    let line = conn.line()?;
    match line.strip_prefix("+OK") {
        Some(rest) => Ok(rest.trim().to_string()),
        None => Err(Error::Other(format!("{} said no to {what}: {}", conn.host(), line.strip_prefix("-ERR").unwrap_or(&line).trim()))),
    }
}

/// Connects to a POP3 port, says hello (STLS when asked), and lets go.
fn probe_pop3(host: &str, port: u16, security: &str, level: TlsLevel, quick: u64) -> Result<Reached> {
    crate::mailnet::with_level(level, host, |engine: Engine| {
        let wait = std::time::Duration::from_secs(quick);
        let mut conn = Conn::open_within(host, port, security == "tls", engine, wait, wait * 2)?;
        let greeting = conn.line()?;
        if greeting.starts_with("* ") {
            return Err(Error::Other(format!("port {port} on {host} is an IMAP server, not POP3: POP3 is usually port 995 (SSL/TLS) or 110 (STARTTLS)")));
        }
        if !greeting.starts_with("+OK") {
            return Err(Error::Other(format!("{host} didn't greet as a POP3 server: {greeting}")));
        }
        if security == "starttls" {
            conn.command("STLS")?;
            if pop_ok(&mut conn, "STLS").is_err() {
                let _ = conn.command("QUIT");
                return Err(Error::Other(format!("{host} doesn't offer STARTTLS (STLS) on port {port}")));
            }
            conn.start_tls(engine)?;
        }
        // what it offers (a server without CAPA takes USER / PASS)
        conn.command("CAPA")?;
        let mut methods = Vec::new();
        if pop_ok(&mut conn, "CAPA").is_ok() {
            loop {
                let line = conn.line()?;
                if line == "." {
                    break;
                }
                let upper = line.to_ascii_uppercase();
                if upper == "USER" {
                    methods.push("USER".to_string());
                } else if let Some(sasl) = upper.strip_prefix("SASL") {
                    methods.extend(sasl.split_whitespace().map(str::to_string));
                }
            }
        } else {
            methods.push("USER".to_string());
        }
        let encryption = conn.security().to_string();
        let _ = conn.command("QUIT");
        Ok(Reached { security: security.to_string(), level, methods, encryption })
    })
}

/// A refusal of the user name or password (as `imap_sync` and `pop3` word them).
fn refused(e: &Error) -> bool {
    matches!(e, Error::Other(m) if m.contains("refused the user name or password"))
}

pub(crate) fn run(plan: &Plan, on_step: &mut dyn FnMut(&Step)) -> (Vec<Step>, Option<Found>, String) {
    let mut steps: Vec<Step> = Vec::new();
    let mut say = |steps: &mut Vec<Step>, what: String, ok: bool, said: String| {
        let step = Step { what, ok, said };
        on_step(&step);
        steps.push(step);
    };
    let host = plan.host.as_str();
    let quick = plan.quick;
    let pop3 = plan.pop3;

    // 1. the ports
    let probe = move |host: &str, port: u16, security: &str, level: TlsLevel| {
        if pop3 { probe_pop3(host, port, security, level, quick) } else { probe_imap(host, port, security, level, quick) }
    };
    let ports = Ports { host, ports: &plan.ports, level: plan.level, allow_plain: plan.allow_plain, other_names: &plan.other_names, quick, probe: &probe };
    let open = reach_ports(&ports, &mut |what, ok, said| say(&mut steps, what, ok, said));
    if open.is_empty() {
        let summary = format!(
            "Eleonora couldn't reach {host} by {} on any of the usual ports. Check the server's name with your provider (and that the account uses {} there); if it's right, this network may block these ports: try another network.",
            protocol_name(pop3),
            protocol_name(pop3)
        );
        return (steps, None, summary);
    }

    // 2. signing in
    let mut refusals = 0usize;
    let mut wrong: HashSet<(String, &'static str)> = HashSet::new();
    'ports: for o in &open {
        let what_port = format!("port {} ({})", o.port, security_name(&o.security));
        let usable = if pop3 { o.methods.iter().any(|m| m == "USER" || m == "PLAIN") } else { o.methods.iter().any(|m| m == "LOGIN" || m == "PLAIN") };
        if !usable {
            say(&mut steps, format!("Signing in on {what_port}"), false, format!("Skipped: it offers only {}, which Eleonora doesn't use.", if o.methods.is_empty() { "no sign-in".to_string() } else { o.methods.join(", ") }));
            continue;
        }
        for user in &plan.users {
            for (label, password) in &plan.passwords {
                let key = (user.to_lowercase(), *label);
                if wrong.contains(&key) {
                    continue;
                }
                if refusals >= MAX_REFUSED {
                    say(&mut steps, "Stopped".into(), false, format!("The server refused {MAX_REFUSED} sign-ins: Eleonora stopped there so it doesn't lock the account out for a while."));
                    break 'ports;
                }
                let what = format!("Signing in on {what_port} as “{user}” with the {label} password");
                match (plan.sign_in)(o, user, password) {
                    Ok(found) => {
                        say(&mut steps, what, true, format!("Signed in; {found}. Nothing on the server was changed."));
                        let found = Found {
                            server: o.host.clone(),
                            port: o.port,
                            security: o.security.clone(),
                            tls_level: o.level.name().into(),
                            user: user.clone(),
                            password: label.to_string(),
                        };
                        return (steps, Some(found), String::new());
                    }
                    Err(e) if refused(&e) => {
                        refusals += 1;
                        wrong.insert(key);
                        say(&mut steps, what, false, format!("Refused: {}", e.to_string().split_once(". The server said: ").map(|(_, w)| w.to_string()).unwrap_or_else(|| e.to_string())));
                    }
                    Err(Error::Network(e)) => {
                        say(&mut steps, what, false, format!("{e}; trying the next port."));
                        continue 'ports;
                    }
                    Err(e) => say(&mut steps, what, false, e.to_string()),
                }
            }
        }
    }
    let summary = if refusals > 0 {
        "The server refused every user name and password it was given. Check the password by signing in to your provider's webmail with it, then type it again in Settings ▸ Accounts ▸ Change…. If webmail works with it, ask your provider which user name their server takes.".to_string()
    } else {
        format!("No combination worked. Send your provider the steps above (they hold no password) and ask which port, encryption, and user name {host} takes for {}.", protocol_name(pop3))
    };
    (steps, None, summary)
}

/// Troubleshoots receiving for a saved IMAP / POP3 account (see the module's notes). `on_step`
/// hears each step as it's done.
pub fn troubleshoot(config: &ImapConfig, on_step: &mut dyn FnMut(&Step)) -> Result<Report> {
    let host = config.server.trim().to_string();
    if host.is_empty() {
        return Err(Error::Other(format!("{} has no incoming server: type the one your provider gave you in Settings ▸ Accounts ▸ Change…, then try again", config.address)));
    }
    let incoming = crate::imap_sync::password(&config.address).ok();
    let outgoing = crate::graph::load_secret(&crate::imap_sync::smtp_secret_name(&config.address)).and_then(|b| String::from_utf8(b).ok());
    let mut passwords: Vec<(&'static str, String)> = Vec::new();
    if let Some(p) = incoming.filter(|p| !p.is_empty()) {
        passwords.push(("incoming", p));
    }
    if let Some(p) = outgoing.filter(|p| !p.is_empty() && !passwords.iter().any(|(_, q)| q == p)) {
        passwords.push(("outgoing", p));
    }
    if passwords.is_empty() {
        return Err(Error::Other(format!("no password for {} is saved on this computer: type it in Settings ▸ Accounts ▸ Change…, save, then try again", config.address)));
    }
    let pop3 = config.is_pop3();
    let (saved_port, saved_security) = (config.port(), config.security().to_string());
    let mut ports: Vec<(u16, String)> = vec![(saved_port, saved_security.clone())];
    let usual: [(u16, &str); 2] = if pop3 { [(995, "tls"), (110, "starttls")] } else { [(993, "tls"), (143, "starttls")] };
    for (p, s) in usual {
        if !ports.iter().any(|(q, t)| *q == p && t == s) {
            ports.push((p, s.to_string()));
        }
    }
    let address = config.address.trim().to_string();
    let local = address.split('@').next().unwrap_or("").to_string();
    let saved_user = config.user().to_string();
    let users = dedupe([saved_user.clone(), address.clone(), local]);
    let base = config.clone();
    let plan = Plan {
        host: host.clone(),
        pop3,
        ports,
        users,
        passwords,
        level: TlsLevel::from_name(&config.tls_level),
        allow_plain: saved_security == "none",
        other_names: vec![config.smtp_server.trim().to_lowercase()],
        quick: QUICK,
        sign_in: Box::new(move |o: &Open, user: &str, password: &str| sign_in(&base, o, user, password)),
    };
    let (steps, found, mut summary) = run(&plan, on_step);
    let same_as_saved = found.as_ref().is_some_and(|f| {
        f.server.eq_ignore_ascii_case(&host)
            && f.port == saved_port
            && f.security == saved_security
            && TlsLevel::from_name(&f.tls_level) == TlsLevel::from_name(&config.tls_level)
            && f.user.eq_ignore_ascii_case(&saved_user)
            && f.password == "incoming"
    });
    if let Some(f) = &found {
        summary = if same_as_saved {
            format!("{} works with the settings saved. If mail still doesn't come in, look at Tools ▸ Activity: downloading may be paused, or the account set to download only some folders.", protocol_name(pop3))
        } else {
            let mut how = format!("port {} ({}), user name “{}”, the {} password", f.port, security_name(&f.security), f.user, f.password);
            if !f.server.eq_ignore_ascii_case(&host) {
                how = format!("the server name {} (its certificate's), {how}", f.server);
            }
            let level = TlsLevel::from_name(&f.tls_level);
            if level != TlsLevel::from_name(&config.tls_level) {
                how.push_str(&format!(", {} encryption", level_name(level)));
            }
            let older = if level == TlsLevel::Compatible && TlsLevel::from_name(&config.tls_level) != TlsLevel::Compatible {
                " The server only accepts older encryption, so this account now allows it (Compatible); ask your provider to update their server."
            } else {
                ""
            };
            format!("These settings work: {how}.{older}")
        };
    }
    Ok(Report { address, protocol: protocol_name(pop3).into(), server: host, steps, found, same_as_saved, saved: false, summary })
}

/// Signs in on a port the way the download does, then reads the Inbox's count (read-only).
fn sign_in(base: &ImapConfig, o: &Open, user: &str, password: &str) -> Result<String> {
    let config = ImapConfig {
        server: o.host.clone(),
        port: o.port,
        security: o.security.clone(),
        tls_level: o.level.name().into(),
        username: user.to_string(),
        ..base.clone()
    };
    let mut connection = Connection::open(&config, Some(password))?;
    let said = match &mut connection {
        Connection::Imap(session, _) => match session.examine("INBOX") {
            Ok(inbox) => format!("the Inbox holds {} message{}", inbox.exists, if inbox.exists == 1 { "" } else { "s" }),
            Err(e) => format!("but the Inbox couldn't be opened ({e})"),
        },
        Connection::Pop(pop) => match pop.count() {
            Ok(n) => format!("the mailbox holds {n} message{}", if n == 1 { "" } else { "s" }),
            Err(e) => format!("but the mailbox couldn't be counted ({e})"),
        },
    };
    connection.logout();
    Ok(said)
}

impl crate::Library {
    /// Keeps what Troubleshoot Receiving found, at once, and asks the download to check mail
    /// with it. A password that worked only as the one for sending is kept as the incoming one
    /// too. The report says so.
    pub fn keep_incoming_found(&self, report: &mut Report) -> Result<()> {
        let Some(found) = report.found.clone().filter(|_| !report.same_as_saved) else { return Ok(()) };
        let mut config = self
            .imap_accounts()?
            .into_iter()
            .find(|c| c.address.eq_ignore_ascii_case(&report.address))
            .ok_or_else(|| Error::Other(format!("{} isn't an IMAP or POP3 account here", report.address)))?;
        config.server = found.server.clone();
        config.port = found.port;
        config.security = found.security.clone();
        config.tls_level = TlsLevel::from_name(&found.tls_level).name().into();
        config.username = if found.user.eq_ignore_ascii_case(&config.address) { String::new() } else { found.user.clone() };
        let password = if found.password == "outgoing" {
            crate::graph::load_secret(&crate::imap_sync::smtp_secret_name(&config.address)).and_then(|b| String::from_utf8(b).ok())
        } else {
            None
        };
        self.save_imap_account(&config, password.as_deref(), None)?;
        let _ = crate::graph_sync::request_check(&self.root);
        report.saved = true;
        report.summary.push_str(" Saved: Eleonora checks this account this way from now on, and is checking it now.");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// An IMAP or POP3 server on this computer (no encryption: tests only), taking `user` /
    /// `password`. Counts sign-ins, and notes any command that would change the mailbox.
    #[derive(Clone)]
    struct Fake {
        pop3: bool,
        user: &'static str,
        password: &'static str,
        /// IMAP: LOGINDISABLED.
        no_login: bool,
        sign_ins: Arc<AtomicUsize>,
        changes: Arc<AtomicUsize>,
    }

    impl Fake {
        fn new(pop3: bool, user: &'static str, password: &'static str) -> Fake {
            Fake { pop3, user, password, no_login: false, sign_ins: Default::default(), changes: Default::default() }
        }

        fn start(&self) -> u16 {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let fake = self.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { break };
                    let fake = fake.clone();
                    std::thread::spawn(move || if fake.pop3 { fake.serve_pop3(stream) } else { fake.serve_imap(stream) });
                }
            });
            port
        }

        fn serve_imap(&self, stream: std::net::TcpStream) {
            let mut out = stream.try_clone().unwrap();
            let mut say = |l: &str| {
                let _ = out.write_all(format!("{l}\r\n").as_bytes());
            };
            say("* OK test IMAP ready");
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                let (tag, rest) = line.split_once(' ').unwrap_or((&line, ""));
                let upper = rest.to_ascii_uppercase();
                if upper.starts_with("CAPABILITY") {
                    say(&format!("* CAPABILITY IMAP4rev1{}", if self.no_login { " LOGINDISABLED" } else { "" }));
                    say(&format!("{tag} OK done"));
                } else if upper.starts_with("LOGIN") {
                    self.sign_ins.fetch_add(1, Ordering::SeqCst);
                    let words: Vec<String> = rest[5..].split_whitespace().map(|w| w.trim_matches('"').to_string()).collect();
                    if words.len() == 2 && words[0] == self.user && words[1] == self.password {
                        say(&format!("{tag} OK LOGIN completed"));
                    } else {
                        say(&format!("{tag} NO [AUTHENTICATIONFAILED] Authentication failed."));
                    }
                } else if upper.starts_with("EXAMINE") {
                    say("* FLAGS (\\Seen)");
                    say("* 42 EXISTS");
                    say("* 0 RECENT");
                    say("* OK [UIDVALIDITY 7] UIDs valid");
                    say(&format!("{tag} OK [READ-ONLY] EXAMINE completed"));
                } else if upper.starts_with("LOGOUT") {
                    say("* BYE");
                    say(&format!("{tag} OK bye"));
                    break;
                } else {
                    if ["SELECT", "STORE", "EXPUNGE", "COPY", "MOVE", "DELETE", "APPEND", "UID"].iter().any(|c| upper.starts_with(c)) {
                        self.changes.fetch_add(1, Ordering::SeqCst);
                    }
                    say(&format!("{tag} BAD unknown"));
                }
            }
        }

        fn serve_pop3(&self, stream: std::net::TcpStream) {
            let mut out = stream.try_clone().unwrap();
            let mut say = |l: &str| {
                let _ = out.write_all(format!("{l}\r\n").as_bytes());
            };
            say("+OK test POP3 ready");
            let mut user = String::new();
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                let upper = line.to_ascii_uppercase();
                if upper == "CAPA" {
                    say("+OK");
                    say("USER");
                    say("UIDL");
                    say(".");
                } else if let Some(u) = line.strip_prefix("USER ") {
                    user = u.to_string();
                    say("+OK");
                } else if let Some(p) = line.strip_prefix("PASS ") {
                    self.sign_ins.fetch_add(1, Ordering::SeqCst);
                    if user == self.user && p == self.password {
                        say("+OK signed in");
                    } else {
                        say("-ERR [AUTH] Authentication failed");
                    }
                } else if upper == "AUTH PLAIN" {
                    say("-ERR not here");
                } else if upper == "STAT" {
                    say("+OK 3 3000");
                } else if upper == "QUIT" {
                    say("+OK bye");
                    break;
                } else {
                    if ["DELE", "RETR", "TOP"].iter().any(|c| upper.starts_with(c)) {
                        self.changes.fetch_add(1, Ordering::SeqCst);
                    }
                    say("-ERR unknown");
                }
            }
        }
    }

    fn plan<'a>(pop3: bool, port: u16, users: &[&str], passwords: &[(&'static str, &str)]) -> Plan<'a> {
        let base = ImapConfig { address: "ann@example.com".into(), protocol: if pop3 { "pop3" } else { "imap" }.into(), ..Default::default() };
        Plan {
            host: "127.0.0.1".into(),
            pop3,
            ports: vec![(port, "none".into())],
            users: users.iter().map(|u| u.to_string()).collect(),
            passwords: passwords.iter().map(|(l, p)| (*l, p.to_string())).collect(),
            level: TlsLevel::High,
            allow_plain: true,
            other_names: Vec::new(),
            quick: 3,
            sign_in: Box::new(move |o: &Open, user: &str, password: &str| sign_in(&base, o, user, password)),
        }
    }

    #[test]
    fn imap_the_full_address_and_the_password_for_sending_are_found_and_nothing_changes() {
        let fake = Fake::new(false, "ann@example.com", "secret");
        let port = fake.start();
        let (steps, found, _) = run(&plan(false, port, &["ann", "ann@example.com"], &[("incoming", "stale-pw"), ("outgoing", "secret")]), &mut |_| {});
        let found = found.expect("found");
        assert_eq!((found.user.as_str(), found.password.as_str(), found.port), ("ann@example.com", "outgoing", port));
        assert!(steps.iter().any(|s| s.ok && s.said.contains("42 messages")), "{steps:?}");
        assert_eq!(fake.changes.load(Ordering::SeqCst), 0, "nothing on the server changed");
        assert!(steps.iter().all(|s| !s.what.contains("secret") && !s.said.contains("secret") && !s.said.contains("stale-pw")));
    }

    #[test]
    fn pop3_signs_in_and_counts_the_mailbox() {
        let fake = Fake::new(true, "ann", "secret");
        let port = fake.start();
        let (steps, found, _) = run(&plan(true, port, &["ann@example.com", "ann"], &[("incoming", "secret")]), &mut |_| {});
        assert_eq!(found.expect("found").user, "ann");
        assert!(steps.iter().any(|s| s.ok && s.said.contains("3 messages")), "{steps:?}");
        assert!(steps.iter().any(|s| s.said.contains("offers sign-in by USER")), "{steps:?}");
        assert_eq!(fake.changes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn the_other_protocol_on_the_port_is_said_plainly() {
        let fake = Fake::new(true, "ann", "secret");
        let port = fake.start();
        let (steps, found, summary) = run(&plan(false, port, &["ann"], &[("incoming", "secret")]), &mut |_| {});
        assert!(found.is_none());
        assert!(steps[0].said.contains("is a POP3 server, not IMAP"), "{}", steps[0].said);
        assert!(summary.contains("couldn't reach"), "{summary}");
        let imap = Fake::new(false, "ann", "secret");
        let port = imap.start();
        let (steps, _, _) = run(&plan(true, port, &["ann"], &[("incoming", "secret")]), &mut |_| {});
        assert!(steps[0].said.contains("is an IMAP server, not POP3"), "{}", steps[0].said);
    }

    #[test]
    fn it_stops_before_the_server_locks_the_account_out() {
        let fake = Fake::new(false, "ann", "right");
        let port = fake.start();
        let (steps, found, summary) = run(&plan(false, port, &["a", "b", "c", "d", "e"], &[("incoming", "x"), ("outgoing", "y")]), &mut |_| {});
        assert!(found.is_none());
        assert!(fake.sign_ins.load(Ordering::SeqCst) <= MAX_REFUSED, "{}", fake.sign_ins.load(Ordering::SeqCst));
        assert!(steps.iter().any(|s| s.what == "Stopped"));
        assert!(summary.contains("refused every user name and password"), "{summary}");
    }

    #[test]
    fn a_server_that_disables_login_is_skipped_not_tried() {
        let mut fake = Fake::new(false, "ann", "secret");
        fake.no_login = true;
        let port = fake.start();
        let (steps, found, _) = run(&plan(false, port, &["ann"], &[("incoming", "secret")]), &mut |_| {});
        assert!(found.is_none());
        assert_eq!(fake.sign_ins.load(Ordering::SeqCst), 0);
        assert!(steps.iter().any(|s| s.said.starts_with("Skipped")), "{steps:?}");
    }

    #[test]
    fn a_port_set_up_the_other_way_is_tried_in_its_other_mode() {
        // SSL/TLS saved on a plain port: SSL/TLS fails, STARTTLS isn't offered, and the account
        // allows no encryption, so it's reached that way; never unencrypted otherwise
        let fake = Fake::new(true, "ann", "secret");
        let port = fake.start();
        let mut p = plan(true, port, &["ann"], &[("incoming", "secret")]);
        p.ports = vec![(port, "tls".into())];
        let (steps, found, _) = run(&p, &mut |_| {});
        assert_eq!(found.expect("found").security, "none");
        assert!(steps[0].said.contains("without encryption"), "{}", steps[0].said);
        p.allow_plain = false;
        let (_, found, _) = run(&p, &mut |_| {});
        assert!(found.is_none());
    }

    #[test]
    fn what_works_is_kept_and_checked_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let l = crate::Library::open(&dir.path().join("lib"), crate::library::Access::Write, &crate::progress::Silent).unwrap();
        let config = ImapConfig {
            address: "ann@example.com".into(),
            protocol: "imap".into(),
            server: "mail.example.com".into(),
            port: 143,
            security: "starttls".into(),
            username: "ann".into(),
            ..Default::default()
        };
        l.save_imap_account(&config, None, None).unwrap();
        let mut report = Report {
            address: "ann@example.com".into(),
            protocol: "IMAP".into(),
            server: "mail.example.com".into(),
            steps: Vec::new(),
            found: Some(Found {
                server: "server12.host.net".into(),
                port: 993,
                security: "tls".into(),
                tls_level: "compatible".into(),
                user: "ann@example.com".into(),
                password: "incoming".into(),
            }),
            same_as_saved: false,
            saved: false,
            summary: "These settings work.".into(),
        };
        l.keep_incoming_found(&mut report).unwrap();
        assert!(report.saved && report.summary.contains("from now on"), "{}", report.summary);
        let saved = l.imap_accounts().unwrap().remove(0);
        assert_eq!(
            (saved.server.as_str(), saved.port, saved.security.as_str(), saved.tls_level.as_str(), saved.username.as_str()),
            ("server12.host.net", 993, "tls", "compatible", "")
        );
        assert!(crate::graph_sync::check_requested(&dir.path().join("lib")), "a check asked for");
    }
}
