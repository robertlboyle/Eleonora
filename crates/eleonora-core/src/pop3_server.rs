//! Mail on Server (Pandora's and classic Eudora's): a POP3 account's messages
//! waiting on its server, with who they're from, their subject and size, and whether Eleonora
//! has them yet; any can be deleted from the server, and one held back for its size fetched at
//! the next check. Read with the server's TOP (headers only), the newest first.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::imap_sync::{Connection, ImapConfig};
use crate::library::Library;

/// At most this many are listed (the newest).
pub const LISTED: usize = 500;

/// One message on the server.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OnServer {
    pub uidl: String,
    pub size: u64,
    pub from: String,
    pub subject: String,
    pub date: String,
    /// Eleonora has it (downloaded).
    pub here: bool,
    /// Over the account's size limit, so left on the server (unless asked for).
    pub big: bool,
    /// Asked for anyway: comes down at the next check.
    pub asked: bool,
}

impl Library {
    fn pop3_config(&self, address: &str) -> Result<ImapConfig> {
        self.imap_accounts()?
            .into_iter()
            .find(|c| c.address.eq_ignore_ascii_case(address) && c.is_pop3())
            .ok_or_else(|| Error::Other(format!("{address} isn't a POP3 account here")))
    }

    /// What's waiting on the POP3 server (the newest `LISTED`, newest first).
    pub fn pop3_on_server(&self, address: &str) -> Result<(Vec<OnServer>, usize)> {
        let config = self.pop3_config(address)?;
        let Connection::Pop(mut pop) = Connection::open(&config, None)? else { return Err(Error::Other("not a POP3 account".into())) };
        let ids = pop.uidl()?;
        let sizes: std::collections::HashMap<u32, u64> = pop.sizes()?.into_iter().collect();
        let total = ids.len();
        let limit = config.pop_skip_over_mb.map(|mb| mb as u64 * 1_000_000);
        let mut here = self.conn.prepare_cached("SELECT EXISTS (SELECT 1 FROM server_items WHERE server_id = ?1)")?;
        let mut out = Vec::new();
        for (n, uidl) in ids.into_iter().rev().take(LISTED) {
            let head = pop.top(n).unwrap_or_default();
            let headers = crate::header_index::read_headers(&head);
            let get = |name: &str| headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()).unwrap_or_default();
            let size = sizes.get(&n).copied().unwrap_or(0);
            out.push(OnServer {
                here: here.query_row([format!("pop:{uidl}")], |r| r.get(0))?,
                big: limit.is_some_and(|l| size > l),
                asked: config.pop_fetch_anyway.contains(&uidl),
                uidl,
                size,
                from: get("from"),
                subject: get("subject"),
                date: get("date"),
            });
        }
        pop.quit();
        Ok((out, total))
    }

    /// Deletes these messages (by UIDL) from the POP3 server. Returns how many went.
    pub fn pop3_delete_on_server(&self, address: &str, uidls: &[String]) -> Result<usize> {
        let config = self.pop3_config(address)?;
        let Connection::Pop(mut pop) = Connection::open(&config, None)? else { return Err(Error::Other("not a POP3 account".into())) };
        let mut gone = 0;
        for (n, uidl) in pop.uidl()? {
            if uidls.contains(&uidl) {
                pop.dele(n)?;
                gone += 1;
            }
        }
        // (the server deletes them as the session ends)
        pop.quit();
        Ok(gone)
    }

    /// Asks for these messages (held back for their size) at the next check.
    pub fn pop3_fetch_anyway(&self, address: &str, uidls: &[String]) -> Result<()> {
        let mut config = self.pop3_config(address)?;
        for u in uidls {
            if !config.pop_fetch_anyway.contains(u) {
                config.pop_fetch_anyway.push(u.clone());
            }
        }
        self.save_imap_account(&config, None, None)?;
        Ok(())
    }
}
