//! What the user's programs share for reading and writing mail (the desktop viewer and the web
//! interface): a message as shown, the addresses the user can write from, how a new message,
//! reply or forward starts, and sending it through the right account.
//!
//! Sending is split in two so a caller holding the library behind a lock can let go of it
//! during the network part: `Library::prepare_send` (reads the library) → `Outgoing::send`
//! (talks to Microsoft 365 or the SMTP server, no library).

use serde::Serialize;

use crate::compose::{self, Draft, Seed};
use crate::error::{Error, Result};
use crate::parse::Addr;
use crate::Library;

#[derive(Clone, Debug, Serialize)]
pub struct Person {
    pub name: String,
    pub address: String,
}

fn people(list: &[Addr]) -> Vec<Person> {
    list.iter().map(|a| Person { name: a.name.clone(), address: a.address.clone() }).collect()
}

#[derive(Clone, Debug, Serialize)]
pub struct AttachmentView {
    /// Where it is in the message (for fetching it: `attachment_bytes`).
    pub part: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// A classic Eudora attachment whose file wasn't found: the path the message wrote.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub missing: Option<String>,
    /// A picture the message shows itself (its HTML names it by `cid:`): left out of the
    /// attachments while the message is shown, listed with the other views.
    pub inline: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct CopyView {
    pub id: i64,
    pub format: String,
    pub size: u64,
    /// "classic Eudora › OldOut.fol/Out1999"
    pub from: String,
}

/// A message as shown.
#[derive(Clone, Debug, Serialize)]
pub struct MessageView {
    pub id: i64,
    /// A payment's receipt, or a receipt's payment (same amount, within 30 minutes).
    pub linked: Vec<crate::links::Linked>,
    /// A meeting is in it (an invitation, an update, a cancellation): the window shows its bar.
    pub calendar: bool,
    pub subject: String,
    /// The subject it came with, when Eleonora shows another (edited by the user or a rule).
    pub original_subject: Option<String>,
    /// Shown from the user's edit of it (`message_edit`): the original is kept, and the window
    /// offers Show the Original.
    #[serde(default)]
    pub edited: bool,
    pub from: Vec<Person>,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
    pub bcc: Vec<Person>,
    pub date: i64,
    pub message_id: String,
    pub message_id_made: bool,
    /// The HTML body: not cleaned, so show it only where no script runs and nothing loads from
    /// the network (a sandboxed frame with a strict content policy).
    pub html: Option<String>,
    pub text: String,
    pub headers: String,
    pub attachments: Vec<AttachmentView>,
    pub folders: Vec<String>,
    /// The folders it's in, by id (a message window acts on it there: Spam, Delete, Transfer…).
    pub folder_ids: Vec<i64>,
    pub size: u64,
    /// What the parser had to fix or guess.
    pub problems: Vec<String>,
    /// Every original copy kept (each source's own bytes).
    pub copies: Vec<CopyView>,
    /// The account it belongs to (its picture settings apply).
    pub account: Option<i64>,
    /// Pictures from the web its HTML names (as written there).
    pub web_pictures: Vec<String>,
    /// Whether they load by themselves: its sender is on Settings ▸ Reading ▸ Pictures from the web's list (address or
    /// @domain), or in the Address Book when that's ticked (`picture_senders::show_for`). Never
    /// for a fraud.
    pub pictures_auto: bool,
    /// A fraud warning, shown above the message (`phishing::warning`).
    pub warning: Option<String>,
    /// In one of an account's Drafts folders: Continue Writing opens it for writing.
    pub draft: bool,
    /// Not read yet: a message window marks it read once shown.
    pub unread: bool,
    /// S/MIME: it came encrypted (opened, or why not) and / or signed (checked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smime: Option<crate::smime::View>,
}

/// The message with every text part's character set given as `charset` (its Content-Type's
/// charset replaced, or added): only header lines are changed, the bodies are the same bytes.
pub fn with_charset(raw: &[u8], charset: &str) -> Result<Vec<u8>> {
    if charset.is_empty() || charset.len() > 40 || !charset.chars().all(|c| c.is_ascii_alphanumeric() || "-_.:".contains(c)) {
        return Err(Error::Other(format!("\"{charset}\" isn't a character set")));
    }
    let mut out = Vec::with_capacity(raw.len() + 64);
    let lines: Vec<&[u8]> = raw.split_inclusive(|&b| b == b'\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let starts = line.len() > 13 && line[..13].eq_ignore_ascii_case(b"content-type:");
        if !starts {
            out.extend_from_slice(line);
            i += 1;
            continue;
        }
        // the whole header, with its folded lines
        let mut header = line.to_vec();
        let mut j = i + 1;
        while j < lines.len() && matches!(lines[j].first(), Some(b' ' | b'\t')) {
            header.extend_from_slice(lines[j]);
            j += 1;
        }
        let text = String::from_utf8_lossy(&header).to_string();
        let ending = if text.ends_with("\r\n") { "\r\n" } else if text.ends_with('\n') { "\n" } else { "" };
        let value = text[13..].trim_end_matches(['\r', '\n']).replace(['\r', '\n'], "");
        if value.trim_start().to_ascii_lowercase().starts_with("text/") {
            let kept: Vec<&str> = value.split(';').map(str::trim).filter(|p| !p.to_ascii_lowercase().starts_with("charset=")).collect();
            out.extend_from_slice(format!("Content-Type: {}; charset=\"{charset}\"{ending}", kept.join("; ")).as_bytes());
        } else {
            out.extend_from_slice(&header);
        }
        i = j;
    }
    Ok(out)
}

/// An address the user can write from.
#[derive(Clone, Debug, Serialize)]
pub struct Identity {
    pub address: String,
    pub name: String,
    /// "Microsoft 365", "Microsoft 365 (shared)", "IMAP", "POP3", "classic Eudora personality"
    pub kind: String,
    /// Some account can send as it.
    pub can_send: bool,
    /// An alias (`aliases`): the account whose server sends it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alias_of: Option<String>,
}

impl Identity {
    /// The account that sends it: its own address, or an alias's account.
    pub fn account(&self) -> &str {
        self.alias_of.as_deref().unwrap_or(&self.address)
    }
}

/// How a new message starts, and who it can be from.
#[derive(Clone, Debug, Serialize)]
pub struct ComposeStart {
    pub seed: Seed,
    pub identities: Vec<Identity>,
    /// A reply: the messages of its conversation sent or received after the one answered
    /// (`thread_newer`), so the window can say it isn't the latest. Empty otherwise.
    pub newer: Vec<crate::thread_newer::ThreadMessage>,
}

/// A message ready to go out: everything read from the library, nothing sent yet.
pub struct Outgoing {
    pub(crate) draft: Draft,
    pub(crate) identity: Identity,
    pub(crate) forwarded: Vec<(String, String, Vec<u8>)>,
    /// IMAP / POP3: (its settings, its account in the library, the library's folder).
    pub(crate) server: Option<(crate::imap_sync::ImapConfig, i64, std::path::PathBuf)>,
    /// S/MIME: signing and encrypting, read from the library before sending (`smime_plan`).
    pub(crate) smime: crate::smime::Protect,
}

/// What a library says about a message's sender: on the whitelist (people the user writes to),
/// the user's own domains, and whether pictures from the web show by themselves for them.
#[derive(Clone, Debug, Default)]
pub struct SenderTrust {
    pub trusted: bool,
    pub own_domains: Vec<String>,
    pub show_pictures: bool,
}

impl SenderTrust {
    fn read(conn: &rusqlite::Connection, from: &str) -> Result<SenderTrust> {
        let domain = from.rsplit_once('@').map(|(_, d)| format!("@{}", d.to_lowercase())).unwrap_or_default();
        let trusted: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sender_rules WHERE kind = 'allow' AND (pattern = lower(?1) OR pattern = ?2))",
            rusqlite::params![from, domain],
            |r| r.get(0),
        )?;
        let mut own_domains: Vec<String> = crate::library::own_addresses_in(conn)?.iter().filter_map(|a| a.split('@').nth(1).map(str::to_lowercase)).collect();
        own_domains.sort();
        own_domains.dedup();
        let show_pictures = crate::picture_senders::show_for(conn, from)?;
        Ok(SenderTrust { trusted, own_domains, show_pictures })
    }

    /// Read from the library at `root` without opening it (a viewer of its own: read-only, never
    /// waiting long for it); nothing known when it can't be read (no one trusted, pictures ask).
    pub fn of_library(root: Option<&std::path::Path>, from: &str) -> SenderTrust {
        let Some(db) = root.map(crate::library::database_file).filter(|p| p.is_file()) else { return SenderTrust::default() };
        let read = || -> Result<SenderTrust> {
            let conn = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
            conn.busy_timeout(std::time::Duration::from_millis(300))?;
            SenderTrust::read(&conn, from)
        };
        read().unwrap_or_default()
    }
}

