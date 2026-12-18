//! Attachments kept as files.
//!
//! With Settings ▸ Data Files ▸ **Keep attachments as files** on, each message's attachments are
//! written once per content into `Attachments/<year>/<month>/<name>` (the message's date), read
//! only, marked as downloaded from the Internet, and the message's record in the packs keeps the
//! message with their encoded bodies cut out plus a list of the cuts (`Cut`). Reading the record
//! (`pack::PackStore::read`) puts them back, so every part of Eleonora still sees the original
//! message byte for byte, checked against the record's own BLAKE3.
//!
//! **Only what can come back exactly is cut out:** a part is cut only when encoding its file
//! again (base64, the same line length and line endings) gives exactly the bytes in the message,
//! and the whole message is put back together and compared before the new record is written.
//! Anything else stays in the message: other encodings, forwarded messages, parts under 512
//! bytes, and by default programs and scripts (antivirus software may delete those files).
//!
//! A file missing or changed later: the message is still shown with that attachment empty
//! (`read_lenient`), and the maintenance report names it. Off again, or **Put Attachments Back**,
//! writes messages whole again; the files stay where they are.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use mail_parser::MimeHeaders as _;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::library::{now, Access, Library};
use crate::pack::{self, Location};

/// The setting (this computer's own: not synced).
pub const SETTING: &str = "attachments-as-files";
/// The newest message whose attachments new mail handling has looked at (the writer's).
const HIGH: &str = "attachments-as-files-high";
/// What the window or a program asked for last (`Request`): written only by them.
const REQUEST: &str = "attachments-as-files-request";
/// The job converting older mail (`Job`): written only by the writer.
const JOB: &str = "attachments-as-files-job";
/// Classic Eudora's attachments (`old_attachments`) looked at so far for moving out: those with
/// a larger id are still to look at (0 again when the options change or a job is asked for).
const CLASSIC_NEXT: &str = "attachments-as-files-classic-next";

/// The start of a detached record's body.
const MAGIC: &[u8; 4] = b"EDT1";
/// Encoded parts smaller than this stay in the message (the cut list would cost more).
const MIN_CUT: usize = 512;

/// Settings ▸ Data Files ▸ Attachments as files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub on: bool,
    /// Attachments smaller than this (KB) stay in the message; 0 = every size.
    pub min_kb: u64,
    /// Pictures shown inside the message (logos, photos in the text) become files too.
    pub pictures: bool,
    /// Programs and scripts become files too (antivirus software may quarantine them).
    pub programs: bool,
    /// Where the files go, inside the library, with variables (`folder_from`).
    pub folder: String,
    /// Empty Trash moves a file to the Recycle Bin / Trash once no message uses it any more. A
    /// file shared by several messages stays until the last is emptied.
    pub delete_on_empty: bool,
    /// Pictures shown inside the message go into a folder of their own, with the same
    /// variables. Empty = with the attachments.
    pub embedded_folder: String,
}

impl Default for Options {
    fn default() -> Options {
        Options { on: false, min_kb: 0, pictures: true, programs: false, folder: DEFAULT_FOLDER.into(), delete_on_empty: false, embedded_folder: String::new() }
    }
}

impl Options {
    /// The folder a file goes into: the embedded pictures' own when it's one and they have one.
    pub fn folder_for(&self, picture: bool) -> &str {
        if picture && !self.embedded_folder.trim().is_empty() {
            &self.embedded_folder
        } else {
            &self.folder
        }
    }
}

/// The folder at first: by the year and month of the message.
pub const DEFAULT_FOLDER: &str = "Attachments/%year%/%month%";
/// The embedded pictures' own folder, when chosen, at first.
pub const DEFAULT_EMBEDDED_FOLDER: &str = "Embedded/%year%/%month%";

/// The variables a folder may use, with what each becomes.
pub const VARIABLES: &[(&str, &str)] = &[
    ("year", "the message's year: 2026"),
    ("month", "its month: 03"),
    ("day", "its day of the month: 21"),
    ("week", "its week of the year (ISO): W12"),
    ("account", "the account it came to: pat@example.com"),
    ("mailbox", "the mailbox it's in, with the folders above it: Clients/Acme"),
    ("sender", "who sent it: ann@example.com"),
    ("recipient", "who it was sent to (the first): pat@example.com"),
    ("filetype", "the file's type, from its name: docx"),
    ("type", "the same as %filetype%"),
];

/// What a message gives the folder's variables.
#[derive(Clone, Debug, Default)]
pub struct Fill {
    /// The message's date (unix seconds; 0 = none).
    pub date: i64,
    pub account: String,
    pub mailbox: String,
    pub sender: String,
    pub recipient: String,
}

/// Checks a folder: inside the library, every variable known. Returns it tidied ('/').
pub fn check_folder(folder: &str) -> Result<String> {
    let tidy: Vec<&str> = folder.split(['/', '\\']).map(str::trim).filter(|p| !p.is_empty() && *p != ".").collect();
    if tidy.is_empty() {
        return Err(Error::Other("give a folder for the attachment files, such as Attachments/%year%/%month%".into()));
    }
    if tidy.iter().any(|p| *p == "..") || folder.contains(':') || folder.starts_with("\\\\") {
        return Err(Error::Other("the folder must be inside the library: a path such as Attachments/%year%/%month%, without a drive or ..".into()));
    }
    let tidy = tidy.join("/");
    let mut rest = tidy.as_str();
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            return Err(Error::Other("a % has no closing %: variables are written %year%".into()));
        };
        let name = after[..end].to_ascii_lowercase();
        if !VARIABLES.iter().any(|(v, _)| *v == name) {
            let known: Vec<String> = VARIABLES.iter().map(|(v, _)| format!("%{v}%")).collect();
            return Err(Error::Other(format!("%{name}% isn't a variable Eleonora knows; these are: {}", known.join(", "))));
        }
        rest = &after[end + 1..];
    }
    Ok(tidy)
}

/// The folder (relative to the library, '/') for one file: the variables filled in, each
/// part made a safe folder name, and one that comes out empty named "Unknown".
pub fn folder_from(folder: &str, fill: &Fill, file_name: &str) -> String {
    let when = chrono::DateTime::from_timestamp(fill.date, 0).filter(|_| fill.date > 0).map(|d| d.with_timezone(&chrono::Local));
    let date = |f: &str| when.map(|d| d.format(f).to_string()).unwrap_or_else(|| "Undated".into());
    let kind = file_name
        .rsplit_once('.')
        .map(|(_, e)| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty() && e.len() <= 12)
        .unwrap_or_else(|| "no type".into());
    let value = |name: &str| -> String {
        match name {
            "year" => date("%Y"),
            "month" => date("%m"),
            "day" => date("%d"),
            "week" => when.map(|d| format!("W{:02}", chrono::Datelike::iso_week(&d).week())).unwrap_or_else(|| "Undated".into()),
            "account" => fill.account.clone(),
            "mailbox" => crate::library::shown_path(&fill.mailbox).to_string(),
            "sender" => fill.sender.to_ascii_lowercase(),
            "recipient" => fill.recipient.to_ascii_lowercase(),
            "filetype" | "type" => kind.clone(),
            _ => String::new(),
        }
    };
    let mut out = String::new();
    let mut rest = folder;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                // (an empty value keeps its place, so it becomes "Unknown" below)
                let v = value(&after[..end].to_ascii_lowercase());
                out.push_str(if v.trim().is_empty() { "\u{0}" } else { &v });
                rest = &after[end + 1..];
            }
            None => rest = after,
        }
    }
    out.push_str(rest);
    out.split(['/', '\\'])
        .filter(|p| !p.trim().is_empty() && p.trim() != "." && p.trim() != "..")
        .map(|p| p.replace('\u{0}', " ").trim().to_string())
        .map(|p| if p.trim_matches(['.', ' ', '_']).is_empty() { "Unknown".to_string() } else { crate::saving::safe_file_name(&p) })
        .collect::<Vec<_>>()
        .join("/")
}

/// Where a mailbox sends its messages' attachment files: Spam / Junk folders (Exchange's Junk
/// Email, Gmail's Spam, Eleonora's Spam) by their top name, the Online Archive's too; Trash
/// never decides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Normal,
    Spam,
    Junk,
    Trash,
}

pub fn place_of_folder(path: &str) -> Place {
    let path = path.strip_prefix("Online Archive/").unwrap_or(path);
    let path = path.strip_prefix("[Gmail]/").or_else(|| path.strip_prefix("[Google Mail]/")).unwrap_or(path);
    match path.split('/').next().unwrap_or("").trim().to_lowercase().as_str() {
        "spam" => Place::Spam,
        "junk" | "junk email" | "junk e-mail" | "junk mail" => Place::Junk,
        "trash" | "deleted items" | "deleted messages" | "bin" => Place::Trash,
        _ => Place::Normal,
    }
}

/// The folder name a place puts at the top ("" for normal mail).
fn place_name(place: Place) -> &'static str {
    match place {
        Place::Spam => "Spam",
        Place::Junk => "Junk",
        _ => "",
    }
}

