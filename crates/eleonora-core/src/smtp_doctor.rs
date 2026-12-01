//! Troubleshoot Sending. Tries the usual ways of reaching and signing in to an account's
//! outgoing (SMTP) server, says what each did in plain words, and **saves the combination that
//! worked at once**: messages waiting in Out after a failure are sent again right away.
//! **Nothing is ever sent while it tries**: each try stops once the server accepts the sign-in
//! and the sender and recipient (MAIL FROM / RCPT TO), then RSET and QUIT.
//!
//! In order:
//! 1. each port: the one saved, then 587 STARTTLS, 465 SSL/TLS, 25 STARTTLS, and 2525 STARTTLS
//!    (connect, EHLO, encryption, which sign-in methods it offers). When a port's usual
//!    encryption fails, its other mode (SSL/TLS for STARTTLS and back: some hosts set a port up
//!    the other way), then the weaker encryption levels (Strict, High, Compatible: the account's
//!    own first), each with the modes that failed to agree on encryption; when the server's
//!    certificate is for another name (a shared host's own name, not `mail.<your domain>`),
//!    that name, with the certificate checked as always (names taken from the error, the
//!    server's greeting, and the incoming server). A certificate that's expired or not trusted
//!    is never accepted;
//! 2. on each port that offers a sign-in: the user names (the saved one for sending, the
//!    incoming one, the full address, the part before the @) with the passwords this computer
//!    keeps (the outgoing one if there is one, then the incoming one), by PLAIN and by LOGIN;
//! 3. when no sign-in worked: POP-before-SMTP (sign in to the incoming server, then send
//!    without a sign-in).
//!
//! Passwords come from the credential store, as sending reads them; they're never shown,
//! logged, or sent unencrypted (unless the account itself is set to no encryption). A
//! combination the server refused isn't tried again on another port, and the troubleshooter
//! stops after `MAX_REFUSED` refused sign-ins so the server doesn't lock the account out.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::imap_sync::ImapConfig;
use crate::doctor::{Ports, Reached, dedupe, reach_ports, security_name, level_name};
pub use crate::doctor::{MAX_REFUSED, Step};
use crate::mailnet::TlsLevel;
use crate::smtp;

/// How long a port may stay silent (seconds) before the troubleshooter moves on.
const QUICK: u64 = crate::doctor::QUICK;

/// Settings that worked.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub port: u16,
    /// "starttls", "tls", or "none".
    pub security: String,
    /// The user name it signed in with (empty: no sign-in, `pop_first`).
    pub user: String,
    /// "login" when only LOGIN worked though PLAIN was offered, else "" (the usual choice).
    pub method: String,
    /// Which saved password worked: "outgoing" or "incoming".
    pub password: String,
    /// POP-before-SMTP: sign in to the incoming server first, then send without a sign-in.
    pub pop_first: bool,
    /// The server's name it worked with (another name when the certificate is for that one).
    #[serde(default)]
    pub server: String,
    /// The encryption level it worked with ("strict", "high", "compatible").
    #[serde(default)]
    pub tls_level: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub address: String,
    pub server: String,
    pub steps: Vec<Step>,
    pub found: Option<Found>,
    /// What worked is what's saved already.
    pub same_as_saved: bool,
    /// What worked was saved for the account (`Library::keep_smtp_found`).
    #[serde(default)]
    pub saved: bool,
    /// Messages waiting in Out after a failed send that go again now.
    #[serde(default)]
    pub released: usize,
    /// What it all means, in plain words.
    pub summary: String,
}

/// Everything the troubleshooter tries with (tests point it at a server on this computer).
pub(crate) struct Plan<'a> {
    pub host: String,
    /// (port, security), in order.
    pub ports: Vec<(u16, String)>,
    pub users: Vec<String>,
    /// ("outgoing" | "incoming", the password).
    pub passwords: Vec<(&'static str, String)>,
    pub level: TlsLevel,
    pub from: String,
    pub to: String,
    /// Passwords may go over a connection that isn't encrypted (the account is set so).
    pub allow_plain: bool,
    /// Signs in to the incoming server for POP-before-SMTP (says how); None = not tried.
    pub pop_sign_in: Option<Box<dyn Fn() -> Result<String> + 'a>>,
    /// Other names the server may go by (the incoming server's), for a certificate made out to
    /// another name.
    pub other_names: Vec<String>,
    pub quick: u64,
}

fn domain(address: &str) -> String {
    address.rsplit_once('@').map(|(_, d)| d.trim().to_lowercase()).unwrap_or_default()
}

enum Tried {
    /// Signed in (or, for POP-before-SMTP, connected); then the sender and recipient: None =
    /// both accepted, else the refusal; and whether the server takes mail for the account's own
    /// address (so a refused recipient is about that recipient, not the settings).
    In(Option<(u16, String)>, bool),
    /// The server's refusal of the sign-in.
    Refused(u16, String),
}

