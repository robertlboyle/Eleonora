//! Classic Eudora's settings, without its mail. From a folder holding classic's files:
//!
//! - `eudora.ini` (over `deudora.ini`, classic's defaults file): each personality (the dominant
//! one in `[Settings]`, the others in `[Persona-<name>]`) as an IMAP / POP3 account, with its
//! servers, ports, encryption, user name, and leave-mail-on-server choice (key names from
//! classic 7.1's EudoraRes.rc: POPAccount, LoginName, PopServer, IMAPServer, UsesIMAP, POPPort,
//! IMAPPort, SSLReceiveUse, SMTPServer, SMTPPort, SSLSendUse, UseSubmissionPort,
//! SmtpAuthAllowed, LeaveMailOnServer, DeleteMailFromServer, LeaveOnServerDays). Passwords
//! aren't read from it: the user types them. - `Filters.pce`: the rules
//! (`rules::import_classic_with`), each personality's «Personality» tests named by address. -
//! The nickname database (`NNdbase.txt`, also named `NNdbase.nnt` or `NNdbase.toc`, any
//! capitals) and the `Nickname` folder's `.txt` / `.nnt` files: the nicknames, as contacts. -
//! The mailboxes (any of them, chosen one by one), each message's status, priority, and label
//! from its `.toc`, and the attachments in `Attach` / `Embedded` (`import_all`, a job). - The
//! signatures (`Sigs/*.txt`, each personality's own as its default), the labels (`[Labels]`),
//! and how often mail was checked (`CheckForMailEvery`).
//!
//! Nothing of classic's is changed: its files are only read.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use crate::cards::{Card, Labeled, Postal};
use crate::error::{Error, Result};
use crate::imap_sync::ImapConfig;
use crate::parse::decode_8bit;

/// One classic personality, and the account Eleonora would make of it.
#[derive(Clone, Debug, Serialize)]
pub struct ClassicPersonality {
    /// "Dominant" for the main one, else its name.
    pub persona: String,
    pub address: String,
    pub config: ImapConfig,
    /// Classic left this personality's mail on the server.
    pub leave_on_server: bool,
    /// An IMAP / POP3 account for this address is in Eleonora already (left as it is).
    pub exists: bool,
    /// Something changed on the way, in words ("No encryption in classic Eudora: …").
    pub notes: Vec<String>,
    /// Its signature's name (in Sigs), "" = none.
    pub signature: String,
}

/// One classic mailbox.
#[derive(Clone, Debug, Serialize)]
pub struct ClassicMailbox {
    /// As the importer finds it ("Business.fol/Clients", "In"): what `ClassicChoice::mailboxes` names.
    pub folder: String,
    /// Its plain name (Business/Clients, Inbox).
    pub shown: String,
    pub bytes: u64,
    /// Its .toc is there (each message's status, priority, and label).
    pub toc: bool,
    /// Its file as it is in the classic folder ("In.mbx", "Business.fol/Clients.mbx"), or the
    /// message files' count for loose ones: what a report names.
    pub file: String,
    /// Message files lying loose in a folder (saved messages, not a mailbox): never a .toc.
    pub loose: bool,
}

/// What's in a classic Eudora folder's settings.
#[derive(Clone, Debug, Default, Serialize)]
pub struct ClassicSettings {
    pub folder: String,
    pub personalities: Vec<ClassicPersonality>,
    /// The rules in Filters.pce (0: none there).
    pub filters: usize,
    /// The nicknames found (groups included).
    pub nicknames: usize,
    pub nickname_files: Vec<String>,
    pub mailboxes: Vec<ClassicMailbox>,
    /// Whose mail the mailboxes are (the main personality's address).
    pub owner: String,
    /// Signature names (in Sigs).
    pub signatures: Vec<String>,
    pub labels: Vec<crate::marks::LabelDef>,
    /// The words in classic's own spelling dictionary (`u*.tlx`).
    pub dictionary: usize,
    /// Its Always change pairs (UCHANGE.TLX), and the typo pairs classic came with (AUTOCORR.TLX).
    pub dictionary_pairs: usize,
    pub typos: usize,
    /// Minutes between checks in classic (0: by hand only).
    pub check_minutes: u32,
    /// Files in Attach and Embedded (attachments and pictures the mailboxes point to).
    pub attachment_files: usize,
    /// Stationery files (brought in with Tools ▸ Stationery ▸ Import Classic Stationery…).
    pub stationery: usize,
    /// The parts that aren't there or can't be read, each saying what won't be imported.
    pub missing: Vec<String>,
    /// Classic's "Delete attachments when emptying Trash" (TidyAttach) was on.
    pub tidy_attach: bool,
    /// The look-and-feel choices classic's eudora.ini (or deudora.ini) holds, for Eleonora to
    /// take on when the person wants. Only what the files set: classic writes a setting there
    /// once it's changed.
    pub look: ClassicLook,
}

/// Classic Eudora's display and keyboard choices Eleonora has its own of (None: not set, so
/// classic's default, which Eleonora's Classic Eudora look already follows).
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct ClassicLook {
    /// "Show message preview pane" (MailboxPreviewPane).
    pub preview_pane: Option<bool>,
    /// The tabs for open windows (ShowMDITaskbar).
    pub window_tabs: Option<bool>,
    /// "Map Ctrl+R to Reply to All" (ReplyToAll).
    pub ctrl_r_all: Option<bool>,
    /// Ctrl+J marks Junk rather than Filter Messages (CtrlJMapping = 1).
    pub ctrl_j_junk: Option<bool>,
    /// The font messages were shown and written in (MessageFont).
    pub message_font: Option<String>,
    /// Its size in points (MessageFontBaseSize 0 to 4 = 9, 10, 12, 14, 16: classic's font.cpp).
    pub message_font_points: Option<u32>,
}

impl ClassicLook {
    pub fn is_empty(&self) -> bool {
        *self == ClassicLook::default()
    }
}

/// The look-and-feel choices in classic's [Settings].
fn read_look(settings: &HashMap<String, String>) -> ClassicLook {
    let flag = |key: &str| settings.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()).map(|v| v != "0");
    let number = |key: &str| settings.get(key).and_then(|v| v.trim().parse::<i64>().ok());
    ClassicLook {
        preview_pane: flag("mailboxpreviewpane"),
        window_tabs: flag("showmditaskbar"),
        ctrl_r_all: flag("replytoall"),
        ctrl_j_junk: number("ctrljmapping").map(|n| n == 1),
        message_font: settings.get("messagefont").map(|v| v.trim().to_string()).filter(|v| !v.is_empty()),
        message_font_points: number("messagefontbasesize").and_then(|n| [9u32, 10, 12, 14, 16].get(usize::try_from(n).ok()?).copied()),
    }
}

/// What to bring in.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ClassicChoice {
    /// The personalities to add as accounts (by address), each with the password typed for it
    /// (none: asked when the account is first checked).
    pub accounts: Vec<AccountChoice>,
    /// Leave every POP3 account's mail on the server, whatever classic did (the "dovetail":
    /// classic Eudora still downloads it on the other computer).
    pub leave_on_server: bool,
    pub filters: bool,
    /// The account whose mailboxes the filters file into; None = each message's own account.
    pub filters_into: Option<String>,
    /// Replace Eleonora's rules with the filters (else they're added after them).
    pub replace_rules: bool,
    /// Make a mailbox a rule names when it isn't there.
    pub make_mailboxes: bool,
    /// Run the rules marked for arriving mail on new mail (from now on).
    pub run_on_arrival: bool,
    pub nicknames: bool,
    /// The account whose address book takes the nicknames (None: the first personality's
    /// account, its address book on this computer).
    pub nicknames_into: Option<i64>,
    /// Bring in mail from the mailboxes (`mailboxes`: these, None = all).
    pub mail: bool,
    pub mailboxes: Option<Vec<String>>,
    /// The mail goes into the main personality's account (its plain mailbox names; In = its
    /// Inbox) when it's here; false = an account of its own ("classic Eudora"), named as classic did.
    pub mail_into_personality: bool,
    /// Every mailbox into this account, one already here, under the mailboxes' plain
    /// names; wins over `mail_into_personality`.
    pub mail_into_account: Option<i64>,
    /// Every mailbox into the account of this personality (one added by this import, or
    /// already here), for people who want every folder under one personality.
    pub mail_into_address: Option<String>,
    /// When the mail's address has an account from somewhere else (the import's question).
    pub merge_account: Option<bool>,
    /// Each message's status, priority, and label from its mailbox's .toc.
    pub marks: bool,
    /// Ignore the .toc to bring in the "missing" messages: those a mailbox file still holds that
    /// its .toc no longer lists (moved or deleted in classic Eudora), into "Recovered from classic
    /// Eudora/<mailbox>", only those the library doesn't already have. Off (the default) = the
    /// .toc is followed wherever there is one, so mail moved in classic doesn't come in twice.
    pub ignore_toc: bool,
    /// The attachments in Attach / Embedded, joined to their messages.
    pub attachments: bool,
    pub signatures: bool,
    pub labels: bool,
    /// Classic's own spelling dictionary words added to Eleonora's (`spell_words`).
    pub dictionary: bool,
    /// With the dictionary: classic's own typo list (AUTOCORR.TLX) as Always change pairs too.
    pub typos: bool,
    /// Each new account checked as often as classic checked (the nearest of Eleonora's choices).
    pub check_every: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct AccountChoice {
    pub address: String,
    pub password: Option<String>,
}

/// What bringing them in did.
#[derive(Clone, Debug, Default, Serialize)]
pub struct ClassicApplied {
    pub accounts: Vec<String>,
    /// Accounts left alone: already in Eleonora.
    pub accounts_kept: Vec<String>,
    pub rules: usize,
    pub contacts: usize,
    /// Nicknames left out: an address already in that address book.
    pub contacts_skipped: usize,
    pub signatures: usize,
    pub labels: usize,
    /// Dictionary words and Always change pairs new to Eleonora's.
    pub dictionary: usize,
    pub dictionary_pairs: usize,
    pub notes: Vec<String>,
}

/// What `import_all` did, in words, step by step.
#[derive(Clone, Debug, Default, Serialize)]
pub struct ClassicImported {
    pub settings: ClassicApplied,
    pub mail: Option<String>,
    /// The mail brought in: messages new to Eleonora, mailboxes read, and the size of those
    /// messages as classic kept them.
    pub messages: u64,
    pub mailboxes: u64,
    pub mail_bytes: u64,
    /// Where the mail went (the account's address or name).
    pub mail_into: Option<String>,
    /// Messages given their classic status, priority, or label.
    pub marked: u64,
    pub attachments: Option<String>,
    /// The mail's address has an account from somewhere else: the mail waits for the user's
    /// answer (add to it, or keep it apart), then is imported on its own.
    pub account_exists: Option<String>,
}