/// The folder for a Spam / Junk message's files: its name put at the top of the folder chosen,
/// after its first part when that's a plain name ("Attachments/%year%/%month%" →
/// "Attachments/Spam/%year%/%month%"), else before it.
pub fn placed(folder: &str, place: &str) -> String {
    if place.is_empty() {
        return folder.to_string();
    }
    match folder.split_once('/') {
        Some((first, rest)) if !first.contains('%') => format!("{first}/{place}/{rest}"),
        None if !folder.contains('%') => format!("{folder}/{place}"),
        _ => format!("{place}/{folder}"),
    }
}

/// How long a cut's base64 is in the message (to know the whole message's length without
/// reading its file).
fn encoded_len(cut: &Cut) -> usize {
    let text = (cut.size as usize).div_ceil(3) * 4;
    if text == 0 {
        return 0;
    }
    let line = if cut.line == 0 { text } else { cut.line as usize };
    let breaks = text.div_ceil(line) - 1 + usize::from(cut.end_eol);
    text + breaks * if cut.crlf { 2 } else { 1 }
}

/// A detached record's body again, with these cuts (the same skeleton).
fn body_with(cuts: &[Cut], skeleton: &[u8]) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(cuts)?;
    let mut out = Vec::with_capacity(8 + json.len() + skeleton.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(skeleton);
    Ok(out)
}

/// The first sender and recipient addresses of a message (for %sender% / %recipient%).
fn people(raw: &[u8]) -> (String, String) {
    let Some(m) = mail_parser::MessageParser::default().parse_headers(raw) else { return Default::default() };
    let first = |a: Option<&mail_parser::Address>| a.and_then(|a| a.first()).and_then(|a| a.address()).unwrap_or("").to_string();
    let recipient = [m.to(), m.cc()].into_iter().map(first).find(|a| !a.is_empty()).unwrap_or_default();
    (first(m.from()), recipient)
}

/// One attachment cut out of a message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    /// Where its encoded body goes back, in the message without it (and the cuts before it put
    /// back): the place in the skeleton.
    pub at: u64,
    /// The file, relative to the library folder, with '/' (any system).
    pub file: String,
    /// BLAKE3 of the file, hex.
    pub hash: String,
    pub size: u64,
    /// Base64 line length.
    pub line: u32,
    /// Lines end with CR LF (else LF).
    pub crlf: bool,
    /// The last line ends with a line break too.
    pub end_eol: bool,
    /// A picture shown inside the message (its file may be in the embedded pictures' folder).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub picture: bool,
}

/// A part that can be cut out: where its base64 is and how it's written.
#[derive(Clone, Debug)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub line: u32,
    pub crlf: bool,
    pub end_eol: bool,
    pub bytes: Vec<u8>,
    pub name: String,
    /// A picture shown inside the message.
    pub picture: bool,
}

/// Base64 written as a message holds it.
pub fn encode_lines(bytes: &[u8], line: u32, crlf: bool, end_eol: bool) -> Vec<u8> {
    let text = base64::engine::general_purpose::STANDARD.encode(bytes);
    let eol: &[u8] = if crlf { b"\r\n" } else { b"\n" };
    let line = if line == 0 { text.len().max(1) } else { line as usize };
    let mut out = Vec::with_capacity(text.len() + text.len() / line * 2 + 2);
    let chunks: Vec<&[u8]> = text.as_bytes().chunks(line).collect();
    for (n, chunk) in chunks.iter().enumerate() {
        out.extend_from_slice(chunk);
        if n + 1 < chunks.len() || end_eol {
            out.extend_from_slice(eol);
        }
    }
    out
}

/// The base64 lines starting at `start`: (end, line length, CR LF, last line ends with a break),
/// or None when they aren't regular (then the part stays in the message).
fn base64_region(raw: &[u8], start: usize) -> Option<(usize, u32, bool, bool)> {
    let b64 = |c: u8| c.is_ascii_alphanumeric() || c == b'+' || c == b'/' || c == b'=';
    let (mut pos, mut end) = (start, start);
    let (mut line, mut crlf, mut end_eol, mut last_short) = (0usize, false, false, false);
    let mut first = true;
    while pos < raw.len() {
        let nl = raw[pos..].iter().position(|&c| c == b'\n').map(|i| pos + i);
        let content_end = match nl {
            Some(i) if i > pos && raw[i - 1] == b'\r' => i - 1,
            Some(i) => i,
            None => raw.len(),
        };
        let content = &raw[pos..content_end];
        if content.is_empty() || !content.iter().all(|&c| b64(c)) {
            break;
        }
        if last_short {
            return None; // a short line in the middle: not one line length
        }
        let this_crlf = nl.is_some_and(|i| i > pos && raw[i - 1] == b'\r');
        if first {
            line = content.len();
            crlf = this_crlf;
            first = false;
        } else if content.len() > line || (nl.is_some() && this_crlf != crlf) {
            return None;
        }
        last_short = content.len() < line;
        match nl {
            Some(i) => {
                end = i + 1;
                end_eol = true;
                pos = i + 1;
            }
            None => {
                end = raw.len();
                end_eol = false;
                break;
            }
        }
    }
    (end > start).then_some((end, line as u32, crlf, end_eol))
}

/// The parts of a message that can be cut out with these options.
pub fn find_parts(raw: &[u8], options: &Options) -> Vec<Found> {
    let Some(message) = mail_parser::MessageParser::default().parse(raw) else { return Vec::new() };
    let html: String = message.parts.iter().filter(|p| p.is_text_html()).filter_map(|p| p.text_contents()).collect();
    let mut found: Vec<Found> = Vec::new();
    for &part_id in &message.attachments {
        let Some(part) = message.parts.get(part_id as usize) else { continue };
        if part.is_message() || part.encoding != mail_parser::Encoding::Base64 {
            continue;
        }
        let mime = part
            .content_type()
            .map(|ct| format!("{}/{}", ct.ctype(), ct.subtype().unwrap_or("")))
            .unwrap_or_default()
            .to_ascii_lowercase();
        let picture = mime.starts_with("image/")
            && part.content_id().map(|cid| cid.trim().trim_matches(['<', '>'])).is_some_and(|cid| !cid.is_empty() && html.contains(&format!("cid:{cid}")));
        if picture && !options.pictures {
            continue;
        }
        let name = part.attachment_name().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| {
            let ext = mime.split('/').nth(1).filter(|e| !e.is_empty() && e.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("bin");
            format!("{}.{ext}", if picture { "picture" } else { "attachment" })
        });
        if !options.programs && crate::saving::runnable(&name) {
            continue;
        }
        let bytes = part.contents();
        if (bytes.len() as u64) < options.min_kb * 1024 {
            continue;
        }
        let start = part.raw_body_offset() as usize;
        let Some((end, line, crlf, end_eol)) = base64_region(raw, start) else { continue };
        if end - start < MIN_CUT {
            continue;
        }
        // exactly the same bytes when written again, or it stays
        let text: Vec<u8> = raw[start..end].iter().copied().filter(|c| *c != b'\r' && *c != b'\n').collect();
        let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(&text) else { continue };
        if encode_lines(&decoded, line, crlf, end_eol) != raw[start..end] {
            continue;
        }
        if found.last().is_some_and(|f| f.end > start) {
            continue; // (never overlapping)
        }
        found.push(Found { start, end, line, crlf, end_eol, bytes: decoded, name, picture });
    }
    found.sort_by_key(|f| f.start);
    found
}