/// The sender and recipient, then RSET: nothing is sent. None = both accepted. With it, whether
/// the server takes mail for the sender's own address: when another recipient is refused, that
/// one is asked too, so a refusal about the recipient (an address that doesn't exist, a domain
/// with no mail server) isn't taken for settings that don't work.
fn sender_and_recipient(conn: &mut crate::mailnet::Conn, from: &str, to: &str) -> Result<(Option<(u16, String)>, bool)> {
    conn.command(&format!("MAIL FROM:<{from}>"))?;
    let (code, text) = smtp::reply(conn)?;
    let mut own = false;
    let refused = if code != 250 {
        Some((code, format!("the sender {from}: {text}")))
    } else {
        conn.command(&format!("RCPT TO:<{to}>"))?;
        let (code, text) = smtp::reply(conn)?;
        let accepted = (250..=251).contains(&code);
        if accepted {
            own = to.eq_ignore_ascii_case(from);
        } else if !to.eq_ignore_ascii_case(from) {
            conn.command(&format!("RCPT TO:<{from}>"))?;
            own = (250..=251).contains(&smtp::reply(conn)?.0);
        }
        (!accepted).then(|| (code, format!("the recipient {to}: {text}")))
    };
    let _ = conn.command("RSET");
    let _ = smtp::reply(conn);
    let _ = conn.command("QUIT");
    Ok((refused, own))
}

