//! Each account's last check, for the window.
//!
//! The download (a program of its own) writes `status/accounts.json` after each account's check:
//! worked, or why not (a sign-in refused, the server out of reach, anything else). The window reads
//! it with the rest of the download's status and says each failed check, unless the user chose
//! Ignore Until It Works for that account (`status/accounts-ignored.json`, written by the window);
//! the account working again takes it off that list, so its next failure is said again.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Error;

const FILE: &str = "status/accounts.json";
const IGNORED: &str = "status/accounts-ignored.json";
/// A failure repeated within this long belongs to the same check (accounts are checked every 5
/// minutes at first).
const SAME_CHECK_SECS: i64 = 240;

/// One account's last check.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Health {
    pub ok: bool,
    /// Why not: "sign-in" (the password or sign-in refused or missing), "network" (the server
    /// couldn't be reached), "other".
    pub kind: String,
    /// The error, in words.
    pub error: String,
    /// When the check ended (Unix seconds): a new failed check has a new time.
    pub at: i64,
    /// Since when it has failed (Unix seconds; 0 while it works).
    pub since: i64,
}

/// What kind of failure an error is.
pub fn kind_of(e: &Error) -> &'static str {
    match e {
        Error::Network(_) => "network",
        _ => {
            let text = e.to_string().to_lowercase();
            const SIGN_IN: &[&str] = &[
                "refused the sign-in",
                "refused the user name or password",
                "sign in again",
                "sign in to google again",
                "isn't on this computer",
                "isn't signed in",
                "not signed in",
                "invalid_grant",
                "authentication",
                "login failed",
                "logon failure",
                "invalid credentials",
                "incorrect password",
                "wrong password",
                "401",
            ];
            if SIGN_IN.iter().any(|s| text.contains(s)) {
                "sign-in"
            } else if text.starts_with("network") || text.contains("timed out") || text.contains("couldn't connect") || text.contains("connection refused") {
                "network"
            } else {
                "other"
            }
        }
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn read_json<T: for<'de> Deserialize<'de> + Default>(path: &Path) -> T {
    std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn write_json<T: Serialize>(path: &Path, value: &T) {
    let tmp = path.with_extension("json.tmp");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if serde_json::to_vec_pretty(value).ok().and_then(|b| std::fs::write(&tmp, b).ok()).is_some() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// Every account's last check, by address (lowercase).
pub fn read(root: &Path) -> BTreeMap<String, Health> {
    read_json(&root.join(FILE))
}

/// Records an account's check: worked (`None`), or the error that stopped it. A check that worked
/// also takes the account off the ignored list, so its next failure is said again.
pub fn record(root: &Path, address: &str, failed: Option<&Error>) {
    let address = address.trim().to_lowercase();
    if address.is_empty() || matches!(failed, Some(Error::Canceled)) {
        return;
    }
    let path = root.join(FILE);
    let mut all: BTreeMap<String, Health> = read_json(&path);
    let before = all.get(&address).cloned().unwrap_or_default();
    // (the same failure again within a few minutes is the same check, as the download looks more
    // often than an account is checked: said once per check, not once per look)
    if let Some(e) = failed {
        if !before.ok && before.error == e.to_string() && now() - before.at < SAME_CHECK_SECS {
            return;
        }
    }
    let health = match failed {
        None => Health { ok: true, at: now(), ..Default::default() },
        Some(e) => Health {
            ok: false,
            kind: kind_of(e).into(),
            error: e.to_string(),
            at: now(),
            since: if before.ok || before.since == 0 { now() } else { before.since },
        },
    };
    all.insert(address.clone(), health);
    write_json(&path, &all);
    if failed.is_none() {
        let mut ignored = ignored(root);
        if ignored.remove(&address) {
            write_json(&root.join(IGNORED), &ignored);
        }
    }
}

/// Forgets an account (taken out of Eleonora).
pub fn forget(root: &Path, address: &str) {
    let address = address.trim().to_lowercase();
    let path = root.join(FILE);
    let mut all: BTreeMap<String, Health> = read_json(&path);
    if all.remove(&address).is_some() {
        write_json(&path, &all);
    }
    set_ignored(root, &address, false);
}

/// The accounts the user chose Ignore Until It Works for.
pub fn ignored(root: &Path) -> BTreeSet<String> {
    read_json(&root.join(IGNORED))
}

/// Ignore Until It Works (on), or say its failures again (off).
pub fn set_ignored(root: &Path, address: &str, on: bool) {
    let address = address.trim().to_lowercase();
    let mut set = ignored(root);
    let changed = if on { set.insert(address) } else { set.remove(&address) };
    if changed {
        write_json(&root.join(IGNORED), &set);
    }
}

const INDEX: &str = "status/index.json";

/// The search index's last save, for the window (one index file Windows wouldn't let
/// Eleonora create stopped every check of an account; now the mail downloads regardless and the
/// index catches up by itself, and while it can't, the window says so).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IndexHealth {
    pub ok: bool,
    /// Why the last save failed, in words.
    pub error: String,
    /// When it was written (Unix seconds).
    pub at: i64,
    /// Since when saves have failed (Unix seconds; 0 while they work).
    pub since: i64,
}

/// The search index's last save (`ok` when none was ever recorded).
pub fn read_index(root: &Path) -> IndexHealth {
    let path = root.join(INDEX);
    if !path.exists() {
        return IndexHealth { ok: true, ..Default::default() };
    }
    read_json(&path)
}

/// Records a save of the search index: worked (`None`), or why not. Written only when it changes
/// (a save works every few seconds while mail arrives).
pub fn record_index(root: &Path, failed: Option<&str>) {
    let before = read_index(root);
    let health = match failed {
        None if before.ok => return,
        None => IndexHealth { ok: true, at: now(), ..Default::default() },
        Some(e) => IndexHealth { ok: false, error: e.to_string(), at: now(), since: if before.ok || before.since == 0 { now() } else { before.since } },
    };
    write_json(&root.join(INDEX), &health);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_index_failing_is_kept_with_when_it_started_until_a_save_works() {
        let dir = std::env::temp_dir().join(format!("eleonora-index-health-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(read_index(&dir).ok);
        record_index(&dir, Some("Access is denied."));
        let h = read_index(&dir);
        assert!(!h.ok && h.since > 0 && h.error == "Access is denied.", "{h:?}");
        record_index(&dir, Some("Access is denied again."));
        assert_eq!(read_index(&dir).since, h.since);
        record_index(&dir, None);
        assert!(read_index(&dir).ok);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failure_is_kept_until_the_account_works_and_ignoring_ends_then() {
        let dir = std::env::temp_dir().join(format!("eleonora-health-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let refused = Error::Other("mail.example.com refused the user name or password".into());
        record(&dir, "Ann@Example.com", Some(&refused));
        let h = read(&dir)["ann@example.com"].clone();
        assert!(!h.ok && h.kind == "sign-in" && h.since > 0, "{h:?}");
        set_ignored(&dir, "ann@example.com", true);
        assert!(ignored(&dir).contains("ann@example.com"));
        // (failing again keeps when it started, and stays ignored)
        record(&dir, "ann@example.com", Some(&refused));
        assert_eq!(read(&dir)["ann@example.com"].since, h.since);
        assert!(ignored(&dir).contains("ann@example.com"));
        // working again: no longer ignored, so the next failure is said
        record(&dir, "ann@example.com", None);
        assert!(read(&dir)["ann@example.com"].ok);
        assert!(ignored(&dir).is_empty());
        // a canceled check isn't a result
        record(&dir, "ann@example.com", Some(&Error::Canceled));
        assert!(read(&dir)["ann@example.com"].ok);
        forget(&dir, "ann@example.com");
        assert!(read(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn errors_are_told_apart() {
        assert_eq!(kind_of(&Error::Network("no route".into())), "network");
        assert_eq!(kind_of(&Error::Other("Microsoft refused the sign-in: invalid_grant".into())), "sign-in");
        assert_eq!(kind_of(&Error::Other("Google ended the sign-in: sign in to Google again".into())), "sign-in");
        assert_eq!(kind_of(&Error::Other("the folder list was empty".into())), "other");
    }
}