type Ini = HashMap<String, HashMap<String, String>>;

/// An ini file's sections and keys (both lowercase), classic's own encoding read as Windows-1252.
fn read_ini(path: &Path, into: &mut Ini) {
    let Ok(bytes) = std::fs::read(path) else { return };
    let text = decode_8bit(&bytes);
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s.trim().to_ascii_lowercase();
            continue;
        }
        if line.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            into.entry(section.clone()).or_default().insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
}

/// The messages a classic .mbx still holds, by its .toc. Classic Eudora's Transfer and Delete take
/// a message's summary out of the .toc but leave its bytes in the .mbx until the mailbox is
/// compacted, so an .mbx can hold mail since moved to another mailbox (an In.mbx holding
/// messages also in another .mbx) or deleted. A .toc that can be read is always followed, even one
/// that seems out of date (the import log says so); None = read every message: no .toc, or one
/// that can't be read. The messages it leaves out come in only when asked
/// (`ImportOptions::classic_unlisted`, the window's Ignore TOC switch).
pub struct ClassicListed {
    starts: std::collections::HashSet<usize>,
    /// Set when few of the .toc's summaries start at a message in the file (it may be out of
    /// date): why, for the import log.
    pub doubt: Option<String>,
}

impl ClassicListed {
    pub fn of(mbx: &Path, mbox: &crate::mbox::MboxFile) -> Option<ClassicListed> {
        Self::checked(mbx, mbox).ok()
    }

    /// As `of`, and when the .toc can't be read, why (for the import log: every message in the
    /// file then comes in). `Err("")` = no .toc at all.
    pub fn checked(mbx: &Path, mbox: &crate::mbox::MboxFile) -> std::result::Result<ClassicListed, String> {
        let Some(toc) = toc_beside(mbx) else { return Err(String::new()) };
        let Some(sums) = std::fs::read(&toc).ok().and_then(|b| crate::classic_export::read_toc_any(&b)) else {
            return Err("its .toc couldn't be read".into());
        };
        // (an empty .toc beside a non-empty .mbx: everything in it was moved or deleted in
        // classic Eudora but not compacted away; followed like any other)
        let spans: std::collections::HashSet<usize> = mbox.spans(0).map(|s| s.from_line).collect();
        let starts: std::collections::HashSet<usize> = sums.iter().map(|s| s.offset as usize).collect();
        let matching = starts.iter().filter(|o| spans.contains(o)).count();
        let doubt = (matching * 10 < starts.len() * 9).then(|| {
            format!(
                "only {} of its .toc's {} summaries point at a message in the file (the .toc may be out of date or belong to another copy)",
                crate::progress::thousands(matching as u64),
                crate::progress::thousands(starts.len() as u64)
            )
        });
        Ok(ClassicListed { starts, doubt })
    }

    /// Whether the message starting at `from_line` is still in this mailbox: only when the .toc
    /// lists it. No entry in the .toc, no message: mail moved or deleted in classic Eudora stays in
    /// the .mbx (at its end too, for the newest) until the mailbox is compacted, and classic Eudora
    /// itself shows only what the .toc lists. What's left out can still come in with Ignore TOC
    /// (`ImportOptions::classic_unlisted`), into its own folder.
    pub fn keeps(&self, from_line: usize) -> bool {
        self.starts.contains(&from_line)
    }
}

/// A file's bytes; a failure names the file.
fn read_file(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|e| Error::Other(format!("{}: {e}", path.display())))
}

/// A file in `dir` by name, any case.
fn find_file(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case(name)))
}

/// The folder holding classic's files: the one given, or the folder of an eudora.ini given.
fn folder_of(path: &Path) -> PathBuf {
    if path.is_file() { path.parent().map(Path::to_path_buf).unwrap_or_default() } else { path.to_path_buf() }
}

/// An address out of "Name <address>" or a bare address.
fn address_in(value: &str) -> String {
    let v = value.trim();
    match (v.rfind('<'), v.rfind('>')) {
        (Some(a), Some(b)) if a < b => v[a + 1..b].trim().to_string(),
        _ => v.trim_matches('"').to_string(),
    }
}

/// Reads a classic Eudora folder's settings (nothing is changed). A part that's missing or can't be
/// read is left out and named in `missing`; only a folder with nothing of classic Eudora's in it is
/// an error.
pub fn read(path: &Path) -> Result<ClassicSettings> {
    read_with(path, &crate::progress::Silent)
}

/// `read`, saying how far it is at each step.
pub fn read_with(path: &Path, progress: &dyn crate::Progress) -> Result<ClassicSettings> {
    let dir = folder_of(path);
    progress.report(0, 0, &format!("Reading eudora.ini in {}", dir.display()));
    if !dir.is_dir() {
        return Err(Error::Other(format!("{} isn't a folder here", dir.display())));
    }
    let mut out = ClassicSettings { folder: dir.display().to_string(), ..Default::default() };
    let mut ini = Ini::new();
    // deudora.ini holds classic's defaults (set by an administrator); eudora.ini wins over it
    if let Some(p) = find_file(&dir, "deudora.ini") {
        if let Err(e) = std::fs::read(&p) {
            out.missing.push(format!("deudora.ini couldn't be read ({e}): classic's defaults from it are left out."));
        }
        read_ini(&p, &mut ini);
    }
    let mut ini_text = String::new();
    match find_file(&dir, "eudora.ini").map(|p| read_file(&p)) {
        Some(Ok(bytes)) => {
            ini_text = decode_8bit(&bytes).into_owned();
            read_ini(&find_file(&dir, "eudora.ini").unwrap_or_default(), &mut ini);
        }
        Some(Err(e)) => out.missing.push(format!("eudora.ini couldn't be read ({e}): no personalities (accounts), labels, or check interval will be imported.")),
        None => out.missing.push("No eudora.ini here: no personalities (accounts), labels, or check interval will be imported.".into()),
    }
    let empty = HashMap::new();
    let dominant = ini.get("settings").unwrap_or(&empty).clone();
    let mut sections: Vec<(String, HashMap<String, String>)> = vec![("Dominant".into(), dominant.clone())];
    // the names as classic wrote them, from [Personalities] when it's there
    let mut names: Vec<String> = ini.get("personalities").map(|p| p.values().filter_map(|v| v.strip_prefix("Persona-").map(str::to_string)).collect()).unwrap_or_default();
    names.sort();
    for (section, keys) in &ini {
        if let Some(rest) = section.strip_prefix("persona-") {
            let name = names.iter().find(|n| n.eq_ignore_ascii_case(rest)).cloned().unwrap_or_else(|| rest.to_string());
            sections.push((name, keys.clone()));
        }
    }
    sections[1..].sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    for (persona, keys) in sections {
        if let Some(p) = personality(&persona, &keys, &dominant) {
            if !out.personalities.iter().any(|q| q.address.eq_ignore_ascii_case(&p.address)) {
                out.personalities.push(p);
            }
        }
    }
    if !ini_text.is_empty() && out.personalities.is_empty() {
        out.missing.push("No personality in eudora.ini has an email address: no accounts will be made.".into());
    }
    match find_file(&dir, "Filters.pce") {
        None => out.missing.push("No Filters.pce here: there are no filters to import.".into()),
        Some(f) => match read_file(&f).map(|b| decode_8bit(&b).into_owned()).and_then(|t| crate::rules::import_classic_with(&t, None, &HashMap::new())) {
            Ok(rules) => out.filters = rules.len(),
            Err(e) => out.missing.push(format!("Filters.pce couldn't be read ({e}): the filters won't be imported.")),
        },
    }
    let files = nickname_files(&dir);
    let mut seen_nicks: std::collections::HashSet<String> = std::collections::HashSet::new();
    if files.is_empty() {
        out.missing.push("No nicknames here (NNdbase.txt, .nnt, or .toc, or a Nickname folder): there are none to import.".into());
    }
    for file in files {
        match read_file(&file) {
            Ok(bytes) => {
                // (each nickname once, though the database may be there under two names)
                for card in parse_nicknames(&decode_8bit(&bytes)) {
                    if seen_nicks.insert(card.nickname.to_lowercase()) {
                        out.nicknames += 1;
                    }
                }
                out.nickname_files.push(file.display().to_string());
            }
            Err(e) => out.missing.push(format!("{e}: its nicknames won't be imported.")),
        }
    }
    out.owner = out.personalities.first().map(|p| p.address.clone()).unwrap_or_default();
    match crate::sources::discover_with(&[dir.clone()], progress) {
        Ok(found) => {
            let total = found.sources.len() as u64;
            for (n, source) in found.sources.into_iter().enumerate() {
                if n % 10 == 0 {
                    progress.report(n as u64, total, &format!("Measuring the mailboxes: {} of {}", n + 1, total));
                }
                let bytes: u64 = source.files.iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum();
                let toc = matches!(source.kind, crate::sources::SourceKind::Mbox) && source.files.first().is_some_and(|f| toc_beside(f).is_some());
                let loose = matches!(source.kind, crate::sources::SourceKind::Eml);
                let shown = if source.folder.is_empty() { "Inbox".into() } else { crate::rules::plain_folder_path(&source.folder) };
                let file = if loose {
                    let first = source.files.first().and_then(|f| f.strip_prefix(&dir).ok()).map(|f| f.display().to_string()).unwrap_or_default();
                    if source.files.len() == 1 { first } else { format!("{} message files, such as {first}", source.files.len()) }
                } else {
                    source.files.first().map(|f| f.strip_prefix(&dir).unwrap_or(f).display().to_string()).unwrap_or_else(|| source.folder.clone())
                };
                out.mailboxes.push(ClassicMailbox { folder: source.folder, shown, bytes, toc, file, loose });
            }
        }
        Err(e) => out.missing.push(format!("The mailboxes couldn't be listed ({e}): no mail will be imported.")),
    }
    if out.mailboxes.is_empty() {
        out.missing.push("No mailboxes (.mbx files) here: no mail will be imported.".into());
    }
    // named,
    // and said what it means. Only
    // real mailboxes: classic's Attach and Embedded folders aren't looked at.
    // (by their files: "In.mbx", not the name they get here; loose message files never have one)
    let without: Vec<&str> = out.mailboxes.iter().filter(|m| !m.toc && !m.loose).map(|m| m.file.as_str()).collect();
    if !without.is_empty() {
        let n = without.len();
        let named = if n <= 8 { without.join(", ") } else { format!("{}, and {} more (each marked \"no .toc file\" in the list)", without[..8].join(", "), n - 8) };
        out.missing.push(format!(
            "{n} {} no .toc file beside {} .mbx file ({named}). Classic Eudora keeps each mailbox's status (read, replied), priority, and labels in a .toc file beside it; without one, {} messages still all come in, only without those marks.",
            if n == 1 { "mailbox has" } else { "mailboxes have" },
            if n == 1 { "its" } else { "their" },
            if n == 1 { "its" } else { "their" }
        ));
    }
    progress.report(0, 0, "Reading the signatures, labels, and spelling dictionaries");
    out.signatures = read_signatures(&dir).into_iter().map(|s| s.name).collect();
    out.labels = crate::marks::classic_labels(&ini_text);
    let found = crate::spell_words::read_classic(&dir);
    (out.dictionary, out.dictionary_pairs, out.typos) = (found.words.len(), found.pairs.len(), found.typos.len());
    out.check_minutes = dominant.get("checkformailevery").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    out.tidy_attach = dominant.get("tidyattach").is_some_and(|v| v.trim() != "0" && !v.trim().is_empty());
    out.look = read_look(&dominant);
    for name in ["Attach", "Embedded"] {
        progress.report(0, 0, &format!("Counting the files in {name}"));
        if let Some(sub) = find_file(&dir, name).filter(|p| p.is_dir()) {
            out.attachment_files += std::fs::read_dir(sub).map(|r| r.flatten().filter(|e| e.path().is_file()).count()).unwrap_or(0);
        }
    }
    for name in ["Stationery", "Stat"] {
        if let Some(sub) = find_file(&dir, name).filter(|p| p.is_dir()) {
            out.stationery += std::fs::read_dir(sub).map(|r| r.flatten().filter(|e| e.path().is_file()).count()).unwrap_or(0);
        }
    }
    if !out.mailboxes.is_empty() && out.attachment_files == 0 {
        out.missing.push("No Attach or Embedded folder here: attachments the old messages point to won't come in (Find Old Attachments can look for them elsewhere later).".into());
    }
    if ini_text.is_empty() && out.mailboxes.is_empty() && out.filters == 0 && out.nicknames == 0 && out.signatures.is_empty() {
        return Err(Error::Other(format!(
            "nothing of classic Eudora's is in {}: choose its own folder (the one holding eudora.ini and the .mbx mailboxes)",
            dir.display()
        )));
    }
    Ok(out)
}