/// A detached record's body: the cut list and the message without the cut parts.
pub fn body(raw: &[u8], cuts: &[(Found, String)]) -> Result<Vec<u8>> {
    let mut skeleton = Vec::with_capacity(raw.len());
    let mut list = Vec::with_capacity(cuts.len());
    let mut pos = 0;
    for (f, file) in cuts {
        skeleton.extend_from_slice(&raw[pos..f.start]);
        list.push(Cut {
            at: skeleton.len() as u64,
            file: file.clone(),
            hash: blake3::hash(&f.bytes).to_hex().to_string(),
            size: f.bytes.len() as u64,
            line: f.line,
            crlf: f.crlf,
            end_eol: f.end_eol,
            picture: f.picture,
        });
        pos = f.end;
    }
    skeleton.extend_from_slice(&raw[pos..]);
    let json = serde_json::to_vec(&list)?;
    let mut out = Vec::with_capacity(8 + json.len() + skeleton.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(&skeleton);
    Ok(out)
}

/// Splits a detached record's body into its cut list and skeleton.
pub fn split(body: &[u8]) -> Result<(Vec<Cut>, &[u8])> {
    let bad = || Error::Other("not a message with attachments kept as files".into());
    if body.len() < 8 || &body[..4] != MAGIC {
        return Err(bad());
    }
    let len = u32::from_le_bytes(body[4..8].try_into().unwrap()) as usize;
    let json = body.get(8..8 + len).ok_or_else(bad)?;
    Ok((serde_json::from_slice(json)?, &body[8 + len..]))
}

/// The whole message from a detached record's body, its files read from the library folder
/// (`root`) and checked. `lenient`: a file missing or changed leaves that part empty and is
/// listed, instead of an error.
pub fn rebuild(body: &[u8], root: &Path, lenient: bool) -> Result<(Vec<u8>, Vec<String>)> {
    let (cuts, skeleton) = split(body)?;
    let mut out = Vec::with_capacity(skeleton.len() + cuts.iter().map(|c| c.size as usize * 4 / 3 + 64).sum::<usize>());
    let mut missing = Vec::new();
    let mut pos = 0usize;
    for cut in &cuts {
        let at = (cut.at as usize).min(skeleton.len());
        if at < pos {
            return Err(Error::Other("the cut list is out of order".into()));
        }
        out.extend_from_slice(&skeleton[pos..at]);
        pos = at;
        match read_file(root, cut) {
            Ok(bytes) => out.extend_from_slice(&encode_lines(&bytes, cut.line, cut.crlf, cut.end_eol)),
            Err(e) if lenient => {
                let _ = e;
                missing.push(cut.file.clone());
            }
            Err(e) => return Err(e),
        }
    }
    out.extend_from_slice(&skeleton[pos..]);
    Ok((out, missing))
}

/// A cut's file, checked against its size and checksum.
fn read_file(root: &Path, cut: &Cut) -> Result<Vec<u8>> {
    let path = file_path(root, &cut.file);
    let err = |detail: &str| Error::AttachmentFile { path: path.display().to_string(), detail: detail.into() };
    if cut.file.split('/').any(|p| p == ".." || p.is_empty()) {
        return Err(err("is outside the library folder"));
    }
    let bytes = std::fs::read(&path).map_err(|_| err("is missing"))?;
    if bytes.len() as u64 != cut.size || blake3::hash(&bytes).to_hex().as_str() != cut.hash {
        return Err(err("was changed"));
    }
    Ok(bytes)
}

/// A file's place from its path relative to the library ('/').
pub fn file_path(root: &Path, relative: &str) -> PathBuf {
    relative.split('/').fold(root.to_path_buf(), |p, part| p.join(part))
}

/// What the window or a program asked for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Request {
    /// "out" = move the attachments of older mail out, "back" = put every one back, "stop".
    pub kind: String,
    pub at: i64,
}

/// The job converting older mail, as the window shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    /// "out", "back", or "" (none running).
    pub kind: String,
    /// The request it answers (`Request::at`).
    pub request: i64,
    /// Messages below this id are still to look at (largest first: newest mail first).
    pub next: i64,
    pub done: u64,
    pub total: u64,
    /// Messages written again (their attachments moved out or put back).
    pub changed: u64,
    /// Attachment files written.
    pub files: u64,
    pub started: i64,
    /// When it finished (0: running); `last` = what it was ("out" / "back" / "stop").
    pub finished: i64,
    pub last: String,
    /// Putting back: classic Eudora's attachment files below this attachment id are still to
    /// look at (0: not started); `classic_done` once they all are.
    pub classic_next: i64,
    pub classic_done: bool,
}

/// What Settings ▸ Data Files shows.
#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub options: Options,
    pub job: Job,
    /// Messages whose attachments are files now.
    pub detached: u64,
    /// Attachment files kept.
    pub files: u64,
    pub bytes: u64,
    /// Where a sample file would go with the folder chosen (with this system's separators).
    pub example: String,
    /// Where an embedded picture would go, the same way.
    pub embedded_example: String,
    /// The variables a folder may use, and what each becomes.
    pub variables: Vec<(String, String)>,
}