/// The first From address of a message (lowercase).
pub fn sender_of(raw: &[u8]) -> String {
    crate::triage::signals(&crate::header_index::read_headers(raw)).from.to_lowercase()
}

/// Whether a message looks like a fraud, and why (None: nothing serious), with what the library
/// says about its sender. Senders on the whitelist are never judged this way.
pub fn fraud_warning_in(raw: &[u8], trust: &SenderTrust) -> Option<String> {
    let headers = crate::header_index::read_headers(raw);
    let s = crate::triage::signals(&headers);
    let subject = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("Subject")).map(|(_, v)| v.clone()).unwrap_or_default();
    // the text too (its lures, a brand it speaks for)
    let text = crate::parse::parse(raw, crate::parse::DateHints::default(), crate::library::now()).body_text;
    crate::phishing::warning(&s, &subject, &text, &trust.own_domains, trust.trusted)
}

/// A message read from a file, shown without a library (the .msg viewer): the same view as a
/// library's message, with the same safety (a fraud's links dead and no pictures). `id` is the
/// number the viewer gives it.
pub fn file_message_view(id: i64, raw: &[u8], trust: &SenderTrust) -> MessageView {
    let warning = fraud_warning_in(raw, trust);
    let d = crate::parse::display(raw, crate::library::now());
    let web_pictures = if warning.is_some() { Vec::new() } else { d.html.as_deref().map(crate::remote_images::find).unwrap_or_default() };
    let html = if warning.is_some() { d.html.as_deref().map(crate::phishing::dead_links) } else { d.html };
    let p = d.parsed;
    let inline = d.inline;
    MessageView {
        id,
        linked: Vec::new(),
        calendar: !crate::invites::calendar_texts(raw).is_empty(),
        original_subject: None,
        edited: false,
        subject: p.subject,
        from: people(&p.from),
        to: people(&p.to),
        cc: people(&p.cc),
        bcc: people(&p.bcc),
        date: p.date,
        message_id: p.message_id,
        message_id_made: p.message_id_made,
        html,
        text: d.text,
        headers: d.headers,
        attachments: p.attachments.into_iter().map(|a| AttachmentView { inline: inline.contains(&a.part), part: a.part, name: a.name, mime: a.mime, size: a.size, missing: None }).collect(),
        folders: Vec::new(),
        folder_ids: Vec::new(),
        size: p.raw_len,
        problems: p.problems.into_iter().filter(|p| p.kind != "no-date").map(|p| p.detail).collect(),
        copies: Vec::new(),
        account: None,
        pictures_auto: trust.show_pictures && warning.is_none() && !web_pictures.is_empty(),
        web_pictures,
        warning,
        draft: false,
        unread: false,
        smime: None,
    }
}

