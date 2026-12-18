//! Imports mbox and EML files into a library.
//!
//! Three stages run at once: a reader thread cuts the files into messages, a parse stage
//! parses and compresses each batch on every core, and the calling thread (the library's
//! only writer) stores them: pack records first (flushed to disk), then the database rows
//! and the checkpoint in one transaction, then index entries (committed every so often).
//! An import that stops (canceled, crashed, power cut) resumes at its last checkpoint, and
//! duplicates are recognized by checksum, so nothing is stored twice.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crossbeam_channel::bounded;
use rayon::prelude::*;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use crate::db::{self, REF_IN_REPLY_TO, REF_REFERENCES, ROLE_BCC, ROLE_CC, ROLE_FROM, ROLE_TO};
use crate::error::{Error, IoContext, Result};
use crate::library::{Library, index_text, now};
use crate::mbox::MboxFile;
use crate::pack::{self, Compression, EncodedRecord};
use crate::parse::{self, DateHints, ParseStatus, ParsedMessage};
use crate::progress::{Progress, thousands};
use crate::sources::{self, Source, SourceKind};

/// Messages used to train the compression dictionary (the first ones imported).
const DICT_SAMPLES: usize = 4000;
const DICT_SAMPLE_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct ImportOptions {
    /// Folder the import goes under; default "Imports/<name of the first path>".
    pub destination: Option<String>,
    pub batch_messages: usize,
    pub batch_bytes: usize,
    /// Make new messages searchable at least this often.
    pub index_commit_messages: u64,
    pub index_commit_interval: Duration,
    /// Start over instead of resuming an earlier, unfinished import of the same files.
    pub restart: bool,
    /// The account the mail belongs to (its address). Default: a classic Eudora folder's own
    /// address (its eudora.ini), else the "imported files" account.
    pub account: Option<String>,
    /// When that address already has an account from somewhere else: Some(true) adds this
    /// archive to it, Some(false) keeps it as an account of its own, None asks (the import
    /// stops with `Error::AccountExists` saying so). The same archive again always continues.
    pub merge_account: Option<bool>,
    /// Only these mailboxes of what's found (by their folder path as found: "Business.fol/Clients",
    /// "In"); None = all.
    pub only: Option<Vec<String>>,
    /// Into this account (its id) instead of one made for the files: classic Eudora's mail into
    /// the account its main personality became, its mailboxes under their plain names (In =
    /// the Inbox, "Business.fol" = Business), so mail the server sends again merges with it.
    pub into_account: Option<i64>,
    /// Leave out messages the library already had before this import (the same bytes, or the
    /// same message by its Message-ID): nothing about them changes, not even another place for
    /// them.
    pub only_new: bool,
    /// Also bring in the messages a classic mailbox file still holds but its .toc no longer
    /// lists, after everything else, into "Recovered from classic Eudora/<mailbox>", leaving out
    /// those the library already has (most were moved to another mailbox, which brings them in
    /// already); the rest were deleted in classic Eudora and kept until a Compact.
    pub classic_unlisted: bool,
}

/// The folder messages classic Eudora no longer listed come into (`classic_unlisted`).
pub const RECOVERED_FOLDER: &str = "Recovered from classic Eudora";

/// Who a classic Eudora folder belonged to: its main address (the dominant personality's
/// return address), the name, and its other personalities' addresses (from eudora.ini).
#[derive(Clone, Debug, PartialEq)]
pub struct EudoraIdentity {
    pub address: String,
    pub name: String,
    pub personalities: Vec<String>,
}

pub fn eudora_identity(dir: &std::path::Path) -> Option<EudoraIdentity> {
    let ini = std::fs::read(dir.join("eudora.ini")).ok()?;
    let text = parse::decode_8bit(&ini);
    let mut section = String::new();
    let (mut address, mut pop, mut name) = (String::new(), String::new(), String::new());
    let mut personalities = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = s.to_ascii_lowercase();
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim().to_ascii_lowercase(), value.trim());
        if value.is_empty() {
            continue;
        }
        match (section.as_str(), key.as_str()) {
            ("settings", "returnaddress") => address = value.to_string(),
            ("settings", "popaccount") => pop = value.to_string(),
            ("settings", "realname") => name = value.to_string(),
            (s, "returnaddress") if s.starts_with("persona-") => personalities.push(value.to_string()),
            _ => {}
        }
    }
    let address = if address.contains('@') { address } else { pop };
    if !address.contains('@') {
        return None;
    }
    personalities.retain(|p| !p.eq_ignore_ascii_case(&address));
    personalities.dedup();
    Some(EudoraIdentity { address, name, personalities })
}

