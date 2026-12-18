//! Aliases: other addresses that reach one of the user's accounts.
//!
//! - One settings item per account, `aliases:<account address>` = `[{address, name}]`, so the
//!   list syncs with the rest of the settings (Settings ▸ Accounts ▸ Aliases…, API
//!   `v1.accounts.aliases` / `aliases_set`, `eleonora-cli accounts aliases`).
//! - **The user's own:** an alias counts as one of their addresses wherever those are used
//!   (`own_addresses`: `from:me` / `to:me`, Hide Mail I Sent, address completion, the list and
//!   spam checks), except a shared mailbox's aliases, which are the team's as its address is.
//! - **Sorting:** rules test «Alias» (the alias a message came to: To, Cc, or a delivery header
//!   such as Delivered-To), and the search word `alias:` (`alias:any`, or an alias's address,
//!   its part before the @, or its name).
//! - **Sending:** each alias is a From address of its own, sent through its account (the
//!   account's SMTP server for IMAP / POP3; Microsoft 365 and Gmail through their own servers,
//!   which allow it only for an address of that mailbox: Exchange's proxy addresses, Gmail's
//!   Send mail as list). A reply to mail that came to an alias is from that alias.
//! - **Classic Eudora's personalities** stay what they are (accounts of their own, or old
//!   addresses listed grayed in From); one added as an alias of an account is sent from it.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// `aliases:<account address, lowercase>`.
pub const PREFIX: &str = "aliases:";

/// One alias of an account.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alias {
    pub address: String,
    /// The name its mail is sent with (empty: the account's).
    pub name: String,
}

/// An account and its aliases.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AccountAliases {
    pub account: String,
    /// "graph", "graph-shared", "imap", "pop3", "gmail", "eudora"…
    pub kind: String,
    pub aliases: Vec<Alias>,
}

/// Whether `a` looks like one email address (something@domain.tld, nothing else).
pub fn plausible_address(a: &str) -> bool {
    let a = a.trim();
    let Some((local, domain)) = a.rsplit_once('@') else { return false };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !a.chars().any(|c| c.is_whitespace() || matches!(c, '<' | '>' | ',' | ';' | '"' | '(' | ')'))
}

/// The headers a server writes for the address a message was delivered to (the one it really
/// came to, even when it came by Bcc or a list).
const DELIVERY_HEADERS: [&str; 4] = ["delivered-to", "x-original-to", "envelope-to", "x-delivered-to"];

/// The addresses in a message's delivery headers (`headers` as `header_index::read_headers`
/// gives them: names lowercase).
pub fn delivery_addresses(headers: &[(String, String)]) -> Vec<String> {
    headers
        .iter()
        .filter(|(n, _)| DELIVERY_HEADERS.contains(&n.to_ascii_lowercase().as_str()))
        .flat_map(|(_, v)| v.split([',', ';']).map(|p| p.trim().trim_start_matches('<').trim_end_matches('>').trim().to_string()).collect::<Vec<_>>())
        .filter(|a| a.contains('@'))
        .collect()
}

/// The first of `aliases` among `addressed` (To and Cc, then the delivery headers), as the
/// alias is written in the list.
pub fn alias_among<'a>(addressed: impl IntoIterator<Item = &'a str>, aliases: &[String]) -> Option<String> {
    for a in addressed {
        if let Some(found) = aliases.iter().find(|x| x.eq_ignore_ascii_case(a.trim())) {
            return Some(found.clone());
        }
    }
    None
}

/// The alias a stored message came to (To, Cc, then Delivered-To and the like), if any.
pub fn addressed_alias(raw: &[u8], aliases: &[String]) -> Option<String> {
    if aliases.is_empty() {
        return None;
    }
    let p = crate::parse::parse(raw, Default::default(), crate::library::now());
    let headers = crate::header_index::read_headers(raw);
    let delivered = delivery_addresses(&headers);
    alias_among(p.to.iter().chain(&p.cc).map(|a| a.address.as_str()).chain(delivered.iter().map(String::as_str)), aliases)
}