impl Library {
    /// Whether a message looks like a fraud, and why (None: nothing serious). Senders on the
    /// whitelist (people the user writes to) are never judged this way.
    pub fn fraud_warning(&self, raw: &[u8]) -> Result<Option<String>> {
        Ok(fraud_warning_in(raw, &SenderTrust::read(&self.conn, &sender_of(raw))?))
    }

    /// Whether message `id` came from classic Eudora (in an account of its own, or imported into
    /// another: its copy from a classic folder) and the repair of its UTF-8 is on.
    pub fn repairs_classic_utf8(&self, id: i64) -> Result<bool> {
        if self.setting("repair-classic-utf8")?.is_some_and(|v| v.trim_matches('"') == "off") {
            return Ok(false);
        }
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM locations l JOIN folders f ON f.id = l.folder JOIN accounts a ON a.id = f.account WHERE l.message = ?1 AND a.kind = 'eudora')
             OR EXISTS (SELECT 1 FROM copies c JOIN folders f ON f.id = c.folder JOIN accounts a ON a.id = f.account WHERE c.message = ?1 AND a.kind = 'eudora')
             OR EXISTS (SELECT 1 FROM old_attachments o WHERE o.message = ?1)",
            [id],
            |r| r.get(0),
        )?)
    }

    /// A message as shown.
    pub fn message_view(&self, id: i64) -> Result<MessageView> {
        self.message_view_as(id, None)
    }

    /// A message as shown, its text read in `charset` when given (View ▸ Character Encoding, for
    /// mail whose sender's program named the wrong one); the stored bytes never change.
    pub fn message_view_as(&self, id: i64, charset: Option<&str>) -> Result<MessageView> {
        // (an attachment kept as a file that's missing shows empty; its file named below)
        let (raw, missing_files) = self.raw_message_shown(id)?;
        let raw = match charset.map(str::trim).filter(|c| !c.is_empty()) {
            Some(cs) => with_charset(&raw, cs)?,
            None => raw,
        };
        // S/MIME: shown decrypted and with its signature checked
        let (raw, smime) = match self.smime_open(&raw) {
            Some((opened, view)) => (opened, Some(view)),
            None => (raw, None),
        };
        let copies = self
            .copies_of(id)?
            .into_iter()
            .map(|c| {
                let account = match (c.account, c.kind_name) {
                    (Some(a), Some(k)) => format!("{a} ({k})"),
                    (Some(a), None) => a,
                    _ => "this library".into(),
                };
                let from = match c.folder {
                    Some(f) => format!("{account} › {f}"),
                    None => account,
                };
                CopyView { id: c.id, format: c.format, size: c.size, from }
            })
            .collect();
        let warning = self.fraud_warning(&raw)?;
        let mut d = crate::parse::display(&raw, crate::library::now());
        // a message without a usable Date header (classic Eudora's own sent mail has none) shows
        // the date stored when it came in (the mailbox's "From " line, the .toc's): read again
        // here without those it showed none
        if d.parsed.date_source != crate::parse::DateSource::Header {
            let stored: i64 = self.conn.query_row("SELECT date FROM messages WHERE id = ?1", [id], |r| r.get(0)).unwrap_or(0);
            if stored > 0 {
                d.parsed.date = stored;
            }
        }
        // classic Eudora 7.1's UTF-8 kept as Windows-1252 ("Ã©" for "é"), put right when shown
        // (Settings ▸ Reading, `repair-classic-utf8`; on unless "off"; the stored bytes never change)
        if self.repairs_classic_utf8(id)? {
            if let Some(t) = crate::parse::repair_utf8_read_as_1252(&d.text) {
                d.text = t;
            }
            if let Some(h) = d.html.as_deref().and_then(crate::parse::repair_utf8_read_as_1252) {
                d.html = Some(h);
            }
            if let Some(s) = crate::parse::repair_utf8_read_as_1252(&d.parsed.subject) {
                d.parsed.subject = s;
            }
        }
        // a fraud: its links dead and no pictures, with no way to turn either back on
        let mut web_pictures = if warning.is_some() { Vec::new() } else { d.html.as_deref().map(crate::remote_images::find).unwrap_or_default() };
        let html = if warning.is_some() { d.html.as_deref().map(crate::phishing::dead_links) } else { d.html };
        // classic Eudora's pictures, kept as files in its Embedded folder, shown in their places
        let (html, classic_shown) = match html {
            // (also a web address: classic kept some pictures from the web as files too)
            Some(h) if h.contains("cid:") || !web_pictures.is_empty() => {
                let (h, shown) = self.classic_pictures_in(id, h)?;
                if !shown.is_empty() && !web_pictures.is_empty() {
                    web_pictures = crate::remote_images::find(&h);
                }
                (Some(h), shown)
            }
            other => (other, Vec::new()),
        };
        // classic's other files, in the places they had between the parts of the page
        let (html, classic_shown) = match html {
            Some(h) if h.contains("class=\"classic-attachment\" data-classic-name=") => {
                let (h, mut more) = self.classic_attachments_in(id, h)?;
                more.extend(classic_shown);
                (Some(h), more)
            }
            other => (other, classic_shown),
        };
        let p = d.parsed;
        let inline = d.inline;
        // a subject the user (or a rule) gave it is shown, with the one it came with under it
        let own = self.shown_subject(id)?.filter(|s| !s.is_empty() && *s != p.subject);
        Ok(MessageView {
            id,
            original_subject: own.is_some().then(|| p.subject.clone()),
            edited: self.message_edited(id).unwrap_or(false),
            subject: own.unwrap_or_else(|| p.subject.clone()),
            from: people(&p.from),
            to: people(&p.to),
            cc: people(&p.cc),
            bcc: people(&p.bcc),
            date: p.date,
            message_id: p.message_id,
            message_id_made: p.message_id_made,
            html,
            text: d.text,
            headers: d.headers,
            attachments: {
                let mut list: Vec<AttachmentView> = p.attachments.into_iter().map(|a| AttachmentView { inline: inline.contains(&a.part), part: a.part, name: a.name, mime: a.mime, size: a.size, missing: None }).collect();
                // classic Eudora's files (kept apart from the message: found and stored, or missing)
                for (part, name, _kind, path, size) in self.old_attachments_of(id)? {
                    let mime = crate::old_attachments::mime_of(&name).to_string();
                    list.push(AttachmentView { inline: classic_shown.contains(&part), part, name, mime, size: size.unwrap_or(0), missing: size.is_none().then_some(path) });
                }
                list
            },
            // the Online Archive is part of the mailbox: its folders shown without it, once
            folders: {
                let mut shown: Vec<String> = self.folder_paths(id)?.iter().map(|p| crate::library::shown_path(p).to_string()).filter(|p| !p.is_empty()).collect();
                shown.sort();
                shown.dedup();
                shown
            },
            folder_ids: {
                let mut stmt = self.conn.prepare_cached("SELECT folder FROM locations WHERE message = ?1 ORDER BY folder")?;
                stmt.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?
            },
            size: p.raw_len,
            // (a missing Date header isn't said: the date shown comes from the envelope or the
            // Received lines and is right, so the note only confused)
            problems: p
                .problems
                .into_iter()
                .filter(|p| p.kind != "no-date")
                .map(|p| p.detail)
                .chain(missing_files.iter().map(|f| format!("The attachment file {f} is missing or was changed, so it shows empty here.")))
                .collect(),
            copies,
            account: self.message_account(id)?,
            pictures_auto: warning.is_none() && !web_pictures.is_empty() && crate::picture_senders::show_for(&self.conn, &sender_of(&raw))?,
            web_pictures,
            warning,
            draft: self.in_drafts_folder(id).unwrap_or(false),
            unread: self.conn.query_row("SELECT flags FROM messages WHERE id = ?1", [id], |r| r.get::<_, i64>(0)).map(|f| f & crate::marks::UNREAD != 0).unwrap_or(false),
            linked: self.links_of(id)?,
            calendar: !crate::invites::calendar_texts(&raw).is_empty(),
            smime,
        })
    }

    /// A message to answer, forward, or take an attachment from: decrypted when it came
    /// encrypted (the stored bytes never change).
    pub fn raw_message_opened(&self, id: i64) -> Result<Vec<u8>> {
        let raw = self.raw_message_shown(id)?.0;
        Ok(match self.smime_open(&raw) {
            Some((opened, _)) => opened,
            None => raw,
        })
    }

    /// An attachment's bytes and type (MIME parts; uuencoded / BinHex blocks inside the text
    /// aren't offered yet).
    pub fn attachment_bytes(&self, id: i64, part: &str) -> Result<(String, Vec<u8>)> {
        if part.starts_with("eudora:") {
            // a classic Eudora file, stored in the library when found
            return self.old_attachment_bytes(id, part)?.map(|(_, mime, bytes)| (mime, bytes)).ok_or_else(|| Error::Other("that old attachment wasn't found when its message was imported".into()));
        }
        // (exactly: an attachment kept as a file that's missing is an error here, never empty)
        let raw = self.raw_message(id)?;
        let raw = self.smime_open(&raw).map(|(o, _)| o).unwrap_or(raw);
        compose::part_bytes(&raw, part).ok_or_else(|| Error::Other(format!("message {id} has no attachment {part}")))
    }

    /// Every address the user can write from: their Microsoft 365 address, each shared mailbox
    /// (sent as that mailbox), IMAP / POP3 accounts with an SMTP server, and old Eudora
    /// personalities (listed, but no account sends as them yet), each account followed by its
    /// aliases (sent through that account). An old personality that's also an alias is listed
    /// once, as the alias.
    pub fn identities(&self) -> Result<Vec<Identity>> {
        let mut out = Vec::new();
        let servers = self.imap_accounts()?;
        let aliases = self.all_aliases()?;
        for a in self.accounts_counted(false)? { // (no message counts: seconds on a big library)
            let Some(address) = a.address.clone() else { continue };
            let start = out.len();
            match a.kind.as_str() {
                "graph" | "graph-shared" => out.push(Identity { name: a.name.clone(), address: address.clone(), kind: a.kind_name.into(), can_send: true, alias_of: None }),
                // (Gmail through Google's own sign-in: sent with the Gmail API)
                "gmail" => {
                    let signed_in = crate::google::signed_in_accounts().iter().any(|g| g.eq_ignore_ascii_case(&address));
                    out.push(Identity { name: a.name.clone(), address: address.clone(), kind: "Gmail".into(), can_send: signed_in, alias_of: None });
                }
                "imap" | "pop3" => {
                    let config = servers.iter().find(|c| c.address.eq_ignore_ascii_case(&address));
                    let name = config.map(|c| c.name.clone()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| a.name.clone());
                    out.push(Identity { name, address: address.clone(), kind: a.kind_name.into(), can_send: config.is_some_and(|c| c.can_send()), alias_of: None });
                }
                "eudora" => {
                    out.push(Identity { name: a.name.clone(), address: address.clone(), kind: "classic Eudora".into(), can_send: false, alias_of: None });
                    // its personalities, from where it came from ("C:\OldMail (personalities: a, b)")
                    if let Some(list) = a.source.as_deref().and_then(|s| s.split_once("(personalities: ")).map(|(_, l)| l.trim_end_matches(')')) {
                        for p in list.split(", ").filter(|p| p.contains('@')) {
                            out.push(Identity { name: a.name.clone(), address: p.to_string(), kind: "classic Eudora personality".into(), can_send: false, alias_of: None });
                        }
                    }
                }
                _ => {}
            }
            // the account's aliases, right after it, sent the way it sends
            if let (Some(own), Some(list)) = (out.get(start).cloned(), aliases.iter().find(|x| x.account.eq_ignore_ascii_case(&address))) {
                for alias in &list.aliases {
                    let name = if alias.name.is_empty() { own.name.clone() } else { alias.name.clone() };
                    out.push(Identity { name, address: alias.address.clone(), kind: own.kind.clone(), can_send: own.can_send, alias_of: Some(own.address.clone()) });
                }
            }
        }
        // an old personality (or classic archive) that's now an alias: listed once, as the alias
        let aliased: Vec<String> = out.iter().filter(|i| i.alias_of.is_some()).map(|i| i.address.to_lowercase()).collect();
        out.retain(|i| i.alias_of.is_some() || i.kind != "classic Eudora personality" || !aliased.contains(&i.address.to_lowercase()));
        Ok(out)
    }

    /// What a new message (`mode` "new"), reply ("reply" / "replyAll"), forward ("forward") or
    /// forward of several messages, each attached ("forwardMany", `ids`) starts with.
    pub fn compose_start(&self, mode: &str, id: Option<i64>, ids: &[i64]) -> Result<ComposeStart> {
        self.compose_start_quoting(mode, id, ids, None, None)
    }

    /// As `compose_start`; a reply quotes the original as `quoting` asks ("classic", "modern", or
    /// "swap": the other way, for Shift or Ctrl on Reply), else as Settings ▸ Writing ▸ Replies and quoting says
    /// (`Quoting::SETTING`).
    /// `excerpt`: the part of the message selected when Reply was chosen (only it is quoted).
    pub fn compose_start_quoting(&self, mode: &str, id: Option<i64>, ids: &[i64], quoting: Option<&str>, excerpt: Option<&compose::Excerpt>) -> Result<ComposeStart> {
        let quoting = compose::Quoting::resolve(quoting, self.setting(compose::Quoting::SETTING)?.as_deref());
        let identities = self.identities()?;
        let mine: Vec<String> = identities.iter().map(|i| i.address.clone()).collect();
        let seed = match (mode, id) {
            ("reply" | "replyAll", Some(id)) => {
                let raw = self.raw_message_opened(id)?;
                let mut seed = compose::reply_excerpt(&raw, mode == "replyAll", &mine, quoting, excerpt);
                // mail that came to an alias is answered from it (To, Cc, then Delivered-To and
                // the like: it may have come by Bcc or a list), even beside the account's address
                let aliases: Vec<String> = identities.iter().filter(|i| i.alias_of.is_some()).map(|i| i.address.clone()).collect();
                if let Some(alias) = crate::aliases::addressed_alias(&raw, &aliases) {
                    seed.to_me = Some(alias);
                }
                seed
            }
            ("forward", Some(id)) => compose::forward(id, &self.raw_message_opened(id)?, &mine),
            ("redirect", Some(id)) => compose::redirect(id, &self.raw_message(id)?, &mine),
            ("again", Some(id)) => compose::again(id, &self.raw_message_opened(id)?, &mine),
            ("continue", Some(id)) => Seed { server_copy: self.server_copy_of(id)?, ..compose::continue_draft(id, &self.raw_message(id)?, &mine) },
            ("forwardMany", _) => {
                let mut messages = Vec::new();
                for id in ids {
                    messages.push((*id, self.raw_message(*id)?));
                }
                compose::forward_many(&messages, &mine)
            }
            _ => Seed::default(),
        };
        // (never stops a reply: only a warning)
        let newer = match (mode, id) {
            ("reply" | "replyAll", Some(id)) => self.thread_newer(id).unwrap_or_default(),
            _ => Vec::new(),
        };
        Ok(ComposeStart { seed, identities, newer })
    }

    /// Reads what sending `draft` needs from the library (who it's from, forwarded
    /// attachments, the account's server); `Outgoing::send` then sends it.
    pub fn prepare_send(&self, draft: Draft) -> Result<Outgoing> {
        let mut draft = draft;
        compose::without_duplicates(&mut draft);
        // a bad address is said now, in the message's window, never later from the Out mailbox
        compose::check_addresses(&draft)?;
        let identity = self
            .identities()?
            .into_iter()
            .find(|i| i.address.eq_ignore_ascii_case(&draft.from))
            .ok_or_else(|| Error::Other("choose who it's from (one of your addresses)".into()))?;
        let mut forwarded = Vec::new();
        for f in &draft.forwarded {
            if let Some((mime, bytes)) = compose::part_bytes(&self.raw_message(f.message)?, &f.part) {
                forwarded.push((f.name.clone(), mime, bytes));
            }
        }
        // (an alias goes out through its account's own server)
        let server = if identity.kind == "IMAP" || identity.kind == "POP3" {
            let config = self
                .imap_accounts()?
                .into_iter()
                .find(|c| c.address.eq_ignore_ascii_case(identity.account()))
                .ok_or_else(|| Error::Other(format!("{} has no settings: open Settings ▸ Accounts ▸ Change… (Classic: Tools ▸ Personalities)", identity.account())))?;
            let account = self.imap_account_id(identity.account())?.ok_or_else(|| Error::Other(format!("{} isn't an account in this library", identity.account())))?;
            Some((config, account, self.root.clone()))
        } else {
            None
        };
        // a name corrected in To, Cc, or Bcc is the one completion offers next time (never stops
        // the message: it's only a suggestion)
        let _ = self.remember_names(&[&draft.to, &draft.cc, &draft.bcc]);
        // everyone it goes to is in the list for completion at once signing and encrypting:
        // what's missing (your certificate, someone's) is said now, in the message's window,
        // before anything is sent
        let smime = self.smime_plan(&draft.from, &compose::recipients(&draft), draft.sign, draft.encrypt)?;
        let _ = self.add_recipients(&[&draft.to, &draft.cc, &draft.bcc]);
        Ok(Outgoing { draft, identity, forwarded, server, smime })
    }
}