/// A mailbox's .toc (same name, any case), when it's there.
fn toc_beside(mbx: &Path) -> Option<PathBuf> {
    let stem = mbx.file_stem()?.to_str()?;
    find_file(mbx.parent()?, &format!("{stem}.toc"))
}

/// Classic's signatures (`Sigs/*.txt`): an HTML one is kept between `<x-html>` tags (a styled
/// one between `<x-rich>`, its tags dropped), else it's plain text.
pub fn read_signatures(dir: &Path) -> Vec<crate::signatures::Signature> {
    let Some(sigs) = find_file(dir, "Sigs").filter(|p| p.is_dir()) else { return Vec::new() };
    let mut files: Vec<PathBuf> = std::fs::read_dir(sigs)
        .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"))).collect())
        .unwrap_or_default();
    files.sort();
    let mut out = Vec::new();
    for file in files {
        let Ok(bytes) = std::fs::read(&file) else { continue };
        let text = decode_8bit(&bytes).into_owned();
        let name = file.file_stem().and_then(|s| s.to_str()).unwrap_or("Signature").to_string();
        out.push(crate::signatures::Signature { name, html: signature_html(&text) });
    }
    out
}

fn between<'a>(text: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let a = lower.find(open)? + open.len();
    let b = lower[a..].find(close).map(|b| a + b).unwrap_or(text.len());
    Some(&text[a..b])
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn signature_html(text: &str) -> String {
    if let Some(html) = between(text, "<x-html>", "</x-html>") {
        return html.trim().to_string();
    }
    let plain = match between(text, "<x-rich>", "</x-rich>") {
        Some(rich) => {
            // enriched text: drop its formatting tags, keep the words
            let mut out = String::new();
            let mut in_tag = false;
            for c in rich.chars() {
                match c {
                    '<' => in_tag = true,
                    '>' if in_tag => in_tag = false,
                    _ if !in_tag => out.push(c),
                    _ => {}
                }
            }
            out
        }
        None => text.to_string(),
    };
    escape(plain.trim_end()).replace("\r\n", "\n").replace('\n', "<br>")
}

/// One personality's account, from its keys (a few fall back to the dominant one's).
fn personality(persona: &str, keys: &HashMap<String, String>, dominant: &HashMap<String, String>) -> Option<ClassicPersonality> {
    let get = |k: &str| keys.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let flag = |k: &str, default: bool| get(k).map(|v| v.trim() != "0").unwrap_or(default);
    let number = |k: &str| get(k).and_then(|v| v.trim().parse::<u32>().ok());
    let pop_account = get("popaccount").unwrap_or("");
    let (login, host) = pop_account.rsplit_once('@').map(|(l, h)| (l.to_string(), h.to_string())).unwrap_or((pop_account.to_string(), String::new()));
    let address = get("returnaddress").map(address_in).filter(|a| a.contains('@')).unwrap_or_else(|| pop_account.to_string());
    if !address.contains('@') {
        return None;
    }
    let mut notes = Vec::new();
    let imap = flag("usesimap", false);
    let server = if imap { get("imapserver") } else { get("popserver") }.map(str::to_string).unwrap_or(host);
    let username = get("loginname").map(str::to_string).unwrap_or(login);
    // SSLReceiveUse / SSLSendUse: 0 never, 1 if available (STARTTLS), 2 required on the
    // alternate port (TLS), 3 required (STARTTLS); classic's default is 1
    let receive = number("sslreceiveuse").unwrap_or(1);
    let security = if receive == 2 { "tls" } else { "starttls" };
    if receive == 0 {
        notes.push("Classic Eudora didn't encrypt reading mail; Eleonora asks the server for encryption (STARTTLS). If the check fails, set Security in Settings ▸ Accounts.".into());
    }
    let port = number(if imap { "imapport" } else { "popport" }).map(|p| p as u16).unwrap_or(match (imap, security) {
        (true, "tls") => 993,
        (true, _) => 143,
        (false, "tls") => 995,
        (false, _) => 110,
    });
    // sending: a personality with no SMTP server of its own sends through the dominant one's
    let smtp_raw = get("smtpserver").or_else(|| dominant.get("smtpserver").map(String::as_str).filter(|v| !v.is_empty())).unwrap_or("").trim().to_string();
    let (smtp_server, smtp_port_given) = match smtp_raw.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty() => (h.to_string(), p.parse::<u16>().ok()),
        _ => (smtp_raw.clone(), None),
    };
    let send = number("sslsenduse").unwrap_or(1);
    let smtp_security = if send == 2 { "tls" } else { "starttls" };
    let submission = flag("usesubmissionport", false);
    let smtp_port = match smtp_port_given.or_else(|| number("smtpport").map(|p| p as u16)) {
        Some(p) => p,
        None if send == 2 => 465,
        None => {
            if !submission && !smtp_server.is_empty() {
                notes.push("Classic Eudora sent mail on port 25; Eleonora uses the submission port, 587, which most providers expect today.".into());
            }
            587
        }
    };
    let leave = flag("leavemailonserver", false);
    let days = number("leaveonserverdays").unwrap_or(0);
    let pop_delete_after_days = if imap {
        None
    } else if !leave {
        Some(0)
    } else if flag("deletemailfromserver", false) && days > 0 {
        Some(days)
    } else {
        None
    };
    if !imap && flag("skipbigmessages", false) {
        notes.push("Classic Eudora skipped the rest of big messages; Eleonora downloads them whole (Skip big messages can be set in Settings ▸ Accounts).".into());
    }
    let config = ImapConfig {
        address: address.clone(),
        name: get("realname").or_else(|| dominant.get("realname").map(String::as_str)).unwrap_or("").to_string(),
        protocol: if imap { "imap" } else { "pop3" }.into(),
        server,
        port,
        security: security.into(),
        tls_level: "high".into(),
        username,
        smtp_server,
        smtp_port,
        smtp_security: smtp_security.into(),
        smtp_tls_level: "high".into(),
        smtp_username: String::new(),
        smtp_auth: Some(flag("smtpauthallowed", true)),
        pop_delete_after_days,
        pop_skip_over_mb: None,
        server_writes: None,
        // (every folder, the usual sign-in method, no POP-before-SMTP)
        ..Default::default()
    };
    if config.server.is_empty() {
        notes.push("No mail server in classic's settings: type it in Settings ▸ Accounts.".into());
    }
    let signature = if flag("usesignature", true) { get("signature").unwrap_or("").trim_end_matches(".txt").to_string() } else { String::new() };
    Some(ClassicPersonality { persona: persona.to_string(), address, config, leave_on_server: leave || imap, exists: false, notes, signature })
}

/// Classic's nickname files: the nickname database under each of its names (NNdbase.txt,
/// NNdbase.nnt, NNdbase.toc, any capitals), and each .txt / .nnt in its Nickname folder.
fn nickname_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = ["NNdbase.txt", "NNdbase.nnt", "NNdbase.toc"].iter().filter_map(|n| find_file(dir, n)).collect();
    for name in ["Nickname", "Nicknames"] {
        if let Some(sub) = find_file(dir, name).filter(|p| p.is_dir()) {
            let mut files: Vec<PathBuf> = std::fs::read_dir(&sub)
                .map(|r| {
                    r.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("nnt"))).collect()
                })
                .unwrap_or_default();
            files.sort();
            out.extend(files);
        }
    }
    out
}