/// Every account's aliases, read from a library's database: (account address, kind, aliases),
/// only accounts still here.
pub fn all_in(conn: &rusqlite::Connection) -> Result<Vec<AccountAliases>> {
    let mut stmt = conn.prepare(
        "SELECT a.address, a.kind, s.value FROM settings_items s JOIN accounts a ON lower(a.address) = substr(s.key, length(?1) + 1)
         WHERE substr(s.key, 1, length(?1)) = ?1 ORDER BY a.id",
    )?;
    let rows: Vec<(String, String, String)> = stmt.query_map([PREFIX], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut out: Vec<AccountAliases> = Vec::new();
    for (account, kind, json) in rows {
        let aliases: Vec<Alias> = serde_json::from_str(&json).unwrap_or_default();
        if aliases.is_empty() || out.iter().any(|o| o.account.eq_ignore_ascii_case(&account)) {
            continue;
        }
        out.push(AccountAliases { account, kind, aliases });
    }
    Ok(out)
}

/// The aliases that are the user's own (not a shared mailbox's), for `own_addresses`.
pub fn own_in(conn: &rusqlite::Connection) -> Result<Vec<String>> {
    Ok(all_in(conn)?.into_iter().filter(|a| a.kind != "graph-shared").flat_map(|a| a.aliases.into_iter().map(|x| x.address)).collect())
}

impl crate::Library {
    /// Every account's aliases (accounts with none left out).
    pub fn all_aliases(&self) -> Result<Vec<AccountAliases>> {
        all_in(&self.conn)
    }

    /// One account's aliases.
    pub fn aliases(&self, account: &str) -> Result<Vec<Alias>> {
        let json = self.setting(&format!("{PREFIX}{}", account.trim().to_lowercase()))?;
        Ok(json.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())
    }

    /// The addresses of the aliases of the account a message belongs to (every account's when
    /// it has none of its own, or the message is in none).
    pub fn alias_addresses_for(&self, account: Option<i64>) -> Result<Vec<String>> {
        let all = self.all_aliases()?;
        if let Some(id) = account {
            let address: Option<String> = rusqlite::OptionalExtension::optional(self.conn.query_row("SELECT address FROM accounts WHERE id = ?1", [id], |r| r.get(0)))?.flatten();
            if let Some(own) = address.and_then(|a| all.iter().find(|x| x.account.eq_ignore_ascii_case(&a))) {
                return Ok(own.aliases.iter().map(|x| x.address.clone()).collect());
            }
        }
        Ok(all.into_iter().flat_map(|a| a.aliases.into_iter().map(|x| x.address)).collect())
    }

    /// Replaces an account's aliases. Each must be one email address, not the account's own,
    /// not another account's, nor another account's alias. Returns the list as kept (trimmed,
    /// without repeats).
    pub fn set_aliases(&self, account: &str, aliases: &[Alias]) -> Result<Vec<Alias>> {
        let account = account.trim();
        let accounts: Vec<String> = {
            let mut stmt = self.conn.prepare("SELECT address FROM accounts WHERE address IS NOT NULL")?;
            stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        let Some(owner) = accounts.iter().find(|a| a.eq_ignore_ascii_case(account)).cloned() else {
            return Err(Error::Other(format!("{account} isn't an account in this library")));
        };
        let others = self.all_aliases()?;
        let mut kept: Vec<Alias> = Vec::new();
        for a in aliases {
            let address = a.address.trim().trim_start_matches('<').trim_end_matches('>').trim().to_string();
            if address.is_empty() {
                continue;
            }
            if !plausible_address(&address) {
                return Err(Error::Other(format!("“{address}” isn't an email address (name@domain)")));
            }
            if address.eq_ignore_ascii_case(&owner) {
                return Err(Error::Other(format!("{address} is the account's own address, not an alias")));
            }
            if accounts.iter().any(|x| x.eq_ignore_ascii_case(&address)) {
                return Err(Error::Other(format!("{address} is an account of its own here, so it can't be an alias of {owner}")));
            }
            if let Some(o) = others.iter().find(|o| !o.account.eq_ignore_ascii_case(&owner) && o.aliases.iter().any(|x| x.address.eq_ignore_ascii_case(&address))) {
                return Err(Error::Other(format!("{address} is already an alias of {}", o.account)));
            }
            if kept.iter().any(|k| k.address.eq_ignore_ascii_case(&address)) {
                continue;
            }
            kept.push(Alias { address, name: a.name.trim().to_string() });
        }
        self.set_setting(&format!("{PREFIX}{}", owner.to_lowercase()), &serde_json::to_string(&kept)?)?;
        Ok(kept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Access, Library, Silent};

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let l = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        for (kind, address) in [("imap", "pat@example.com"), ("imap", "ann@other.example"), ("graph-shared", "team@example.com")] {
            crate::db::import_account(&l.conn, kind, Some(address), address, "test", false, 0).unwrap();
        }
        (dir, l)
    }

    fn alias(a: &str) -> Alias {
        Alias { address: a.into(), name: String::new() }
    }

    #[test]
    fn aliases_are_kept_per_account_and_checked() {
        let (_d, l) = library();
        let kept = l.set_aliases("Pat@Example.com", &[alias(" billing@example.com "), alias("BILLING@example.com"), Alias { address: "bob@example.com".into(), name: "Bob".into() }, alias("")]).unwrap();
        assert_eq!(kept.len(), 2, "trimmed, repeats and empty lines left out");
        assert_eq!(l.aliases("pat@example.com").unwrap(), kept);
        assert_eq!(l.all_aliases().unwrap()[0].account, "pat@example.com");
        assert!(l.set_aliases("pat@example.com", &[alias("not an address")]).is_err());
        assert!(l.set_aliases("pat@example.com", &[alias("pat@example.com")]).is_err(), "its own address");
        assert!(l.set_aliases("pat@example.com", &[alias("ann@other.example")]).is_err(), "another account");
        assert!(l.set_aliases("ann@other.example", &[alias("billing@example.com")]).is_err(), "another account's alias");
        assert!(l.set_aliases("nobody@x.example", &[alias("a@x.example")]).is_err(), "no such account");
        // the user's own addresses take the aliases in, but not a shared mailbox's
        l.set_aliases("team@example.com", &[alias("sales@example.com")]).unwrap();
        let own = l.own_addresses().unwrap();
        assert!(own.iter().any(|a| a == "billing@example.com") && own.iter().any(|a| a == "bob@example.com"));
        assert!(!own.iter().any(|a| a == "sales@example.com"));
        // an empty list takes them away (kept as an item, so the change syncs)
        l.set_aliases("pat@example.com", &[]).unwrap();
        assert!(l.aliases("pat@example.com").unwrap().is_empty());
        assert!(!l.own_addresses().unwrap().iter().any(|a| a == "billing@example.com"));
    }

    #[test]
    fn the_alias_a_message_came_to_is_found_in_to_cc_or_delivery_headers() {
        let aliases = vec!["billing@example.com".to_string()];
        let to = b"From: ann@x.example\r\nTo: Billing <Billing@example.com>\r\nSubject: hi\r\n\r\nhello\r\n";
        assert_eq!(addressed_alias(to, &aliases).as_deref(), Some("billing@example.com"));
        let bcc = b"Delivered-To: billing@example.com\r\nFrom: ann@x.example\r\nTo: list@x.example\r\nSubject: hi\r\n\r\nhello\r\n";
        assert_eq!(addressed_alias(bcc, &aliases).as_deref(), Some("billing@example.com"));
        let other = b"From: ann@x.example\r\nTo: pat@example.com\r\nSubject: hi\r\n\r\nhello\r\n";
        assert_eq!(addressed_alias(other, &aliases), None);
        assert!(plausible_address("a.b@c.example") && !plausible_address("a@b") && !plausible_address("A <a@b.c>"));
    }
}