impl Outgoing {
    /// The message as it goes out: made, then signed and / or encrypted when asked.
    pub(crate) fn build(&self, draft: &Draft, now: chrono::DateTime<chrono::Local>) -> Result<(Vec<u8>, String)> {
        let (mime, id) = compose::build_mime(draft, &self.forwarded, now)?;
        if self.smime.is_empty() {
            return Ok((mime, id));
        }
        Ok((crate::smime::protect(&mime, &self.smime)?, id))
    }

    /// Sends it: through the account's SMTP server (IMAP / POP3; the sent copy to its Sent
    /// folder), or Microsoft 365 (the user's own address; a shared mailbox as Send As, else Send
    /// on Behalf). Returns the Message-ID.
    pub fn send(self) -> Result<String> {
        let now = chrono::Local::now();
        if let Some((config, account, root)) = &self.server {
            let (mime, id) = self.build(&self.draft, now)?;
            let recipients = compose::recipients(&self.draft);
            // (an alias: the account's own address is the envelope sender, so bounces come to it)
            let sent = crate::imap_sync::send(config, root, *account, &recipients, &mime).map_err(|e| match &self.identity.alias_of {
                Some(owner) => Error::Other(format!(
                    "{e}\nThis was sent as the alias {} through {owner}'s server. Some servers send only from the address you sign in with: ask the mail provider to let {owner} send as {}.",
                    self.identity.address, self.identity.address
                )),
                None => e,
            })?;
            if let crate::imap_sync::SentCopy::NotKept(why) = sent {
                return Err(Error::Other(format!("Sent, but the copy for your Sent folder couldn't be kept: {why}")));
            }
            return Ok(id);
        }
        // Gmail (Google's own sign-in): the Gmail API sends it and keeps the copy in Sent Mail
        if self.identity.kind == "Gmail" {
            let (mime, id) = self.build(&self.draft, now)?;
            let mut client = crate::google::GoogleClient::resume(self.identity.account())?;
            // Gmail sends as an alias only once it's on Gmail's Send mail as list (else it
            // quietly puts the account's own address in From): said before anything is sent
            if let Some(owner) = &self.identity.alias_of {
                client.check_send_as(owner, &self.identity.address)?;
            }
            client.send(&mime)?;
            return Ok(id);
        }
        if !self.identity.can_send {
            return Err(Error::Other(format!("no account can send as {} yet (it's an old Eudora personality)", self.identity.address)));
        }
        // the Microsoft account the address is (several may be signed in: a work account and an
        // Outlook.com one); else the default one, for a shared mailbox it opens
        let signed_in = crate::graph::GraphClient::signed_in_accounts();
        let which = signed_in.iter().find(|a| a.eq_ignore_ascii_case(self.identity.account())).map(String::as_str);
        let mut client = crate::graph::GraphClient::resume_best(which, crate::graph::ALL_SCOPES)?; // (a personal account: its own permissions)
        let own = client.account.clone();
        let (mime, id) = self.build(&self.draft, now)?;
        if self.identity.address.eq_ignore_ascii_case(&own) {
            client.send_mime(&mime)?;
            return Ok(id);
        }
        // an alias of the user's own mailbox: one of its addresses in Microsoft 365 (checked
        // first; Exchange keeps it in From only where the organization allows sending from
        // aliases, else it puts the mailbox's main address there)
        if self.identity.alias_of.as_deref().is_some_and(|o| o.eq_ignore_ascii_case(&own)) {
            client.check_proxy_address(&self.identity.address)?;
            client.send_mime(&mime)?;
            return Ok(id);
        }
        // a shared mailbox: Send As, else Send on Behalf
        let mut shared = client.worker();
        shared.set_mailbox(Some(self.identity.account().to_string()));
        match shared.send_mime(&mime) {
            Ok(()) => Ok(id),
            Err(as_error) => {
                let on_behalf = Draft { sender: Some(own), ..self.draft.clone() };
                let (mime, id) = self.build(&on_behalf, now)?;
                client.send_mime(&mime).map(|_| id).map_err(|e| Error::Other(format!("{as_error}\nAnd on behalf of it: {e}")))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Access, Library, Silent};

    /// An .eml opened from a file (not in the library) shows, and can be answered.
    /// View ▸ Character Encoding: a text part read in the set chosen, the other parts as they were.
    #[test]
    fn a_message_can_be_read_in_another_character_set() {
        let raw = b"Subject: x\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain;\r\n charset=utf-8\r\n\r\nCaf\xe9\r\n--b\r\nContent-Type: image/png\r\n\r\nxx\r\n--b--\r\n";
        let out = super::with_charset(raw, "windows-1252").unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("Content-Type: text/plain; charset=\"windows-1252\"\r\n\r\nCaf"));
        assert!(text.contains("Content-Type: image/png"));
        assert!(text.contains("multipart/mixed; boundary=b"));
        let parsed = crate::parse::display(&out, 0);
        assert!(parsed.text.contains("Café"), "{}", parsed.text);
        assert!(super::with_charset(raw, "bad charset;").is_err());
    }

    #[test]
    fn a_message_opened_from_a_file_shows_and_can_be_answered() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let raw = b"From: Ann <ann@a.com>\r\nTo: me@x.com\r\nSubject: From a file\r\nMessage-ID: <f1@a>\r\nDate: Mon, 26 Oct 2026 10:00:00 -0400\r\n\r\nHello there\r\n".to_vec();
        let id = crate::library::open_message_file(raw);
        assert!(id < 0);
        let v = library.message_view(id).unwrap();
        assert_eq!(v.subject, "From a file");
        assert!(v.folders.is_empty() && v.account.is_none());
        let start = library.compose_start("reply", Some(id), &[]).unwrap();
        assert_eq!(start.seed.subject, "Re: From a file");
        assert!(library.message_view(-999_999).is_err(), "a number never given");
    }