/// A nickname file's entries as contacts: `alias <nick> <addresses>` and `note <nick>
/// <field:value>…<free text>` (a quoted nick may hold spaces; line breaks in a note are
/// character 3, as nickdoc.cpp keeps them). A nickname for several addresses (a group) is one
/// contact holding them all, in category "Eudora group".
pub fn parse_nicknames(text: &str) -> Vec<Card> {
    let mut order: Vec<String> = Vec::new();
    let mut aliases: HashMap<String, (String, String)> = HashMap::new();
    let mut notes: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        let (word, rest) = match line.split_once(' ') {
            Some(x) => x,
            None => continue,
        };
        let (nick, rest) = take_nick(rest);
        if nick.is_empty() {
            continue;
        }
        let key = nick.to_lowercase();
        match word {
            "alias" => {
                if !aliases.contains_key(&key) && !notes.contains_key(&key) {
                    order.push(key.clone());
                }
                aliases.insert(key, (nick, rest.trim().to_string()));
            }
            "note" => {
                if !aliases.contains_key(&key) && !notes.contains_key(&key) {
                    order.push(key.clone());
                }
                notes.insert(key, rest.to_string());
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for key in order {
        let Some((nick, addresses)) = aliases.get(&key).cloned() else { continue };
        let mut card = Card { nickname: nick.clone(), ..Default::default() };
        let list = split_list(&addresses);
        for item in &list {
            let address = address_in(item);
            if address.contains('@') && !card.emails.iter().any(|e| e.value.eq_ignore_ascii_case(&address)) {
                card.emails.push(Labeled { kind: "home".into(), value: address });
            }
        }
        let (mut fields, free) = note_fields(notes.get(&key).map(String::as_str).unwrap_or(""));
        let f = |k: &str| fields.get(k).cloned().unwrap_or_default();
        card.name = f("name");
        card.given = f("first");
        card.family = f("last");
        card.title = f("title");
        card.company = f("company");
        for (k, kind) in [("otheremail", "other")] {
            for e in f(k).split(['\n', ',']).map(str::trim).filter(|e| e.contains('@')) {
                if !card.emails.iter().any(|x| x.value.eq_ignore_ascii_case(e)) {
                    card.emails.push(Labeled { kind: kind.into(), value: e.to_string() });
                }
            }
        }
        for (k, kind) in [("phone", "home"), ("phone2", "work"), ("mobile", "mobile"), ("mobile2", "mobile"), ("fax", "home fax"), ("fax2", "work fax"), ("otherphone", "other")] {
            for p in f(k).split('\n').map(str::trim).filter(|p| !p.is_empty()) {
                card.phones.push(Labeled { kind: kind.into(), value: p.to_string() });
            }
        }
        // an "address" holding email addresses and no street ("<address:also abuse@isp.example>"):
        // the addresses are more of this contact's, the words go to the notes
        let mut extra_notes: Vec<String> = Vec::new();
        for k in ["address", "address2"] {
            let v = fields.get(k).cloned().unwrap_or_default();
            if v.contains('@') {
                let words: Vec<&str> = v.split_whitespace().collect();
                let emails: Vec<String> = words.iter().map(|w| w.trim_matches(|c: char| matches!(c, '<' | '>' | ',' | ';' | '"' | '(' | ')'))).filter(|w| w.contains('@') && w.contains('.')).map(str::to_string).collect();
                let rest: Vec<&str> = words.iter().copied().filter(|w| !w.contains('@')).collect();
                if !emails.is_empty() && !rest.iter().any(|w| w.chars().any(|c| c.is_ascii_digit())) {
                    for e in emails {
                        if !card.emails.iter().any(|x| x.value.eq_ignore_ascii_case(&e)) {
                            card.emails.push(Labeled { kind: "other".into(), value: e });
                        }
                    }
                    extra_notes.push(v.clone());
                    fields.remove(k);
                }
            }
        }
        let f = |k: &str| fields.get(k).cloned().unwrap_or_default();
        for (suffix, kind) in [("", "home"), ("2", "work")] {
            let postal = Postal {
                kind: kind.into(),
                street: f(&format!("address{suffix}")),
                city: f(&format!("city{suffix}")),
                region: f(&format!("state{suffix}")),
                postal_code: f(&format!("zip{suffix}")),
                country: f(&format!("country{suffix}")),
            };
            if [&postal.street, &postal.city, &postal.region, &postal.postal_code, &postal.country].iter().any(|s| !s.trim().is_empty()) {
                card.addresses.push(postal);
            }
        }
        for k in ["web", "web2", "otherweb"] {
            for w in f(k).split('\n').map(str::trim).filter(|w| !w.is_empty()) {
                card.websites.push(w.to_string());
            }
        }
        card.notes = [free.trim().to_string()].into_iter().chain(extra_notes).filter(|n| !n.is_empty()).collect::<Vec<_>>().join("\n");
        if card.emails.len() > 1 && card.name.is_empty() && card.given.is_empty() && card.family.is_empty() && list.len() > 1 {
            card.categories.push("Eudora group".into());
        }
        if card.name.is_empty() && card.given.is_empty() && card.family.is_empty() {
            card.name = nick;
        }
        out.push(card);
    }
    out
}

/// The nickname at the start (quoted when it holds spaces) and what follows it.
fn take_nick(rest: &str) -> (String, &str) {
    let rest = rest.trim_start();
    if let Some(r) = rest.strip_prefix('"') {
        match r.find('"') {
            Some(end) => (r[..end].to_string(), &r[end + 1..]),
            None => (r.to_string(), ""),
        }
    } else {
        match rest.split_once([' ', '\t']) {
            Some((n, r)) => (n.to_string(), r),
            None => (rest.to_string(), ""),
        }
    }
}

/// A list of addresses split at commas outside quotes and <>.
fn split_list(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut cur, mut quote, mut angle) = (String::new(), false, false);
    for c in s.chars() {
        match c {
            '"' => quote = !quote,
            '<' => angle = true,
            '>' => angle = false,
            ',' if !quote && !angle => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out.into_iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// A note's `<field:value>` pieces (lowercase names; character 3 as line breaks) and the free
/// text around them.
fn note_fields(note: &str) -> (HashMap<String, String>, String) {
    let note = note.replace('\u{3}', "\n");
    let mut fields = HashMap::new();
    let mut free = String::new();
    let mut rest = note.as_str();
    while let Some(start) = rest.find('<') {
        let after = &rest[start + 1..];
        let field = after.find(':').filter(|&c| after[..c].chars().all(|ch| ch.is_ascii_alphanumeric()) && c > 0);
        match (field, after.find('>')) {
            (Some(c), Some(end)) if c < end => {
                free.push_str(&rest[..start]);
                fields.insert(after[..c].to_ascii_lowercase(), after[c + 1..end].trim().to_string());
                rest = &after[end + 1..];
            }
            _ => {
                free.push_str(&rest[..start + 1]);
                rest = after;
            }
        }
    }
    free.push_str(rest);
    (fields, free.trim().to_string())
}

impl crate::Library {
    /// A classic Eudora folder's settings, each personality marked when Eleonora has it already.
    pub fn classic_settings(&self, path: &Path) -> Result<ClassicSettings> {
        self.classic_settings_with(path, &crate::progress::Silent)
    }

    /// `classic_settings`, saying how far it is.
    pub fn classic_settings_with(&self, path: &Path, progress: &dyn crate::Progress) -> Result<ClassicSettings> {
        let mut settings = read_with(path, progress)?;
        for p in &mut settings.personalities {
            p.exists = self.imap_account_id(&p.address)?.is_some();
        }
        Ok(settings)
    }

    /// Brings in what was chosen of a classic Eudora folder's settings (its files only read).
    pub fn apply_classic_settings(&self, path: &Path, choice: &ClassicChoice) -> Result<ClassicApplied> {
        let settings = self.classic_settings(path)?;
        let dir = folder_of(path);
        let mut done = ClassicApplied::default();
        for chosen in &choice.accounts {
            let Some(p) = settings.personalities.iter().find(|p| p.address.eq_ignore_ascii_case(&chosen.address)) else {
                done.notes.push(format!("{}: not among classic's personalities", chosen.address));
                continue;
            };
            if p.exists {
                done.accounts_kept.push(p.address.clone());
                continue;
            }
            let mut config = p.config.clone();
            if choice.leave_on_server && config.is_pop3() {
                config.pop_delete_after_days = None;
            }
            if let Err(e) = self.save_imap_account(&config, chosen.password.as_deref(), None) {
                done.notes.push(format!("{} couldn't be added as an account ({e}): add it in Settings ▸ Accounts.", p.address));
                continue;
            }
            for n in &p.notes {
                done.notes.push(format!("{}: {n}", p.address));
            }
            done.accounts.push(p.address.clone());
        }
        // classic compares a personality's name; Eleonora the account's address
        let personas: HashMap<String, String> = settings.personalities.iter().map(|p| (p.persona.to_lowercase(), p.address.clone())).collect();
        let filters = || -> Result<Vec<crate::rules::Rule>> {
            let f = find_file(&dir, "Filters.pce").ok_or_else(|| Error::Other("there's no Filters.pce".into()))?;
            crate::rules::import_classic_with(&decode_8bit(&read_file(&f)?), choice.filters_into.as_deref(), &personas)
        };
        if choice.filters {
            match filters() {
                Err(e) => done.notes.push(format!("The filters weren't imported: {e}.")),
                Ok(new) => {
                let mut rules = if choice.replace_rules { Vec::new() } else { self.rules()? };
                let read = new.len();
                let same = crate::rules::add_new_rules(&mut rules, new);
                done.rules = read - same;
                if same > 0 {
                    done.notes.push(format!("{same} of the {read} filters were already in your rules, so they weren't added again."));
                }
                self.set_rules(&rules)?;
                if choice.make_mailboxes {
                    self.set_rules_make_mailboxes(true)?;
                }
                if choice.run_on_arrival {
                    self.set_setting(crate::rules::INCOMING_ON_KEY, "on")?;
                }
                }
            }
        }
        if choice.signatures {
            let found = read_signatures(&dir);
            if found.is_empty() {
                done.notes.push("No signatures were found in the Sigs folder, so none were imported.".into());
            }
            let mut sigs = self.signatures()?;
            for sig in found {
                if sigs.list.iter().any(|s| s.name.eq_ignore_ascii_case(&sig.name)) {
                    done.notes.push(format!("A signature called {} is here already: left as it is.", sig.name));
                    continue;
                }
                sigs.list.push(sig);
                done.signatures += 1;
            }
            for p in &settings.personalities {
                if let Some(sig) = sigs.list.iter().find(|s| !p.signature.is_empty() && s.name.eq_ignore_ascii_case(&p.signature)).map(|s| s.name.clone()) {
                    sigs.defaults.entry(p.address.to_lowercase()).or_insert(sig.clone());
                    if p.persona == "Dominant" && sigs.fallback.is_empty() {
                        sigs.fallback = sig;
                    }
                }
            }
            self.set_signatures(&sigs)?;
        }
        if choice.labels && settings.labels.is_empty() {
            done.notes.push("eudora.ini names no labels, so the label list stays as it is.".into());
        }
        if choice.labels && !settings.labels.is_empty() {
            self.set_label_list(&settings.labels, &[])?;
            done.labels = settings.labels.len();
        }
        if choice.dictionary {
            let (added, pairs, _) = self.import_classic_spelling(&dir, choice.typos)?;
            done.dictionary = added;
            done.dictionary_pairs = pairs;
        }
        if choice.check_every && settings.check_minutes > 0 {
            // the nearest of Eleonora's choices
            let minutes = *crate::graph_sync::CHECK_CHOICES
                .iter()
                .filter(|c| **c != crate::graph_sync::MANUAL)
                .min_by_key(|c| (**c as i64 - settings.check_minutes as i64).abs())
                .unwrap_or(&5);
            for address in &done.accounts {
                crate::graph_sync::set_check_minutes(self, address, minutes)?;
            }
        }
        if choice.nicknames {
            // none chosen: the first personality's account here (an address book on this computer)
            let first = settings.personalities.iter().find_map(|p| self.imap_account_id(&p.address).ok().flatten());
            let target = match choice.nicknames_into.or(first) {
                Some(account) => self.contact_targets()?.into_iter().find(|t| t.account == account),
                None => None,
            };
            let files = nickname_files(&dir);
            if files.is_empty() {
                done.notes.push("No nickname files were found (NNdbase.txt, .nnt, or .toc, or a Nickname folder), so no contacts were imported.".into());
            } else if target.is_none() {
                done.notes.push("The nicknames weren't imported: there's no address book to put them in (add an account, then import again with only Nicknames ticked).".into());
            }
            if let Some(target) = target.filter(|_| !files.is_empty()) {
            let account = target.account;
            let mut have: std::collections::HashSet<String> =
                self.cards("", Some(account))?.iter().flat_map(|r| r.card.emails.iter().map(|e| e.value.to_lowercase())).collect();
            let tx = self.conn.unchecked_transaction()?;
            for file in files {
                let bytes = match read_file(&file) {
                    Ok(b) => b,
                    Err(e) => {
                        done.notes.push(format!("{e}: its nicknames weren't imported."));
                        continue;
                    }
                };
                for card in parse_nicknames(&decode_8bit(&bytes)) {
                    if !card.emails.is_empty() && card.emails.iter().all(|e| have.contains(&e.value.to_lowercase())) {
                        done.contacts_skipped += 1;
                        continue;
                    }
                    for e in &card.emails {
                        have.insert(e.value.to_lowercase());
                    }
                    self.create_card(account, &target.book, &card)?;
                    done.contacts += 1;
                }
            }
            tx.commit()?;
            }
        }
        Ok(done)
    }
}

/// Everything chosen of a classic Eudora folder, in order: the settings (accounts, filters,
/// nicknames, signatures, labels), then the mailboxes' mail, each message's status, priority,
/// and label from the .toc files, and the attachments in Attach / Embedded. A job: progress says
/// which step of how many.
pub fn import_all(library: &mut crate::Library, path: &Path, choice: &ClassicChoice, progress: &dyn crate::Progress) -> Result<ClassicImported> {
    let dir = folder_of(path);
    let steps = 1 + [choice.mail, choice.mail && choice.marks, choice.attachments].iter().filter(|b| **b).count();
    let mut step = 0;
    let mut next = |what: &str| {
        step += 1;
        progress.report(0, 0, &format!("Step {step} of {steps}: {what}"));
    };
    next("accounts, filters, nicknames, and other settings");
    let settings = library.apply_classic_settings(&dir, choice)?;
    let mut out = ClassicImported { settings, ..Default::default() };
    // a step that can't be done says so, and the next one goes on
    if choice.mail {
        next("mail from the mailboxes");
        let found = read(&dir).ok();
        let owner = found.as_ref().map(|f| f.owner.clone()).unwrap_or_default();
        let here: Vec<String> = found.as_ref().map(|f| f.mailboxes.iter().map(|m| m.folder.clone()).collect()).unwrap_or_default();
        let mut wanted = choice.mailboxes.clone();
        if let Some(list) = &mut wanted {
            let gone: Vec<String> = list.iter().filter(|m| !here.contains(m)).cloned().collect();
            if !gone.is_empty() {
                out.settings.notes.push(format!("Not found, so not imported: {}.", gone.join(", ")));
                list.retain(|m| here.contains(m));
            }
        }
        if here.is_empty() || wanted.as_ref().is_some_and(|w| w.is_empty()) {
            out.settings.notes.push("No mail was imported: none of the mailboxes chosen are in that folder.".into());
        } else {
            let chosen = match (&choice.mail_into_account, &choice.mail_into_address) {
                (Some(id), _) => Some(*id),
                (None, Some(address)) => library.account_id_of(address)?,
                _ => None,
            };
            if chosen.is_none() && (choice.mail_into_account.is_some() || choice.mail_into_address.is_some()) {
                out.settings.notes.push("The account chosen for the mail isn't here, so the mail went into the main personality's account.".into());
            }
            let into = match chosen {
                Some(id) => Some(id),
                None if choice.mail_into_personality && !owner.is_empty() => library.imap_account_id(&owner)?,
                None => None,
            };
            out.mail_into = match into {
                Some(id) => library.account_name_of(id)?,
                None => None,
            };
            if choice.mail_into_personality && chosen.is_none() && into.is_none() {
                let who = if owner.is_empty() { "The main personality".to_string() } else { owner.clone() };
                out.settings.notes.push(format!("{who} isn't an account here, so the mail went into an account of its own (classic Eudora)."));
            }
            let options = crate::ImportOptions { only: wanted.clone(), into_account: into, merge_account: choice.merge_account, classic_unlisted: choice.ignore_toc, ..Default::default() };
            match crate::import(library, &[dir.clone()], &options, progress) {
                Ok(r) => {
                    let c = &r.counts;
                    (out.messages, out.mailboxes, out.mail_bytes) = (c.imported, r.sources as u64, c.bytes);
                    out.mail = Some(format!(
                        "{} mailboxes: {} messages read, {} new, {} already here, {} merged with copies from elsewhere, {} unreadable (kept as text)",
                        r.sources, c.seen, c.imported, c.duplicates + c.new_locations, c.merged, c.unreadable
                    ));
                    if c.unlisted > 0 {
                        let new = c.unlisted.saturating_sub(c.recovered_already);
                        out.settings.notes.push(format!(
                            "{} message{} no longer in a mailbox's .toc (moved or deleted in classic Eudora) {} brought in too: {} new, in “{}”; {} left out because the library already has {} (moved to another mailbox in classic Eudora).",
                            crate::progress::thousands(c.unlisted),
                            if c.unlisted == 1 { "" } else { "s" },
                            if c.unlisted == 1 { "was" } else { "were" },
                            crate::progress::thousands(new),
                            crate::import::RECOVERED_FOLDER,
                            crate::progress::thousands(c.recovered_already),
                            if c.recovered_already == 1 { "it" } else { "them" },
                        ));
                    }
                    if c.left_in_classic > 0 {
                        out.settings.notes.push(format!(
                            "{} message{} left out: still in a mailbox file but no longer in its .toc, so moved to another mailbox or deleted in classic Eudora (classic leaves their bytes behind until the mailbox is compacted).",
                            c.left_in_classic,
                            if c.left_in_classic == 1 { " was" } else { "s were" }
                        ));
                    }
                    if r.canceled {
                        return Ok(out);
                    }
                    if choice.marks {
                        // the mailboxes chosen that have no .toc, every one by name
                        let without: Vec<String> = found
                            .as_ref()
                            .map(|f| f.mailboxes.iter().filter(|m| !m.toc && !m.loose && wanted.as_ref().is_none_or(|w| w.contains(&m.folder))).map(|m| m.file.clone()).collect())
                            .unwrap_or_default();
                        if !without.is_empty() {
                            out.settings.notes.push(format!(
                                "{} {} no .toc file ({}). Classic Eudora keeps each mailbox's status (read, replied), priority, and labels in a .toc file beside it; {} messages all came in, only without those marks.",
                                without.len(),
                                if without.len() == 1 { "mailbox has" } else { "mailboxes have" },
                                without.join(", "),
                                if without.len() == 1 { "its" } else { "their" }
                            ));
                        }
                        next("status, priority, and labels from the .toc files");
                        match library.classic_marks(&dir, wanted.as_deref(), progress) {
                            Ok((marked, notes)) => {
                                out.marked = marked;
                                out.settings.notes.extend(notes);
                            }
                            Err(e) => out.settings.notes.push(format!("Classic's status, priority, and labels weren't brought in: {e}.")),
                        }
                    }
                }
                Err(crate::Error::Canceled) => return Ok(out),
                // the address has an account from somewhere else: the window asks, then imports
                // only the mail again
                Err(e @ crate::Error::AccountExists { .. }) => out.account_exists = Some(e.to_string()),
                Err(e) => out.settings.notes.push(format!("The mail wasn't imported: {e}.")),
            }
        }
    }
    if choice.attachments {
        next("attachments in Attach and Embedded");
        match library.find_old_attachments(&[dir.clone()], progress) {
            Ok(r) => out.attachments = Some(format!("{} found on disk, {} still missing", r.found_on_disk + r.found_in_copies, r.missing)),
            Err(e) => out.settings.notes.push(format!("The attachments weren't brought in: {e}.")),
        }
    }
    Ok(out)
}

impl crate::Library {
    /// Gives imported classic mail its status (unread, replied, forwarded, redirected),
    /// priority, and label from each mailbox's .toc: a message is found by its exact bytes, its
    /// summary by where it starts in the .mbx (else by its place, when the counts agree). Only
    /// this library changes (never a server). Returns how many messages changed.
    pub fn classic_marks(&self, path: &Path, only: Option<&[String]>, progress: &dyn crate::Progress) -> Result<(u64, Vec<String>)> {
        let mut notes = Vec::new();
        let dir = folder_of(path);
        // classic's label n, named as the settings file names it (crate::marks::classic_labels)
        let ini_text = find_file(&dir, "eudora.ini").and_then(|p| std::fs::read(p).ok()).map(|b| decode_8bit(&b).into_owned()).unwrap_or_default();
        let labels = crate::marks::classic_labels(&ini_text);
        let label_name = |n: i16| labels.get(n as usize - 1).map(|l| l.name.clone()).unwrap_or_else(|| format!("Label {n}"));
        let mut used_labels: std::collections::BTreeSet<i16> = Default::default();
        let found = crate::sources::discover_with(&[dir.clone()], progress)?;
        let sources: Vec<_> = found
            .sources
            .into_iter()
            .filter(|s| matches!(s.kind, crate::sources::SourceKind::Mbox))
            .filter(|s| only.is_none_or(|o| o.iter().any(|f| f == &s.folder)))
            .collect();
        let mut changed = 0u64;
        let mut unreadable: Vec<String> = Vec::new();
        for (i, source) in sources.iter().enumerate() {
            progress.report(i as u64, sources.len() as u64, &format!("Status, priority, and labels: mailbox {} of {} ({})", i + 1, sources.len(), source.folder));
            if progress.canceled() {
                break;
            }
            let mbx = &source.files[0];
            let Some(toc) = toc_beside(mbx) else { continue };
            let sums = match read_file(&toc).map(|b| crate::classic_export::read_toc_any(&b)) {
                Ok(Some(sums)) => sums,
                Ok(None) => {
                    unreadable.push(crate::rules::plain_folder_path(&source.folder));
                    continue;
                }
                Err(e) => {
                    notes.push(format!("{e}: {}'s messages keep no classic status, priority, or labels.", source.folder));
                    continue;
                }
            };
            let by_offset: HashMap<u32, &crate::classic_export::Summary> = sums.iter().map(|s| (s.offset, s)).collect();
            let mbox = match crate::mbox::MboxFile::open(mbx) {
                Ok(m) => m,
                Err(e) => {
                    notes.push(format!("{} couldn't be read again for its .toc ({e}).", source.folder));
                    continue;
                }
            };
            let spans: Vec<_> = mbox.spans(0).collect();
            let by_place = spans.len() == sums.len();
            let tx = self.conn.unchecked_transaction()?;
            for (k, span) in spans.into_iter().enumerate() {
                let sum = by_offset.get(&(span.from_line as u32)).copied().or_else(|| by_place.then(|| &sums[k]));
                let Some(sum) = sum else { continue };
                let m = mbox.message(span);
                let hash = *blake3::hash(&m.raw).as_bytes();
                let Some(id) = self.conn.query_row("SELECT message FROM copies WHERE content_hash = ?1", [&hash[..]], |r| r.get::<_, i64>(0)).optional()? else { continue };
                let flags: i64 = self.conn.query_row("SELECT flags FROM messages WHERE id = ?1", [id], |r| r.get(0))?;
                let status = match sum.state {
                    0 => Some(crate::marks::UNREAD),
                    1 => Some(0),
                    2 => Some(crate::marks::REPLIED),
                    3 => Some(crate::marks::FORWARDED),
                    4 => Some(crate::marks::REDIRECTED),
                    _ => None,
                };
                let mut new = flags;
                if let Some(bits) = status {
                    new = (new & !(crate::marks::UNREAD | crate::marks::REPLIED | crate::marks::FORWARDED | crate::marks::REDIRECTED)) | bits;
                }
                if (1..=5).contains(&sum.priority) && sum.priority != 3 {
                    new = crate::marks::with_priority(new, Some(sum.priority as u8));
                }
                let mut touched = false;
                // a message with no Date header (classic's own sent mail) is dated by its "From "
                // line, read as this computer's local time: classic shows that time. The .toc's
                // seconds only fill in a date nothing else gave (they had put sent mail hours
                // after classic's own time, out of order among the replies).
                if sum.seconds > 0 && crate::parse::raw_header(&m.raw, "Date").is_none() {
                    let n = self.conn.execute(
                        "UPDATE messages SET date = ?2 WHERE id = ?1 AND date != ?2 AND (date = 0 OR date_source NOT IN (?3, ?4, ?5))",
                        rusqlite::params![id, sum.seconds, crate::parse::DateSource::Header.code(), crate::parse::DateSource::Received.code(), crate::parse::DateSource::Envelope.code()],
                    )?;
                    if n > 0 {
                        self.conn.execute("INSERT OR IGNORE INTO index_pending (message) VALUES (?1)", [id])?;
                        touched = true;
                    }
                }
                if new != flags {
                    self.conn.execute("UPDATE messages SET flags = ?2 WHERE id = ?1", rusqlite::params![id, new])?;
                    touched = true;
                }
                if (1..=7).contains(&sum.label) {
                    used_labels.insert(sum.label);
                    touched |= self.conn.execute("INSERT OR IGNORE INTO categories (message, label) VALUES (?1, ?2)", rusqlite::params![id, label_name(sum.label)])? > 0;
                }
                if touched {
                    changed += 1;
                }
            }
            tx.commit()?;
        }
        // every label given to a message is in the label list with classic's color, even when
        // the label list wasn't brought in: else its rows were drawn gray, as a label Eleonora
        // doesn't know (labeled messages weren't colored at all)
        if !used_labels.is_empty() {
            let mut list = self.label_list()?;
            let mut added = false;
            for n in &used_labels {
                let Some(def) = labels.get(*n as usize - 1) else { continue };
                match list.iter_mut().find(|l| l.name.eq_ignore_ascii_case(&def.name)) {
                    // (a label shown only because messages carry it: gray until now)
                    Some(l) if l.color.eq_ignore_ascii_case("#808080") && !def.color.eq_ignore_ascii_case("#808080") => {
                        l.color = def.color.clone();
                        added = true;
                    }
                    Some(_) => {}
                    None => {
                        list.push(def.clone());
                        added = true;
                    }
                }
            }
            if added {
                self.set_setting(crate::marks::LABELS_KEY, &serde_json::to_string(&list)?)?;
            }
        }
        if !unreadable.is_empty() {
            // (one note, not one per mailbox: the mail itself came in either way)
            let shown: Vec<&str> = unreadable.iter().take(10).map(String::as_str).collect();
            notes.push(format!(
                "{} mailbox{}' .toc file{} too damaged to read ({}{}): {} mail came in, without classic's status, priority, and labels.",
                unreadable.len(),
                if unreadable.len() == 1 { "" } else { "es" },
                if unreadable.len() == 1 { " is" } else { "s are" },
                shown.join(", "),
                if unreadable.len() > shown.len() { ", …" } else { "" },
                if unreadable.len() == 1 { "its" } else { "their" },
            ));
        }
        Ok((changed, notes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INI: &str = "[Settings]\r\nPOPAccount=ann@pop.example.com\r\nRealName=Ann Smith\r\nReturnAddress=Ann Smith <ann@example.com>\r\nSMTPServer=smtp.example.com\r\nLeaveMailOnServer=1\r\nSSLReceiveUse=2\r\nSavePasswordText=c2VjcmV0\r\n[Personalities]\r\nPersona1=Persona-Work\r\n[Persona-Work]\r\nPOPAccount=ann.w@imap.work.com\r\nUsesIMAP=1\r\nUsesPOP=0\r\nReturnAddress=ann@work.com\r\n";

    fn folder(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            let p = dir.path().join(name);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        dir
    }

    #[test]
    fn personalities_become_accounts_with_their_servers() {
        let dir = folder(&[("eudora.ini", INI), ("deudora.ini", "[Settings]\r\nSMTPAuthAllowed=0\r\nRealName=Default Name\r\n")]);
        let s = read(dir.path()).unwrap();
        assert_eq!(s.personalities.len(), 2);
        let ann = &s.personalities[0];
        assert_eq!((ann.persona.as_str(), ann.address.as_str()), ("Dominant", "ann@example.com"));
        let c = &ann.config;
        assert_eq!((c.protocol.as_str(), c.server.as_str(), c.port, c.security.as_str(), c.username.as_str()), ("pop3", "pop.example.com", 995, "tls", "ann"));
        assert_eq!((c.smtp_server.as_str(), c.smtp_port, c.smtp_auth), ("smtp.example.com", 587, Some(false)));
        assert_eq!(c.name, "Ann Smith");
        assert_eq!(c.pop_delete_after_days, None, "classic left it on the server");
        let work = &s.personalities[1];
        assert_eq!((work.persona.as_str(), work.config.protocol.as_str(), work.config.server.as_str(), work.config.port), ("Work", "imap", "imap.work.com", 143));
        assert_eq!(work.config.smtp_server, "smtp.example.com", "a personality without an SMTP server sends through the dominant one's");
    }

    #[test]
    fn the_look_and_feel_classic_was_set_to_is_read() {
        let ini = "[Settings]\r\nReturnAddress=a@x.com\r\nMailboxPreviewPane=0\r\nShowMDITaskbar=1\r\nReplyToAll=1\r\nCtrlJMapping=1\r\nMessageFont=Georgia\r\nMessageFontBaseSize=3\r\n";
        let dir = folder(&[("eudora.ini", ini)]);
        let look = read(dir.path()).unwrap().look;
        assert_eq!(look, ClassicLook {
            preview_pane: Some(false),
            window_tabs: Some(true),
            ctrl_r_all: Some(true),
            ctrl_j_junk: Some(true),
            message_font: Some("Georgia".into()),
            message_font_points: Some(14),
        });
        // nothing set: nothing to take on
        let dir = folder(&[("eudora.ini", "[Settings]\r\nReturnAddress=a@x.com\r\n")]);
        assert!(read(dir.path()).unwrap().look.is_empty());
    }

    #[test]
    fn pop3_delete_choices_follow_classic() {
        let ini = "[Settings]\r\nPOPAccount=a@pop.x.com\r\nReturnAddress=a@x.com\r\nLeaveMailOnServer=0\r\n[Persona-B]\r\nPOPAccount=b@pop.x.com\r\nReturnAddress=b@x.com\r\nLeaveMailOnServer=1\r\nDeleteMailFromServer=1\r\nLeaveOnServerDays=7\r\n";
        let dir = folder(&[("Eudora.INI", ini)]);
        let s = read(&dir.path().join("Eudora.INI")).unwrap();
        assert_eq!(s.personalities[0].config.pop_delete_after_days, Some(0));
        assert_eq!(s.personalities[1].config.pop_delete_after_days, Some(7));
    }

    #[test]
    fn a_nickname_with_spaces_and_an_address_note_reads_as_classic_wrote_it() {
        // from a real classic nickname database
        let text = "alias \"Acme help desk\" help@isp.example\r\nnote \"Acme help desk\" <address:also abuse@isp.example><phone:555-0142><name:Acme help desk>\r\n";
        let cards = parse_nicknames(text);
        assert_eq!(cards.len(), 1);
        let c = &cards[0];
        assert_eq!(c.nickname, "Acme help desk");
        assert_eq!(c.name, "Acme help desk");
        let emails: Vec<&str> = c.emails.iter().map(|e| e.value.as_str()).collect();
        assert_eq!(emails, ["help@isp.example", "abuse@isp.example"]);
        assert_eq!(c.phones.len(), 1);
        assert_eq!(c.phones[0].value, "555-0142");
        assert!(c.addresses.is_empty(), "{:?}", c.addresses);
        assert!(c.notes.contains("also abuse@isp.example"));
    }

    #[test]
    fn every_name_of_the_nickname_database_is_found() {
        let dir = std::env::temp_dir().join(format!("eleonora-nn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Nickname")).unwrap();
        for n in ["nndbase.NNT", "NNdbase.toc", "Nickname/friends.nnt", "Nickname/work.txt", "Nickname/skip.doc"] {
            std::fs::write(dir.join(n), "alias a a@b.c\r\n").unwrap();
        }
        let names: Vec<String> = nickname_files(&dir).iter().map(|p| p.file_name().unwrap().to_string_lossy().to_lowercase()).collect();
        assert_eq!(names, ["nndbase.nnt", "nndbase.toc", "friends.nnt", "work.txt"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nicknames_read_with_their_notes_and_groups() {
        let text = "alias ann ann@example.com\r\nnote ann <name:Ann Smith><phone:555-1212><company:Acme><otheremail:a2@x.com>Met at the fair\u{3}in 1999\r\nalias \"the team\" bob@x.com, \"Cy D\" <cy@x.com>\r\n";
        let cards = parse_nicknames(text);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].name, "Ann Smith");
        assert_eq!(cards[0].emails.iter().map(|e| e.value.as_str()).collect::<Vec<_>>(), vec!["ann@example.com", "a2@x.com"]);
        assert_eq!(cards[0].phones[0].value, "555-1212");
        assert_eq!(cards[0].company, "Acme");
        assert_eq!(cards[0].notes, "Met at the fair\nin 1999");
        assert_eq!(cards[1].nickname, "the team");
        assert_eq!(cards[1].emails.len(), 2);
        assert_eq!(cards[1].categories, vec!["Eudora group".to_string()]);
    }

    #[test]
    fn everything_comes_in_and_filters_find_or_make_their_mailboxes() {
        let filters = "3\r\nrule Work mail\r\nincoming\r\nheader «Personality»\r\nverb is\r\nvalue Work\r\nconjunction ignore\r\nheader \r\nverb contains\r\nvalue \r\ntransfer Business.fol\\Clients.mbx\r\n";
        let dir = folder(&[("eudora.ini", INI), ("Filters.pce", filters), ("Nickname/Friends.txt", "alias ann ann@friend.com\r\n")]);
        let lib_dir = tempfile::tempdir().unwrap();
        let library = crate::Library::open(&lib_dir.path().join("lib"), crate::library::Access::Write, &crate::progress::Silent).unwrap();
        let s = library.classic_settings(dir.path()).unwrap();
        assert_eq!((s.filters, s.nicknames), (1, 1));
        let choice = ClassicChoice {
            accounts: s.personalities.iter().map(|p| AccountChoice { address: p.address.clone(), password: None }).collect(),
            leave_on_server: true,
            filters: true,
            make_mailboxes: true,
            run_on_arrival: true,
            nicknames: true,
            ..Default::default()
        };
        // the nicknames need an address book: a POP3 account's, on this computer
        let mut choice = choice;
        let done = library.apply_classic_settings(dir.path(), &ClassicChoice { nicknames: false, ..choice.clone() }).unwrap();
        assert_eq!(done.accounts.len(), 2);
        let ann = library.imap_account_id("ann@example.com").unwrap().unwrap();
        choice.accounts.clear();
        choice.filters = false;
        choice.nicknames_into = Some(ann);
        let again = library.apply_classic_settings(dir.path(), &choice).unwrap();
        assert_eq!((again.contacts, again.accounts.len()), (1, 0));
        assert_eq!(library.cards("", Some(ann)).unwrap().len(), 1);
        let pending: i64 = library.conn.query_row("SELECT COUNT(*) FROM pending_ops WHERE kind LIKE 'card-%'", [], |r| r.get(0)).unwrap();
        assert_eq!(pending, 0, "a POP3 account's address book stays on this computer");
        // the filter names the personality by address and files into the message's own account
        let rules = library.rules().unwrap();
        assert_eq!(rules[0].tests[0].value, "ann@work.com");
        assert!(matches!(&rules[0].actions[0], crate::rules::Action::Transfer { account: None, .. }));
        let inbox = crate::db::ensure_folder(&library.conn, ann, "Inbox").unwrap();
        let made = library.rule_folder_for_test("Business.fol/Clients", inbox).unwrap().unwrap();
        let path: String = library.conn.query_row("SELECT path FROM folders WHERE id = ?1", [made], |r| r.get(0)).unwrap();
        assert_eq!(path, "Business/Clients");
        assert_eq!(library.rule_folder_for_test("BUSINESS.FOL/Clients", inbox).unwrap(), Some(made), "found again under either name");
    }

    #[test]
    fn chosen_mailboxes_come_into_the_personality_with_their_toc_marks() {
        let msg = |n: u32, subject: &str| format!("From ???@??? Mon Jan 01 00:00:0{n} 2001\r\nFrom: Bob <bob@x.com>\r\nTo: ann@example.com\r\nSubject: {subject}\r\nMessage-ID: <{n}@x.com>\r\nDate: Mon, 1 Jan 2001 00:00:0{n} +0000\r\n\r\nHello {n}\r\n\r\n");
        let (a, b) = (msg(1, "First"), msg(2, "Second"));
        let mbx = format!("{a}{b}");
        let sums = vec![
            crate::classic_export::Summary { offset: 0, length: a.len() as u32, state: 0, priority: 1, label: 2, ..Default::default() },
            crate::classic_export::Summary { offset: a.len() as u32, length: b.len() as u32, state: 2, priority: 3, label: 0, ..Default::default() },
        ];
        let toc = crate::classic_export::toc_bytes("In", 0, mbx.len() as u64, &sums);
        let ini = format!("{INI}[Labels]\r\nLabel2=255,0,0,Important!!!\r\n");
        let dir = folder(&[("eudora.ini", &ini), ("In.mbx", &mbx), ("Business.fol/Clients.mbx", &msg(3, "Third")), ("Sigs/Standard.txt", "Ann\r\nAcme & Co")]);
        std::fs::write(dir.path().join("In.toc"), toc).unwrap();
        let s = read(dir.path()).unwrap();
        let shown: Vec<(&str, &str, bool)> = s.mailboxes.iter().map(|m| (m.folder.as_str(), m.shown.as_str(), m.toc)).collect();
        assert!(shown.contains(&("In", "Inbox", true)), "{shown:?}");
        assert!(shown.iter().any(|(_, plain, _)| *plain == "Business/Clients"), "{shown:?}");
        assert_eq!(s.signatures, vec!["Standard".to_string()]);
        let lib_dir = tempfile::tempdir().unwrap();
        let mut library = crate::Library::open(&lib_dir.path().join("lib"), crate::library::Access::Write, &crate::progress::Silent).unwrap();
        let choice = ClassicChoice {
            accounts: vec![AccountChoice { address: "ann@example.com".into(), password: None }],
            mail: true,
            mailboxes: Some(vec!["In".into()]),
            mail_into_personality: true,
            marks: true,
            signatures: true,
            labels: true,
            ..Default::default()
        };
        let done = import_all(&mut library, dir.path(), &choice, &crate::progress::Silent).unwrap();
        assert_eq!(done.marked, 2, "{done:?}");
        assert!(done.account_exists.is_none());
        assert_eq!(done.settings.signatures, 1);
        let ann = library.imap_account_id("ann@example.com").unwrap().unwrap();
        let folders: Vec<String> = {
            let mut stmt = library.conn.prepare("SELECT f.path FROM folders f JOIN locations l ON l.folder = f.id WHERE f.account = ?1 GROUP BY f.path").unwrap();
            stmt.query_map([ann], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap()
        };
        assert_eq!(folders, vec!["Inbox".to_string()], "only the mailbox chosen, as the account's Inbox");
        let first: i64 = library.conn.query_row("SELECT id FROM messages WHERE subject = 'First'", [], |r| r.get(0)).unwrap();
        let second: i64 = library.conn.query_row("SELECT id FROM messages WHERE subject = 'Second'", [], |r| r.get(0)).unwrap();
        let f1 = library.flags_of(first).unwrap();
        assert!(f1 & crate::marks::UNREAD != 0);
        assert_eq!(crate::marks::priority_of(f1), Some(1));
        assert_eq!(library.labels_on(first).unwrap(), vec!["Important!!!".to_string()]);
        assert!(library.flags_of(second).unwrap() & crate::marks::REPLIED != 0);
        let sig = library.signatures().unwrap();
        assert_eq!(sig.list[0].html, "Ann<br>Acme &amp; Co");
    }

    #[test]
    fn sent_mail_keeps_its_from_line_time_and_labels_get_their_colors_without_the_label_list() {
        // classic's own sent mail: no Date header, only the "From " line in local time
        let a = "From ???@??? Wed Nov 04 11:40:25 2026\r\nFrom: Ann <ann@example.com>\r\nTo: bob@x.com\r\nSubject: Sent one\r\nMessage-ID: <s1@example.com>\r\n\r\nHi\r\n\r\n".to_string();
        let sums = vec![crate::classic_export::Summary { offset: 0, length: a.len() as u32, state: 1, label: 2, seconds: 1_000_000_000, ..Default::default() }];
        let toc = crate::classic_export::toc_bytes("Out", 0, a.len() as u64, &sums);
        let ini = format!("{INI}[Labels]\r\nLabel2=255,0,0,Important!!!\r\n");
        let dir = folder(&[("eudora.ini", &ini), ("Out.mbx", &a)]);
        std::fs::write(dir.path().join("Out.toc"), toc).unwrap();
        let lib_dir = tempfile::tempdir().unwrap();
        let mut library = crate::Library::open(&lib_dir.path().join("lib"), crate::library::Access::Write, &crate::progress::Silent).unwrap();
        let choice = ClassicChoice {
            accounts: vec![AccountChoice { address: "ann@example.com".into(), password: None }],
            mail: true,
            mail_into_personality: true,
            marks: true,
            labels: false,
            ..Default::default()
        };
        import_all(&mut library, dir.path(), &choice, &crate::progress::Silent).unwrap();
        let (id, date): (i64, i64) = library.conn.query_row("SELECT id, date FROM messages WHERE subject = 'Sent one'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(Some(date), crate::mbox::envelope_date(b"From ???@??? Wed Nov 04 11:40:25 2026"), "the From line's local time, not the .toc's seconds");
        assert_eq!(library.labels_on(id).unwrap(), vec!["Important!!!".to_string()]);
        let list = library.label_list().unwrap();
        let def = list.iter().find(|l| l.name == "Important!!!").expect("in the label list");
        assert_eq!(def.color, "#ff0000");
    }

    #[test]
    fn missing_parts_are_named_and_the_rest_still_comes_in() {
        // only eudora.ini: no filters, nicknames, mailboxes, signatures, or attachments
        let dir = folder(&[("eudora.ini", INI)]);
        let s = read(dir.path()).unwrap();
        let said = s.missing.join(" | ");
        for part in ["No Filters.pce", "No nicknames", "No mailboxes"] {
            assert!(said.contains(part), "{said}");
        }
        let lib_dir = tempfile::tempdir().unwrap();
        let mut library = crate::Library::open(&lib_dir.path().join("lib"), crate::library::Access::Write, &crate::progress::Silent).unwrap();
        let choice = ClassicChoice {
            accounts: vec![AccountChoice { address: "ann@example.com".into(), password: None }],
            filters: true,
            nicknames: true,
            signatures: true,
            labels: true,
            mail: true,
            mailboxes: Some(vec!["Gone".into()]),
            marks: true,
            attachments: true,
            ..Default::default()
        };
        let done = import_all(&mut library, dir.path(), &choice, &crate::progress::Silent).unwrap();
        assert_eq!(done.settings.accounts, vec!["ann@example.com".to_string()], "the account still comes in");
        let notes = done.settings.notes.join(" | ");
        for part in ["filters weren't imported", "No nickname files", "No signatures", "Not found, so not imported: Gone", "No mail was imported"] {
            assert!(notes.contains(part), "{notes}");
        }
        // a folder with nothing of classic Eudora's in it is the only failure
        let empty = folder(&[("readme.txt", "hello")]);
        assert!(read(empty.path()).is_err());
    }
}

#[cfg(test)]
mod classic_listed {
    use crate::classic_export::{toc_bytes, Summary};

    /// A message moved to another mailbox in classic Eudora is gone from the .toc but still in the
    /// .mbx: it isn't imported there (it comes in from the mailbox it went to).
    #[test]
    fn mail_moved_or_deleted_in_classic_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let mail = |n: u32| format!("From ???@??? Thu Nov 19 12:42:15 2026\r\nFrom: a@example.com\r\nMessage-ID: <m{n}@example.com>\r\nSubject: Number {n}\r\n\r\nText {n}\r\n\r\n");
        let parts: Vec<String> = (1..=3).map(mail).collect();
        let mbx: String = parts.concat();
        let offset = |k: usize| parts[..k].iter().map(String::len).sum::<usize>() as u32;
        std::fs::write(dir.path().join("In.mbx"), &mbx).unwrap();
        // message 2 was transferred away: its summary is gone, its bytes stay
        let sums: Vec<Summary> = [0usize, 2].iter().map(|&k| Summary { offset: offset(k), length: parts[k].len() as u32, ..Default::default() }).collect();
        std::fs::write(dir.path().join("In.toc"), toc_bytes("In", 0, mbx.len() as u64, &sums)).unwrap();
        let lib_dir = tempfile::tempdir().unwrap();
        let mut library = crate::Library::open(lib_dir.path(), crate::Access::Write, &crate::progress::Silent).unwrap();
        let report = crate::import(&mut library, &[dir.path().to_path_buf()], &crate::ImportOptions::default(), &crate::progress::Silent).unwrap();
        assert_eq!(report.counts.imported, 2);
        assert_eq!(report.counts.left_in_classic, 1);
        // a .toc that doesn't seem to describe the .mbx is still followed (mail moved out of In
        // in classic Eudora mustn't come in twice), and the import log says it's in doubt
        let bad: Vec<Summary> = (0..3).map(|k| Summary { offset: 7 + k, length: 10, ..Default::default() }).collect();
        std::fs::write(dir.path().join("In.toc"), toc_bytes("In", 0, mbx.len() as u64, &bad)).unwrap();
        let mbox = crate::mbox::MboxFile::open(&dir.path().join("In.mbx")).unwrap();
        let listed = super::ClassicListed::of(&dir.path().join("In.mbx"), &mbox).unwrap();
        assert!(listed.doubt.as_deref().unwrap_or("").contains("only 0 of its .toc's 3 summaries"), "{:?}", listed.doubt);
        // no .toc at all: every message
        std::fs::remove_file(dir.path().join("In.toc")).unwrap();
        assert_eq!(super::ClassicListed::checked(&dir.path().join("In.mbx"), &mbox).err().as_deref(), Some(""));
    }

    /// The newest mail moved out of In in classic Eudora sits at In.mbx's end, after the last
    /// summary: it's left out like the rest, and so is mail added after the .toc was saved. No
    /// entry in the .toc, no message.
    #[test]
    fn the_newest_mail_moved_out_in_classic_is_left_out_too() {
        let dir = tempfile::tempdir().unwrap();
        let mail = |n: u32| format!("From ???@??? Thu Nov 19 12:42:15 2026\r\nFrom: a@example.com\r\nMessage-ID: <t{n}@example.com>\r\nSubject: Number {n}\r\n\r\nText {n}\r\n\r\n");
        let parts: Vec<String> = (1..=4).map(mail).collect();
        let saved: String = parts[..3].concat();
        // messages 2 and 3 (the newest when the .toc was saved) were transferred away
        let sums = vec![Summary { offset: 0, length: parts[0].len() as u32, ..Default::default() }];
        std::fs::write(dir.path().join("In.toc"), toc_bytes("In", 0, saved.len() as u64, &sums)).unwrap();
        // and message 4 was added after (the .toc never saved again)
        std::fs::write(dir.path().join("In.mbx"), parts.concat()).unwrap();
        let mbox = crate::mbox::MboxFile::open(&dir.path().join("In.mbx")).unwrap();
        let listed = super::ClassicListed::of(&dir.path().join("In.mbx"), &mbox).unwrap();
        let kept: Vec<usize> = mbox.spans(0).enumerate().filter(|(_, s)| listed.keeps(s.from_line)).map(|(i, _)| i + 1).collect();
        assert_eq!(kept, vec![1]);
    }

    /// Asked for, the messages the .toc no longer lists come in too, after every mailbox, into
    /// "Recovered from classic Eudora/<mailbox>": only those the library doesn't have (one
    /// moved to another mailbox is there already, so it isn't in two places).
    #[test]
    fn mail_no_longer_listed_can_be_recovered() {
        let dir = tempfile::tempdir().unwrap();
        let mail = |n: u32| format!("From ???@??? Thu Nov 19 12:42:15 2026\r\nFrom: a@example.com\r\nMessage-ID: <m{n}@example.com>\r\nSubject: Number {n}\r\n\r\nText {n}\r\n\r\n");
        let parts: Vec<String> = (1..=4).map(mail).collect();
        let mbx: String = parts.concat();
        std::fs::write(dir.path().join("In.mbx"), &mbx).unwrap();
        // messages 1 and 4 still listed: 2 was moved to Amazon, 3 deleted
        let offset = |k: usize| parts[..k].iter().map(String::len).sum::<usize>() as u32;
        let sums: Vec<Summary> = [0usize, 3].iter().map(|&k| Summary { offset: offset(k), length: parts[k].len() as u32, ..Default::default() }).collect();
        std::fs::write(dir.path().join("In.toc"), toc_bytes("In", 0, mbx.len() as u64, &sums)).unwrap();
        std::fs::write(dir.path().join("Amazon.mbx"), &parts[1]).unwrap();
        let lib_dir = tempfile::tempdir().unwrap();
        let mut library = crate::Library::open(lib_dir.path(), crate::Access::Write, &crate::progress::Silent).unwrap();
        let options = crate::ImportOptions { classic_unlisted: true, ..Default::default() };
        let report = crate::import(&mut library, &[dir.path().to_path_buf()], &options, &crate::progress::Silent).unwrap();
        let c = &report.counts;
        assert_eq!((c.imported, c.unlisted, c.recovered_already, c.left_in_classic), (4, 2, 1, 0), "{c:?}");
        let places = |subject: &str| -> Vec<String> {
            let mut stmt = library
                .conn
                .prepare("SELECT f.path FROM messages m JOIN locations l ON l.message = m.id JOIN folders f ON f.id = l.folder WHERE m.subject = ?1 ORDER BY f.path")
                .unwrap();
            stmt.query_map([subject], |r| r.get::<_, String>(0)).unwrap().map(|p| p.unwrap()).collect()
        };
        assert!(places("Number 2").iter().all(|p| !p.contains("Recovered")), "moved: only where it went, {:?}", places("Number 2"));
        assert_eq!(places("Number 3").len(), 1);
        assert!(places("Number 3")[0].ends_with(&format!("{}/In", crate::import::RECOVERED_FOLDER)), "{:?}", places("Number 3"));
        assert!(places("Number 1").iter().all(|p| !p.contains("Recovered")));
        assert!(places("Number 4").iter().all(|p| !p.contains("Recovered")));
    }

    /// Counts, over a real classic folder, the messages each mailbox's .toc no longer lists:
    /// `ELEONORA_CLASSIC=C:\OldMail cargo test -p eleonora-core --lib left_in_real_classic -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn left_in_real_classic() {
        let dir = std::path::PathBuf::from(std::env::var("ELEONORA_CLASSIC").unwrap());
        let found = crate::sources::discover_with(&[dir], &crate::progress::Silent).unwrap();
        let (mut all, mut left, mut trusted, mut boxes) = (0u64, 0u64, 0u64, 0u64);
        for s in found.sources.iter().filter(|s| matches!(s.kind, crate::sources::SourceKind::Mbox)) {
            boxes += 1;
            let mbox = crate::mbox::MboxFile::open(&s.files[0]).unwrap();
            let n = mbox.count();
            all += n;
            if let Some(l) = super::ClassicListed::of(&s.files[0], &mbox) {
                trusted += 1;
                let gone = mbox.spans(0).filter(|sp| !l.keeps(sp.from_line)).count() as u64;
                if gone > 0 {
                    println!("{}: {gone} of {n} no longer in its .toc", s.folder);
                }
                left += gone;
            }
        }
        println!("{boxes} mailboxes ({trusted} with a .toc that matches), {all} messages, {left} left out");
    }
}

#[cfg(test)]
mod timing {
    /// Times reading a real classic folder: `ELEONORA_CLASSIC=C:\OldMail cargo test -p eleonora-core --lib classic_read_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn classic_read_timing() {
        struct Say(std::time::Instant);
        impl crate::Progress for Say {
            fn report(&self, done: u64, total: u64, stage: &str) {
                if done % 200 == 0 || total == 0 {
                    eprintln!("{:>7.2} s  {stage}", self.0.elapsed().as_secs_f64());
                }
            }
        }
        let dir = std::env::var("ELEONORA_CLASSIC").unwrap_or_else(|_| r"C:\OldMail".into());
        let say = Say(std::time::Instant::now());
        let s = super::read_with(std::path::Path::new(&dir), &say).unwrap();
        eprintln!("{:>7.2} s  done: {} mailboxes", say.0.elapsed().as_secs_f64(), s.mailboxes.len());
    }
}
