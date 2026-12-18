//! New mail in an IMAP Inbox the moment it arrives: IDLE (RFC 2177).
//!
//! Each IMAP account (not POP3, which can't announce anything) gets a thread of its own with a
//! connection of its own that opens the Inbox read-only (EXAMINE) and waits in IDLE. When the
//! server says the Inbox has more messages (EXISTS), the account is noted here (`take_new`); the
//! download, between checks, then fetches that Inbox alone at once, and during a check it fetches
//! it before going on with older mail (`graph_sync::produce_imap`). Nothing is polled: the account's
//! own interval still checks the rest of it. A server without IDLE is said once and left to its
//! interval. IDLE is issued again every 2 minutes (well within the 29 the RFC asks for), which is
//! also how soon a removed account's thread notices and quits.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::imap_sync::ImapConfig;

/// How long one IDLE waits before it's issued again.
const IDLE_FOR: Duration = Duration::from_secs(120);
/// The longest wait before signing in again after the connection failed.
const RETRY_MAX: Duration = Duration::from_secs(600);

/// Accounts (lowercase addresses) whose Inbox the server said has new mail, not yet fetched.
static NEW: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The accounts watched: address → the settings it was started with and its stop switch.
static WATCHED: Mutex<Option<HashMap<String, (ImapConfig, Arc<AtomicBool>)>>> = Mutex::new(None);
/// What each watcher last said (address → line), for the log: said once each time it changes.
static SAID: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// The accounts with new mail announced, taken (each once).
pub fn take_new() -> Vec<String> {
    std::mem::take(&mut *NEW.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Whether any account has new mail announced and not yet taken.
pub fn any_new() -> bool {
    !NEW.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
}

/// Whether this account has new mail announced (not taken).
pub fn has_new(address: &str) -> bool {
    NEW.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|a| a.eq_ignore_ascii_case(address))
}

/// Takes one account's announcement (its Inbox is being fetched now).
pub fn take_one(address: &str) {
    NEW.lock().unwrap_or_else(|e| e.into_inner()).retain(|a| !a.eq_ignore_ascii_case(address));
}

fn announce(address: &str) {
    let key = address.to_lowercase();
    let mut new = NEW.lock().unwrap_or_else(|e| e.into_inner());
    if !new.contains(&key) {
        new.push(key);
    }
}

fn say(address: &str, line: String) {
    let mut said = SAID.lock().unwrap_or_else(|e| e.into_inner());
    match said.iter_mut().find(|(a, _)| a == address) {
        Some((_, l)) => *l = line,
        None => said.push((address.to_string(), line)),
    }
}

/// What the watchers have said since last asked (each line once), for the download's log.
pub fn news() -> Vec<String> {
    static SHOWN: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
    let said = SAID.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    for (address, line) in said {
        if !shown.iter().any(|(a, l)| a == &address && l == &line) {
            shown.retain(|(a, _)| a != &address);
            shown.push((address, line.clone()));
            out.push(line);
        }
    }
    out
}

/// Watches the Inbox of each of these accounts (IMAP ones that are checked automatically; the
/// caller leaves out POP3 and accounts checked only when asked): starts a watcher for an account
/// not watched yet or whose settings changed, and stops the ones no longer given.
pub fn watch(accounts: &[ImapConfig]) {
    let mut watched = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
    let watched = watched.get_or_insert_with(HashMap::new);
    let wanted: HashMap<String, &ImapConfig> = accounts.iter().filter(|c| !c.is_pop3()).map(|c| (c.address.to_lowercase(), c)).collect();
    watched.retain(|address, (config, stop)| {
        let keep = wanted.get(address).is_some_and(|c| *c == config);
        if !keep {
            stop.store(true, Ordering::Relaxed);
        }
        keep
    });
    for (address, config) in wanted {
        if watched.contains_key(&address) {
            continue;
        }
        let stop = Arc::new(AtomicBool::new(false));
        watched.insert(address.clone(), (config.clone(), stop.clone()));
        let config = config.clone();
        let _ = std::thread::Builder::new().name(format!("imap-idle {address}")).spawn(move || {
            // (the IMAP library panics on a server that refuses IDLE after offering it: that
            // account is then simply left to its interval)
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&config, &stop))).is_err() {
                say(&config.address, format!("{}: the server didn't accept IDLE; new mail comes in at each check.", config.address));
            }
        });
    }
}