    /// An account's aliases are From addresses sent through it, and a reply to mail sent to an
    /// alias is from that alias, even beside the account's own address.
    #[test]
    fn aliases_are_from_addresses_and_replies_to_them_come_from_them() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        crate::db::import_account(&library.conn, "imap", Some("pat@example.com"), "Pat", "mail.example.com:993", false, 0).unwrap();
        library.set_setting("imap-account:pat@example.com", r#"{"address":"pat@example.com","name":"Pat","server":"mail.example.com","smtp_server":"smtp.example.com"}"#).unwrap();
        library.set_aliases("pat@example.com", &[crate::aliases::Alias { address: "billing@example.com".into(), name: "Billing".into() }]).unwrap();
        let ids = library.identities().unwrap();
        let alias = ids.iter().find(|i| i.address == "billing@example.com").expect("the alias is a From address");
        assert_eq!(alias.alias_of.as_deref(), Some("pat@example.com"));
        assert_eq!(alias.account(), "pat@example.com");
        assert!(alias.can_send && alias.kind == "IMAP" && alias.name == "Billing");
        let raw = b"From: Ann <ann@a.com>\r\nTo: pat@example.com, billing@example.com\r\nSubject: Hi\r\nMessage-ID: <h1@a>\r\nDate: Mon, 26 Oct 2026 10:00:00 -0400\r\n\r\nHello\r\n".to_vec();
        let id = crate::library::open_message_file(raw);
        let start = library.compose_start("reply", Some(id), &[]).unwrap();
        assert_eq!(start.seed.to_me.as_deref(), Some("billing@example.com"), "the alias wins over the account's address");
        let all = library.compose_start("replyAll", Some(id), &[]).unwrap();
        assert!(!all.seed.cc.contains("billing") && !all.seed.to.contains("billing"), "Reply to All leaves your alias out");
        // sending from it goes through the account's server
        let draft = crate::compose::Draft { from: "billing@example.com".into(), to: "ann@a.com".into(), subject: "Re: Hi".into(), text: "ok".into(), ..Default::default() };
        let out = library.prepare_send(draft).unwrap();
        assert_eq!(out.server.as_ref().map(|s| s.0.address.as_str()), Some("pat@example.com"));
    }
}