pub(crate) fn run(plan: &Plan, on_step: &mut dyn FnMut(&Step)) -> (Vec<Step>, Option<Found>, String) {
    let mut steps: Vec<Step> = Vec::new();
    let mut say = |steps: &mut Vec<Step>, what: String, ok: bool, said: String| {
        let step = Step { what, ok, said };
        on_step(&step);
        steps.push(step);
    };
    let host = plan.host.as_str();
    let outside = domain(&plan.to) != domain(&plan.from);

    // 1. the ports
    let ports = Ports {
        host,
        ports: &plan.ports,
        level: plan.level,
        allow_plain: plan.allow_plain,
        other_names: &plan.other_names,
        quick: plan.quick,
        probe: &|host: &str, port: u16, security: &str, level: TlsLevel| {
            crate::mailnet::with_level(level, host, |engine| {
                let (mut conn, caps) = smtp::connect(host, port, security, engine, Some(plan.quick))?;
                let encryption = conn.security().to_string();
                let _ = conn.command("QUIT");
                Ok(Reached { security: security.to_string(), level, methods: smtp::auth_methods(&caps), encryption })
            })
        },
    };
    let open = reach_ports(&ports, &mut |what, ok, said| say(&mut steps, what, ok, said));
    if open.is_empty() {
        let summary = format!(
            "Eleonora couldn't reach {host} on any of the usual ports. Check the server's name with your provider; if it's right, this network (a hotel, an office, a mobile hotspot) may block sending: try another network."
        );
        return (steps, None, summary);
    }

    // 2. signing in
    let mut refusals = 0usize;
    let mut wrong: HashSet<(String, &'static str, String)> = HashSet::new();
    let mut signed_in_somewhere = false;
    let mut sender_refused: Option<String> = None;
    'ports: for o in &open {
        let what_port = format!("port {} ({})", o.port, security_name(&o.security));
        let methods: Vec<&str> = ["PLAIN", "LOGIN"].into_iter().filter(|m| o.methods.iter().any(|x| x == m)).collect();
        if o.methods.is_empty() {
            say(&mut steps, format!("Signing in on {what_port}"), false, "Skipped: this port takes no sign-in (it's for servers handing mail to each other, or it lets this network send without one).".into());
            continue;
        }
        if methods.is_empty() {
            say(&mut steps, format!("Signing in on {what_port}"), false, format!("Skipped: it offers only {}, and Eleonora signs in with PLAIN or LOGIN.", o.methods.join(", ")));
            continue;
        }
        for user in &plan.users {
            for (label, password) in &plan.passwords {
                for (n, method) in methods.iter().enumerate() {
                    let key = (user.to_lowercase(), *label, method.to_string());
                    if wrong.contains(&key) {
                        continue;
                    }
                    if refusals >= MAX_REFUSED {
                        say(&mut steps, "Stopped".into(), false, format!("The server refused {MAX_REFUSED} sign-ins: Eleonora stopped there so it doesn't lock the account out for a while."));
                        break 'ports;
                    }
                    let what = format!("Signing in on {what_port} as “{user}” with the {label} password ({method})");
                    let tried = crate::mailnet::with_level(o.level, &o.host, |engine| {
                        let (mut conn, caps) = smtp::connect(&o.host, o.port, &o.security, engine, Some(plan.quick))?;
                        let (code, text) = smtp::sign_in(&mut conn, &caps, user, password, method)?;
                        if code != 235 {
                            let _ = conn.command("QUIT");
                            return Ok(Tried::Refused(code, text));
                        }
                        let (refused, own) = sender_and_recipient(&mut conn, &plan.from, &plan.to)?;
                        Ok(Tried::In(refused, own))
                    });
                    // (signed in and the sender's own address taken, but the recipient chosen
                    // refused: the settings work; the refusal is about that recipient)
                    let mut note = String::new();
                    let tried = match tried {
                        Ok(Tried::In(Some((code, text)), true)) if text.starts_with("the recipient") => {
                            note = format!(" The server refused {text} ({code}): that's about that address (it may not exist, or its domain may have no mail server), not these settings.");
                            say(&mut steps, what.clone(), true, format!("Signed in, and the server accepts mail from {} to {}, but refuses {text} ({code}). Nothing was sent.", plan.from, plan.from));
                            Ok(Tried::In(None, true))
                        }
                        other => {
                            if let Ok(Tried::In(None, _)) = &other {
                                say(&mut steps, what.clone(), true, format!("Signed in, and the server accepts mail from {} to {}. Nothing was sent.", plan.from, plan.to));
                            }
                            other
                        }
                    };
                    match tried {
                        Ok(Tried::In(None, _)) => {
                            // (the usual method when it's the first one tried: PLAIN when offered)
                            let method = if n == 0 { String::new() } else { method.to_lowercase() };
                            let found = Found {
                                port: o.port,
                                security: o.security.clone(),
                                user: user.clone(),
                                method,
                                password: label.to_string(),
                                pop_first: false,
                                server: o.host.clone(),
                                tls_level: o.level.name().into(),
                            };
                            return (steps, Some(found), note);
                        }
                        Ok(Tried::In(Some((code, text)), _)) => {
                            signed_in_somewhere = true;
                            sender_refused.get_or_insert_with(|| format!("{code} {text}"));
                            say(&mut steps, what, false, format!("Signed in, but the server refuses {text} ({code})."));
                        }
                        Ok(Tried::Refused(code, text)) => {
                            // (a method it doesn't take after all isn't a wrong password)
                            if code == 502 || code == 504 {
                                say(&mut steps, what, false, format!("The server doesn't take {method} here ({code} {text})."));
                                continue;
                            }
                            refusals += 1;
                            wrong.insert(key);
                            say(&mut steps, what, false, format!("Refused: {code} {text}"));
                        }
                        Err(Error::Network(e)) => {
                            say(&mut steps, what, false, format!("The connection was lost ({e}); trying the next port."));
                            continue 'ports;
                        }
                        Err(e) => say(&mut steps, what, false, e.to_string()),
                    }
                }
            }
        }
    }

    // 3. POP-before-SMTP
    if let Some(pop) = &plan.pop_sign_in {
        match pop() {
            Err(e) => say(&mut steps, "POP-before-SMTP".into(), false, format!("Signing in to the incoming server didn't work ({e}), so this couldn't be tried.")),
            Ok(how) => {
                say(&mut steps, "POP-before-SMTP".into(), true, format!("{how}; now sending without a sign-in."));
                for o in &open {
                    let what = format!("Sending without a sign-in on port {} ({})", o.port, security_name(&o.security));
                    let tried = crate::mailnet::with_level(o.level, &o.host, |engine| {
                        let (mut conn, _) = smtp::connect(&o.host, o.port, &o.security, engine, Some(plan.quick))?;
                        sender_and_recipient(&mut conn, &plan.from, &plan.to)
                    });
                    match tried {
                        Ok((None, _)) if outside => {
                            say(&mut steps, what, true, format!("The server accepts mail from {} to {} after the incoming sign-in. Nothing was sent.", plan.from, plan.to));
                            let found = Found {
                                port: o.port,
                                security: o.security.clone(),
                                user: String::new(),
                                method: String::new(),
                                password: "incoming".into(),
                                pop_first: true,
                                server: o.host.clone(),
                                tls_level: o.level.name().into(),
                            };
                            return (steps, Some(found), String::new());
                        }
                        Ok((None, _)) => say(&mut steps, what, false, format!(
                            "Accepted mail for {}, but that address is on the server itself, so this doesn't show whether it would pass mail on to other providers. Type an address at another provider (yours at Gmail, say) as the test recipient to check.",
                            plan.to
                        )),
                        Ok((Some((code, text)), _)) => say(&mut steps, what, false, format!("Refused {text} ({code}).")),
                        Err(e) => say(&mut steps, what, false, e.to_string()),
                    }
                }
            }
        }
    }

    let summary = if let Some(refusal) = sender_refused.filter(|_| signed_in_somewhere) {
        format!(
            "The sign-in works, but the server refuses the sender or the recipient ({refusal}). Your provider may require that you sign in with the same address you send from, or limit what this account may send: ask them, quoting this answer."
        )
    } else if refusals > 0 && plan.users.len() * plan.passwords.len() > 0 {
        "The server refused every user name and password it was given. Check the password: sign in to your provider's webmail with it, then type it again in Settings ▸ Accounts ▸ Change… (both password boxes, if you use one for sending). If webmail works with it, ask your provider which user name sending takes.".to_string()
    } else {
        format!("No combination worked. Send your provider the steps above (they hold no password) and ask which port, encryption, and user name {host} takes for sending.")
    };
    (steps, None, summary)
}