impl Default for ImportOptions {
    fn default() -> Self {
        ImportOptions {
            destination: None,
            batch_messages: 1000,
            batch_bytes: 32 * 1024 * 1024,
            index_commit_messages: 250_000,
            index_commit_interval: Duration::from_secs(120),
            restart: false,
            account: None,
            merge_account: None,
            only: None,
            into_account: None,
            only_new: false,
            classic_unlisted: false,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    /// Messages read from the files (also those already in the library).
    pub seen: u64,
    pub imported: u64,
    /// Identical to a message already in the same folder.
    pub duplicates: u64,
    /// Identical to a message already in the library, now also in another folder.
    pub new_locations: u64,
    /// Another copy of a message already in the library (same Message-ID, date, sender and
    /// subject, different bytes): only where it is was recorded, the stored copy is kept.
    pub merged: u64,
    /// Original copies kept for messages already stored (a second pass for originals).
    pub copies_kept: u64,
    /// Left out because the library already had them (`ImportOptions::only_new`).
    pub already_here: u64,
    /// Imported with something fixed or guessed.
    pub fixed: u64,
    /// The parser couldn't read them: kept raw and searchable as text.
    pub unreadable: u64,
    /// Still in a classic .mbx but no longer in its .toc: moved to another mailbox or deleted in
    /// classic Eudora, the bytes waiting for a Compact. Left out.
    pub left_in_classic: u64,
    /// Read when asked (`classic_unlisted`): the messages classic no longer listed.
    #[serde(default)]
    pub unlisted: u64,
    /// Of those: left out as the library had them.
    #[serde(default)]
    pub recovered_already: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ProblemSummary {
    pub count: u64,
    pub example: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ImportReport {
    pub import_id: i64,
    pub destination: String,
    pub sources: usize,
    pub counts: Counts,
    /// Messages done by an earlier run of this import (resumed).
    pub resumed_after: u64,
    pub total: u64,
    pub problems: BTreeMap<String, ProblemSummary>,
    pub skipped_files: Vec<(PathBuf, String)>,
    pub elapsed_secs: f64,
    pub canceled: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Checkpoint {
    /// Source being read.
    source: usize,
    /// mbox: byte offset of the next message's "From " line; EML: index of the next file.
    offset: usize,
    /// Messages done in all sources (for progress).
    done: u64,
    counts: Counts,
}

struct Incoming {
    raw: Vec<u8>,
    hints: DateHints,
    origin: String,
    /// Marks the source kept (Outlook's unread / replied / forwarded: `marks::UNREAD`…), given
    /// to the message when it's new here; 0 = read.
    flags: i64,
}

struct Batch {
    source: usize,
    messages: Vec<Incoming>,
    /// Where to continue after this batch.
    next: (usize, usize),
}

/// A message parsed and compressed, ready for the writer.
pub(crate) struct Prepared {
    parsed: ParsedMessage,
    record: EncodedRecord,
    origin: String,
    /// Kept only while dictionary samples are being collected.
    sample: Option<Vec<u8>>,
    folder: i64,
    /// The item's id on its server (downloads), recorded in `server_items`.
    pub(crate) server_id: Option<String>,
    /// The message's bytes were made by Eleonora from `originals` (an archive item's MIME, made
    /// from Exchange's export): as another copy of a stored message they aren't kept (the
    /// originals are).
    derived: bool,
    /// The source's own bytes, kept as copies of the message (Exchange's export).
    originals: Vec<Original>,
    /// Marks for a message new to the library (`Incoming::flags`).
    flags: i64,
    /// From a classic mailbox's unlisted messages: kept only when new to the library.
    recovered: bool,
}

impl Prepared {
    /// Keeps `original` (the source's own bytes this message was made from) with it.
    pub(crate) fn made_from(mut self, original: Original) -> Prepared {
        self.derived = true;
        self.originals.push(original);
        self
    }
}

/// A source's own bytes, compressed for the packs, kept as a copy of a message.
pub(crate) struct Original {
    record: EncodedRecord,
    hash: [u8; 32],
    size: u64,
    format: &'static str,
}

/// Prepares a source's own bytes (e.g. Exchange's export, `format` "exchange-export").
pub(crate) fn original(bytes: &[u8], format: &'static str, folder: &str, compression: &Compression) -> Result<Original> {
    let hash = *blake3::hash(bytes).as_bytes();
    let meta = serde_json::to_vec(&serde_json::json!({ "copy": format, "folder": folder }))?;
    Ok(Original { record: pack::encode(bytes, hash, meta, compression)?, hash, size: bytes.len() as u64, format })
}

/// What the writer does with one message.
enum Plan {
    /// The same bytes are stored already (as a message or a copy).
    Same(i64),
    /// The same bytes as an earlier message of this batch.
    SameAsItem(usize),
    /// Another copy of a stored message (Message-ID and the sanity checks agree); its own
    /// bytes are kept as a copy (None: made by Eleonora, not kept).
    Copy(i64, Option<pack::Location>),
    /// Another copy of an earlier, new message of this batch.
    CopyOfItem(usize, Option<pack::Location>),
    New(pack::Location),
}

/// The message these bytes are stored for (as its own or as a copy).
fn stored_bytes(conn: &rusqlite::Connection, hash: &[u8; 32]) -> Result<Option<i64>> {
    let mut messages = conn.prepare_cached("SELECT id FROM messages WHERE content_hash = ?1")?;
    if let Some(id) = messages.query_row(params![&hash[..]], |r| r.get(0)).optional()? {
        return Ok(Some(id));
    }
    let mut copies = conn.prepare_cached("SELECT message FROM copies WHERE content_hash = ?1")?;
    Ok(copies.query_row(params![&hash[..]], |r| r.get(0)).optional()?)
}

/// Appends the originals not stored yet; returns where each new one went.
fn append_originals(
    library: &Library,
    item: &Prepared,
    seen: &mut std::collections::HashSet<[u8; 32]>,
) -> Result<Vec<(usize, pack::Location)>> {
    let mut out = Vec::new();
    for (k, o) in item.originals.iter().enumerate() {
        if seen.contains(&o.hash) || stored_bytes(&library.conn, &o.hash)?.is_some() {
            continue;
        }
        seen.insert(o.hash);
        out.push((k, library.packs.append(&o.record)?));
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn insert_copy(
    tx: &Transaction,
    message: i64,
    folder: Option<i64>,
    server_id: Option<&str>,
    format: &str,
    hash: &[u8; 32],
    size: u64,
    location: pack::Location,
    added: i64,
) -> Result<()> {
    tx.prepare_cached(
        "INSERT OR IGNORE INTO copies (message, folder, server_id, format, content_hash, size, pack, pack_offset, pack_len, added)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )?
    .execute(params![message, folder, server_id, format, &hash[..], size as i64, location.pack as i64, location.offset as i64, location.len as i64, added])?;
    Ok(())
}

struct PreparedBatch {
    items: Vec<Prepared>,
    next: (usize, usize),
}

#[derive(Serialize, Deserialize)]
struct RecordMeta<'a> {
    mid: &'a str,
    date: i64,
    ds: u8,
    folder: &'a str,
}

/// A classic folder path with ".fol" / ".mbx" taken off each level ("356Stuff.fol/356Ads.mbx" =
/// "356Stuff/356Ads"); "In" and "Out" keep their names (an account of its own).
pub(crate) fn without_classic_endings(path: &str) -> String {
    path.split(['/', '\\'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let lower = p.to_ascii_lowercase();
            if lower.ends_with(".fol") || lower.ends_with(".mbx") { p[..p.len() - 4].trim() } else { p }
        })
        .collect::<Vec<_>>()
        .join("/")
}

pub fn import(library: &mut Library, paths: &[PathBuf], options: &ImportOptions, progress: &dyn Progress) -> Result<ImportReport> {
    if paths.is_empty() {
        return Err(Error::Other("nothing to import".into()));
    }
    progress.report(0, 0, "Looking for mailboxes…");
    let discovery = sources::discover_with(paths, progress)?;
    import_found(library, paths, discovery, options, progress)
}

/// Imports mailboxes already found (`sources::discover`, or a backup's folders: `backup_import`);
/// `paths` are what the user chose (named as the account's source, and to resume by).
pub(crate) fn import_found(library: &mut Library, paths: &[PathBuf], discovery: sources::Discovery, options: &ImportOptions, progress: &dyn Progress) -> Result<ImportReport> {
    let started = Instant::now();
    let mut sources = discovery.sources;
    if let Some(only) = &options.only {
        sources.retain(|s| only.iter().any(|o| o == &s.folder));
        if sources.is_empty() {
            return Err(Error::Other("none of the mailboxes chosen were found".into()));
        }
    }
    // Whose mail: the address given, else a classic Eudora folder's own, else "imported files".
    let eudora = paths.iter().find(|p| p.is_dir()).and_then(|p| eudora_identity(p));
    let (kind, address, account_name) = match (&options.account, &eudora) {
        (Some(a), _) => ("mbox", Some(a.clone()), String::new()),
        (None, Some(e)) => ("eudora", Some(e.address.clone()), e.name.clone()),
        (None, None) => ("local", None, String::new()),
    };
    let account_source = match &eudora {
        Some(e) if !e.personalities.is_empty() => format!("{} (personalities: {})", paths[0].display(), e.personalities.join(", ")),
        _ => paths[0].display().to_string(),
    };
    // An account of its own holds its folders at the top; "imported files" groups by import.
    let destination = options.destination.clone().unwrap_or_else(|| {
        if address.is_some() || options.into_account.is_some() {
            return String::new();
        }
        let name = paths[0].file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Imported".into());
        format!("Imports/{name}")
    });

    // Count first, so progress has a real total.
    let mut per_source = Vec::with_capacity(sources.len());
    let mut left_per_source = vec![0u64; sources.len()];
    let mut left_in_classic = 0u64;
    // why a classic mailbox's .toc wasn't used (every message in its file came in), or why it's
    // in doubt (followed anyway), for the log
    let mut toc_unused = vec![String::new(); sources.len()];
    for (i, source) in sources.iter().enumerate() {
        progress.report(i as u64, sources.len() as u64, &format!("Counting messages: mailbox {} of {}", i + 1, sources.len()));
        per_source.push(match source.kind {
            SourceKind::Mbox => {
                // (a classic mailbox: only what its .toc still lists; see ClassicListed)
                let mbox = MboxFile::open(&source.files[0])?;
                match crate::classic_settings::ClassicListed::checked(&source.files[0], &mbox) {
                    Ok(listed) => {
                        if let Some(doubt) = &listed.doubt {
                            toc_unused[i] = format!("?{doubt}");
                        }
                        let (mut kept, mut left) = (0u64, 0u64);
                        for span in mbox.spans(0) {
                            if listed.keeps(span.from_line) { kept += 1 } else { left += 1 }
                        }
                        left_in_classic += left;
                        left_per_source[i] = left;
                        kept
                    }
                    Err(why) => {
                        if !why.is_empty() {
                            toc_unused[i] = why;
                        }
                        mbox.count()
                    }
                }
            }
            SourceKind::Eml => source.files.len() as u64,
            SourceKind::Pst { items, .. } | SourceKind::Library { items, .. } => items,
            SourceKind::MboxUnlisted => 0,
        });
    }
    // the messages classic no longer listed, when asked: after every mailbox, each mailbox's
    // into "Recovered from classic Eudora/<its folder>"
    let mut unlisted = 0u64;
    if options.classic_unlisted {
        let extra: Vec<(Source, u64)> = sources
            .iter()
            .zip(&left_per_source)
            .filter(|(s, left)| **left > 0 && matches!(s.kind, SourceKind::Mbox))
            .map(|(s, left)| {
                let folder = if s.folder.is_empty() { RECOVERED_FOLDER.to_string() } else { format!("{RECOVERED_FOLDER}/{}", s.folder) };
                (Source { kind: SourceKind::MboxUnlisted, folder, files: s.files.clone() }, *left)
            })
            .collect();
        for (s, left) in extra {
            unlisted += left;
            sources.push(s);
            per_source.push(left);
            left_per_source.push(0);
            toc_unused.push(String::new());
        }
        left_in_classic = 0;
    }
    let total: u64 = per_source.iter().sum();
    // each mailbox's size, for the time left
    let size_of = |p: &PathBuf| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    // (a .pst's folders share its size by how many messages each holds)
    let mut pst_items: std::collections::HashMap<&PathBuf, u64> = std::collections::HashMap::new();
    for s in &sources {
        if let SourceKind::Pst { items, .. } = s.kind {
            *pst_items.entry(&s.files[0]).or_default() += items;
        }
    }
    let source_bytes: Vec<Vec<u64>> = sources
        .iter()
        .map(|s| match s.kind {
            SourceKind::Pst { items, .. } => vec![size_of(&s.files[0]) * items / pst_items.get(&s.files[0]).copied().unwrap_or(1).max(1)],
            SourceKind::Library { bytes, .. } => vec![bytes],
            _ => s.files.iter().map(size_of).collect(),
        })
        .collect();
    let bytes_total: u64 = source_bytes.iter().flatten().sum();
    // bytes read once a checkpoint is reached: whole mailboxes before it, then the part of this
    // one (an mbox's offset in bytes, a folder of .eml files the files before the next)
    let bytes_at = |source: usize, offset: usize| -> u64 {
        let before: u64 = source_bytes.iter().take(source).flatten().sum();
        let here = match (sources.get(source).map(|s| &s.kind), source_bytes.get(source)) {
            (Some(SourceKind::Mbox | SourceKind::MboxUnlisted), Some(b)) => (offset as u64).min(b.iter().sum()),
            (Some(SourceKind::Eml), Some(b)) => b.iter().take(offset).sum(),
            (Some(SourceKind::Pst { items, .. } | SourceKind::Library { items, .. }), Some(b)) => b.iter().sum::<u64>() * (offset as u64).min(*items) / (*items).max(1),
            _ => 0,
        };
        before + here
    };

    // Folders, and the import row (new, or the unfinished one being resumed).
    let source_key = serde_json::to_string(&(
        paths.iter().map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone())).collect::<Vec<_>>(),
        &destination,
        &options.only,
        &options.into_account,
    ))?;
    let (import_id, checkpoint, folder_ids) = {
        let tx = library.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut separate = false;
        if let (None, Some(address)) = (options.into_account, &address) {
            if let Some((id, source)) = db::find_account(&tx, kind, address)? {
                let same_archive = source.as_deref().is_some_and(|s| s.starts_with(&paths[0].display().to_string()));
                match options.merge_account {
                    _ if same_archive => {}
                    Some(true) => {}
                    Some(false) => separate = true,
                    None => {
                        let messages: i64 = tx.query_row(
                            "SELECT COUNT(DISTINCT l.message) FROM locations l JOIN folders f ON f.id = l.folder WHERE f.account = ?1",
                            params![id],
                            |r| r.get(0),
                        )?;
                        return Err(Error::AccountExists {
                            address: address.clone(),
                            messages: messages as u64,
                            came_from: source.unwrap_or_default(),
                        });
                    }
                }
            }
        }
        let account = match options.into_account {
            Some(id) => id,
            None => db::import_account(&tx, kind, address.as_deref(), &account_name, &account_source, separate, now())?,
        };
        // Classic folders are named without ".fol" / ".mbx" either way, and a mailbox already in the
        // account under either spelling is used, so importing again never splits a mailbox in two.
        let existing: Vec<(i64, String)> = {
            let mut stmt = tx.prepare("SELECT id, path FROM folders WHERE account = ?1")?;
            let rows = stmt.query_map(params![account], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let mut folder_ids = Vec::with_capacity(sources.len());
        for source in &sources {
            let source_folder = if options.into_account.is_some() {
                if source.folder.is_empty() { "Inbox".to_string() } else { crate::rules::plain_folder_path(&source.folder) }
            } else {
                without_classic_endings(&source.folder)
            };
            let path = match (destination.is_empty(), source_folder.is_empty()) {
                (true, true) => "Imported".to_string(),
                (true, false) => source_folder.clone(),
                (false, true) => destination.clone(),
                (false, false) => format!("{destination}/{}", source_folder),
            };
            let same = crate::rules::plain_folder_path(&path).to_lowercase();
            let id = match existing.iter().find(|(_, p)| *p == path).or_else(|| existing.iter().find(|(_, p)| crate::rules::plain_folder_path(p).to_lowercase() == same)) {
                Some((id, p)) => {
                    folder_ids.push((*id, p.clone()));
                    continue;
                }
                None => db::ensure_folder(&tx, account, &path)?,
            };
            folder_ids.push((id, path));
        }
        let earlier: Option<(i64, Option<String>)> = if options.restart {
            None
        } else {
            tx.query_row(
                "SELECT id, checkpoint FROM imports WHERE source_key = ?1 AND status != 'done' ORDER BY id DESC LIMIT 1",
                params![source_key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
        };
        let (id, checkpoint) = match earlier {
            Some((id, cp)) => {
                tx.execute("UPDATE imports SET status = 'running' WHERE id = ?1", params![id])?;
                (id, cp.and_then(|c| serde_json::from_str::<Checkpoint>(&c).ok()).unwrap_or_default())
            }
            None => {
                let listed: Vec<String> = sources.iter().flat_map(|s| s.files.iter().map(|f| f.display().to_string())).collect();
                tx.execute(
                    "INSERT INTO imports (source_key, sources, started, status) VALUES (?1, ?2, ?3, 'running')",
                    params![source_key, serde_json::to_string(&listed)?, now()],
                )?;
                (tx.last_insert_rowid(), Checkpoint::default())
            }
        };
        tx.commit()?;
        (id, checkpoint, folder_ids)
    };
    let resumed_after = checkpoint.done;

    let compression = RwLock::new(library.compression());
    let need_samples = AtomicBool::new(compression.read().unwrap().dict.is_none());
    let stop = AtomicBool::new(false);
    let mut state = WriterState::new(import_id, checkpoint.clone());
    if options.only_new {
        state.only_new(library)?;
    }
    let mut samples: Vec<Vec<u8>> = Vec::new();
    let mut sample_bytes = 0usize;

    let outcome: Result<()> = std::thread::scope(|scope| {
        let (batch_tx, batch_rx) = bounded::<Batch>(4);
        let (ready_tx, ready_rx) = bounded::<PreparedBatch>(4);
        let sources_ref = &sources;
        let folder_ref = &folder_ids;
        let stop_ref = &stop;
        let start = (checkpoint.source, checkpoint.offset);

        let reader = scope.spawn(move || read_sources(sources_ref, start, options, &batch_tx, stop_ref));
        let compression_ref = &compression;
        let need_ref = &need_samples;
        let parser = scope.spawn(move || {
            for batch in batch_rx {
                let current = compression_ref.read().unwrap().clone();
                let keep_raw = need_ref.load(Ordering::Relaxed);
                let (folder_id, folder) = (folder_ref[batch.source].0, folder_ref[batch.source].1.as_str());
                let recovering = matches!(sources_ref[batch.source].kind, SourceKind::MboxUnlisted);
                let items: Vec<Result<Prepared>> = batch
                    .messages
                    .into_par_iter()
                    .map(|m| prepare(m.raw, m.hints, m.origin, folder, folder_id, None, &current, keep_raw).map(|mut p| {
                        p.flags = m.flags;
                        p.recovered = recovering;
                        p
                    }))
                    .collect();
                let items = match items.into_iter().collect::<Result<Vec<_>>>() {
                    Ok(items) => items,
                    Err(e) => return Err(e),
                };
                if ready_tx.send(PreparedBatch { items, next: batch.next }).is_err() {
                    break;
                }
            }
            Ok(())
        });

        let mut result = Ok(());
        let mut last_commit = Instant::now();
        let mut since_commit = 0u64;
        // (the pace measured from here, on this computer: a resumed import counts only this run)
        let reading_from = Instant::now();
        let bytes_from = bytes_at(start.0, start.1);
        // every mailbox gets a line of its own once it's done, an empty one too (it sends no
        // batch, so the progress lines never name it, and a log could leave some out)
        let mut logged_to = start.0;
        let log_done = |upto: usize, logged_to: &mut usize| {
            while *logged_to < upto.min(sources.len()) {
                let k = *logged_to;
                let name = folder_ref.get(k).map(|f| f.1.as_str()).filter(|f| !f.is_empty()).unwrap_or(sources[k].folder.as_str());
                let file = sources[k].files.first().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let left = left_per_source[k];
                let gone = match (left, options.classic_unlisted) {
                    (0, _) => String::new(),
                    (_, true) => format!("; {} no longer in its .toc (moved or deleted in classic Eudora), brought in at the end", thousands(left)),
                    (_, false) => format!("; {} left out, moved or deleted in classic Eudora", thousands(left)),
                };
                let gone = match toc_unused.get(k).filter(|w| !w.is_empty()) {
                    Some(doubt) if doubt.starts_with('?') => format!(
                        "{gone}; its .toc was followed, though {}{}",
                        &doubt[1..],
                        if options.classic_unlisted { "" } else { ": tick Ignore TOC to bring in the messages it leaves out" }
                    ),
                    Some(why) => format!("{gone}; every message in the file was brought in, because {why}"),
                    None => gone,
                };
                progress.event(&format!(
                    "Mailbox {} of {} done: {name} ({file}): {} message{}{gone}",
                    k + 1,
                    sources.len(),
                    thousands(per_source[k]),
                    if per_source[k] == 1 { "" } else { "s" }
                ));
                *logged_to += 1;
            }
        };
        for batch in ready_rx.iter() {
            if progress.canceled() {
                stop.store(true, Ordering::SeqCst);
                result = Err(Error::Canceled);
                break;
            }
            if need_samples.load(Ordering::Relaxed) {
                for item in &batch.items {
                    if let Some(raw) = &item.sample {
                        if samples.len() < DICT_SAMPLES && sample_bytes < DICT_SAMPLE_BYTES {
                            sample_bytes += raw.len();
                            samples.push(raw.clone());
                        }
                    }
                }
            }
            let n = batch.items.len() as u64;
            if let Err(e) = state.store_batch(library, batch) {
                stop.store(true, Ordering::SeqCst);
                result = Err(e);
                break;
            }
            since_commit += n;
            log_done(state.checkpoint.source, &mut logged_to);
            // which mailbox, how far into it, and how far overall
            let at = state.checkpoint.source.min(sources.len().saturating_sub(1));
            let before: u64 = per_source[..at].iter().sum();
            let in_box = state.checkpoint.done.saturating_sub(before).min(per_source.get(at).copied().unwrap_or(0));
            let name = folder_ref.get(at).map(|f| f.1.as_str()).filter(|f| !f.is_empty()).unwrap_or(sources[at].folder.as_str());
            let bytes_done = bytes_at(state.checkpoint.source, state.checkpoint.offset);
            let left = crate::progress::time_left(bytes_done.saturating_sub(bytes_from), bytes_total.saturating_sub(bytes_from), reading_from.elapsed())
                .map(|t| format!(", {t}"))
                .unwrap_or_default();
            progress.report(
                state.checkpoint.done,
                total,
                &format!(
                    "Mailbox {} of {}: {name}, message {} of {} · all mailboxes: {} of {} messages ({} of {} MB){left}",
                    at + 1,
                    sources.len(),
                    thousands(in_box),
                    thousands(per_source.get(at).copied().unwrap_or(0)),
                    thousands(state.checkpoint.done),
                    thousands(total),
                    thousands(bytes_done / 1_000_000),
                    thousands(bytes_total / 1_000_000)
                ),
            );
            if need_samples.load(Ordering::Relaxed) && (samples.len() >= DICT_SAMPLES || sample_bytes >= DICT_SAMPLE_BYTES) {
                progress.report(0, 0, &format!("Training the compression dictionary on {} messages…", thousands(samples.len() as u64)));
                match pack::train_dictionary(&samples).and_then(|bytes| library.packs.add_dictionary(&bytes, crate::library::ZSTD_LEVEL)) {
                    Ok(dict) => {
                        let store = compression.read().unwrap().store;
                        *compression.write().unwrap() = Compression { level: crate::library::ZSTD_LEVEL, dict: Some(dict), store }
                    }
                    Err(e) => eprintln!("compression dictionary not trained: {e}"),
                }
                need_samples.store(false, Ordering::Relaxed);
                samples = Vec::new();
            }
            if since_commit >= options.index_commit_messages || last_commit.elapsed() >= options.index_commit_interval {
                if let Err(e) = commit_index(library) {
                    result = Err(e);
                    stop.store(true, Ordering::SeqCst);
                    break;
                }
                since_commit = 0;
                last_commit = Instant::now();
            }
        }
        if result.is_ok() {
            // (the mailboxes after the last one with mail: empty, or all of it moved away)
            log_done(sources.len(), &mut logged_to);
        }
        drop(ready_rx);
        let read_result = reader.join().map_err(|_| Error::Other("the mailbox reader stopped unexpectedly".into()))?;
        let parse_result = parser.join().map_err(|_| Error::Other("the message parser stopped unexpectedly".into()))?;
        result.and(read_result).and(parse_result)
    });

    let canceled = matches!(outcome, Err(Error::Canceled));
    // Whatever happened, make what was stored searchable and record where to resume.
    progress.report(0, 0, "Making the new messages searchable…");
    commit_index(library)?;
    let status = match &outcome {
        Ok(()) => "done",
        Err(Error::Canceled) => "canceled",
        Err(_) => "failed",
    };
    library.conn.execute(
        "UPDATE imports SET status = ?2, finished = ?3, counts = ?4 WHERE id = ?1",
        params![import_id, status, now(), serde_json::to_string(&state.checkpoint.counts)?],
    )?;
    if let Err(e) = outcome {
        if !canceled {
            return Err(e);
        }
    }

    let mut counts = state.checkpoint.counts.clone();
    counts.left_in_classic = left_in_classic;
    counts.unlisted = unlisted;
    let report = ImportReport {
        import_id,
        destination,
        sources: sources.len(),
        counts,
        resumed_after,
        total,
        problems: state.problems,
        skipped_files: discovery.skipped,
        elapsed_secs: started.elapsed().as_secs_f64(),
        canceled,
    };
    let path = library.root.join("imports").join(format!("import-{import_id}.json"));
    std::fs::write(&path, serde_json::to_vec_pretty(&report)?).context(|| format!("writing {}", path.display()))?;
    Ok(report)
}

/// Saves the search index; one that can't save never stops the mail (`Library::save_index`).
pub(crate) fn commit_index(library: &Library) -> Result<()> {
    library.save_index(&crate::progress::Silent)
}

/// Reader thread: cuts the sources into batches, from the checkpoint on.
fn read_sources(sources: &[Source], start: (usize, usize), options: &ImportOptions, out: &crossbeam_channel::Sender<Batch>, stop: &AtomicBool) -> Result<()> {
    // (a .pst opened once for all of its folders)
    let mut pst: Option<crate::pst::Pst> = None;
    for (index, source) in sources.iter().enumerate().skip(start.0) {
        let first = if index == start.0 { start.1 } else { 0 };
        let mut messages = Vec::new();
        let mut bytes = 0usize;
        let send = |messages: Vec<Incoming>, next: (usize, usize)| -> bool { out.send(Batch { source: index, messages, next }).is_ok() };
        match source.kind {
            SourceKind::Mbox | SourceKind::MboxUnlisted => {
                let unlisted = matches!(source.kind, SourceKind::MboxUnlisted);
                let path = &source.files[0];
                let mbox = MboxFile::open(path)?;
                let listed = crate::classic_settings::ClassicListed::of(path, &mbox);
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                for span in mbox.spans(first) {
                    if stop.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    // the mailbox's own: what the .toc lists; the recovered: only what it doesn't
                    if listed.as_ref().is_some_and(|l| l.keeps(span.from_line) == unlisted) {
                        continue;
                    }
                    let m = mbox.message(span);
                    bytes += m.raw.len();
                    messages.push(Incoming {
                        raw: m.raw.into_owned(),
                        hints: DateHints { envelope: m.envelope_date, file: None },
                        origin: format!("{name} at byte {}", span.from_line),
                        flags: 0,
                    });
                    if messages.len() >= options.batch_messages || bytes >= options.batch_bytes {
                        let next = if span.next >= mbox.data().len() { (index + 1, 0) } else { (index, span.next) };
                        if !send(std::mem::take(&mut messages), next) {
                            return Ok(());
                        }
                        bytes = 0;
                    }
                }
                if !messages.is_empty() && !send(messages, (index + 1, 0)) {
                    return Ok(());
                }
            }
            SourceKind::Pst { nid, .. } => {
                let path = &source.files[0];
                if pst.as_ref().is_none_or(|p| p.path() != path.as_path()) {
                    pst = Some(crate::pst::Pst::open(path)?);
                }
                let Some(file) = pst.as_ref() else { continue };
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                let ids = file.messages(nid)?;
                for (i, message) in ids.iter().enumerate().skip(first) {
                    if stop.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    let origin = format!("{name}, folder {}, message {} of {}", source.folder, i + 1, ids.len());
                    // nothing dropped: a message that can't be read comes in as a note saying so
                    let (raw, flags) = file.message_mime_marked(*message).unwrap_or_else(|e| (unreadable_pst_message(&name, &source.folder, i + 1, &e.to_string()), 0));
                    bytes += raw.len();
                    messages.push(Incoming { raw, hints: DateHints::default(), origin, flags });
                    if messages.len() >= options.batch_messages || bytes >= options.batch_bytes {
                        let next = if i + 1 >= ids.len() { (index + 1, 0) } else { (index, i + 1) };
                        if !send(std::mem::take(&mut messages), next) {
                            return Ok(());
                        }
                        bytes = 0;
                    }
                }
                if !messages.is_empty() && !send(messages, (index + 1, 0)) {
                    return Ok(());
                }
            }
            SourceKind::Library { folder, .. } => {
                // another library's folder, its messages by id (the checkpoint's offset = how many
                // done): each one's original bytes, and its marks for when it's new here
                let root = &source.files[0];
                let conn = rusqlite::Connection::open_with_flags(crate::library::database_file(root), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
                let packs = crate::pack::PackStore::open(&root.join("packs"), &root.join("dicts"), crate::pack::DEFAULT_PACK_LIMIT, crate::library::ZSTD_LEVEL)?;
                let rows: Vec<(i64, crate::pack::Location, i64, i64)> = {
                    let mut stmt = conn.prepare(
                        "SELECT m.id, m.pack, m.pack_offset, m.pack_len, m.flags, m.date FROM locations l JOIN messages m ON m.id = l.message
                         WHERE l.folder = ?1 ORDER BY m.id",
                    )?;
                    let rows = stmt.query_map(params![folder], |r| Ok((r.get(0)?, Library::location(r, 1)?, r.get(4)?, r.get(5)?)))?;
                    rows.collect::<rusqlite::Result<_>>()?
                };
                for (i, (id, location, flags, date)) in rows.iter().enumerate().skip(first) {
                    if stop.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    let origin = format!("the backup's {}, message {} of {}", source.folder, i + 1, rows.len());
                    // nothing dropped: a message whose bytes can't be read comes in as a note saying so
                    let raw = match packs.read(*location) {
                        Ok(r) => r.raw,
                        Err(_) => match packs.read_lenient(*location) {
                            Ok((r, _)) => r.raw,
                            Err(e) => unreadable_backup_message(&source.folder, *id, &e.to_string()),
                        },
                    };
                    bytes += raw.len();
                    messages.push(Incoming { raw, hints: DateHints { envelope: Some(*date), file: None }, origin, flags: *flags });
                    if messages.len() >= options.batch_messages || bytes >= options.batch_bytes {
                        let next = if i + 1 >= rows.len() { (index + 1, 0) } else { (index, i + 1) };
                        if !send(std::mem::take(&mut messages), next) {
                            return Ok(());
                        }
                        bytes = 0;
                    }
                }
                if !messages.is_empty() && !send(messages, (index + 1, 0)) {
                    return Ok(());
                }
            }
            SourceKind::Eml => {
                for (i, file) in source.files.iter().enumerate().skip(first) {
                    if stop.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    let mut raw = std::fs::read(file).context(|| format!("reading {}", file.display()))?;
                    let mut flags = 0;
                    // an Outlook .msg file: as an internet message (nothing dropped: one that
                    // can't be read comes in as a note saying why)
                    if crate::msg_read::looks_like_msg(&raw) {
                        let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                        (raw, flags) = crate::msg_read::to_eml_marked(&raw).unwrap_or_else(|e| (unreadable_msg_file(&name, &e.to_string()), 0));
                    }
                    let modified = std::fs::metadata(file)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs() as i64);
                    bytes += raw.len();
                    messages.push(Incoming { raw, hints: DateHints { envelope: None, file: modified }, origin: file.display().to_string(), flags });
                    if messages.len() >= options.batch_messages || bytes >= options.batch_bytes {
                        let next = if i + 1 >= source.files.len() { (index + 1, 0) } else { (index, i + 1) };
                        if !send(std::mem::take(&mut messages), next) {
                            return Ok(());
                        }
                        bytes = 0;
                    }
                }
                if !messages.is_empty() && !send(messages, (index + 1, 0)) {
                    return Ok(());
                }
            }
        }
    }
    Ok(())
}

/// A note standing in for a message of a backup whose bytes couldn't be read.
fn unreadable_backup_message(folder: &str, id: i64, why: &str) -> Vec<u8> {
    let why = why.replace(['\r', '\n'], " ");
    format!(
        "From: Eleonora\r\nSubject: A message from a backup that couldn't be read ({folder}, message {id})\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThe backup's mailbox {folder} held a message (number {id} there) whose bytes couldn't be read: {why}\r\n"
    )
    .into_bytes()
}

/// A note standing in for a message of a .pst / .ost that couldn't be read, so it's counted, found
/// by searching, and named in the import's report.
fn unreadable_pst_message(file: &str, folder: &str, number: usize, why: &str) -> Vec<u8> {
    let why = why.replace(['\r', '\n'], " ");
    format!(
        "Subject: A message Eleonora couldn't read from {file}\r\nX-Eleonora-Import-Problem: {why}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nMessage {number} of the folder \"{folder}\" in {file} couldn't be read: {why}\r\n"
    )
    .into_bytes()
}

/// A note standing in for an Outlook .msg file that couldn't be read.
fn unreadable_msg_file(file: &str, why: &str) -> Vec<u8> {
    let why = why.replace(['\r', '\n'], " ");
    format!(
        "Subject: An Outlook message file Eleonora couldn't read: {file}\r\nX-Eleonora-Import-Problem: {why}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThe file {file} couldn't be read: {why}\r\n"
    )
    .into_bytes()
}

/// Parse stage, one message (runs on the rayon pool). `folder` is the folder's path (kept in the
/// pack record, so the library can be rebuilt from the packs), `folder_id` its row.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare(
    raw: Vec<u8>,
    hints: DateHints,
    origin: String,
    folder: &str,
    folder_id: i64,
    server_id: Option<String>,
    compression: &Compression,
    keep_raw: bool,
) -> Result<Prepared> {
    let parsed = parse::parse(&raw, hints, now());
    let meta = serde_json::to_vec(&RecordMeta { mid: &parsed.message_id, date: parsed.date, ds: parsed.date_source.code(), folder })?;
    let record = pack::encode(&raw, parsed.hash, meta, compression)?;
    Ok(Prepared { parsed, record, origin, sample: keep_raw.then_some(raw), folder: folder_id, server_id, derived: false, originals: Vec::new(), flags: 0, recovered: false })
}

/// Dates closer than this are the same message's (time zones, a missing Date header read
/// from the mbox envelope).
const SAME_MESSAGE_DATES: i64 = 36 * 3600;
/// Dates before 1980 are broken (old clients), so they don't count against a match.
const PLAUSIBLE_DATE: i64 = 315_532_800;

/// A subject for comparing copies: lowercase, without "Re:" / "Fwd:" prefixes, spaces collapsed.
pub(crate) fn subject_key(subject: &str) -> String {
    let mut s = subject.trim().to_lowercase();
    loop {
        let before = s.len();
        for prefix in ["re:", "fwd:", "fw:", "aw:", "sv:", "wg:", "re :", "fw :"] {
            if let Some(rest) = s.strip_prefix(prefix) {
                s = rest.trim_start().to_string();
            }
        }
        if s.len() == before {
            break;
        }
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn dates_agree(a: i64, b: i64) -> bool {
    a < PLAUSIBLE_DATE || b < PLAUSIBLE_DATE || (a - b).abs() <= SAME_MESSAGE_DATES
}

fn senders_agree(a: &str, b: &str) -> bool {
    a.is_empty() || b.is_empty() || a.eq_ignore_ascii_case(b)
}

fn first_sender(m: &ParsedMessage) -> &str {
    m.from.first().map(|a| a.address.as_str()).unwrap_or("")
}

/// Two parsed messages are copies of one message.
fn alike(a: &ParsedMessage, b: &ParsedMessage) -> bool {
    a.message_id == b.message_id
        && a.message_id_made == b.message_id_made
        && dates_agree(a.date, b.date)
        && senders_agree(first_sender(a), first_sender(b))
        && subject_key(&a.subject) == subject_key(&b.subject)
}

/// A stored message this one is another copy of: the same Message-ID, and date, sender and
/// subject agree (Message-IDs do collide: broken old clients, mailing-list copies).
pub(crate) fn same_message(conn: &rusqlite::Connection, m: &ParsedMessage) -> Result<Option<i64>> {
    if m.message_id.is_empty() {
        return Ok(None);
    }
    let mut candidates = conn.prepare_cached("SELECT id, date, subject FROM messages WHERE message_id = ?1 AND message_id_made = ?2 LIMIT 20")?;
    let rows: Vec<(i64, i64, String)> =
        candidates.query_map(params![m.message_id, m.message_id_made], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
    let mut sender = conn.prepare_cached(
        "SELECT a.address FROM message_addresses ma JOIN addresses a ON a.id = ma.address WHERE ma.message = ?1 AND ma.role = 0 ORDER BY ma.position LIMIT 1",
    )?;
    let key = subject_key(&m.subject);
    for (id, date, subject) in rows {
        if !dates_agree(date, m.date) || subject_key(&subject) != key {
            continue;
        }
        let stored: String = sender.query_row(params![id], |r| r.get(0)).optional()?.unwrap_or_default();
        if senders_agree(&stored, first_sender(m)) {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

pub(crate) struct WriterState {
    import_id: i64,
    checkpoint: Checkpoint,
    addresses: HashMap<String, i64>,
    problems: BTreeMap<String, ProblemSummary>,
    /// With `only_new`: the messages the library had when the import started are those up to
    /// this id (left alone).
    had_up_to: Option<i64>,
}

impl WriterState {
    pub(crate) fn new(import_id: i64, checkpoint: Checkpoint) -> WriterState {
        WriterState { import_id, checkpoint, addresses: HashMap::new(), problems: BTreeMap::new(), had_up_to: None }
    }

    /// Leaves out messages the library has now (`ImportOptions::only_new`).
    fn only_new(&mut self, library: &Library) -> Result<()> {
        self.had_up_to = Some(library.conn.query_row("SELECT COALESCE(MAX(id), 0) FROM messages", [], |r| r.get(0))?);
        Ok(())
    }

    fn had(&self, id: i64) -> bool {
        self.had_up_to.is_some_and(|top| id <= top)
    }

    pub(crate) fn counts(&self) -> &Counts {
        &self.checkpoint.counts
    }

    fn store_batch(&mut self, library: &mut Library, batch: PreparedBatch) -> Result<()> {
        self.checkpoint.done += batch.items.len() as u64;
        self.checkpoint.source = batch.next.0;
        self.checkpoint.offset = batch.next.1;
        self.store(library, &batch.items)
    }

    /// Stores messages in one transaction (each in its own folder), with the checkpoint.
    pub(crate) fn store(&mut self, library: &mut Library, items: &[Prepared]) -> Result<()> {
        // Decide what each message is, and append the new ones' pack records first: once
        // flushed, the database may point at them.
        let mut plans = Vec::with_capacity(items.len());
        let mut originals: Vec<Vec<(usize, pack::Location)>> = Vec::with_capacity(items.len());
        {
            let mut here_hash: HashMap<[u8; 32], usize> = HashMap::new();
            let mut here_id: HashMap<&str, Vec<usize>> = HashMap::new();
            let mut seen_originals = std::collections::HashSet::new();
            for (i, item) in items.iter().enumerate() {
                let m = &item.parsed;
                // a copy's own bytes are kept, unless Eleonora made them (its originals are)
                let keep = |library: &Library| -> Result<Option<pack::Location>> {
                    if item.derived { Ok(None) } else { Ok(Some(library.packs.append(&item.record)?)) }
                };
                let plan = if let Some(id) = stored_bytes(&library.conn, &m.hash)? {
                    Plan::Same(id)
                } else if let Some(&j) = here_hash.get(&m.hash) {
                    Plan::SameAsItem(j)
                } else if let Some(id) = same_message(&library.conn, m)? {
                    here_hash.insert(m.hash, i);
                    // (a message the library had, left alone: its bytes aren't kept either)
                    if self.had(id) { Plan::Same(id) } else { Plan::Copy(id, keep(library)?) }
                } else if let Some(j) = here_id.get(m.message_id.as_str()).and_then(|js| js.iter().copied().find(|&j| alike(&items[j].parsed, m))) {
                    here_hash.insert(m.hash, i);
                    Plan::CopyOfItem(j, keep(library)?)
                } else {
                    here_hash.insert(m.hash, i);
                    here_id.entry(m.message_id.as_str()).or_default().push(i);
                    Plan::New(library.packs.append(&item.record)?)
                };
                plans.push(plan);
                originals.push(append_originals(library, item, &mut seen_originals)?);
            }
        }
        library.packs.flush(true)?;

        let added = now();
        let tx = library.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut ids: Vec<i64> = vec![0; items.len()];
        for (i, ((item, plan), new_originals)) in items.iter().zip(plans).zip(originals).enumerate() {
            let m = &item.parsed;
            self.checkpoint.counts.seen += 1;
            self.checkpoint.counts.bytes += m.raw_len;
            let server_id = item.server_id.as_deref();
            let (id, copy, kept) = match plan {
                Plan::Same(id) if self.had(id) => {
                    self.checkpoint.counts.already_here += 1;
                    continue;
                }
                // a message classic no longer listed that the library has (moved in classic to
                // a mailbox imported already): no second place for it
                Plan::Same(_) | Plan::SameAsItem(_) | Plan::Copy(..) | Plan::CopyOfItem(..) if item.recovered => {
                    self.checkpoint.counts.recovered_already += 1;
                    continue;
                }
                Plan::Same(id) => (id, false, None),
                Plan::SameAsItem(j) => (ids[j], false, None),
                Plan::Copy(id, kept) => (id, true, kept),
                Plan::CopyOfItem(j, kept) => (ids[j], true, kept),
                Plan::New(location) => {
                    let id = self.insert_message(&tx, m, location, item.folder, server_id, added, item.flags)?;
                    ids[i] = id;
                    insert_copy(&tx, id, Some(item.folder), server_id, "mime", &m.hash, m.raw_len, location, added)?;
                    for (k, at) in new_originals {
                        let o = &item.originals[k];
                        insert_copy(&tx, id, Some(item.folder), server_id, o.format, &o.hash, o.size, at, added)?;
                    }
                    self.note_problems(&tx, m, id, &item.origin)?;
                    let text = index_text(m);
                    library.index.add(&text.as_doc(id, m.date, m.raw_len, m.attached() as u64, &[item.folder]))?;
                    note_server_item(&tx, item, id)?;
                    continue;
                }
            };
            ids[i] = id;
            // this source's own bytes, and what it was made from, as copies of the message
            if let Some(at) = kept {
                insert_copy(&tx, id, Some(item.folder), server_id, "mime", &m.hash, m.raw_len, at, added)?;
            }
            for (k, at) in new_originals {
                let o = &item.originals[k];
                insert_copy(&tx, id, Some(item.folder), server_id, o.format, &o.hash, o.size, at, added)?;
            }
            // moved away from this folder in Eleonora, the server not caught up yet: the server's
            // copy here is the same item on its way out, not a message to put back (2026-10-18:
            // mail the rules had filed showed up in the Inbox again as well)
            let moved_away: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM pending_ops WHERE kind = 'move' AND json_extract(payload, '$.message') = ?1 AND json_extract(payload, '$.from') = ?2)",
                params![id, item.folder],
                |r| r.get(0),
            )?;
            if moved_away {
                self.checkpoint.counts.duplicates += 1;
                continue;
            }
            let added_here = tx
                .prepare_cached("INSERT OR IGNORE INTO locations (message, folder, date, server_id) SELECT id, ?2, date, ?3 FROM messages WHERE id = ?1")?
                .execute(params![id, item.folder, item.server_id])?;
            if copy {
                self.checkpoint.counts.merged += 1;
            } else if added_here == 1 {
                self.checkpoint.counts.new_locations += 1;
            } else {
                self.checkpoint.counts.duplicates += 1;
            }
            if added_here == 1 {
                // the index entry lists the message's folders: rewrite it
                tx.prepare_cached("INSERT OR IGNORE INTO index_pending (message) VALUES (?1)")?.execute(params![id])?;
                let folders = folders_of(&tx, id)?;
                let date: i64 = tx.query_row("SELECT date FROM messages WHERE id = ?1", params![id], |r| r.get(0))?;
                let text = index_text(m);
                library.index.replace(&text.as_doc(id, date, m.raw_len, m.attached() as u64, &folders))?;
            }
            note_server_item(&tx, item, id)?;
        }
        tx.execute(
            "UPDATE imports SET checkpoint = ?2 WHERE id = ?1",
            params![self.import_id, serde_json::to_string(&self.checkpoint)?],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn insert_message(
        &mut self,
        tx: &Transaction,
        m: &ParsedMessage,
        location: pack::Location,
        folder: i64,
        server_id: Option<&str>,
        added: i64,
        flags: i64,
    ) -> Result<i64> {
        tx.prepare_cached(
            "INSERT INTO messages (content_hash, message_id, message_id_made, date, date_source, from_display, subject, snippet,
                size, attachment_count, list_id, parse_status, pack, pack_offset, pack_len, added, flags)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        )?
        .execute(params![
            &m.hash[..],
            m.message_id,
            m.message_id_made,
            m.date,
            m.date_source.code(),
            m.from_display(),
            m.subject,
            m.snippet,
            m.raw_len as i64,
            m.attached() as i64,
            m.list_id,
            m.status.code(),
            location.pack as i64,
            location.offset as i64,
            location.len as i64,
            added,
            flags,
        ])?;
        let id = tx.last_insert_rowid();
        match m.status {
            ParseStatus::Ok => {}
            ParseStatus::Fixed => self.checkpoint.counts.fixed += 1,
            ParseStatus::Failed => self.checkpoint.counts.unreadable += 1,
        }
        self.checkpoint.counts.imported += 1;
        tx.prepare_cached("INSERT INTO locations (message, folder, date, server_id) VALUES (?1, ?2, ?3, ?4)")?
            .execute(params![id, folder, m.date, server_id])?;
        self.insert_details(tx, id, m)?;
        Ok(id)
    }

    /// Addresses, references and attachments of a message.
    fn insert_details(&mut self, tx: &Transaction, id: i64, m: &ParsedMessage) -> Result<()> {
        for (role, list) in [(ROLE_FROM, &m.from), (ROLE_TO, &m.to), (ROLE_CC, &m.cc), (ROLE_BCC, &m.bcc)] {
            for (position, a) in list.iter().enumerate() {
                let address = self.address_id(tx, &a.address)?;
                tx.prepare_cached("INSERT OR IGNORE INTO message_addresses (message, role, position, address, name) VALUES (?1, ?2, ?3, ?4, ?5)")?
                    .execute(params![id, role, position as i64, address, a.name])?;
            }
        }
        for (kind, list) in [(REF_IN_REPLY_TO, &m.in_reply_to), (REF_REFERENCES, &m.references)] {
            for (position, r) in list.iter().enumerate() {
                tx.prepare_cached("INSERT OR IGNORE INTO message_refs (message, kind, position, ref) VALUES (?1, ?2, ?3, ?4)")?
                    .execute(params![id, kind, position as i64, r])?;
            }
        }
        for a in &m.attachments {
            let attachment: i64 = tx
                .prepare_cached(
                    "INSERT INTO attachments (hash, size, mime) VALUES (?1, ?2, ?3)
                     ON CONFLICT (hash) DO UPDATE SET size = excluded.size RETURNING id",
                )?
                .query_row(params![&a.hash[..], a.size as i64, a.mime], |r| r.get(0))?;
            tx.prepare_cached("INSERT OR IGNORE INTO attachment_refs (message, part, attachment, name, kind) VALUES (?1, ?2, ?3, ?4, ?5)")?
                .execute(params![id, a.part, attachment, a.name, a.kind.code()])?;
        }
        Ok(())
    }

    /// Keeps sources' own bytes for messages already stored (fetched again: earlier only where
    /// they were was recorded). Each item: the message it belongs to, and the copy as fetched
    /// (its bytes kept unless Eleonora made them; its originals kept). Returns the copies added.
    pub(crate) fn add_copies(&mut self, library: &mut Library, items: &[(i64, Prepared)]) -> Result<u64> {
        let mut seen = std::collections::HashSet::new();
        let mut plans = Vec::with_capacity(items.len());
        for (_, item) in items {
            let hash = item.parsed.hash;
            let main = if !item.derived && !seen.contains(&hash) && stored_bytes(&library.conn, &hash)?.is_none() {
                seen.insert(hash);
                Some(library.packs.append(&item.record)?)
            } else {
                None
            };
            plans.push((main, append_originals(library, item, &mut seen)?));
        }
        library.packs.flush(true)?;
        let added = now();
        let tx = library.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut n = 0;
        for ((message, item), (main, originals)) in items.iter().zip(plans) {
            let server_id = item.server_id.as_deref();
            if let Some(at) = main {
                insert_copy(&tx, *message, Some(item.folder), server_id, "mime", &item.parsed.hash, item.parsed.raw_len, at, added)?;
                n += 1;
            }
            for (k, at) in originals {
                let o = &item.originals[k];
                insert_copy(&tx, *message, Some(item.folder), server_id, o.format, &o.hash, o.size, at, added)?;
                n += 1;
            }
        }
        tx.commit()?;
        self.checkpoint.counts.copies_kept += n;
        Ok(n)
    }

    /// An edit of a message (`message_edit`): `item` stored as its "edited" copy and shown in
    /// its place; None puts its original (its first copy that isn't an edit) back in front.
    pub(crate) fn file_edit(&mut self, library: &mut Library, message: i64, item: Option<Prepared>) -> Result<()> {
        let copy: Option<i64> = match item {
            Some(item) => {
                let hash = item.parsed.hash;
                let have: Option<i64> = library.conn.query_row("SELECT id FROM copies WHERE content_hash = ?1", params![&hash[..]], |r| r.get(0)).optional()?;
                match have {
                    Some(id) => Some(id),
                    None => {
                        let at = library.packs.append(&item.record)?;
                        library.packs.flush(true)?;
                        let tx = library.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
                        insert_copy(&tx, message, Some(item.folder), None, "edited", &hash, item.parsed.raw_len, at, now())?;
                        tx.commit()?;
                        library.conn.query_row("SELECT id FROM copies WHERE content_hash = ?1", params![&hash[..]], |r| r.get(0)).optional()?
                    }
                }
            }
            None => library.conn.query_row("SELECT id FROM copies WHERE message = ?1 AND format != 'edited' ORDER BY id LIMIT 1", params![message], |r| r.get(0)).optional()?,
        };
        if let Some(copy) = copy {
            self.swap_to_copy(library, message, copy)?;
        }
        Ok(())
    }

    /// Makes copy `copy` (one of message `message`'s own copies) the bytes the message is shown
    /// and searched from: the more original copy of a duplicate (`Library::prefer_originals`).
    /// The message keeps its id, folders, server items, Message-ID and date; what's read from
    /// the bytes (subject, preview, addresses, attachments) is read again from the copy, and
    /// the search entry is redone. The bytes it had stay as a copy.
    pub(crate) fn swap_to_copy(&mut self, library: &mut Library, message: i64, copy: i64) -> Result<()> {
        let (hash, location): (Vec<u8>, pack::Location) = library.conn.query_row(
            "SELECT content_hash, pack, pack_offset, pack_len FROM copies WHERE id = ?1 AND message = ?2",
            params![copy, message],
            |r| Ok((r.get(0)?, Library::location(r, 1)?)),
        )?;
        let raw = library.packs.read(location)?.raw;
        let m = parse::parse(&raw, DateHints::default(), now());
        let tx = library.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        for table in ["message_addresses", "message_refs", "attachment_refs"] {
            tx.execute(&format!("DELETE FROM {table} WHERE message = ?1"), params![message])?;
        }
        tx.execute(
            "UPDATE messages SET content_hash = ?2, from_display = ?3, subject = ?4, snippet = ?5, size = ?6, attachment_count = ?7, list_id = ?8,
                parse_status = ?9, pack = ?10, pack_offset = ?11, pack_len = ?12 WHERE id = ?1",
            params![
                message,
                hash,
                m.from_display(),
                m.subject,
                m.snippet,
                m.raw_len as i64,
                m.attached() as i64,
                m.list_id,
                m.status.code(),
                location.pack as i64,
                location.offset as i64,
                location.len as i64
            ],
        )?;
        self.insert_details(&tx, message, &m)?;
        tx.execute("INSERT OR IGNORE INTO index_pending (message) VALUES (?1)", params![message])?;
        let folders = folders_of(&tx, message)?;
        let date: i64 = tx.query_row("SELECT date FROM messages WHERE id = ?1", params![message], |r| r.get(0))?;
        tx.commit()?;
        library.index.replace(&index_text(&m).as_doc(message, date, m.raw_len, m.attached() as u64, &folders))?;
        Ok(())
    }

    /// Puts another copy in place of stored message `old` (e.g. an archive item that a later
    /// converter could read). When the copy turns out to be a message the library has already
    /// (same bytes, or same Message-ID and the checks agree), `old`'s folders and server items
    /// move to that message and `old` is removed; otherwise `old` is rewritten from the copy.
    /// Returns the message that now stands for it.
    pub(crate) fn replace_message(&mut self, library: &mut Library, old: i64, item: &Prepared) -> Result<i64> {
        let m = &item.parsed;
        let target = match stored_bytes(&library.conn, &m.hash)?.filter(|&id| id != old) {
            Some(id) => Some(id),
            None => same_message(&library.conn, m)?.filter(|&id| id != old),
        };
        let location = if target.is_none() { Some(library.packs.append(&item.record)?) } else { None };
        let new_originals = append_originals(library, item, &mut std::collections::HashSet::new())?;
        library.packs.flush(true)?;
        // where the old bytes came from: the copies made now come from there too
        let (from_folder, from_server): (Option<i64>, Option<String>) = library
            .conn
            .query_row(
                "SELECT folder, server_id FROM copies WHERE message = ?1 ORDER BY id LIMIT 1",
                params![old],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or((Some(item.folder), item.server_id.clone()));
        let added = now();
        let tx = library.conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // the old bytes were Eleonora's own note (holding the export), not an original
        tx.execute("DELETE FROM copies WHERE message = ?1", params![old])?;
        let id = match (target, location) {
            (Some(target), _) => {
                tx.execute("UPDATE OR IGNORE locations SET message = ?2 WHERE message = ?1", params![old, target])?;
                tx.execute("UPDATE OR IGNORE server_items SET message = ?2 WHERE message = ?1", params![old, target])?;
                // (rows that couldn't move: the target was already in that folder)
                for table in ["locations", "server_items", "message_addresses", "message_refs", "attachment_refs", "index_pending"] {
                    tx.execute(&format!("DELETE FROM {table} WHERE message = ?1"), params![old])?;
                }
                tx.execute("UPDATE import_problems SET message = ?2 WHERE message = ?1", params![old, target])?;
                tx.execute("DELETE FROM messages WHERE id = ?1", params![old])?;
                library.index.delete(old as u64)?;
                self.checkpoint.counts.merged += 1;
                target
            }
            (None, Some(location)) => {
                for table in ["message_addresses", "message_refs", "attachment_refs"] {
                    tx.execute(&format!("DELETE FROM {table} WHERE message = ?1"), params![old])?;
                }
                tx.execute(
                    "UPDATE messages SET content_hash = ?2, message_id = ?3, message_id_made = ?4, date = ?5, date_source = ?6, from_display = ?7,
                        subject = ?8, snippet = ?9, size = ?10, attachment_count = ?11, list_id = ?12, parse_status = ?13, pack = ?14,
                        pack_offset = ?15, pack_len = ?16 WHERE id = ?1",
                    params![
                        old,
                        &m.hash[..],
                        m.message_id,
                        m.message_id_made,
                        m.date,
                        m.date_source.code(),
                        m.from_display(),
                        m.subject,
                        m.snippet,
                        m.raw_len as i64,
                        m.attached() as i64,
                        m.list_id,
                        m.status.code(),
                        location.pack as i64,
                        location.offset as i64,
                        location.len as i64
                    ],
                )?;
                tx.execute("UPDATE locations SET date = ?2 WHERE message = ?1", params![old, m.date])?;
                self.insert_details(&tx, old, m)?;
                insert_copy(&tx, old, from_folder, from_server.as_deref(), "mime", &m.hash, m.raw_len, location, added)?;
                self.checkpoint.counts.imported += 1;
                old
            }
            (None, None) => unreachable!("a copy without a match always gets a pack record"),
        };
        for (k, at) in new_originals {
            let o = &item.originals[k];
            insert_copy(&tx, id, from_folder, from_server.as_deref(), o.format, &o.hash, o.size, at, added)?;
        }
        let folders = folders_of(&tx, id)?;
        let date: i64 = tx.query_row("SELECT date FROM messages WHERE id = ?1", params![id], |r| r.get(0))?;
        tx.commit()?;
        let text = index_text(m);
        library.index.replace(&text.as_doc(id, date, m.raw_len, m.attached() as u64, &folders))?;
        Ok(id)
    }

    fn address_id(&mut self, tx: &Transaction, address: &str) -> Result<i64> {
        let key = address.to_lowercase();
        if let Some(id) = self.addresses.get(&key) {
            return Ok(*id);
        }
        let id: i64 = tx
            .prepare_cached("INSERT INTO addresses (address) VALUES (?1) ON CONFLICT (address) DO UPDATE SET address = excluded.address RETURNING id")?
            .query_row(params![key], |r| r.get(0))?;
        if self.addresses.len() > 2_000_000 {
            self.addresses.clear();
        }
        self.addresses.insert(key, id);
        Ok(id)
    }

    fn note_problems(&mut self, tx: &Transaction, m: &ParsedMessage, id: i64, origin: &str) -> Result<()> {
        for p in &m.problems {
            tx.prepare_cached("INSERT INTO import_problems (import, message, source, kind, detail) VALUES (?1, ?2, ?3, ?4, ?5)")?
                .execute(params![self.import_id, id, origin, p.kind, p.detail])?;
            let entry = self
                .problems
                .entry(p.kind.to_string())
                .or_insert_with(|| ProblemSummary { count: 0, example: format!("{} ({origin})", p.detail) });
            entry.count += 1;
        }
        Ok(())
    }
}

fn note_server_item(tx: &Transaction, item: &Prepared, message: i64) -> Result<()> {
    if let Some(server_id) = &item.server_id {
        tx.prepare_cached("INSERT OR IGNORE INTO server_items (folder, server_id, message) VALUES (?1, ?2, ?3)")?
            .execute(params![item.folder, server_id, message])?;
    }
    Ok(())
}

fn folders_of(tx: &Transaction, id: i64) -> Result<Vec<i64>> {
    let mut stmt = tx.prepare_cached("SELECT folder FROM locations WHERE message = ?1 ORDER BY folder")?;
    Ok(stmt.query_map(params![id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Access;
    use crate::progress::Silent;

    fn message(received: &str, id: &str, subject: &str, date: &str) -> String {
        format!("Received: {received}\r\nFrom: Ann <ann@example.com>\r\nTo: bob@example.com\r\nSubject: {subject}\r\nDate: {date}\r\nMessage-ID: <{id}>\r\n\r\nHello there.\r\n")
    }

    fn import_files(library: &mut Library, dir: &std::path::Path, files: &[(&str, String)], into: &str) -> Counts {
        let mut paths = Vec::new();
        for (name, text) in files {
            let path = dir.join(name);
            std::fs::write(&path, text).unwrap();
            paths.push(path);
        }
        let options = ImportOptions { destination: Some(into.into()), ..Default::default() };
        import(library, &paths, &options, &Silent).unwrap().counts
    }

    /// Outlook's marks come along from .msg (and .pst) files: unread and replied stay so, and a
    /// message read in Outlook comes in read.
    #[test]
    fn outlook_files_keep_their_read_and_replied_marks() {
        use crate::fts::{Prop, Value};
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let write = |name: &str, n: u32, flags: Option<i64>, verb: Option<i64>| {
            let mime = format!("From: Ann <ann@example.com>\r\nTo: bob@example.com\r\nSubject: Note {n}\r\nDate: Mon, 2 Mar 2026 10:00:00 +0000\r\nMessage-ID: <m{n}@example.com>\r\n\r\nHello\r\n");
            let mut item = crate::msg::from_mime(mime.as_bytes());
            item.props.0.retain(|p| p.id != 0x0E07);
            for (id, v) in [(0x0E07u16, flags), (0x1081, verb)] {
                if let Some(v) = v {
                    item.props.0.push(Prop { id, ptype: 0x0003, named: None, value: Value::Int(v) });
                }
            }
            std::fs::write(src.join(name), crate::msg::write(&item).unwrap()).unwrap();
        };
        write("unread.msg", 1, Some(0), Some(102));
        write("read.msg", 2, Some(1), Some(104));
        let options = ImportOptions { destination: Some("Saved".into()), ..Default::default() };
        import(&mut library, &[src], &options, &Silent).unwrap();
        let flags = |n: u32| -> i64 {
            library.conn.query_row("SELECT flags FROM messages WHERE message_id = ?1", params![format!("m{n}@example.com")], |r| r.get(0)).unwrap()
        };
        assert_eq!(flags(1) & (crate::marks::UNREAD | crate::marks::REPLIED), crate::marks::UNREAD | crate::marks::REPLIED);
        assert_eq!(flags(2) & (crate::marks::UNREAD | crate::marks::FORWARDED), crate::marks::FORWARDED);
        // and the folder's unread count says so
        let unread: i64 = library.conn.query_row("SELECT SUM(unread) FROM folder_counts", [], |r| r.get(0)).unwrap();
        assert_eq!(unread, 1);
    }

    /// A slip in a name ("Fred Kestaru" for Fred Kestrau): the search finds the one
    /// message with the slip, and offers the spelling the mail holds, with how many that finds.
    #[test]
    fn a_misspelled_search_offers_the_spelling_the_mail_has() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let from = |n: usize, name: &str, body: &str| {
            format!("From: {name} <fkestrau@example-law.com>\r\nTo: bob@example.com\r\nSubject: Project update {n}\r\nDate: Mon, {} Jan 2024 10:00:00 +0000\r\nMessage-ID: <s{n}@x>\r\n\r\n{body}\r\n", n + 1)
        };
        // ("free", spelled like "Fred" and in many more messages: a word the mail has, never
        // "corrected")
        let free = |n: usize| format!("From: Shop <deals@example.com>\r\nTo: bob@example.com\r\nSubject: Free shipping {n}\r\nDate: Tue, 2 Jan 2024 10:00:00 +0000\r\nMessage-ID: <f{n}@x>\r\n\r\nFree delivery.\r\n");
        let files: Vec<(String, String)> = (0..5)
            .map(|n| (format!("{n}.eml"), from(n, "Fred Kestrau", "Regards, Fred Kestrau")))
            .chain((0..30).map(|n| (format!("free{n}.eml"), free(n))))
            .chain(std::iter::once(("typo.eml".to_string(), format!("From: Ann <ann@example.com>\r\nTo: bob@example.com\r\nSubject: Hanover\r\nDate: Mon, 9 Jan 2024 10:00:00 +0000\r\nMessage-ID: <t@x>\r\n\r\nAsk Fred Kestaru about it.\r\n"))))
            .collect();
        let refs: Vec<(&str, String)> = files.iter().map(|(n, t)| (n.as_str(), t.clone())).collect();
        import_files(&mut library, &src, &refs, "Inbox");
        let (result, _) = library.search("Fred Kestaru", 10, crate::SortOrder::Newest).unwrap();
        assert_eq!(result.total, 1, "only the message with the slip");
        let s = result.suggestions.first().expect("a spelling offered");
        assert_eq!(s.query, "Fred Kestrau");
        assert!(s.why.contains("“Kestrau”") && s.why.contains("5 messages"), "{}", s.why);
        // a field name and lowercase are kept as typed
        let (result, _) = library.search("from:kestaru", 10, crate::SortOrder::Newest).unwrap();
        assert_eq!(result.suggestions.first().map(|s| s.query.as_str()), Some("from:kestrau"));
        // a search that finds plenty offers nothing
        let (result, _) = library.search("Township", 10, crate::SortOrder::Newest).unwrap();
        assert!(result.suggestions.is_empty());
        assert_eq!(crate::index::edits("kestaru", "kestrau"), 1, "two letters swapped count as one change");
    }

    #[test]
    fn copies_with_the_same_message_id_are_merged() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let date = "Fri, 31 Dec 1999 20:38:46 -0500";
        let first = import_files(&mut library, &src, &[("a.eml", message("from a by b", "1@x", "Hello", date))], "Old");
        assert_eq!(first.imported, 1);

        // Another copy (other Received lines, "Re:" doesn't matter, 3 hours off): merged.
        // Same Message-ID but another subject (a collision): kept apart.
        let second = import_files(
            &mut library,
            &src,
            &[
                ("b.eml", message("from c by d", "1@x", "RE: Hello", "Sat, 1 Jan 2000 01:38:46 +0000")),
                ("c.eml", message("from c by d", "1@x", "Something else", date)),
            ],
            "Server",
        );
        assert_eq!((second.imported, second.merged), (1, 1), "{second:?}");
        let locations: i64 = library.conn.query_row("SELECT COUNT(*) FROM locations", [], |r| r.get(0)).unwrap();
        assert_eq!(locations, 3);
        let messages: i64 = library.conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap();
        assert_eq!(messages, 2);
        // every copy keeps its own bytes: the first copy and the merged one, byte for byte
        let first: i64 = library.conn.query_row("SELECT id FROM messages WHERE subject = 'Hello'", [], |r| r.get(0)).unwrap();
        let copies = library.copies_of(first).unwrap();
        assert_eq!(copies.len(), 2, "{copies:?}");
        assert_eq!(copies[1].folder.as_deref(), Some("Server"));
        let kept = library.copy_bytes(copies[1].id).unwrap();
        assert_eq!(kept, message("from c by d", "1@x", "RE: Hello", "Sat, 1 Jan 2000 01:38:46 +0000").into_bytes());
        // the merged copy is found in its new folder
        let (result, _) = library.search("hello", 10, crate::SortOrder::Newest).unwrap();
        assert_eq!(result.total, 2);
    }

    /// Mailboxes left out of search: their messages are still indexed, but searches leave them
    /// out (and say how many), unless asked to look everywhere; a level's switch applies to what's
    /// under it, and a switch below puts one back.
    #[test]
    fn searches_leave_out_the_mailboxes_switched_off() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mail = |id: &str, mailer: &str| format!("From: bob@x.com\r\nTo: me@x.com\r\nSubject: note {id}\r\nMessage-ID: <{id}@x>\r\nX-Mailer: {mailer}\r\nDate: Fri, 1 Dec 1999 20:38:46 -0500\r\n\r\nhello\r\n");
        import_files(&mut library, &src, &[("a.eml", mail("1", "Outlook")), ("b.eml", mail("2", "Outlook"))], "Inbox");
        import_files(&mut library, &src, &[("c.eml", mail("3", "Eudora"))], "Lists");
        let found = |l: &Library, q: &str, everywhere: bool| {
            let (r, _) = l.search_scoped(q, 10, crate::SortOrder::Newest, everywhere).unwrap();
            (r.total, r.hidden)
        };
        assert_eq!(found(&library, "hello", false), (3, 0));
        let lists = library.find_folder("Lists").unwrap().unwrap();
        let state = library.set_search_scope(&format!("folder:{lists}"), Some(false)).unwrap();
        assert_eq!(state.excluded, vec![lists]);
        assert_eq!(found(&library, "hello", false), (2, 1), "Lists left out, and counted");
        assert_eq!(found(&library, "hello", true), (3, 0), "Include all mailboxes");
        // new mail is taken into account without working everything out again: one more in Lists
        // (left out), and a copy of a Lists message arriving in the Inbox (shown again)
        import_files(&mut library, &src, &[("d.eml", mail("4", "Eudora"))], "Lists");
        assert_eq!(found(&library, "hello", false), (2, 2));
        import_files(&mut library, &src, &[("e.eml", mail("4", "Eudora"))], "Inbox");
        assert_eq!(found(&library, "hello", false), (3, 1), "a message also in a searched folder shows");
        // header searches too
        while library.update_header_index(10).unwrap() > 0 {}
        library.commit_header_index().unwrap();
        assert_eq!(found(&library, "x-mailer:eudora", false), (1, 1), "the Inbox copy of 4, not 3");
        assert_eq!(found(&library, "x-mailer:outlook", false), (2, 0));
        // the whole account off, then the Inbox put back
        let account: i64 = library.conn.query_row("SELECT account FROM folders WHERE id = ?1", [lists], |r| r.get(0)).unwrap();
        library.set_search_scope(&format!("folder:{lists}"), None).unwrap();
        library.set_search_scope(&format!("account:{account}"), Some(false)).unwrap();
        assert_eq!(found(&library, "hello", false), (0, 4));
        let inbox = library.find_folder("Inbox").unwrap().unwrap();
        library.set_search_scope(&format!("folder:{inbox}"), Some(true)).unwrap();
        assert_eq!(found(&library, "hello", false), (3, 1), "one folder searched again");
        // a switch that says what the level above says is dropped
        library.set_search_scope(&format!("account:{account}"), Some(true)).unwrap();
        assert!(!library.search_scope().unwrap().contains_key(&format!("account:{account}")));
        assert!(library.set_search_scope("folder:x", Some(true)).is_err());
    }

    /// `in:` finds every account's mailbox of a kind whatever it's called (Inbox and classic's In,
    /// Sent Items, Sent, and classic's Out…), where messages are now (after a move too), and
    /// `from:me` / `to:me` are the user's own addresses.
    #[test]
    fn in_finds_every_mailbox_of_a_kind_and_from_me_is_your_own_mail() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mail = |from: &str, to: &str, id: &str| format!("From: {from}\r\nTo: {to}\r\nSubject: roof {id}\r\nMessage-ID: <{id}@x>\r\nDate: Fri, 1 Dec 1999 12:00:00 +0000\r\n\r\nroof\r\n");
        import_files(&mut library, &src, &[("1.eml", mail("ann@a.com", "me@x.com", "1"))], "Inbox");
        import_files(&mut library, &src, &[("2.eml", mail("bob@b.com", "me@x.com", "2"))], "In");
        import_files(&mut library, &src, &[("3.eml", mail("me@x.com", "ann@a.com", "3"))], "Sent Items");
        import_files(&mut library, &src, &[("4.eml", mail("me@x.com", "bob@b.com", "4"))], "Out");
        import_files(&mut library, &src, &[("5.eml", mail("spam@s.com", "me@x.com", "5"))], "Junk Email");
        import_files(&mut library, &src, &[("6.eml", mail("carol@c.com", "me@x.com", "6"))], "Clients/Acme");
        library.conn.execute("UPDATE accounts SET address = 'me@x.com'", []).unwrap();
        let found = |l: &Library, q: &str| {
            let (_, rows) = l.search(q, 10, crate::SortOrder::Newest).unwrap();
            let mut ids: Vec<String> = rows.into_iter().map(|r| r.message_id.trim_matches(['<', '>']).split('@').next().unwrap().to_string()).collect();
            ids.sort();
            ids.join(",")
        };
        assert_eq!(found(&library, "in:inbox roof"), "1,2", "Inbox and classic's In");
        assert_eq!(found(&library, "in:In"), "1,2");
        assert_eq!(found(&library, "in:sent roof"), "3,4", "Sent Items and classic's Out");
        assert_eq!(found(&library, r#"in:"Sent Items""#), "3,4");
        assert_eq!(found(&library, "folder:spam"), "5");
        assert_eq!(found(&library, "in:acme"), "6", "a folder inside another, by its own name");
        assert_eq!(found(&library, "in:clients/acme"), "6");
        assert_eq!(found(&library, "-in:junk roof"), "1,2,3,4,6");
        assert_eq!(found(&library, "in:inbox OR in:junk"), "1,2,5");
        assert_eq!(found(&library, "in:nothing-called-this"), "");
        assert_eq!(found(&library, "from:me roof"), "3,4");
        assert_eq!(found(&library, "to:me in:inbox"), "1,2");
        assert_eq!(found(&library, "recipient:me"), "1,2,5,6");
        // a message moved is found where it is now
        let junk = library.find_folder("Junk Email").unwrap().unwrap();
        let acme = library.find_folder("Clients/Acme").unwrap().unwrap();
        let five = library.search("roof 5", 1, crate::SortOrder::Newest).unwrap().1[0].id;
        library.move_messages(&[five], junk, acme).unwrap();
        assert_eq!(found(&library, "in:acme"), "5,6");
        assert_eq!(found(&library, "in:junk"), "");
        assert_eq!(super::super::search_marks::folder_kind("Sent.mbx"), Some("sent"));
    }

    /// Mail to an account's alias is the user's own (`to:me`, `from:me`) and found by `alias:`
    #[test]
    fn mail_to_an_alias_is_your_own_and_found_by_alias() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mail = |from: &str, to: &str, id: &str| format!("From: {from}\r\nTo: {to}\r\nSubject: roof {id}\r\nMessage-ID: <{id}@x>\r\nDate: Fri, 1 Dec 1999 12:00:00 +0000\r\n\r\nroof\r\n");
        import_files(&mut library, &src, &[("1.eml", mail("ann@a.com", "me@x.com", "1")), ("2.eml", mail("bob@b.com", "Me Too <metoo@x.com>", "2")), ("3.eml", mail("metoo@x.com", "ann@a.com", "3"))], "Inbox");
        library.conn.execute("UPDATE accounts SET address = 'me@x.com'", []).unwrap();
        let found = |l: &Library, q: &str| {
            let (_, rows) = l.search(q, 10, crate::SortOrder::Newest).unwrap();
            let mut ids: Vec<String> = rows.into_iter().map(|r| r.message_id.trim_matches(['<', '>']).split('@').next().unwrap().to_string()).collect();
            ids.sort();
            ids.join(",")
        };
        assert_eq!(found(&library, "to:me roof"), "1");
        library.set_aliases("me@x.com", &[crate::aliases::Alias { address: "metoo@x.com".into(), name: "Work".into() }]).unwrap();
        assert_eq!(found(&library, "to:me roof"), "1,2", "the alias is one of your addresses");
        assert_eq!(found(&library, "from:me roof"), "3");
        assert_eq!(found(&library, "alias:any roof"), "2");
        assert_eq!(found(&library, "alias:metoo"), "2");
        assert_eq!(found(&library, "alias:work"), "2", "by its name");
        assert_eq!(found(&library, "alias:none roof"), "1,3");
        assert_eq!(found(&library, "alias:other"), "");
    }

    #[test]
    fn boolean_searches_group_words_and_any_header() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mail = |from: &str, id: &str, subject: &str, ext: Option<&str>| {
            let ext = ext.map(|e| format!("X-Whatever-Ext-Header: {e}
")).unwrap_or_default();
            format!("From: {from}
To: me@x.com
Subject: {subject}
Message-ID: <{id}@x>
{ext}Date: Fri, 1 Dec 1999 12:00:00 +0000

hello
")
        };
        import_files(
            &mut library,
            &src,
            &[
                ("1.eml", mail("ann@a.com", "1", "roof", Some("alpha"))),
                ("2.eml", mail("bob@b.com", "2", "roof", Some("beta"))),
                ("3.eml", mail("ann@a.com", "3", "paint", Some("alpha"))),
                ("4.eml", mail("carol@c.com", "4", "roof", None)),
                ("5.eml", mail("dave@d.com", "5", "gutter contract", None)),
            ],
            "Inbox",
        );
        while library.update_header_index(10).unwrap() > 0 {}
        library.commit_header_index().unwrap();
        let found = |q: &str| {
            let (_, rows) = library.search(q, 10, crate::SortOrder::Newest).unwrap();
            let mut ids: Vec<String> = rows.into_iter().map(|r| r.message_id.trim_matches(['<', '>']).split('@').next().unwrap().to_string()).collect();
            ids.sort();
            ids.join(",")
        };
        assert_eq!(found("x-whatever-ext-header:alpha"), "1,3");
        assert_eq!(found("x-whatever-ext-header=alpha"), "1,3", "name=value");
        assert_eq!(found("(subject:roof AND from:ann) OR (subject:paint AND x-whatever-ext-header:alpha)"), "1,3");
        assert_eq!(found("subject:roof NOT (from:bob OR x-whatever-ext-header:alpha)"), "4");
        assert_eq!(found("(x-whatever-ext-header=alpha OR x-whatever-ext-header=beta) AND NOT from:bob"), "1,3");
        assert_eq!(found("subject:roof AND NOT x-whatever-ext-header:*"), "4");
        assert_eq!(found("(roof AND ann) NOT (roof AND bob)"), "1");
        // what Advanced Search's groups make
        assert_eq!(found("from:ann subject:roof NOT ( from:bob subject:roof )"), "1");
        assert_eq!(found("( X-Whatever-Ext-Header:alpha OR X-Whatever-Ext-Header:beta ) subject:roof"), "1,2");
        assert_eq!(found("subject:roof OR ( received:>=1970-01-01 NOT ( from:bob ) )"), "1,2,3,4,5");
        assert_eq!(found("subject:paint OR ( received:>=1970-01-01 NOT ( from:ann ) )"), "2,3,4,5");
        // nested parentheses, NOT( with no space, + for AND, and = with a phrase
        assert_eq!(found(r#"((roof+ann) AND NOT(bob+beta)) OR subject="gutter contract""#), "1,5");
        assert_eq!(found(r#"((roof AND ann) AND NOT(bob AND beta)) OR subject="gutter contract""#), "1,5");
        assert_eq!(found(r#"((roof OR paint) AND NOT(bob OR carol)) OR subject="gutter contract""#), "1,3,5");
        assert_eq!(found("(((roof OR paint) NOT carol) NOT (from:bob)) OR (paint AND x-whatever-ext-header=alpha)"), "1,3");
        // AND before OR, and the operators only in capitals
        assert_eq!(found("roof AND ann OR paint"), "1,3", "(roof AND ann) OR paint");
        assert_eq!(found("paint OR roof AND bob"), "2,3");
        assert_eq!(found("roof AND (ann OR paint)"), "1", "parentheses around the OR: roof with ann, or roof with paint");
        assert_eq!(found("roof (ann OR bob)"), "1,2");
        assert_eq!(found("paint OR roof bob"), "2,3");
        assert_eq!(found("NOT from:bob"), "1,3,4,5");
        assert_eq!(found("roof and ann"), "", "lowercase and is a word");
    }

    #[test]
    fn attachments_are_found_by_name_and_by_type() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mail = |id: &str, files: &[&str]| {
            let mut m = format!("From: ann@a.com
To: me@x.com
Subject: s{id}
Message-ID: <{id}@x>
Date: Fri, 1 Dec 1999 12:00:00 +0000
MIME-Version: 1.0
Content-Type: multipart/mixed; boundary=\"b\"

--b
Content-Type: text/plain

hello
");
            for f in files {
                m.push_str(&format!("--b
Content-Type: application/octet-stream; name=\"{f}\"
Content-Disposition: attachment; filename=\"{f}\"
Content-Transfer-Encoding: base64

aGVsbG8=
"));
            }
            m.push_str("--b--
");
            m
        };
        import_files(
            &mut library,
            &src,
            &[
                ("1.eml", mail("1", &["Q3 report.pdf"])),
                ("2.eml", mail("2", &["budget.xlsx", "photo.JPG"])),
                ("3.eml", mail("3", &["notes.docx"])),
                ("4.eml", mail("4", &["old.doc"])),
                ("5.eml", mail("5", &[])),
            ],
            "Inbox",
        );
        let found = |q: &str| {
            let (_, rows) = library.search(q, 10, crate::SortOrder::Newest).unwrap();
            let mut ids: Vec<String> = rows.into_iter().map(|r| r.message_id.trim_matches(['<', '>']).split('@').next().unwrap().to_string()).collect();
            ids.sort();
            ids.join(",")
        };
        assert_eq!(found("filetype:pdf"), "1");
        assert_eq!(found("filetype:doc"), "4", "doc isn't docx");
        assert_eq!(found("ext:.docx"), "3");
        assert_eq!(found("filetype:document"), "1,3,4");
        assert_eq!(found("filetype:spreadsheet"), "2");
        assert_eq!(found("filetype:image"), "2", "any case");
        assert_eq!(found("filetype:pdf,xlsx"), "1,2");
        assert_eq!(found("filetype:spreadsheets"), "2");
        assert_eq!(found("filetype:excel received:1999"), "2", "beside a date word");
        assert_eq!(found("filetype:document -filetype:pdf"), "3,4");
        assert_eq!(found("attachment:report"), "1");
        assert_eq!(found(r#"attachment:"q3 report""#), "1");
        assert_eq!(found("attachment:budg*"), "2");
        assert_eq!(found("hasattachment:no"), "5");
        assert_eq!(found("(filetype:spreadsheet OR attachment:notes) from:ann"), "2,3");
    }

    #[test]
    fn a_header_value_with_spaces_and_dots_is_a_phrase_in_quotes() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mail = |id: &str, from: &str, value: &str| {
            format!("From: {from}\r\nTo: me@x.com\r\nSubject: s{id}\r\nMessage-ID: <{id}@x>\r\nX-Whatever-New-Header: {value}\r\nDate: Fri, 1 Dec 1999 12:00:00 +0000\r\n\r\nhello\r\n")
        };
        import_files(
            &mut library,
            &src,
            &[
                ("1.eml", mail("1", "ann@a.com", "Some Value 3.0")),
                ("2.eml", mail("2", "bob@b.com", "Some Value 3.0 beta")),
                ("3.eml", mail("3", "ann@a.com", "Some Value 3.1")),
                ("4.eml", mail("4", "carol@c.com", "Other Value 3.0")),
                ("5.eml", mail("5", "dave@d.com", "v 3.05")),
            ],
            "Inbox",
        );
        while library.update_header_index(10).unwrap() > 0 {}
        library.commit_header_index().unwrap();
        let found = |q: &str| {
            let (_, rows) = library.search(q, 10, crate::SortOrder::Newest).unwrap();
            let mut ids: Vec<String> = rows.into_iter().map(|r| r.message_id.trim_matches(['<', '>']).split('@').next().unwrap().to_string()).collect();
            ids.sort();
            ids.join(",")
        };
        assert_eq!(found(r#"x-whatever-new-header="Some Value 3.0""#), "1,2", "the words in that order, anywhere in the value");
        assert_eq!(found(r#"X-WHATEVER-NEW-HEADER:"some value 3.0""#), "1,2", "any case, : or =");
        assert_eq!(found(r#"x-whatever-new-header="Some Value 3.0" -x-whatever-new-header=beta"#), "1");
        assert_eq!(found(r#"(x-whatever-new-header="Some Value 3.0" AND from:ann) OR x-whatever-new-header="other value""#), "1,4");
        assert_eq!(found("x-whatever-new-header=3.1"), "3");
        assert_eq!(found("x-whatever-new-header=3.05"), "5");
        assert_eq!(found("x-whatever-new-header=3.0"), "1,2,4", "never part of a word");
        assert_eq!(found("x-whatever-new-header:*"), "1,2,3,4,5");
    }

    #[test]
    fn all_mail_can_hide_what_i_sent_and_any_header_can_be_searched() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mail = |from: &str, id: &str, mailer: &str, day: u32| {
            format!("From: {from}\r\nTo: other@x.com\r\nSubject: note {id}\r\nMessage-ID: <{id}@x>\r\nX-Mailer: {mailer}\r\nDate: Fri, {day} Dec 1999 12:00:00 +0000\r\n\r\nhello\r\n")
        };
        import_files(&mut library, &src, &[("in.eml", mail("Bob <bob@x.com>", "1", "Outlook Express 6", 1)), ("in2.eml", mail("carol@x.com", "2", "Thunderbird", 2))], "Inbox");
        import_files(&mut library, &src, &[("out.eml", mail("Me <ME@example.com>", "3", "Eudora 7", 3))], "Out");
        let mine = library.address_ids(&["me@example.com".into(), "nobody@nowhere".into()]).unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(library.count_all_except_from(&mine).unwrap(), 2);
        assert_eq!(library.count_all_except_from(&[]).unwrap(), 3);
        let shown: Vec<String> = library.list_all_except_from(&mine, None, 10).unwrap().into_iter().map(|r| r.subject).collect();
        assert_eq!(shown, vec!["note 2", "note 1"]);
        let first = library.cursor_all_except_from(&mine, 1).unwrap().unwrap();
        assert_eq!(library.list_all_except_from(&mine, Some(first), 10).unwrap().len(), 0, "the second row was the last");

        // header search: the background step indexes new mail first, then older
        while library.update_header_index(2).unwrap() > 0 {}
        library.commit_header_index().unwrap();
        let (r, rows) = library.search("x-mailer:outlook", 10, crate::SortOrder::Newest).unwrap();
        assert_eq!((r.total, rows[0].subject.as_str()), (1, "note 1"));
        let (r, _) = library.search("hello -x-mailer:eudora", 10, crate::SortOrder::Newest).unwrap();
        assert_eq!(r.total, 2, "words and header parts together");
        let coverage = library.header_coverage().unwrap();
        assert_eq!((coverage.covered, coverage.total), (3, 3));
        let values = library.header_values(&[rows[0].id], &["X-Mailer".into(), "Message-ID:".into()]).unwrap();
        assert_eq!(values, vec![vec!["Outlook Express 6".to_string(), "<1@x>".to_string()]]);

        // Outlook's search words
        let found = |q: &str| library.search(q, 10, crate::SortOrder::Newest).unwrap().0.total;
        assert_eq!(found("hasattachment:no"), 3);
        assert_eq!(found("hasattachment:yes"), 0);
        assert_eq!(found("received:1999"), 3);
        assert_eq!(found("received:12/2/1999"), 1);
        assert_eq!(found("received:12/1/1999..12/2/1999"), 2);
        assert_eq!(found("sent:2020"), 0);
        assert_eq!(found("size:tiny"), 3);
        assert_eq!(found("size:>5MB"), 0);
        assert_eq!(found("folder:out"), 1);
        assert_eq!(found("in:inbox subject:note"), 2);
        assert_eq!(found("-folder:inbox"), 1);
        assert_eq!(found("participants:bob"), 1);
        assert_eq!(found("note AND NOT carol"), 2);
        assert_eq!(found("folder:nowhere"), 0);
        // From / To / recipients / sender, by name or address
        assert_eq!(found("from:bob@x.com"), 1);
        assert_eq!(found("from:carol"), 1);
        assert_eq!(found("sender:bob"), 1);
        assert_eq!(found("to:other@x.com"), 3);
        assert_eq!(found("recipient:other"), 3);
        assert_eq!(found("from:bob to:other@x.com"), 1);
        assert_eq!(found("recipient:nobody"), 0);
        // status, priority, labels, and accounts (search_marks.rs), plainly and inside OR / groups
        let note = |n: &str| library.search(&format!("subject:\"note {n}\""), 1, crate::SortOrder::Newest).unwrap().1[0].id;
        let (one, two) = (note("1"), note("2"));
        library.set_status(&[one], crate::marks::Status::parse("unread").unwrap()).unwrap();
        library.set_label(&[one], "Personal", true).unwrap();
        library.set_priority(&[two], Some(2)).unwrap();
        assert_eq!(found("is:unread"), 1);
        assert_eq!(found("is:read"), 2);
        assert_eq!(found("isread:no note"), 1);
        assert_eq!(found("-is:unread"), 2, "only an exclusion");
        assert_eq!(found("note -is:unread"), 2);
        assert_eq!(found("label:personal"), 1);
        assert_eq!(found("label:none"), 2);
        assert_eq!(found("label:any is:unread"), 1);
        assert_eq!(found("priority:high"), 1);
        assert_eq!(found("priority:high is:unread"), 0, "both must hold");
        assert_eq!(found("priority:high OR is:unread"), 2, "either one");
        assert_eq!(found("(from:carol OR label:Personal) hello"), 2);
        assert_eq!(found("from:carol OR -is:unread"), 2);
        assert_eq!(found("is:unread x-mailer:outlook"), 1, "with a header search");
        assert_eq!(found("is:unread x-mailer:thunderbird"), 0);
        assert_eq!(found("x-mailer:outlook OR x-mailer:thunderbird"), 2, "headers beside OR");
        assert_eq!(found("from:carol OR -x-mailer:eudora"), 2);
        assert_eq!(found("(x-mailer:outlook OR is:unread) hello"), 1);
        let account = library.search("subject:\"note 1\"", 1, crate::SortOrder::Newest).unwrap().1[0].id;
        let address: String = library.conn.query_row(
            "SELECT a.name FROM accounts a JOIN folders f ON f.account = a.id JOIN locations l ON l.folder = f.id WHERE l.message = ?1",
            [account],
            |r| r.get(0),
        ).unwrap();
        assert!(found(&format!("account:\"{address}\"")) >= 1);
        assert_eq!(found("account:nobody@nowhere"), 0);
        assert!(library.search("is:unrad", 10, crate::SortOrder::Newest).is_ok(), "an unknown status is just a header word");
        // a word's start inside OR and groups (the advanced search's "starts with" under Match any)
        assert_eq!(found("from:bo* OR from:car*"), 2);
        assert_eq!(found("(from:bo* OR subject:zzz) hello"), 1);
        assert_eq!(found("from:zq* OR from:car*"), 1, "a start no word has finds nothing");
        assert_eq!(found("(car* OR is:unread)"), 2);
        // what the window's Advanced Search makes (advsearch.js), as it writes it
        assert_eq!(found("from:bo* OR ( received:>=1970-01-01 -subject:note ) OR is:unread"), 1);
        assert_eq!(found("from:bo* OR ( received:>=1970-01-01 -subject:zzz ) OR is:unread"), 3);
        assert_eq!(found("received:1999-12-01..1999-12-02 ( account:nobody OR account:other )"), 0);
        assert_eq!(found("hello ( from:zq* OR label:nothing )"), 0, "two empty sets in one group find nothing");
        assert_eq!(found("( received:\"last week\" OR size:>5MB ) hello"), 0);
        assert_eq!(found("List-Id:* OR -X-Mailer:outlook"), 2);
        assert_eq!(found("-label:\"Personal\" priority:high hasattachment:no"), 1);
        assert_eq!(found("\"note 1\"* recipient:\"x.com\""), 1);
        assert_eq!(found("folder:\"Inbox\" -is:unread"), 1);
        // a search still being typed: repaired as far as it can be, with notes, never an error
        for q in ["from:", "subject:", "\"unclosed", "(note", "note \"hello", "note AND", "date:[2024 TO", "a ) b"] {
            let (r, _) = library.search(q, 10, crate::SortOrder::Newest).unwrap_or_else(|e| panic!("{q}: {e}"));
            assert!(!r.notes.is_empty(), "{q} has a note");
        }
        assert_eq!(library.search("note \"hello", 10, crate::SortOrder::Newest).unwrap().0.total, 3, "repaired, it still searches");
        assert!(library.search("note", 10, crate::SortOrder::Newest).unwrap().0.notes.is_empty());
        // slips get a suggestion that finds what was meant
        let (r, _) = library.search("form:bob", 10, crate::SortOrder::Newest).unwrap();
        assert_eq!((r.total, r.suggestions[0].query.as_str()), (0, "from:bob"));
        assert_eq!(found(&r.suggestions[0].query), 1);

        // a whole list's ids, for Select All
        assert_eq!(library.list_ids(&[], &[]).unwrap().len(), 3);
        assert_eq!(library.list_ids(&[], &mine).unwrap().len(), 2);
        let inbox = library.find_folder("Inbox").unwrap().unwrap();
        assert!(library.list_ids(&[inbox], &mine).unwrap().iter().all(|(_, f)| *f == inbox));
    }

    #[test]
    fn a_stored_message_can_be_replaced_by_a_better_copy() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let date = "Fri, 31 Dec 1999 20:38:46 -0500";
        import_files(&mut library, &src, &[("a.eml", message("a", "1@x", "Hello", date))], "Old");
        import_files(&mut library, &src, &[("n1.eml", message("n", "n1@note", "Note one", date)), ("n2.eml", message("n", "n2@note", "Note two", date))], "Archive");
        let id = |mid: &str| -> i64 { library.conn.query_row("SELECT id FROM messages WHERE message_id = ?1", params![mid], |r| r.get(0)).unwrap() };
        let (original, note1, note2) = (id("1@x"), id("n1@note"), id("n2@note"));
        let archive = library.find_folder("Archive").unwrap().unwrap();
        let mut writer = WriterState::new(0, Checkpoint::default());
        let compression = library.compression();

        // note 1 turns out to be a copy of the message in "Old": it joins it, the note goes,
        // and Exchange's export it was made from is kept with the message
        let copy = prepare(message("z", "1@x", "Hello", date).into_bytes(), DateHints::default(), "t".into(), "Archive", archive, None, &compression, false)
            .unwrap()
            .made_from(super::original(b"EXCHANGE EXPORT BYTES", "exchange-export", "Archive", &compression).unwrap());
        assert_eq!(writer.replace_message(&mut library, note1, &copy).unwrap(), original);
        assert_eq!(library.folder_paths(original).unwrap(), vec!["Archive".to_string(), "Old".to_string()]);
        let copies = library.copies_of(original).unwrap();
        assert_eq!(copies.iter().map(|c| c.format.as_str()).collect::<Vec<_>>(), vec!["mime", "exchange-export"], "{copies:?}");
        assert_eq!(library.copy_bytes(copies[1].id).unwrap(), b"EXCHANGE EXPORT BYTES");
        assert!(library.copies_of(note1).unwrap().is_empty(), "the note isn't an original");
        let gone: i64 = library.conn.query_row("SELECT COUNT(*) FROM messages WHERE id = ?1", params![note1], |r| r.get(0)).unwrap();
        assert_eq!(gone, 0);

        // note 2 becomes a message of its own, in place
        let fresh = prepare(message("z", "2@x", "Real subject", date).into_bytes(), DateHints::default(), "t".into(), "Archive", archive, None, &compression, false).unwrap();
        assert_eq!(writer.replace_message(&mut library, note2, &fresh).unwrap(), note2);
        commit_index(&library).unwrap();
        assert_eq!(library.rows(&[note2]).unwrap()[0].subject, "Real subject");
        let (found, _) = library.search("subject:real", 10, crate::SortOrder::Newest).unwrap();
        assert_eq!(found.ids, vec![note2 as u64]);
        let (found, _) = library.search("subject:note", 10, crate::SortOrder::Newest).unwrap();
        assert_eq!(found.total, 0);
    }

    /// An index file Windows refused to write ("Access is denied") had stopped every later check.
    /// Now the mail is stored regardless, the problem recorded for the window, and the index
    /// catches up once it can write again.
    #[test]
    fn mail_is_stored_while_the_search_index_cant_write_and_found_once_it_can() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let date = "Fri, 31 Dec 1999 20:38:46 -0500";
        import_files(&mut library, &src, &[("a.eml", message("a", "1@x", "Apples", date))], "Inbox");
        assert!(crate::account_health::read_index(&library.root).ok);

        library.index.refuse_writes(true);
        let counts = import_files(&mut library, &src, &[("b.eml", message("b", "2@x", "Bananas", date))], "Inbox");
        assert_eq!(counts.imported, 1, "the message is stored though the index can't write");
        let health = crate::account_health::read_index(&library.root);
        assert!(!health.ok && health.error.contains("Access is denied"), "{health:?}");
        let counts = import_files(&mut library, &src, &[("c.eml", message("c", "3@x", "Cherries", date))], "Inbox");
        assert_eq!(counts.imported, 1);
        let stored: i64 = library.conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0)).unwrap();
        assert_eq!(stored, 3);

        // the folder works again (and it's time to try again): the next save catches up
        library.index.refuse_writes(false);
        library.index.tried_again(true);
        commit_index(&library).unwrap();
        assert!(library.index.trouble().is_none());
        assert!(crate::account_health::read_index(&library.root).ok);
        for word in ["apples", "bananas", "cherries"] {
            let (found, _) = library.search(&format!("subject:{word}"), 10, crate::SortOrder::Newest).unwrap();
            assert_eq!(found.ids.len(), 1, "{word}");
        }
        let pending: i64 = library.conn.query_row("SELECT COUNT(*) FROM index_pending", [], |r| r.get(0)).unwrap();
        assert_eq!(pending, 0);
    }

    /// Before 2.0.19 a refused index file lost what one writer thread held and the next save
    /// counted it as done: maintenance finds such messages and indexes them again.
    #[test]
    fn messages_missing_from_the_search_index_are_found_and_added() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let date = "Fri, 31 Dec 1999 20:38:46 -0500";
        import_files(&mut library, &src, &[("a.eml", message("a", "1@x", "Apples", date)), ("b.eml", message("b", "2@x", "Bananas", date))], "Inbox");
        assert_eq!(library.repair_index_missing(&Silent).unwrap(), 0);
        // (lost as the old code lost it: gone from the index, the save's highest id past it)
        let bananas: i64 = library.conn.query_row("SELECT id FROM messages WHERE message_id = '2@x'", [], |r| r.get(0)).unwrap();
        library.index.delete(bananas as u64).unwrap();
        library.index.commit(library.index.committed_max_id().unwrap()).unwrap();
        assert_eq!(library.search("subject:bananas", 10, crate::SortOrder::Newest).unwrap().0.total, 0);

        assert_eq!(library.repair_index_missing(&Silent).unwrap(), 1);
        assert_eq!(library.search("subject:bananas", 10, crate::SortOrder::Newest).unwrap().0.ids, vec![bananas as u64]);
        assert_eq!(library.repair_index_missing(&Silent).unwrap(), 0);
    }

    fn eudora_folder(dir: &std::path::Path, address: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(
            dir.join("eudora.ini"),
            format!("[Settings]\r\nPOPAccount=pat@mail.example.com\r\nRealName=Pat\r\nReturnAddress={address}\r\nSavePasswordText=secret\r\n[Persona-Other]\r\nReturnAddress=other@example.net\r\n"),
        )
        .unwrap();
        std::fs::write(dir.join("In.mbx"), message("a", &format!("{address}-1@x"), "Hi", "Fri, 31 Dec 1999 20:38:46 -0500").replacen("Received", "From ???@??? Fri Dec 31 20:38:46 1999\r\nReceived", 1)).unwrap();
        std::fs::write(dir.join("In.toc"), b"\x00\x01").unwrap();
    }

    #[test]
    fn a_classic_eudora_folder_becomes_its_owners_account() {
        let dir = tempfile::tempdir().unwrap();
        let who = eudora_identity(&{
            eudora_folder(&dir.path().join("mail"), "pat@example.com");
            dir.path().join("mail")
        })
        .unwrap();
        assert_eq!(who, EudoraIdentity { address: "pat@example.com".into(), name: "Pat".into(), personalities: vec!["other@example.net".into()] });

        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        import(&mut library, &[dir.path().join("mail")], &ImportOptions::default(), &Silent).unwrap();
        let accounts = library.accounts().unwrap();
        let eudora = accounts.iter().find(|a| a.kind == "eudora").unwrap();
        assert_eq!((eudora.address.as_deref(), eudora.kind_name, eudora.messages), (Some("pat@example.com"), "classic Eudora", 1));
        assert!(eudora.source.as_deref().unwrap().contains("other@example.net"));
        // its folders are at the account's top, not under "Imports/…"
        assert_eq!(library.folders().unwrap().iter().map(|f| f.path.clone()).collect::<Vec<_>>(), vec!["In".to_string()]);

        // a second archive for the same address: the user is asked, then decides
        eudora_folder(&dir.path().join("mail2"), "pat@example.com");
        let again = import(&mut library, &[dir.path().join("mail2")], &ImportOptions::default(), &Silent);
        assert!(matches!(again, Err(Error::AccountExists { messages: 1, .. })), "{again:?}");
        let apart = ImportOptions { merge_account: Some(false), ..Default::default() };
        import(&mut library, &[dir.path().join("mail2")], &apart, &Silent).unwrap();
        assert_eq!(library.accounts().unwrap().iter().filter(|a| a.kind == "eudora").count(), 2);
        // the same archive again just continues (no question)
        import(&mut library, &[dir.path().join("mail")], &ImportOptions::default(), &Silent).unwrap();

        library.set_account_label(eudora.id, Some("Old Eudora")).unwrap();
        assert_eq!(library.accounts().unwrap()[0].shown(), "Old Eudora");
        library.set_account_label(eudora.id, Some(" ")).unwrap();
        assert_eq!(library.accounts().unwrap()[0].shown(), "pat@example.com");

        // the archive was really a personality's: its address changes, the old one becomes a personality
        assert_eq!(library.set_account_address(eudora.id, "Other@example.net").unwrap(), "pat@example.com");
        let a = library.accounts().unwrap().into_iter().find(|a| a.id == eudora.id).unwrap();
        assert_eq!(a.address.as_deref(), Some("other@example.net"));
        assert!(a.source.as_deref().unwrap().contains("pat@example.com") && !a.source.as_deref().unwrap().contains("other@example.net"));
    }

    #[test]
    fn transfer_delete_and_undo() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let date = "Fri, 31 Dec 1999 20:38:46 -0500";
        import_files(&mut library, &src, &[("a.eml", message("a", "1@x", "Hello", date))], "Inbox");
        import_files(&mut library, &src, &[("b.eml", message("b", "2@x", "Other", date))], "Projects");
        let inbox = library.find_folder("Imports/Inbox").unwrap().or(library.find_folder("Inbox").unwrap()).unwrap();
        let projects = library.find_folder("Imports/Projects").unwrap().or(library.find_folder("Projects").unwrap()).unwrap();
        let id: i64 = library.conn.query_row("SELECT id FROM messages WHERE subject = 'Hello'", [], |r| r.get(0)).unwrap();

        // Transfer within an account: it leaves the Inbox, it's in Projects
        assert_eq!(library.move_messages(&[id], inbox, projects).unwrap(), 1);
        assert_eq!(library.count(&[inbox]).unwrap(), 0);
        assert_eq!(library.count(&[projects]).unwrap(), 2);
        // (an imported account isn't on a server: nothing queued for one)
        assert!(library.pending_changes().unwrap().is_empty());

        // Delete = to the account's Trash (made when there's none); Undo = moving it back
        let account: i64 = library.conn.query_row("SELECT account FROM folders WHERE id = ?1", [projects], |r| r.get(0)).unwrap();
        let trash = library.trash_folder(account).unwrap();
        library.move_messages(&[id], projects, trash).unwrap();
        assert_eq!(library.folder_paths(id).unwrap(), vec!["Trash".to_string()]);
        library.move_messages(&[id], trash, projects).unwrap();
        assert_eq!(library.folder_paths(id).unwrap().len(), 1);

        // Copy To: in both
        library.copy_messages(&[id], inbox).unwrap();
        assert_eq!(library.folder_paths(id).unwrap().len(), 2);
    }

    #[test]
    fn address_completion_from_sent_and_received_mail() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mail = |from: &str, to: &str, id: &str| format!("From: {from}\r\nTo: {to}\r\nSubject: s\r\nMessage-ID: <{id}>\r\n\r\nx\r\n");
        import_files(
            &mut library,
            &src,
            &[
                ("1.eml", mail("Me <me@x.com>", "Ann Smith <ann@a.com>", "1@x")),
                ("2.eml", mail("Me <me@x.com>", "Ann Smith <ann@a.com>", "2@x")),
                ("3.eml", mail("Andy Brown <andy@b.com>", "me@x.com", "3@x")),
                ("4.eml", mail("Me <me@x.com>", "Bob Anders <bob@c.com>", "4@x")),
                ("5.eml", mail("Me <me@x.com>", "Annie <ann@a.com>", "5@x")),
            ],
            "All",
        );
        assert_eq!(library.rebuild_contacts(&["me@x.com".to_string()]).unwrap(), 3);
        let names = |typed: &str, sent: bool, received: bool| -> Vec<String> {
            library.complete_address(typed, sent, received, 10).unwrap().into_iter().map(|(_, a)| a).collect()
        };
        // written to twice first; a word of the name matches; I'm never offered myself
        assert_eq!(names("an", true, true), vec!["ann@a.com", "bob@c.com", "andy@b.com"]);
        assert_eq!(names("an", true, false), vec!["ann@a.com", "bob@c.com"], "only people I wrote to");
        assert_eq!(names("an", false, true), vec!["andy@b.com"], "only people who wrote to me");
        assert!(names("me", true, true).is_empty());
        // any part of a name or address, and several words each anywhere
        assert_eq!(names("nders", true, true), vec!["bob@c.com"]);
        assert_eq!(names("b.co", true, true), vec!["andy@b.com"]);
        assert_eq!(names("brown and", true, true), vec!["andy@b.com"]);
        // the full name, not a nickname used once
        let name_of = |l: &Library, a: &str| l.complete_address(a, true, true, 5).unwrap().into_iter().find(|(_, x)| x == a).map(|(n, _)| n);
        assert_eq!(name_of(&library, "ann@a.com").as_deref(), Some("Ann Smith"));
        // once listed, people stay when their mail is gone
        library.connection().execute_batch("DELETE FROM message_addresses").unwrap();
        library.rebuild_contacts(&["me@x.com".to_string()]).unwrap();
        assert_eq!(names("an", true, true), vec!["ann@a.com", "bob@c.com", "andy@b.com"]);
        assert_eq!(name_of(&library, "ann@a.com").as_deref(), Some("Ann Smith"));
        // a name corrected while writing is offered from then on, and outlasts a rebuild
        let address = "ann@a.com";
        assert_eq!(library.remember_names(&[&format!("Mike Jones <{address}>, bare@x.com"), ""]).unwrap(), 1);
        assert_eq!(library.remember_names(&[&format!("Mike Jones <{address}>")]).unwrap(), 0);
        let named = |l: &Library| l.complete_address(&address, true, true, 5).unwrap().into_iter().find(|(_, a)| a.eq_ignore_ascii_case(&address)).map(|(n, _)| n);
        assert_eq!(named(&library).as_deref(), Some("Mike Jones"));
        library.rebuild_contacts(&["me@x.com".to_string()]).unwrap();
        assert_eq!(named(&library).as_deref(), Some("Mike Jones"));
    }

    #[test]
    fn subjects_compare_without_reply_prefixes() {
        assert_eq!(subject_key("Re: FW:  Budget   2026"), "budget 2026");
        assert_eq!(subject_key("Budget 2026"), "budget 2026");
        assert!(dates_agree(0, 946_690_726));
        assert!(!dates_agree(946_690_726, 946_690_726 + 3 * 86_400));
    }
}