impl Library {
    /// The attachment files a message uses (their content hashes), noted before it's emptied
    /// from the Trash (`drop_unused_files`).
    pub(crate) fn attachment_files_of(&self, message: i64) -> Result<Vec<Vec<u8>>> {
        // (classic Eudora's attachments: whose they are is in `old_attachments`)
        let mut stmt = self.conn.prepare_cached(
            "SELECT hash FROM detached_uses WHERE message = ?1
             UNION SELECT a.hash FROM old_attachments o JOIN attachments a ON a.id = o.attachment WHERE o.message = ?1",
        )?;
        Ok(stmt.query_map(params![message], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// After Empty Trash: with "Delete attachments when emptying Trash" on, each of these files
    /// that no message uses any more goes to the Recycle Bin / Trash (`recycle`), and is
    /// forgotten. A file still used by another message stays. Returns how many went, and the
    /// ones the trash couldn't take (named, kept).
    pub fn drop_unused_files(&self, hashes: &[Vec<u8>]) -> Result<(u64, Vec<String>)> {
        let mut gone = 0;
        let mut kept = Vec::new();
        if hashes.is_empty() || !self.attachment_file_options().delete_on_empty {
            return Ok((0, kept));
        }
        let mut seen = std::collections::HashSet::new();
        for hash in hashes {
            if !seen.insert(hash.clone()) {
                continue;
            }
            let used: bool = self.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM detached_uses WHERE hash = ?1)
                     OR EXISTS (SELECT 1 FROM old_attachments o JOIN attachments a ON a.id = o.attachment WHERE a.hash = ?1)",
                params![hash],
                |r| r.get(0),
            )?;
            if used {
                continue;
            }
            let path: Option<String> = self.conn.query_row("SELECT path FROM detached_files WHERE hash = ?1", params![hash], |r| r.get(0)).optional()?;
            let Some(path) = path else { continue };
            let full = file_path(&self.root, &path);
            match crate::recycle::to_trash(&full) {
                Ok(()) => {
                    self.conn.execute("DELETE FROM detached_files WHERE hash = ?1", params![hash])?;
                    gone += 1;
                }
                Err(e) => kept.push(format!("{path} ({e})")),
            }
        }
        Ok((gone, kept))
    }

    pub fn attachment_file_options(&self) -> Options {
        self.setting(SETTING).ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
    }

    /// Saves the options. Switching off asks nothing of older mail (Put Attachments Back does);
    /// switching on handles new mail from then on (Move Older Mail does the rest).
    pub fn set_attachment_file_options(&self, options: &Options) -> Result<()> {
        let embedded_folder = if options.embedded_folder.trim().is_empty() { String::new() } else { check_folder(&options.embedded_folder)? };
        let options = Options { folder: check_folder(&options.folder)?, embedded_folder, ..options.clone() };
        // (classic Eudora's attachments looked at again under the new choices)
        if options != self.attachment_file_options() {
            self.set_setting(CLASSIC_NEXT, "0")?;
        }
        self.set_setting(SETTING, &serde_json::to_string(&options)?)
    }

    /// What a message gives the folder's variables: the account and mailbox it first came
    /// into, its sender and first recipient.
    fn fill_for(&self, id: i64, date: i64, raw: &[u8]) -> Result<Fill> {
        let (account, mailbox): (String, String) = self
            .conn
            .query_row(
                "SELECT COALESCE(NULLIF(a.address, ''), a.name, ''), f.path FROM locations l JOIN folders f ON f.id = l.folder
                 LEFT JOIN accounts a ON a.id = f.account WHERE l.message = ?1 ORDER BY l.id LIMIT 1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or_default();
        let (sender, recipient) = people(raw);
        Ok(Fill { date, account, mailbox, sender, recipient })
    }

    /// Asks the writer (the download) to move older mail's attachments out ("out"), put every
    /// one back ("back"), or stop ("stop").
    pub fn request_attachment_files(&self, kind: &str) -> Result<()> {
        if !matches!(kind, "out" | "back" | "stop") {
            return Err(Error::Other(format!("unknown request “{kind}”: out, back or stop")));
        }
        if kind == "out" && !self.attachment_file_options().on {
            return Err(Error::Other("switch on “Keep attachments as files” first".into()));
        }
        // (milliseconds: two clicks in a second are two requests)
        let at = chrono::Utc::now().timestamp_millis();
        if kind != "stop" {
            self.set_setting(CLASSIC_NEXT, "0")?;
        }
        self.set_setting(REQUEST, &serde_json::to_string(&Request { kind: kind.into(), at })?)
    }

    pub fn attachment_files_status(&self) -> Result<Status> {
        let job: Job = self.setting(JOB)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let detached: i64 = self.conn.query_row("SELECT COUNT(*) FROM detached_messages", [], |r| r.get(0))?;
        let (files, bytes): (i64, i64) = self.conn.query_row("SELECT COUNT(*), COALESCE(SUM(size), 0) FROM detached_files", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let options = self.attachment_file_options();
        let sample = Fill {
            date: chrono::Local::now().timestamp(),
            account: "pat@example.com".into(),
            mailbox: "Inbox".into(),
            sender: "ann@example.com".into(),
            recipient: "pat@example.com".into(),
        };
        let example = format!("{}/report.docx", folder_from(&options.folder, &sample, "report.docx")).replace('/', std::path::MAIN_SEPARATOR_STR);
        let embedded_example = format!("{}/logo.png", folder_from(options.folder_for(true), &sample, "logo.png")).replace('/', std::path::MAIN_SEPARATOR_STR);
        let variables = VARIABLES.iter().map(|(v, what)| (format!("%{v}%"), what.to_string())).collect();
        Ok(Status { options, job, detached: detached as u64, files: files as u64, bytes: bytes as u64, example, embedded_example, variables })
    }

    /// The writer's round (the download): new mail's attachments moved out when the option is
    /// on, then up to `limit` older messages of a job asked for. Returns (messages looked at,
    /// what to say) when something was done.
    pub fn attachment_files_step(&self, limit: usize) -> Result<Option<(u64, String)>> {
        if self.access != Access::Write {
            return Ok(None);
        }
        let options = self.attachment_file_options();
        let mut looked = 0u64;
        let mut said = Vec::new();

        // new mail
        if options.on {
            let high: Option<i64> = self.setting(HIGH)?.and_then(|v| v.parse().ok());
            let max: i64 = self.conn.query_row("SELECT COALESCE(MAX(id), 0) FROM messages", [], |r| r.get(0))?;
            match high {
                None => self.set_setting(HIGH, &max.to_string())?, // (from now on)
                Some(high) if high < max => {
                    let ids: Vec<i64> = self.ids_with_attachments("id > ?1 ORDER BY id LIMIT ?2", params![high, limit as i64])?;
                    let last = ids.last().copied().unwrap_or(max);
                    let (changed, files) = self.detach_messages(&ids, &options)?;
                    looked += ids.len() as u64;
                    if changed > 0 {
                        said.push(format!("{} new message{} with attachments kept as files ({} file{})", changed, if changed == 1 { "" } else { "s" }, files, if files == 1 { "" } else { "s" }));
                    }
                    self.set_setting(HIGH, &(if ids.len() < limit { max } else { last }).to_string())?;
                }
                Some(_) => {}
            }
        } else if self.setting(HIGH)?.is_some() {
            self.conn.execute("DELETE FROM settings_items WHERE key = ?1", params![HIGH])?;
        }

        // classic Eudora's attachments (stored apart from their messages by its import or Find
        // Old Attachments): moved out too while this is on, unless Put Attachments Back was the
        // last thing asked
        let last_asked: Request = self.setting(REQUEST)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        if options.on && last_asked.kind != "back" {
            let (seen, files) = self.detach_classic(&options, limit)?;
            looked += seen;
            if files > 0 {
                said.push(format!("{files} classic Eudora attachment{} kept as files", if files == 1 { "" } else { "s" }));
            }
        }

        // files of messages moved into Spam / Junk or back out
        let placed_now = self.recheck_places(limit)?;
        if placed_now > 0 {
            looked += placed_now;
            said.push(format!("{placed_now} attachment file{} moved with {} message (Spam / Junk)", if placed_now == 1 { "" } else { "s" }, if placed_now == 1 { "its" } else { "their" }));
        }

        // a job asked for
        let request: Request = self.setting(REQUEST)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        let mut job: Job = self.setting(JOB)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
        if request.at != 0 && request.at != job.request {
            job = Job { request: request.at, last: request.kind.clone(), started: now(), next: i64::MAX, ..Job::default() };
            match request.kind.as_str() {
                "out" => {
                    job.kind = "out".into();
                    job.total = self.conn.query_row(
                        "SELECT COUNT(*) FROM messages m WHERE EXISTS (SELECT 1 FROM attachment_refs r WHERE r.message = m.id)
                           AND NOT EXISTS (SELECT 1 FROM detached_messages d WHERE d.message = m.id)",
                        [],
                        |r| r.get::<_, i64>(0),
                    )? as u64;
                }
                "back" => {
                    job.kind = "back".into();
                    job.total = self.conn.query_row("SELECT COUNT(*) FROM detached_messages", [], |r| r.get::<_, i64>(0))? as u64
                        + self.conn.query_row(&format!("SELECT COUNT(*) {CLASSIC_OUT}"), params![i64::MAX], |r| r.get::<_, i64>(0))? as u64;
                }
                _ => job.finished = now(), // stop
            }
            self.set_setting(JOB, &serde_json::to_string(&job)?)?;
        }
        if job.kind == "out" && !options.on {
            job.kind.clear();
            job.finished = now();
            self.set_setting(JOB, &serde_json::to_string(&job)?)?;
        }
        // putting back: classic Eudora's attachment files first, then the messages
        if job.kind == "back" && !job.classic_done {
            let next = if job.classic_next == 0 { i64::MAX } else { job.classic_next };
            match self.attach_classic(next, limit)? {
                None => job.classic_done = true,
                Some((last, seen, back)) => {
                    job.classic_next = last;
                    job.done += seen;
                    job.changed += back;
                    looked += seen;
                    said.push(format!("Putting attachments back: {} of {}", crate::progress::thousands(job.done), crate::progress::thousands(job.total.max(job.done))));
                }
            }
            self.set_setting(JOB, &serde_json::to_string(&job)?)?;
            return Ok((looked > 0).then(|| (looked, said.join("; "))));
        }
        if !job.kind.is_empty() {
            let ids: Vec<i64> = if job.kind == "out" {
                self.ids_with_attachments("id < ?1 ORDER BY id DESC LIMIT ?2", params![job.next, limit as i64])?
            } else {
                let mut stmt = self.conn.prepare("SELECT message FROM detached_messages WHERE message < ?1 ORDER BY message DESC LIMIT ?2")?;
                let rows = stmt.query_map(params![job.next, limit as i64], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
                rows
            };
            match ids.last() {
                None => {
                    job.kind.clear();
                    job.finished = now();
                }
                Some(&last) => {
                    let (changed, files) = if job.kind == "out" { self.detach_messages(&ids, &options)? } else { (self.attach_messages(&ids)?, 0) };
                    job.next = last;
                    job.done += ids.len() as u64;
                    job.changed += changed;
                    job.files += files;
                    looked += ids.len() as u64;
                    said.push(format!(
                        "{}: message {} of {}",
                        if job.kind == "out" { "Moving attachments out of older mail" } else { "Putting attachments back" },
                        crate::progress::thousands(job.done.min(job.total.max(job.done))),
                        crate::progress::thousands(job.total.max(job.done))
                    ));
                }
            }
            self.set_setting(JOB, &serde_json::to_string(&job)?)?;
        }
        Ok((looked > 0).then(|| (looked, said.join("; "))))
    }

    /// Messages that have an attachment, not yet kept as files (`tail`: the WHERE's rest).
    fn ids_with_attachments(&self, tail: &str, args: impl rusqlite::Params) -> Result<Vec<i64>> {
        let sql = format!(
            "SELECT id FROM messages m WHERE EXISTS (SELECT 1 FROM attachment_refs r WHERE r.message = m.id)
               AND NOT EXISTS (SELECT 1 FROM detached_messages d WHERE d.message = m.id) AND {tail}"
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let ids = stmt.query_map(args, |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    fn message_location(&self, id: i64) -> Result<Option<(Location, i64)>> {
        Ok(self
            .conn
            .query_row("SELECT pack, pack_offset, pack_len, date FROM messages WHERE id = ?1", params![id], |r| Ok((Library::location(r, 0)?, r.get(3)?)))
            .optional()?)
    }

    /// Moves these messages' attachments out into files. Returns (messages written again,
    /// files written).
    fn detach_messages(&self, ids: &[i64], options: &Options) -> Result<(u64, u64)> {
        if !ids.is_empty() && self.packs.writing_pack().is_none() {
            self.packs.start_writing()?;
        }
        let compression = self.compression();
        let root = self.root.clone();
        let mut moved: Vec<(i64, Location, Location)> = Vec::new();
        let mut kept: Vec<i64> = Vec::new();
        let mut new_files: Vec<NewFile> = Vec::new();
        let mut uses: Vec<(i64, [u8; 32])> = Vec::new();
        let mut recheck: Vec<i64> = Vec::new();
        for &id in ids {
            let Some((at, date)) = self.message_location(id)? else { continue };
            let record = match self.packs.read(at) {
                Ok(r) => r,
                Err(_) => continue, // (damaged or a file missing: left as it is)
            };
            if record.detached {
                kept.push(id);
                continue;
            }
            let found = find_parts(&record.raw, options);
            if found.is_empty() {
                continue;
            }
            let fill = self.fill_for(id, date, &record.raw)?;
            // a Spam / Junk message's files go under Spam / Junk
            let place = place_name(self.message_place(id)?.unwrap_or(Place::Normal));
            let mut cuts = Vec::with_capacity(found.len());
            let mut used = Vec::new();
            for f in found {
                let hash = *blake3::hash(&f.bytes).as_bytes();
                let file = match self.detached_file(&hash, f.bytes.len() as u64, &new_files)? {
                    Some((file, there)) => {
                        if there != place {
                            recheck.push(id); // (shared with mail placed otherwise: settled next round)
                        }
                        file
                    }
                    None => {
                        let file = write_attachment_file(&root, &folder_from(&placed(options.folder_for(f.picture), place), &fill, &f.name), &f.name, &f.bytes)?;
                        new_files.push((hash, file.clone(), f.bytes.len() as u64, place.to_string()));
                        file
                    }
                };
                used.push(hash);
                cuts.push((f, file));
            }
            let body = body(&record.raw, &cuts)?;
            // put back together and compared before anything is written
            let (again, _) = rebuild(&body, &root, false)?;
            if *blake3::hash(&again).as_bytes() != record.hash {
                continue;
            }
            let encoded = pack::encode_detached(record.raw.len(), record.hash, record.meta, &body, &compression)?;
            let to = self.packs.append(&encoded)?;
            moved.push((id, at, to));
            uses.extend(used.into_iter().map(|h| (id, h)));
        }
        self.repoint(
            &moved,
            |conn, id| {
                conn.execute("INSERT OR IGNORE INTO detached_messages (message) VALUES (?1)", params![id])?;
                for (_, hash) in uses.iter().filter(|(m, _)| *m == id) {
                    conn.execute("INSERT OR IGNORE INTO detached_uses (hash, message) VALUES (?1, ?2)", params![&hash[..], id])?;
                }
                if recheck.contains(&id) {
                    conn.execute("INSERT OR IGNORE INTO detached_recheck (message) VALUES (?1)", params![id])?;
                }
                Ok(())
            },
            Some(&new_files),
            &kept,
        )?;
        Ok((moved.len() as u64, new_files.len() as u64))
    }

    /// Writes these messages whole again (their attachments back inside). Returns how many.
    fn attach_messages(&self, ids: &[i64]) -> Result<u64> {
        if !ids.is_empty() && self.packs.writing_pack().is_none() {
            self.packs.start_writing()?;
        }
        let compression = self.compression();
        let mut moved = Vec::new();
        let mut gone = Vec::new();
        for &id in ids {
            let Some((at, _)) = self.message_location(id)? else {
                gone.push(id);
                continue;
            };
            let Ok(record) = self.packs.read(at) else { continue }; // (a file missing: stays as it is)
            if !record.detached {
                gone.push(id);
                continue;
            }
            let encoded = pack::encode(&record.raw, record.hash, record.meta, &compression)?;
            let to = self.packs.append(&encoded)?;
            moved.push((id, at, to));
        }
        let forget = |conn: &rusqlite::Connection, id: i64| -> rusqlite::Result<()> {
            conn.execute("DELETE FROM detached_messages WHERE message = ?1", params![id])?;
            conn.execute("DELETE FROM detached_uses WHERE message = ?1", params![id])?;
            conn.execute("DELETE FROM detached_recheck WHERE message = ?1", params![id])?;
            Ok(())
        };
        self.repoint(&moved, forget, None, &[])?;
        for id in gone {
            forget(&self.conn, id)?;
        }
        Ok(moved.len() as u64)
    }

    /// A file already kept for this content (in the database, or written in this batch), still
    /// there at its size: its path and place ("", "Spam", "Junk").
    fn detached_file(&self, hash: &[u8; 32], size: u64, batch: &[NewFile]) -> Result<Option<(String, String)>> {
        let known = match batch.iter().find(|(h, ..)| h == hash) {
            Some((_, file, _, place)) => Some((file.clone(), place.clone())),
            None => self
                .conn
                .query_row("SELECT path, place FROM detached_files WHERE hash = ?1", params![&hash[..]], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
                .optional()?,
        };
        Ok(known.filter(|(file, _)| std::fs::metadata(file_path(&self.root, file)).is_ok_and(|m| m.len() == size)))
    }

    /// Where a message's files belong: Spam or Junk when every mailbox it's in (Trash aside) is
    /// one, Normal when any isn't; None when it's only in Trash or nowhere (nothing moves).
    pub fn message_place(&self, id: i64) -> Result<Option<Place>> {
        let places: Vec<Place> = self.folder_paths(id)?.iter().map(|p| place_of_folder(p)).filter(|p| *p != Place::Trash).collect();
        Ok(match places.first() {
            None => None,
            Some(_) if places.contains(&Place::Normal) => Some(Place::Normal),
            Some(&first) => Some(first),
        })
    }

    /// Files of messages whose mailboxes changed (Spam / Junk and back), up to `limit`
    /// messages: each file moved to where its messages now put it, their records pointing at
    /// it. Returns how many files moved. The writer only.
    pub fn recheck_places(&self, limit: usize) -> Result<u64> {
        if self.access != Access::Write {
            return Ok(0);
        }
        let ids: Vec<i64> = {
            let mut stmt = self.conn.prepare("SELECT message FROM detached_recheck ORDER BY message LIMIT ?1")?;
            let rows = stmt.query_map(params![limit as i64], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        if ids.is_empty() {
            return Ok(0);
        }
        let options = self.attachment_file_options();
        let mut moved = 0;
        for &id in &ids {
            self.conn.execute("DELETE FROM detached_recheck WHERE message = ?1", params![id])?;
            let Some((at, date)) = self.message_location(id)? else { continue };
            let Ok(record) = self.packs.read_body(at) else { continue };
            if !record.detached {
                continue;
            }
            let Ok((cuts, skeleton)) = split(&record.raw) else { continue };
            let mut hashes: Vec<[u8; 32]> = Vec::new();
            for cut in &cuts {
                let Ok(bytes) = blake3::Hash::from_hex(&cut.hash) else { continue };
                let hash = *bytes.as_bytes();
                self.conn.execute("INSERT OR IGNORE INTO detached_uses (hash, message) VALUES (?1, ?2)", params![&hash[..], id])?;
                if !hashes.contains(&hash) {
                    hashes.push(hash);
                }
            }
            let fill = self.fill_for(id, date, skeleton)?;
            for hash in hashes {
                if self.place_file(&hash, &options, &fill)? {
                    moved += 1;
                }
            }
        }
        Ok(moved)
    }

    /// Moves one file to where the messages using it put it now (any normal one: the usual
    /// folder; all Spam / Junk: under Spam / Junk), copying it first and rewriting those
    /// messages' records, and only then removing the old file. Returns whether it moved.
    fn place_file(&self, hash: &[u8; 32], options: &Options, fill: &Fill) -> Result<bool> {
        let Some((path, size, place)) = self
            .conn
            .query_row("SELECT path, size, place FROM detached_files WHERE hash = ?1", params![&hash[..]], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
            })
            .optional()?
        else {
            return Ok(false);
        };
        let users: Vec<i64> = {
            let mut stmt = self.conn.prepare_cached("SELECT message FROM detached_uses WHERE hash = ?1")?;
            let rows = stmt.query_map(params![&hash[..]], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        let mut want: Option<Place> = None;
        for &u in &users {
            match self.message_place(u)? {
                Some(Place::Normal) => want = Some(Place::Normal),
                Some(p) if want.is_none() => want = Some(p),
                _ => {}
            }
        }
        let Some(want) = want else { return Ok(false) };
        let want = place_name(want);
        if want == place {
            return Ok(false);
        }
        // every record using it read first: if one can't be, nothing moves
        let mut records = Vec::new();
        for &u in &users {
            let Some((at, _)) = self.message_location(u)? else { continue };
            let record = match self.packs.read_body(at) {
                Ok(r) if r.detached => r,
                _ => return Ok(false),
            };
            records.push((u, at, record));
        }
        let old = file_path(&self.root, &path);
        let Ok(bytes) = std::fs::read(&old) else { return Ok(false) };
        if bytes.len() as i64 != size || blake3::hash(&bytes).as_bytes() != hash {
            return Ok(false); // (changed or missing: left for the user to see)
        }
        let name = path.rsplit('/').next().unwrap_or("attachment").to_string();
        let hex = blake3::Hash::from_bytes(*hash).to_hex().to_string();
        let picture = records.iter().any(|(_, _, r)| split(&r.raw).is_ok_and(|(cuts, _)| cuts.iter().any(|c| c.hash == hex && c.picture)));
        let new = write_attachment_file(&self.root, &folder_from(&placed(options.folder_for(picture), want), fill, &name), &name, &bytes)?;
        if self.packs.writing_pack().is_none() {
            self.packs.start_writing()?;
        }
        let compression = self.compression();
        let mut moved = Vec::new();
        for (u, at, record) in records {
            let Ok((mut cuts, skeleton)) = split(&record.raw) else { return Ok(false) };
            for cut in cuts.iter_mut().filter(|c| c.hash == hex) {
                cut.file = new.clone();
            }
            let raw_len = skeleton.len() + cuts.iter().map(encoded_len).sum::<usize>();
            let body = body_with(&cuts, skeleton)?;
            // put back together from the new place and compared before anything is written
            let (again, _) = rebuild(&body, &self.root, false)?;
            if again.len() != raw_len || *blake3::hash(&again).as_bytes() != record.hash {
                return Ok(false);
            }
            let encoded = pack::encode_detached(raw_len, record.hash, record.meta, &body, &compression)?;
            moved.push((u, at, self.packs.append(&encoded)?));
        }
        self.repoint(&moved, |_, _| Ok(()), Some(&[(*hash, new.clone(), size as u64, want.to_string())]), &[])?;
        if new != path {
            remove_file(&old);
        }
        Ok(true)
    }

    /// Points the database at the records just written (synced to disk first, so it never
    /// points at data that isn't there), in one savepoint.
    fn repoint(
        &self,
        moved: &[(i64, Location, Location)],
        each: impl Fn(&rusqlite::Connection, i64) -> rusqlite::Result<()>,
        files: Option<&[NewFile]>,
        kept: &[i64],
    ) -> Result<()> {
        if moved.is_empty() && kept.is_empty() && files.is_none_or(|f| f.is_empty()) {
            return Ok(());
        }
        self.packs.flush(true)?;
        self.conn.execute_batch("SAVEPOINT attachment_files")?;
        let result = (|| -> Result<()> {
            for (hash, file, size, place) in files.unwrap_or(&[]) {
                self.conn.execute(
                    "INSERT OR REPLACE INTO detached_files (hash, path, size, place) VALUES (?1, ?2, ?3, ?4)",
                    params![&hash[..], file, *size as i64, place],
                )?;
            }
            for (id, from, to) in moved {
                for table in ["messages", "copies"] {
                    let key = if table == "messages" { "id" } else { "message" };
                    self.conn.execute(
                        &format!("UPDATE {table} SET pack = ?2, pack_offset = ?3, pack_len = ?4 WHERE {key} = ?1 AND pack = ?5 AND pack_offset = ?6"),
                        params![id, to.pack, to.offset as i64, to.len, from.pack, from.offset as i64],
                    )?;
                }
                each(&self.conn, *id)?;
            }
            for id in kept {
                each(&self.conn, *id)?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.conn.execute_batch("RELEASE attachment_files")?;
                Ok(())
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK TO attachment_files; RELEASE attachment_files");
                Err(e)
            }
        }
    }

    /// Classic Eudora's attachments still in the packs, after the cursor (`CLASSIC_NEXT`), up to
    /// `limit`: each written into the folder chosen (once per content; an identical file
    /// already kept is used), then its copy in the packs let go (Optimize takes the space back).
    /// The options' limits apply as to other attachments. Returns (looked at, files kept).
    fn detach_classic(&self, options: &Options, limit: usize) -> Result<(u64, u64)> {
        let after: i64 = self.setting(CLASSIC_NEXT)?.and_then(|v| v.parse().ok()).unwrap_or(0);
        let rows: Vec<(i64, Vec<u8>, i64, Location)> = {
            let mut stmt = self.conn.prepare(
                "SELECT a.id, a.hash, a.size, f.pack, f.pack_offset, f.pack_len FROM attachments a JOIN attachment_files f ON f.attachment = a.id
                 WHERE a.id > ?1 AND EXISTS (SELECT 1 FROM old_attachments o WHERE o.attachment = a.id) ORDER BY a.id LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![after, limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, Library::location(r, 3)?)))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        let Some(&(last, ..)) = rows.last() else { return Ok((0, 0)) };
        let root = self.root.clone();
        let mut new_files: Vec<NewFile> = Vec::new();
        let mut out: Vec<i64> = Vec::new();
        for (id, hash, size, at) in &rows {
            let Ok(hash) = <[u8; 32]>::try_from(hash.as_slice()) else { continue };
            // (the first message naming it gives the folder's variables; a picture when it's one
            // shown in its message)
            let first: Option<(i64, String, String)> = self
                .conn
                .query_row("SELECT message, name, kind FROM old_attachments WHERE attachment = ?1 ORDER BY message LIMIT 1", params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .optional()?;
            let Some((message, name, kind)) = first else { continue };
            let picture = kind == "embedded";
            if (picture && !options.pictures) || (!options.programs && crate::saving::runnable(&name)) || (*size as u64) < options.min_kb * 1024 {
                continue;
            }
            if self.detached_file(&hash, *size as u64, &new_files)?.is_none() {
                let Ok(record) = self.packs.read(*at) else { continue };
                if *blake3::hash(&record.raw).as_bytes() != hash {
                    continue; // (damaged: left where it is)
                }
                let (date, raw) = match self.message_location(message)? {
                    Some((loc, date)) => (date, self.packs.read_body(loc).map(|r| r.raw).unwrap_or_default()),
                    None => (now(), Vec::new()),
                };
                let fill = self.fill_for(message, date, &raw)?;
                let place = place_name(self.message_place(message)?.unwrap_or(Place::Normal));
                let file = write_attachment_file(&root, &folder_from(&placed(options.folder_for(picture), place), &fill, &name), &name, &record.raw)?;
                new_files.push((hash, file, *size as u64, place.to_string()));
            }
            out.push(*id);
        }
        self.conn.execute_batch("SAVEPOINT classic_files")?;
        let result = (|| -> Result<()> {
            for (hash, file, size, place) in &new_files {
                self.conn.execute(
                    "INSERT OR REPLACE INTO detached_files (hash, path, size, place) VALUES (?1, ?2, ?3, ?4)",
                    params![&hash[..], file, *size as i64, place],
                )?;
            }
            for id in &out {
                self.conn.execute("DELETE FROM attachment_files WHERE attachment = ?1", params![id])?;
            }
            self.set_setting(CLASSIC_NEXT, &last.to_string())?;
            Ok(())
        })();
        match result {
            Ok(()) => self.conn.execute_batch("RELEASE classic_files")?,
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK TO classic_files; RELEASE classic_files");
                return Err(e);
            }
        }
        Ok((rows.len() as u64, out.len() as u64))
    }

    /// Put Attachments Back for classic Eudora's attachments kept as files: up to `limit` below
    /// attachment id `before`, each file read (and checked) into the packs again; the file stays
    /// where it is. None when there are no more; else (the last id, looked at, put back).
    fn attach_classic(&self, before: i64, limit: usize) -> Result<Option<(i64, u64, u64)>> {
        let rows: Vec<(i64, Vec<u8>, i64, String)> = {
            let mut stmt = self.conn.prepare(&format!("SELECT a.id, a.hash, a.size, d.path {CLASSIC_OUT} ORDER BY a.id DESC LIMIT ?2"))?;
            let rows = stmt.query_map(params![before, limit as i64], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?.collect::<rusqlite::Result<_>>()?;
            rows
        };
        let Some(&(last, ..)) = rows.last() else { return Ok(None) };
        if self.packs.writing_pack().is_none() {
            self.packs.start_writing()?;
        }
        let compression = self.compression();
        let mut stored: Vec<(i64, Location)> = Vec::new();
        for (id, hash, size, path) in &rows {
            let Ok(bytes) = std::fs::read(file_path(&self.root, path)) else { continue }; // (missing: said when opened)
            if bytes.len() as i64 != *size || blake3::hash(&bytes).as_bytes()[..] != hash[..] {
                continue;
            }
            let Ok(hash) = <[u8; 32]>::try_from(hash.as_slice()) else { continue };
            let name = path.rsplit('/').next().unwrap_or("attachment");
            let meta = serde_json::to_vec(&serde_json::json!({ "attachment": name }))?;
            let record = pack::encode(&bytes, hash, meta, &compression)?;
            stored.push((*id, self.packs.append(&record)?));
        }
        self.packs.flush(true)?;
        for (id, at) in &stored {
            self.conn.execute(
                "INSERT OR REPLACE INTO attachment_files (attachment, pack, pack_offset, pack_len) VALUES (?1, ?2, ?3, ?4)",
                params![id, at.pack as i64, at.offset as i64, at.len as i64],
            )?;
        }
        Ok(Some((last, rows.len() as u64, stored.len() as u64)))
    }

    /// A classic Eudora attachment kept as a file: its bytes, checked against what was kept.
    pub(crate) fn classic_file_bytes(&self, attachment: i64) -> Result<Option<Vec<u8>>> {
        let found: Option<(Vec<u8>, i64, String)> = self
            .conn
            .query_row(
                "SELECT a.hash, d.size, d.path FROM attachments a JOIN detached_files d ON d.hash = a.hash WHERE a.id = ?1",
                params![attachment],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((hash, size, path)) = found else { return Ok(None) };
        let full = file_path(&self.root, &path);
        let err = |detail: &str| Error::AttachmentFile { path: full.display().to_string(), detail: detail.into() };
        let bytes = std::fs::read(&full).map_err(|_| err("is missing"))?;
        if bytes.len() as i64 != size || blake3::hash(&bytes).as_bytes()[..] != hash[..] {
            return Err(err("was changed"));
        }
        Ok(Some(bytes))
    }

    /// The kept file for an attachment of this content, when there is one and it's unchanged
    /// in size (opening it opens that file).
    pub fn attachment_file_for(&self, bytes: &[u8]) -> Option<PathBuf> {
        let hash = *blake3::hash(bytes).as_bytes();
        let (file, _) = self.detached_file(&hash, bytes.len() as u64, &[]).ok().flatten()?;
        Some(file_path(&self.root, &file))
    }
}

/// Classic Eudora's attachments kept as files (not in the packs): the FROM clause, ?1 = below
/// this attachment id.
const CLASSIC_OUT: &str = "FROM attachments a JOIN detached_files d ON d.hash = a.hash
     WHERE a.id < ?1 AND NOT EXISTS (SELECT 1 FROM attachment_files f WHERE f.attachment = a.id)
       AND EXISTS (SELECT 1 FROM old_attachments o WHERE o.attachment = a.id)";

/// A file written in a batch: its hash, path, size, and place ("", "Spam", "Junk").
type NewFile = ([u8; 32], String, u64, String);

/// Removes an attachment file Eleonora wrote (read only: made writable first).
fn remove_file(path: &Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        let mut permissions = meta.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = std::fs::set_permissions(path, permissions);
    }
    let _ = std::fs::remove_file(path);
}

/// Writes an attachment file into `folder` (relative, '/') under its own name (" (2)" when taken
/// by other content), read only and marked as downloaded; returns its path relative to `root`.
fn write_attachment_file(root: &Path, folder: &str, name: &str, bytes: &[u8]) -> Result<String> {
    let dir = file_path(root, folder);
    std::fs::create_dir_all(&dir).map_err(|e| Error::Other(format!("{}: {e}", dir.display())))?;
    let (path, there) = crate::saving::place_for(&dir, &crate::saving::safe_file_name(name), bytes);
    if !there {
        std::fs::write(&path, bytes).map_err(|e| Error::Other(format!("{}: {e}", path.display())))?;
        crate::saving::mark_downloaded(&path);
        if let Ok(meta) = std::fs::metadata(&path) {
            let mut permissions = meta.permissions();
            permissions.set_readonly(true);
            let _ = std::fs::set_permissions(&path, permissions);
        }
    }
    let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    Ok(format!("{folder}/{file}"))
}

#[cfg(test)]
mod tests {

    #[test]
    fn files_no_message_uses_go_only_when_chosen_and_never_a_shared_one() {
        let dir = tempfile::tempdir().unwrap();
        let library = crate::Library::open(&dir.path().join("lib"), crate::library::Access::Write, &crate::progress::Silent).unwrap();
        let (shared, alone) = (vec![1u8; 32], vec![2u8; 32]);
        library.conn.execute("INSERT INTO detached_files (hash, path, size) VALUES (?1, 'Attach/a.jpg', 1), (?2, 'Attach/b.jpg', 1)", params![shared, alone]).unwrap();
        // a.jpg still used by message 7; b.jpg by nothing any more
        library.conn.execute("INSERT INTO detached_uses (hash, message) VALUES (?1, 7)", params![shared]).unwrap();
        let both = vec![shared.clone(), alone.clone()];
        assert_eq!(library.drop_unused_files(&both).unwrap().0, 0, "off by default: nothing goes");
        library.set_attachment_file_options(&Options { delete_on_empty: true, ..Default::default() }).unwrap();
        // (b.jpg isn't on disk here: a file already gone counts as moved, so no real Recycle Bin is touched)
        assert_eq!(library.drop_unused_files(&both).unwrap().0, 1);
        let left: Vec<String> = library.conn.prepare("SELECT path FROM detached_files").unwrap().query_map([], |r| r.get::<_, String>(0)).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(left, vec!["Attach/a.jpg".to_string()], "the shared file stays while a message uses it");
    }
    use super::*;

    fn message(attachment: &[u8], line: usize, crlf: bool) -> Vec<u8> {
        let eol = if crlf { "\r\n" } else { "\n" };
        let b64 = base64::engine::general_purpose::STANDARD.encode(attachment);
        let lines: Vec<&str> = b64.as_bytes().chunks(line).map(|c| std::str::from_utf8(c).unwrap()).collect();
        format!(
            "From: a@example.com{eol}To: b@example.com{eol}Subject: files{eol}MIME-Version: 1.0{eol}Content-Type: multipart/mixed; boundary=\"XX\"{eol}{eol}--XX{eol}Content-Type: text/plain{eol}{eol}Hello{eol}--XX{eol}Content-Type: application/pdf; name=\"report.pdf\"{eol}Content-Disposition: attachment; filename=\"report.pdf\"{eol}Content-Transfer-Encoding: base64{eol}{eol}{}{eol}--XX--{eol}",
            lines.join(eol)
        )
        .into_bytes()
    }

    fn pdf() -> Vec<u8> {
        (0..5000u32).map(|i| (i * 7 % 251) as u8).collect()
    }

    #[test]
    fn a_cut_message_comes_back_byte_for_byte() {
        for (line, crlf) in [(76, true), (72, false), (64, true)] {
            let dir = tempfile::tempdir().unwrap();
            let raw = message(&pdf(), line, crlf);
            let found = find_parts(&raw, &Options { on: true, ..Options::default() });
            assert_eq!(found.len(), 1, "line {line}");
            assert_eq!(found[0].bytes, pdf());
            let file = write_attachment_file(dir.path(), "Attachments/2024/03", &found[0].name, &found[0].bytes).unwrap();
            assert_eq!(file, "Attachments/2024/03/report.pdf");
            let body = body(&raw, &[(found[0].clone(), file)]).unwrap();
            assert!(body.len() < raw.len() / 2);
            let (again, missing) = rebuild(&body, dir.path(), false).unwrap();
            assert!(missing.is_empty());
            assert_eq!(again, raw);
        }
    }

    #[test]
    fn a_missing_or_changed_file_is_said_and_shown_empty_when_lenient() {
        let dir = tempfile::tempdir().unwrap();
        let raw = message(&pdf(), 76, true);
        let found = find_parts(&raw, &Options { on: true, ..Options::default() });
        let file = write_attachment_file(dir.path(), "Attachments/2024/03", &found[0].name, &found[0].bytes).unwrap();
        let body = body(&raw, &[(found[0].clone(), file.clone())]).unwrap();
        let path = file_path(dir.path(), &file);
        let mut p = std::fs::metadata(&path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        std::fs::set_permissions(&path, p).unwrap();
        std::fs::write(&path, b"changed").unwrap();
        assert!(matches!(rebuild(&body, dir.path(), false), Err(Error::AttachmentFile { .. })));
        let (shown, missing) = rebuild(&body, dir.path(), true).unwrap();
        assert_eq!(missing, vec![file]);
        assert!(shown.len() < raw.len() && shown.starts_with(b"From: a@example.com"));
    }

    #[test]
    fn options_decide_what_is_cut() {
        let raw = message(&pdf(), 76, true);
        assert!(find_parts(&raw, &Options { on: true, min_kb: 10, ..Options::default() }).is_empty()); // (5,000 bytes)
        let exe = String::from_utf8(raw.clone()).unwrap().replace("report.pdf", "setup.exe").into_bytes();
        assert!(find_parts(&exe, &Options { on: true, ..Options::default() }).is_empty());
        assert_eq!(find_parts(&exe, &Options { on: true, programs: true, ..Options::default() }).len(), 1);
    }

    #[test]
    fn a_library_moves_attachments_out_reads_them_exactly_and_puts_them_back() {
        use crate::progress::Silent;
        use crate::{import, ImportOptions};
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let file = dir.path().join("1.eml");
        std::fs::write(&file, message(&pdf(), 76, true)).unwrap();
        let plain = dir.path().join("2.eml");
        std::fs::write(&plain, b"From: a@example.com
Subject: none
Message-ID: <2@a>

No files.
").unwrap();
        import(&mut library, &[file, plain], &ImportOptions { destination: Some("Inbox".into()), ..Default::default() }, &Silent).unwrap();
        let id: i64 = library.conn.query_row("SELECT id FROM messages WHERE subject = 'files'", [], |r| r.get(0)).unwrap();
        let before = library.raw_message(id).unwrap();

        // switched on: nothing happens to mail already there until asked
        library.set_attachment_file_options(&Options { on: true, ..Options::default() }).unwrap();
        library.attachment_files_step(100).unwrap();
        assert_eq!(library.attachment_files_status().unwrap().detached, 0);
        library.request_attachment_files("out").unwrap();
        let (looked, said) = library.attachment_files_step(100).unwrap().unwrap();
        assert_eq!(looked, 1, "{said}");
        library.attachment_files_step(100).unwrap(); // (finishes the job)
        let status = library.attachment_files_status().unwrap();
        assert_eq!((status.detached, status.files, status.job.changed, status.job.total), (1, 1, 1, 1), "{status:?}");
        assert!(status.job.kind.is_empty() && status.job.finished > 0);
        let kept: String = library.conn.query_row("SELECT path FROM detached_files", [], |r| r.get(0)).unwrap();
        assert!(kept.starts_with("Attachments/") && kept.ends_with("/report.pdf"), "{kept}");
        let path = file_path(&library.root, &kept);
        assert_eq!(std::fs::read(&path).unwrap(), pdf());
        assert!(std::fs::metadata(&path).unwrap().permissions().readonly());
        assert_eq!(library.raw_message(id).unwrap(), before, "read back exactly");
        assert_eq!(library.attachment_file_for(&pdf()).unwrap(), path, "opening opens the kept file");
        let view = library.message_view(id).unwrap();
        assert!(view.problems.iter().all(|p| !p.contains("missing")));

        // the file taken away: still shown, said, and never read as the original
        let moved_away = dir.path().join("away.pdf");
        std::fs::rename(&path, &moved_away).unwrap();
        assert!(matches!(library.raw_message(id), Err(Error::AttachmentFile { .. })));
        let view = library.message_view(id).unwrap();
        assert!(view.problems.iter().any(|p| p.contains("report.pdf")), "{:?}", view.problems);
        std::fs::rename(&moved_away, &path).unwrap();

        // put back
        library.request_attachment_files("back").unwrap();
        library.attachment_files_step(100).unwrap();
        library.attachment_files_step(100).unwrap();
        assert_eq!(library.attachment_files_status().unwrap().detached, 0);
        let mut p = std::fs::metadata(&path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        p.set_readonly(false);
        std::fs::set_permissions(&path, p).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(library.raw_message(id).unwrap(), before, "whole again, with no file needed");
    }

    #[test]
    fn folders_fill_in_their_variables() {
        let fill = Fill {
            date: chrono::NaiveDate::from_ymd_opt(2026, 3, 21).unwrap().and_hms_opt(12, 0, 0).unwrap().and_local_timezone(chrono::Local).unwrap().timestamp(),
            account: "pat@example.com".into(),
            mailbox: "Online Archive/Clients/Acme".into(),
            sender: "Ann@Example.com".into(),
            recipient: String::new(),
        };
        assert_eq!(folder_from(DEFAULT_FOLDER, &fill, "x.pdf"), "Attachments/2026/03");
        assert_eq!(folder_from("attachments\\%account%\\%year%\\%type%", &fill, "pat.DOCX"), "attachments/pat@example.com/2026/docx");
        assert_eq!(folder_from("A/%mailbox%/%day%-%week%", &fill, "x"), "A/Clients/Acme/21-W12");
        assert_eq!(folder_from("A/%sender%/%recipient%/%filetype%", &fill, "README"), "A/ann@example.com/Unknown/no type");
        assert_eq!(folder_from("A/%year%", &Fill::default(), "x"), "A/Undated");
        assert_eq!(check_folder("\\attachments\\%Year%\\%month%\\").unwrap(), "attachments/%Year%/%month%");
        assert!(check_folder("C:\\Mail").is_err() && check_folder("../out").is_err() && check_folder("").is_err());
        assert!(check_folder("A/%color%").unwrap_err().to_string().contains("%color%"));
        assert!(check_folder("A/%year").is_err());
    }

    #[test]
    fn spam_and_junk_files_follow_their_messages() {
        use crate::progress::Silent;
        use crate::{import, ImportOptions};
        assert_eq!(placed(DEFAULT_FOLDER, "Spam"), "Attachments/Spam/%year%/%month%");
        assert_eq!(placed("%account%/%type%", "Junk"), "Junk/%account%/%type%");
        assert_eq!(placed("Files", "Junk"), "Files/Junk");
        assert_eq!(place_of_folder("Online Archive/Junk Email"), Place::Junk);
        assert_eq!(place_of_folder("[Gmail]/Spam"), Place::Spam);
        assert_eq!(place_of_folder("Deleted Items"), Place::Trash);
        assert_eq!(place_of_folder("Clients/Spam"), Place::Normal);

        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let file = dir.path().join("1.eml");
        std::fs::write(&file, message(&pdf(), 76, true)).unwrap();
        import(&mut library, &[file], &ImportOptions { destination: Some("Inbox".into()), ..Default::default() }, &Silent).unwrap();
        let (id, inbox, account): (i64, i64, i64) = library
            .conn
            .query_row("SELECT l.message, l.folder, f.account FROM locations l JOIN folders f ON f.id = l.folder", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap();
        let before = library.raw_message(id).unwrap();
        library.set_attachment_file_options(&Options { on: true, ..Options::default() }).unwrap();
        library.request_attachment_files("out").unwrap();
        for _ in 0..3 {
            library.attachment_files_step(100).unwrap();
        }
        let path = |l: &Library| l.conn.query_row("SELECT path, place FROM detached_files", [], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).unwrap();
        let (normal, place) = path(&library);
        assert!(normal.starts_with("Attachments/2") && place.is_empty(), "{normal}");

        // into Junk: the file goes under Attachments/Junk, the message still reads exactly
        let junk = crate::db::ensure_folder(&library.conn, account, "Junk Email").unwrap();
        library.move_messages(&[id], inbox, junk).unwrap();
        library.attachment_files_step(100).unwrap();
        let (in_junk, place) = path(&library);
        assert!(in_junk.starts_with("Attachments/Junk/") && place == "Junk", "{in_junk}");
        assert!(file_path(&library.root, &in_junk).exists() && !file_path(&library.root, &normal).exists());
        assert_eq!(library.raw_message(id).unwrap(), before);

        // to Trash: nothing moves; back to the Inbox: back where it belongs
        let trash = crate::db::ensure_folder(&library.conn, account, "Deleted Items").unwrap();
        library.move_messages(&[id], junk, trash).unwrap();
        library.attachment_files_step(100).unwrap();
        assert_eq!(path(&library).0, in_junk);
        library.move_messages(&[id], trash, inbox).unwrap();
        library.attachment_files_step(100).unwrap();
        let (back, place) = path(&library);
        assert_eq!((back.as_str(), place.as_str()), (normal.as_str(), ""));
        assert!(!file_path(&library.root, &in_junk).exists());
        assert_eq!(library.raw_message(id).unwrap(), before);
    }

    #[test]
    fn pictures_shown_in_the_message_go_to_their_own_folder_when_chosen() {
        use crate::progress::Silent;
        use crate::{import, ImportOptions};
        let picture: Vec<u8> = (0..3000u32).map(|i| (i * 13 % 251) as u8).collect();
        let b64 = |b: &[u8]| {
            let t = base64::engine::general_purpose::STANDARD.encode(b);
            t.as_bytes().chunks(76).map(|c| std::str::from_utf8(c).unwrap().to_string()).collect::<Vec<_>>().join("\r\n")
        };
        let raw = format!(
            "From: a@example.com\r\nTo: b@example.com\r\nSubject: logo\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"XX\"\r\n\r\n--XX\r\nContent-Type: multipart/related; boundary=\"YY\"\r\n\r\n--YY\r\nContent-Type: text/html\r\n\r\n<p>Hi <img src=\"cid:logo1\"></p>\r\n--YY\r\nContent-Type: image/png; name=\"logo.png\"\r\nContent-ID: <logo1>\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--YY--\r\n--XX\r\nContent-Type: application/pdf; name=\"report.pdf\"\r\nContent-Disposition: attachment; filename=\"report.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}\r\n--XX--\r\n",
            b64(&picture),
            b64(&pdf())
        );
        let found = find_parts(raw.as_bytes(), &Options { on: true, ..Options::default() });
        assert_eq!(found.iter().map(|f| (f.name.as_str(), f.picture)).collect::<Vec<_>>(), vec![("logo.png", true), ("report.pdf", false)]);

        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let file = dir.path().join("1.eml");
        std::fs::write(&file, &raw).unwrap();
        import(&mut library, &[file], &ImportOptions { destination: Some("Inbox".into()), ..Default::default() }, &Silent).unwrap();
        let id: i64 = library.conn.query_row("SELECT id FROM messages", [], |r| r.get(0)).unwrap();
        assert!(library.set_attachment_file_options(&Options { on: true, embedded_folder: "../x".into(), ..Options::default() }).is_err());
        library.set_attachment_file_options(&Options { on: true, embedded_folder: DEFAULT_EMBEDDED_FOLDER.into(), ..Options::default() }).unwrap();
        library.request_attachment_files("out").unwrap();
        for _ in 0..3 {
            library.attachment_files_step(100).unwrap();
        }
        let paths: Vec<String> = library.conn.prepare("SELECT path FROM detached_files ORDER BY path").unwrap().query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        assert_eq!(paths.len(), 2);
        assert!(paths[0].starts_with("Attachments/2") && paths[0].ends_with("/report.pdf"), "{paths:?}");
        assert!(paths[1].starts_with("Embedded/2") && paths[1].ends_with("/logo.png"), "{paths:?}");
        assert_eq!(library.raw_message(id).unwrap(), raw.as_bytes());
        assert!(library.attachment_files_status().unwrap().embedded_example.contains("Embedded"));
    }

    #[test]
    fn base64_written_again_matches() {
        let bytes = pdf();
        let text = encode_lines(&bytes, 76, true, true);
        assert!(text.ends_with(b"\r\n"));
        assert_eq!(base64_region(&[b"x\r\n\r\n".as_slice(), &text, b"--XX"].concat(), 5).unwrap().1, 76);
    }
}