/// Troubleshoots sending for a saved IMAP / POP3 account (see the module's notes). `to`: the
/// recipient to check (empty: the account's own address). `on_step` hears each step as it's
/// done.
pub fn troubleshoot(config: &ImapConfig, to: Option<&str>, on_step: &mut dyn FnMut(&Step)) -> Result<Report> {
    let host = config.smtp_server.trim().to_string();
    if host.is_empty() {
        return Err(Error::Other(format!("{} has no outgoing (SMTP) server: type the one your provider gave you in Settings ▸ Accounts ▸ Change…, then try again", config.address)));
    }
    let incoming = crate::imap_sync::password(&config.address).ok();
    let outgoing = crate::graph::load_secret(&crate::imap_sync::smtp_secret_name(&config.address)).and_then(|b| String::from_utf8(b).ok());
    let mut passwords: Vec<(&'static str, String)> = Vec::new();
    if let Some(p) = outgoing.filter(|p| !p.is_empty()) {
        passwords.push(("outgoing", p));
    }
    if let Some(p) = incoming.clone().filter(|p| !p.is_empty() && !passwords.iter().any(|(_, q)| q == p)) {
        passwords.push(("incoming", p));
    }
    if passwords.is_empty() {
        return Err(Error::Other(format!("no password for {} is saved on this computer: type it in Settings ▸ Accounts ▸ Change…, save, then try again", config.address)));
    }
    let saved = crate::imap_sync::smtp_settings(config, "");
    let (saved_port, saved_security, saved_user) = (saved.port, saved.security.to_string(), saved.user.to_string());
    let mut ports: Vec<(u16, String)> = vec![(saved_port, saved_security.clone())];
    for (p, s) in [(587, "starttls"), (465, "tls"), (25, "starttls"), (2525, "starttls")] {
        if !ports.iter().any(|(q, t)| *q == p && t == s) {
            ports.push((p, s.to_string()));
        }
    }
    let address = config.address.trim().to_string();
    let local = address.split('@').next().unwrap_or("").to_string();
    let users = dedupe([saved_user.clone(), config.user().to_string(), address.clone(), local]);
    let pop_config = config.clone();
    let pop_password = incoming;
    let pop_sign_in: Option<Box<dyn Fn() -> Result<String>>> = pop_password.map(|password| {
        Box::new(move || {
            let kind = if pop_config.is_pop3() { "POP3" } else { "IMAP" };
            match crate::imap_sync::Connection::open(&pop_config, Some(&password)) {
                Ok(c) => {
                    c.logout();
                    // (an IMAP account's server may count only a POP3 sign-in: that too, quietly)
                    if !pop_config.is_pop3() {
                        let pop = ImapConfig { protocol: "pop3".into(), port: 995, security: "tls".into(), ..pop_config.clone() };
                        if let Ok(c) = crate::imap_sync::Connection::open(&pop, Some(&password)) {
                            c.logout();
                            return Ok(format!("Signed in to {} by IMAP and by POP3", pop_config.server.trim()));
                        }
                    }
                    Ok(format!("Signed in to {} by {kind}", pop_config.server.trim()))
                }
                Err(e) => Err(e),
            }
        }) as Box<dyn Fn() -> Result<String>>
    });
    let to = to.map(str::trim).filter(|t| t.contains('@')).unwrap_or(&address).to_string();
    let plan = Plan {
        host: host.clone(),
        ports,
        users,
        passwords,
        level: TlsLevel::from_name(&config.smtp_tls_level),
        from: address.clone(),
        to,
        allow_plain: saved_security == "none",
        pop_sign_in,
        other_names: vec![config.server.trim().to_lowercase()].into_iter().filter(|n| !n.is_empty()).collect(),
        quick: QUICK,
    };
    let (steps, found, mut summary) = run(&plan, on_step);
    // (with settings found, what `run` says is a note about the recipient checked, if any)
    let note = if found.is_some() { std::mem::take(&mut summary) } else { String::new() };
    let separate = plan.passwords.iter().any(|(l, _)| *l == "outgoing");
    let same_as_saved = found.as_ref().is_some_and(|f| {
        let saved_label = if separate { "outgoing" } else { "incoming" };
        f.port == saved_port
            && f.security == saved_security
            && f.pop_first == config.smtp_pop_first
            && (f.pop_first || (config.smtp_auth != Some(false) && f.user.eq_ignore_ascii_case(&saved_user) && f.password == saved_label))
            && f.method == config.smtp_auth_method.to_lowercase()
            && f.server.eq_ignore_ascii_case(&host)
            && TlsLevel::from_name(&f.tls_level) == TlsLevel::from_name(&config.smtp_tls_level)
    });
    if let Some(f) = &found {
        summary = if same_as_saved {
            "Sending works with the settings saved. If a message still doesn't go, its refusal is about that message (a recipient, its size, or what's in it): the message's error in the Out mailbox says which.".to_string()
        } else {
            let mut how = if f.pop_first {
                format!("port {} ({}), signing in to the incoming server first (POP-before-SMTP)", f.port, security_name(&f.security))
            } else {
                format!("port {} ({}), user name “{}”, the {} password{}", f.port, security_name(&f.security), f.user, f.password, if f.method.is_empty() { String::new() } else { format!(", sign-in by {}", f.method.to_uppercase()) })
            };
            if !f.server.eq_ignore_ascii_case(&host) {
                how = format!("the server name {} (its certificate's), {how}", f.server);
            }
            let level = TlsLevel::from_name(&f.tls_level);
            if level != TlsLevel::from_name(&config.smtp_tls_level) {
                how.push_str(&format!(", {} encryption", level_name(level)));
            }
            let older = if level == TlsLevel::Compatible && TlsLevel::from_name(&config.smtp_tls_level) != TlsLevel::Compatible {
                " The server only accepts older encryption, so sending from this account now allows it (Compatible); ask your provider to update their server."
            } else {
                ""
            };
            format!("These settings work: {how}.{older}")
        };
        summary.push_str(&note);
    }
    Ok(Report { address, server: host, steps, found, same_as_saved, saved: false, released: 0, summary })
}

impl crate::Library {
    /// Saves settings Troubleshoot Sending found for an account (passwords unchanged, except
    /// that a separate outgoing password is dropped when the incoming one is what worked).
    pub fn save_smtp_found(&self, address: &str, found: &Found) -> Result<()> {
        let mut config = self
            .imap_accounts()?
            .into_iter()
            .find(|c| c.address.eq_ignore_ascii_case(address))
            .ok_or_else(|| Error::Other(format!("{address} isn't an IMAP or POP3 account here")))?;
        config.smtp_port = found.port;
        config.smtp_security = found.security.clone();
        config.smtp_pop_first = found.pop_first;
        config.smtp_auth_method = found.method.clone();
        if !found.server.trim().is_empty() {
            config.smtp_server = found.server.trim().to_string();
        }
        if !found.tls_level.is_empty() {
            config.smtp_tls_level = TlsLevel::from_name(&found.tls_level).name().into();
        }
        if found.pop_first || found.user.is_empty() {
            config.smtp_auth = Some(false);
            config.smtp_username = String::new();
        } else {
            config.smtp_auth = Some(true);
            config.smtp_username = if found.user.eq_ignore_ascii_case(config.user()) { String::new() } else { found.user.clone() };
        }
        if found.password == "incoming" {
            crate::graph::delete_secret(&crate::imap_sync::smtp_secret_name(address));
        }
        self.save_imap_account(&config, None, None)?;
        Ok(())
    }

    /// Keeps what Troubleshoot Sending found, at once, and sends again right away the messages
    /// from that account waiting in Out after a failed try. The report says so.
    pub fn keep_smtp_found(&self, report: &mut Report) -> Result<()> {
        let Some(found) = report.found.clone().filter(|_| !report.same_as_saved) else { return Ok(()) };
        self.save_smtp_found(&report.address, &found)?;
        report.saved = true;
        report.released = self.release_failed_sends(&report.address)?;
        report.summary.push_str(" Saved: Eleonora sends from this account this way from now on.");
        if report.released > 0 {
            let n = report.released;
            report.summary.push_str(&format!(" {n} message{} waiting in Out {} being sent again now.", if n == 1 { "" } else { "s" }, if n == 1 { "is" } else { "are" }));
        }
        Ok(())
    }

    /// Messages from `address` waiting in Out after a failed send: due again now. How many.
    fn release_failed_sends(&self, address: &str) -> Result<usize> {
        let mut stmt = self.conn.prepare("SELECT id, payload FROM pending_ops WHERE kind = 'outbox' AND attempts > 0")?;
        let rows: Vec<(i64, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        let mut released = 0;
        for (id, payload) in rows {
            let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&payload) else { continue };
            let from = v["draft"]["from"].as_str().unwrap_or("");
            if !from.to_lowercase().contains(&address.to_lowercase()) || v["retry_at"].is_null() {
                continue;
            }
            v.as_object_mut().map(|o| o.remove("retry_at"));
            self.conn.execute("UPDATE pending_ops SET payload = ?2 WHERE id = ?1 AND kind = 'outbox'", rusqlite::params![id, v.to_string()])?;
            released += 1;
        }
        Ok(released)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use std::io::{BufRead, BufReader, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// An SMTP server on this computer (no encryption: tests only). It takes `user` /
    /// `password` by the methods it offers (`login_only`: PLAIN is offered but always refused),
    /// and refuses MAIL / RCPT until signed in or until `pop` says the mailbox was read.
    #[derive(Clone)]
    struct Fake {
        offers: &'static str,
        user: &'static str,
        password: &'static str,
        login_only: bool,
        refuse_sender: bool,
        /// A recipient it refuses even after signing in (an address that doesn't exist).
        refuse_to: Option<&'static str>,
        pop: Arc<AtomicBool>,
        sign_ins: Arc<AtomicUsize>,
        data: Arc<AtomicBool>,
    }

    impl Fake {
        fn new(offers: &'static str, user: &'static str, password: &'static str) -> Fake {
            Fake { offers, user, password, login_only: false, refuse_sender: false, refuse_to: None, pop: Default::default(), sign_ins: Default::default(), data: Default::default() }
        }

        fn start(&self) -> u16 {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let fake = self.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { break };
                    let fake = fake.clone();
                    std::thread::spawn(move || fake.serve(stream));
                }
            });
            port
        }

        fn serve(&self, stream: std::net::TcpStream) {
            let b64 = |t: &str| String::from_utf8(base64::engine::general_purpose::STANDARD.decode(t.trim()).unwrap_or_default()).unwrap_or_default();
            let mut out = stream.try_clone().unwrap();
            let mut say = |t: &str| {
                let _ = out.write_all(format!("{t}\r\n").as_bytes());
            };
            say("220 fake ESMTP");
            let mut authed = false;
            let mut login: Option<Option<String>> = None;
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if let Some(step) = login.take() {
                    match step {
                        None => {
                            login = Some(Some(b64(&line)));
                            say("334 UGFzc3dvcmQ6");
                        }
                        Some(user) => {
                            self.sign_ins.fetch_add(1, Ordering::SeqCst);
                            if user == self.user && b64(&line) == self.password {
                                authed = true;
                                say("235 2.7.0 Authentication successful");
                            } else {
                                say("535 5.7.8 Authentication credentials invalid");
                            }
                        }
                    }
                    continue;
                }
                let upper = line.to_uppercase();
                if upper.starts_with("EHLO") {
                    say("250-fake");
                    if !self.offers.is_empty() {
                        say(&format!("250-AUTH {}", self.offers));
                    }
                    say("250 8BITMIME");
                } else if let Some(rest) = line.strip_prefix("AUTH PLAIN ") {
                    self.sign_ins.fetch_add(1, Ordering::SeqCst);
                    if !self.login_only && b64(rest) == format!("\0{}\0{}", self.user, self.password) {
                        authed = true;
                        say("235 2.7.0 Authentication successful");
                    } else {
                        say("535 5.7.8 Authentication credentials invalid");
                    }
                } else if upper == "AUTH LOGIN" {
                    login = Some(None);
                    say("334 VXNlcm5hbWU6");
                } else if upper.starts_with("MAIL FROM") && self.refuse_sender {
                    say("550 5.7.1 Sender address rejected: not owned by user");
                } else if upper.starts_with("RCPT TO") && authed && self.refuse_to.is_some_and(|t| upper.contains(&t.to_uppercase())) {
                    say("550 The mail server could not deliver mail to that address.");
                } else if upper.starts_with("MAIL FROM") || upper.starts_with("RCPT TO") {
                    if authed || self.pop.load(Ordering::SeqCst) {
                        say("250 OK");
                    } else {
                        say("550 5.7.1 SMTP AUTH is required");
                    }
                } else if upper == "DATA" {
                    self.data.store(true, Ordering::SeqCst);
                    say("554 no");
                } else if upper == "RSET" {
                    say("250 OK");
                } else if upper == "QUIT" {
                    say("221 bye");
                    break;
                } else {
                    say("502 5.5.2 Unknown command");
                }
            }
        }
    }

    fn plan<'a>(port: u16, users: &[&str], passwords: &[(&'static str, &str)]) -> Plan<'a> {
        Plan {
            host: "127.0.0.1".into(),
            ports: vec![(port, "none".into())],
            users: users.iter().map(|u| u.to_string()).collect(),
            passwords: passwords.iter().map(|(l, p)| (*l, p.to_string())).collect(),
            level: TlsLevel::High,
            from: "ann@example.com".into(),
            to: "bob@elsewhere.net".into(),
            allow_plain: true,
            pop_sign_in: None,
            other_names: Vec::new(),
            quick: 3,
        }
    }

    #[test]
    fn the_full_address_and_the_incoming_password_are_found_and_nothing_is_sent() {
        let fake = Fake::new("PLAIN LOGIN", "ann@example.com", "secret");
        let port = fake.start();
        let (steps, found, _) = run(&plan(port, &["ann", "ann@example.com"], &[("outgoing", "old"), ("incoming", "secret")]), &mut |_| {});
        let found = found.expect("found");
        assert_eq!((found.user.as_str(), found.password.as_str(), found.method.as_str(), found.pop_first), ("ann@example.com", "incoming", "", false));
        assert!(!fake.data.load(Ordering::SeqCst), "nothing is sent");
        // passwords never appear in what's said
        assert!(steps.iter().all(|s| !s.what.contains("secret") && !s.said.contains("secret") && !s.said.contains("old")));
    }

    #[test]
    fn a_recipient_refused_after_signing_in_doesn_t_hide_settings_that_work() {
        // (the beta tester's host refused a made-up outside address after the sign-in worked:
        // the settings were thrown away and every other port and user name tried in vain)
        let mut fake = Fake::new("PLAIN LOGIN", "ann@example.com", "secret");
        fake.refuse_to = Some("bob@elsewhere.net");
        let port = fake.start();
        let (steps, found, note) = run(&plan(port, &["ann@example.com", "ann"], &[("incoming", "secret")]), &mut |_| {});
        let found = found.expect("the sign-in that worked is found");
        assert_eq!(found.user, "ann@example.com");
        assert!(note.contains("bob@elsewhere.net") && note.contains("not these settings"), "{note}");
        assert_eq!(fake.sign_ins.load(Ordering::SeqCst), 1, "nothing else tried");
        assert!(steps.last().unwrap().ok);
        assert!(!fake.data.load(Ordering::SeqCst), "nothing is sent");
    }

    #[test]
    fn login_is_used_when_plain_is_offered_but_refused() {
        let mut fake = Fake::new("PLAIN LOGIN", "ann", "secret");
        fake.login_only = true;
        let port = fake.start();
        let (_, found, _) = run(&plan(port, &["ann"], &[("incoming", "secret")]), &mut |_| {});
        assert_eq!(found.expect("found").method, "login");
    }

    #[test]
    fn it_stops_before_the_server_locks_the_account_out() {
        let fake = Fake::new("PLAIN LOGIN", "ann", "right");
        let port = fake.start();
        let (steps, found, summary) = run(&plan(port, &["a", "b", "c", "d", "e"], &[("outgoing", "x"), ("incoming", "y")]), &mut |_| {});
        assert!(found.is_none());
        assert!(fake.sign_ins.load(Ordering::SeqCst) <= MAX_REFUSED, "{}", fake.sign_ins.load(Ordering::SeqCst));
        assert!(steps.iter().any(|s| s.what == "Stopped"));
        assert!(summary.contains("refused every user name and password"), "{summary}");
    }

    #[test]
    fn pop_before_smtp_is_tried_when_no_sign_in_is_offered() {
        let fake = Fake::new("", "ann", "secret");
        let port = fake.start();
        let pop = fake.pop.clone();
        let mut p = plan(port, &["ann"], &[("incoming", "secret")]);
        p.pop_sign_in = Some(Box::new(move || {
            pop.store(true, Ordering::SeqCst);
            Ok("Signed in to the test server by POP3".into())
        }));
        let (steps, found, _) = run(&p, &mut |_| {});
        let found = found.expect("found");
        assert!(found.pop_first && found.user.is_empty());
        assert!(steps.iter().any(|s| s.said.contains("takes no sign-in")));
    }

    #[test]
    fn a_closed_port_is_said_and_the_next_one_tried() {
        let fake = Fake::new("PLAIN", "ann", "secret");
        let port = fake.start();
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut p = plan(port, &["ann"], &[("incoming", "secret")]);
        p.ports.insert(0, (closed, "none".into()));
        let (steps, found, _) = run(&p, &mut |_| {});
        assert_eq!(found.expect("found").port, port);
        assert!(!steps[0].ok && steps[0].said.starts_with("No answer"), "{}", steps[0].said);
    }

    #[test]
    fn a_refused_sender_after_signing_in_says_the_sign_in_isn_t_the_problem() {
        let mut fake = Fake::new("PLAIN", "ann", "secret");
        fake.refuse_sender = true;
        let port = fake.start();
        let (steps, found, summary) = run(&plan(port, &["ann"], &[("incoming", "secret")]), &mut |_| {});
        assert!(found.is_none());
        assert!(steps.iter().any(|s| s.said.starts_with("Signed in, but the server refuses the sender")));
        assert!(summary.starts_with("The sign-in works"), "{summary}");
    }

    #[test]
    fn found_settings_are_saved_for_the_account() {
        let dir = tempfile::tempdir().unwrap();
        let l = crate::Library::open(&dir.path().join("lib"), crate::library::Access::Write, &crate::progress::Silent).unwrap();
        let config = ImapConfig {
            address: "ann@example.com".into(),
            protocol: "pop3".into(),
            server: "mail.example.com".into(),
            username: "ann".into(),
            smtp_server: "mail.example.com".into(),
            smtp_port: 25,
            smtp_security: "starttls".into(),
            ..Default::default()
        };
        l.save_imap_account(&config, None, None).unwrap();
        let found = Found { port: 465, security: "tls".into(), user: "ann@example.com".into(), method: "login".into(), password: "incoming".into(), pop_first: false, server: String::new(), tls_level: String::new() };
        l.save_smtp_found("ann@example.com", &found).unwrap();
        let saved = l.imap_accounts().unwrap().remove(0);
        assert_eq!((saved.smtp_port, saved.smtp_security.as_str(), saved.smtp_username.as_str(), saved.smtp_auth_method.as_str(), saved.smtp_auth), (465, "tls", "ann@example.com", "login", Some(true)));
        let pop = Found { port: 587, security: "starttls".into(), user: String::new(), method: String::new(), password: "incoming".into(), pop_first: true, server: String::new(), tls_level: String::new() };
        l.save_smtp_found("ann@example.com", &pop).unwrap();
        let saved = l.imap_accounts().unwrap().remove(0);
        assert!(saved.smtp_pop_first && saved.smtp_auth == Some(false) && saved.smtp_username.is_empty());
    }

    #[test]
    fn a_port_set_up_the_other_way_is_tried_in_its_other_mode() {
        // a plain server where SSL/TLS was saved: SSL/TLS fails, STARTTLS isn't offered, and the
        // account allows no encryption, so it's reached that way (a real server: the other mode)
        let fake = Fake::new("PLAIN", "ann", "secret");
        let port = fake.start();
        let mut p = plan(port, &["ann"], &[("incoming", "secret")]);
        p.ports = vec![(port, "tls".into())];
        let (steps, found, _) = run(&p, &mut |_| {});
        assert_eq!(found.expect("found").security, "none");
        assert!(steps[0].ok && steps[0].said.contains("without encryption"), "{}", steps[0].said);
        // never unencrypted unless the account says so
        p.allow_plain = false;
        let (steps, found, _) = run(&p, &mut |_| {});
        assert!(found.is_none());
        assert!(!steps[0].ok, "{}", steps[0].said);
    }

    #[test]
    fn what_works_is_kept_and_waiting_mail_goes_again_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let l = crate::Library::open(&dir.path().join("lib"), crate::library::Access::Write, &crate::progress::Silent).unwrap();
        let config = ImapConfig {
            address: "ann@example.com".into(),
            protocol: "imap".into(),
            server: "server12.host.net".into(),
            username: "ann".into(),
            smtp_server: "mail.example.com".into(),
            smtp_port: 25,
            smtp_security: "starttls".into(),
            smtp_tls_level: "high".into(),
            ..Default::default()
        };
        l.save_imap_account(&config, None, None).unwrap();
        let draft = crate::compose::Draft { from: "ann@example.com".into(), to: "bob@elsewhere.net".into(), subject: "Hi".into(), ..Default::default() };
        let id = l.queue_message(&draft, 1).unwrap();
        assert_eq!(l.claim_due(false).unwrap().len(), 1);
        l.send_failed(id, "550 SMTP AUTH is required").unwrap();
        assert!(l.claim_due(false).unwrap().is_empty(), "waits before trying again");
        let found = Found {
            port: 465,
            security: "tls".into(),
            user: "ann@example.com".into(),
            method: String::new(),
            password: "incoming".into(),
            pop_first: false,
            server: "server12.host.net".into(),
            tls_level: "compatible".into(),
        };
        let mut report = Report {
            address: "ann@example.com".into(),
            server: "mail.example.com".into(),
            steps: Vec::new(),
            found: Some(found),
            same_as_saved: false,
            saved: false,
            released: 0,
            summary: "These settings work.".into(),
        };
        l.keep_smtp_found(&mut report).unwrap();
        assert!(report.saved && report.released == 1, "{report:?}");
        assert!(report.summary.contains("from now on") && report.summary.contains("sent again now"), "{}", report.summary);
        let saved = l.imap_accounts().unwrap().remove(0);
        assert_eq!((saved.smtp_server.as_str(), saved.smtp_port, saved.smtp_security.as_str(), saved.smtp_tls_level.as_str()), ("server12.host.net", 465, "tls", "compatible"));
        assert_eq!(l.claim_due(false).unwrap().len(), 1, "due again at once");
    }
}