/// Stops every watcher (the download is ending).
pub fn stop_all() {
    if let Some(watched) = WATCHED.lock().unwrap_or_else(|e| e.into_inner()).take() {
        for (_, (_, stop)) in watched {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// How one watch ended.
enum Ended {
    Stopped,
    NoIdle,
}

/// One account's watcher: signs in, waits in IDLE, signs in again after trouble (2 s, doubling
/// up to 10 minutes; the network back or not).
fn run(config: &ImapConfig, stop: &AtomicBool) {
    let mut wait = Duration::from_secs(2);
    while !stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        match watch_once(config, stop, &|| crate::imap_sync::open_session(config)) {
            Ok(Ended::Stopped) => return,
            Ok(Ended::NoIdle) => {
                say(&config.address, format!("{}: its server doesn't announce new mail (no IMAP IDLE); new mail comes in at each check.", config.address));
                return;
            }
            Err(e) => {
                // (a connection that worked for a while starts over quickly)
                if started.elapsed() > Duration::from_secs(300) {
                    wait = Duration::from_secs(2);
                }
                say(&config.address, format!("{}: waiting for new mail stopped ({e}); trying again in {} seconds.", config.address, wait.as_secs()));
                let until = Instant::now() + wait;
                while Instant::now() < until {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(500));
                }
                wait = (wait * 2).min(RETRY_MAX);
            }
        }
    }
}

fn watch_once(config: &ImapConfig, stop: &AtomicBool, open: &dyn Fn() -> crate::error::Result<crate::imap_sync::Session>) -> crate::error::Result<Ended> {
    use imap::types::UnsolicitedResponse;
    let failed = |what: &str, e: imap::Error| match e {
        imap::Error::Io(io) => crate::error::Error::Network(format!("{what}: {io}")),
        other => crate::error::Error::Other(format!("{what}: {other}")),
    };
    let mut session = open()?;
    let idle = session.capabilities().map_err(|e| failed("asking what the server can do", e))?.has_str("IDLE");
    if !idle {
        let _ = session.logout();
        return Ok(Ended::NoIdle);
    }
    let inbox = session.examine("INBOX").map_err(|e| failed("opening the Inbox", e))?;
    let mut count = inbox.exists;
    say(&config.address, format!("{}: Eleonora hears of new mail in the Inbox the moment it arrives (IMAP IDLE).", config.address));
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = session.logout();
            return Ok(Ended::Stopped);
        }
        let mut grew = false;
        {
            let mut handle = session.idle();
            handle.timeout(IDLE_FOR).keepalive(false);
            handle
                .wait_while(|response| match response {
                    // more messages than before: new mail (a count after deletions isn't)
                    UnsolicitedResponse::Exists(n) => {
                        let more = n > count;
                        count = n;
                        grew |= more;
                        !more
                    }
                    UnsolicitedResponse::Expunge(_) => {
                        count = count.saturating_sub(1);
                        true
                    }
                    _ => true,
                })
                .map_err(|e| failed("waiting for new mail", e))?;
        }
        if grew {
            announce(&config.address);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcements_are_taken_once_each() {
        announce("Fay-Idle@Example.com");
        announce("fay-idle@example.com");
        announce("gus-idle@example.com");
        assert!(has_new("FAY-IDLE@example.com") && any_new());
        take_one("fay-idle@example.com");
        assert!(!has_new("fay-idle@example.com"));
        // (not `take_new`: the other tests here announce at the same time)
        take_one("gus-idle@example.com");
        assert!(!has_new("gus-idle@example.com"));
    }

    /// A tiny IMAP server on this computer: greets, offers IDLE (or not), signs in, opens the
    /// Inbox with 3 messages, and while idling says a deletion (not new mail), then a fourth
    /// message (new mail).
    fn fake_server(offers_idle: bool) -> u16 {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut out = stream.try_clone().unwrap();
            let mut lines = BufReader::new(stream);
            let caps = if offers_idle { "IMAP4rev1 IDLE" } else { "IMAP4rev1" };
            out.write_all(b"* OK fake ready\r\n").unwrap();
            let mut line = String::new();
            while { line.clear(); lines.read_line(&mut line).unwrap_or(0) > 0 } {
                let mut words = line.split_whitespace();
                let (tag, command) = (words.next().unwrap_or("").to_string(), words.next().unwrap_or("").to_ascii_uppercase());
                let answer = match command.as_str() {
                    "CAPABILITY" => format!("* CAPABILITY {caps}\r\n{tag} OK done\r\n"),
                    "LOGIN" => format!("{tag} OK signed in\r\n"),
                    "EXAMINE" => format!("* 3 EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY 7] ok\r\n{tag} OK [READ-ONLY] done\r\n"),
                    "IDLE" => {
                        out.write_all(b"+ idling\r\n").unwrap();
                        std::thread::sleep(Duration::from_millis(100));
                        out.write_all(b"* 2 EXPUNGE\r\n* 2 EXISTS\r\n").unwrap();
                        std::thread::sleep(Duration::from_millis(100));
                        out.write_all(b"* 3 EXISTS\r\n").unwrap();
                        // DONE
                        line.clear();
                        lines.read_line(&mut line).unwrap();
                        format!("{tag} OK idle done\r\n")
                    }
                    "LOGOUT" => {
                        let _ = out.write_all(format!("* BYE\r\n{tag} OK bye\r\n").as_bytes());
                        return;
                    }
                    _ => format!("{tag} BAD unknown\r\n"),
                };
                out.write_all(answer.as_bytes()).unwrap();
            }
        });
        port
    }

    #[test]
    fn idle_announces_new_mail_after_a_deletion() {
        let port = fake_server(true);
        let config = ImapConfig { address: "ivy-idle@example.com".into(), server: "127.0.0.1".into(), port, security: "none".into(), ..Default::default() };
        let stop = AtomicBool::new(false);
        let open = || crate::imap_sync::connect_imap(&config, "secret").map(|(s, _)| s);
        // (the watch ends when the fake server hangs up after its one IDLE)
        let ended = std::thread::scope(|scope| {
            let watcher = scope.spawn(|| watch_once(&config, &stop, &open));
            let until = Instant::now() + Duration::from_secs(10);
            while !has_new("ivy-idle@example.com") && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(20));
            }
            stop.store(true, Ordering::Relaxed);
            watcher.join().unwrap()
        });
        assert!(has_new("ivy-idle@example.com"), "the fourth message was announced");
        take_one("ivy-idle@example.com");
        assert!(matches!(ended, Ok(Ended::Stopped) | Err(_)));
    }

    #[test]
    fn a_server_without_idle_is_left_to_its_interval() {
        let port = fake_server(false);
        let config = ImapConfig { address: "jo-idle@example.com".into(), server: "127.0.0.1".into(), port, security: "none".into(), ..Default::default() };
        let open = || crate::imap_sync::connect_imap(&config, "secret").map(|(s, _)| s);
        assert!(matches!(watch_once(&config, &AtomicBool::new(false), &open), Ok(Ended::NoIdle)));
        assert!(!has_new("jo-idle@example.com"));
    }

    #[test]
    fn a_line_is_said_once_until_it_changes() {
        say("hal-idle@example.com", "one".into());
        assert!(news().contains(&"one".to_string()));
        assert!(!news().contains(&"one".to_string()));
        say("hal-idle@example.com", "two".into());
        assert_eq!(news().iter().filter(|l| *l == "two").count(), 1);
    }
}
