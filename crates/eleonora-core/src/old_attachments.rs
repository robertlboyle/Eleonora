//! Classic Eudora's attachments: Eleonora kept them as files outside the mailbox (its Attach
//! folder, or wherever it was set to save them; pictures in its `embedded` folder) and left a
//! line in the message: `Attachment Converted: "C:\TEMP\Budget.xls"`, `Embedded Content:
//! image001.jpg: 00000001,…`, and in mail the user sent, `X-Attachments: D:\Docs\a.doc;`.
//!
//! Each such reference is recorded (`old_attachments`), and the files are looked for: at the
//! path written, in the classic folder's own Attach and embedded folders, in folders the user
//! points to (old backup drives), and in other copies of the same message (Microsoft 365's,
//! when the mail was imported there while the files still existed). A file found is stored
//! **in the library** (in the packs, once per content), so it shows as a normal attachment,
//! travels in backups and to any OS, and never needs the old Windows path again. One not
//! found stays listed as missing in its message: nothing is dropped silently. Looking again
//! later only fills what's still missing.

use std::collections::HashMap;
use std::path::PathBuf;

use rusqlite::{OptionalExtension, params};

use crate::error::{Error, Result};
use crate::library::Library;
use crate::pack::Location;
use crate::progress::Progress;

/// One reference to a file in a classic message.
#[derive(Clone, Debug, PartialEq)]
pub struct OldRef {
    /// "attached" (received), "embedded" (a picture in the message), "sent" (attached when sending).
    pub kind: &'static str,
    /// As written in the message (a Windows path, or an embedded picture's name).
    pub path: String,
    /// The file's name.
    pub name: String,
    /// An embedded picture's four numbers from its "Embedded Content:" line, as classic wrote
    /// them (mime.cpp `WriteEmbeddedElements`): the multipart/related part's number, the hash of
    /// its Content-ID, the hash of its Content-Location, the hash of the part's number and its
    /// absolute web address. A hash of nothing is 1.
    pub hashes: Option<[u32; 4]>,
}

/// Classic Eudora's `HashMT` (QCUtils services.cpp: Karp and Rabin's hash, prime 2^31 - 19),
/// over the string's bytes, as its "Embedded Content:" lines carry it.
pub fn classic_hash(text: &str) -> u32 {
    const PRIME: u32 = 2_147_483_629;
    let mut sum: u32 = 0;
    for &byte in text.as_bytes() {
        let mut bit = 0x80u8;
        while bit != 0 {
            sum += sum;
            if sum >= PRIME {
                sum -= PRIME;
            }
            if byte & bit != 0 {
                sum += 1;
            }
            if sum >= PRIME {
                sum -= PRIME;
            }
            bit >>= 1;
        }
    }
    sum.wrapping_add(1)
}

/// The four numbers after an embedded picture's name ("00000001,09197423,00000000,00000000").
fn embedded_hashes(rest: &str) -> Option<[u32; 4]> {
    let (_, ids) = rest.rsplit_once(": ")?;
    let mut out = [0u32; 4];
    let mut parts = ids.trim().split(',');
    for slot in &mut out {
        *slot = u32::from_str_radix(parts.next()?.trim(), 16).ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// The file name in a path written by Windows or the Mac.
fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).trim().to_string()
}

/// `name: 00000001,…` (an embedded picture, stored by name in the `embedded` folder).
fn embedded_name(rest: &str) -> Option<String> {
    let (name, ids) = rest.split_once(": ")?;
    let looks_like_ids = ids.len() >= 8 && ids[..8].chars().all(|c| c.is_ascii_hexdigit());
    (looks_like_ids && !name.contains(['\\', '/'])).then(|| name.trim().to_string())
}

/// The files a classic message refers to, in order.
pub fn references(raw: &[u8]) -> Vec<OldRef> {
    let text = String::from_utf8_lossy(raw);
    let mut out = Vec::new();
    let mut in_headers = true;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if in_headers && line.is_empty() {
            in_headers = false;
            continue;
        }
        if in_headers {
            if let Some(rest) = line.strip_prefix("X-Attachments:") {
                for path in rest.split(';').map(str::trim).filter(|p| !p.is_empty() && p.len() > 2) {
                    out.push(OldRef { kind: "sent", path: path.to_string(), name: file_name(path), hashes: None });
                }
            }
            continue;
        }
        let rest = line.strip_prefix("Attachment Converted:").or_else(|| line.strip_prefix("Embedded Content:"));
        let Some(rest) = rest.map(str::trim) else { continue };
        if rest.is_empty() {
            continue;
        }
        if let Some(quoted) = rest.strip_prefix('"') {
            let path = quoted.split('"').next().unwrap_or("").to_string();
            if !path.is_empty() {
                out.push(OldRef { kind: "attached", name: file_name(&path), path, hashes: None });
            }
        } else if let Some(name) = embedded_name(rest) {
            out.push(OldRef { kind: "embedded", path: name.clone(), name, hashes: embedded_hashes(rest) });
        } else {
            out.push(OldRef { kind: "attached", name: file_name(rest), path: rest.to_string(), hashes: None });
        }
    }
    out.retain(|r| !r.name.is_empty());
    out
}

/// A file type by its name (what the viewer shows; the bytes are what they are).
pub fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "png" => "image/png",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "pdf" => "application/pdf",
        "doc" => "application/msword",
        "xls" => "application/vnd.ms-excel",
        "ppt" => "application/vnd.ms-powerpoint",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "zip" => "application/zip",
        "txt" | "log" => "text/plain",
        "htm" | "html" => "text/html",
        "rtf" => "application/rtf",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        _ => "application/octet-stream",
    }
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct FindReport {
    /// Messages read for references (the first time only).
    pub scanned: u64,
    /// References recorded so far, in all.
    pub references: u64,
    /// Found this time: on disk, in another copy of the message.
    pub found_on_disk: u64,
    pub found_in_copies: u64,
    /// Bytes stored (files already in the library aren't stored again).
    pub stored_bytes: u64,
    /// Still missing after this look.
    pub missing: u64,
    /// Of those, ones with several different files of that name (none taken: can't tell which).
    pub ambiguous: u64,
}

/// Where a classic account's own folder is ("C:\OldMail (personalities: …)" → "C:\OldMail").
fn classic_root(source: &str) -> Option<PathBuf> {
    let path = source.split(" (").next()?.trim();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// Every file under these folders by lowercase name (an old backup drive: one walk).
fn index_folders(folders: &[PathBuf], progress: &dyn Progress) -> HashMap<String, Vec<PathBuf>> {
    let mut by_name: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut dirs: Vec<PathBuf> = folders.to_vec();
    let mut seen = 0u64;
    while let Some(dir) = dirs.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue }; // (unreadable: skipped)
        for entry in entries.flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(t) if t.is_dir() => dirs.push(path),
                Ok(t) if t.is_file() => {
                    by_name.entry(entry.file_name().to_string_lossy().to_lowercase()).or_default().push(path);
                    seen += 1;
                    if seen % 5000 == 0 {
                        progress.report(0, 0, &format!("Looking through the folders: {seen} files so far…"));
                    }
                }
                _ => {}
            }
        }
    }
    by_name
}

impl Library {
    /// Records the file references of every classic message not read yet (a message is read
    /// once: the setting "old-attachments-read-2" is the highest message id done).
    fn read_old_references(&self, progress: &dyn Progress) -> Result<u64> {
        let after: i64 = self.setting("old-attachments-read-2")?.and_then(|v| v.parse().ok()).unwrap_or(0);
        let mut stmt = self.conn.prepare(
            "SELECT DISTINCT m.id, m.pack, m.pack_offset, m.pack_len FROM messages m JOIN locations l ON l.message = m.id JOIN folders f ON f.id = l.folder
             JOIN accounts a ON a.id = f.account
             WHERE m.id > ?1 AND (a.kind IN ('eudora', 'local', 'mbox')
                   -- (classic mail imported into an account already here: a copy from a file, no server's)
                   OR EXISTS (SELECT 1 FROM copies c WHERE c.message = m.id AND c.server_id IS NULL AND c.format = 'mime'))
             ORDER BY m.id",
        )?;
        let rows: Vec<(i64, Location)> = stmt.query_map(params![after], |r| Ok((r.get(0)?, Library::location(r, 1)?)))?.collect::<rusqlite::Result<_>>()?;
        let total = rows.len() as u64;
        let finder = [memchr::memmem::Finder::new(b"Attachment Converted:"), memchr::memmem::Finder::new(b"Embedded Content:"), memchr::memmem::Finder::new(b"X-Attachments:")];
        let mut insert = self.conn.prepare_cached("INSERT OR IGNORE INTO old_attachments (message, part, kind, path, name) VALUES (?1, ?2, ?3, ?4, ?5)")?;
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        let mut done = 0u64;
        let result = (|| -> Result<()> {
            for (id, location) in &rows {
                done += 1;
                if done % 2000 == 0 {
                    progress.report(done, total, &format!("Reading old messages for attachments: {done} of {total}"));
                    if progress.canceled() {
                        return Err(Error::Canceled);
                    }
                }
                let raw = self.packs.read(*location)?.raw;
                if !finder.iter().any(|f| f.find(&raw).is_some()) {
                    continue;
                }
                for (n, r) in references(&raw).into_iter().enumerate() {
                    insert.execute(params![id, format!("eudora:{}", n + 1), r.kind, r.path, r.name])?;
                }
            }
            Ok(())
        })();
        self.conn.execute_batch(if result.is_ok() { "COMMIT" } else { "ROLLBACK" })?;
        result?;
        if let Some((last, _)) = rows.last() {
            self.set_setting("old-attachments-read-2", &last.to_string())?;
        }
        Ok(total)
    }

    /// Stores a file's bytes in the library (once per content) and returns its attachment id.
    fn store_attachment_file(&self, name: &str, bytes: &[u8], stored: &mut u64) -> Result<i64> {
        let hash = blake3::hash(bytes);
        if let Some(id) = self
            .conn
            // (in the packs, or kept as a file: then the next round of the download leaves it there)
            .query_row(
                "SELECT a.id FROM attachments a WHERE a.hash = ?1
                   AND (EXISTS (SELECT 1 FROM attachment_files f WHERE f.attachment = a.id) OR EXISTS (SELECT 1 FROM detached_files d WHERE d.hash = a.hash))",
                params![&hash.as_bytes()[..]],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        {
            return Ok(id);
        }
        self.conn.execute("INSERT OR IGNORE INTO attachments (hash, size, mime) VALUES (?1, ?2, ?3)", params![&hash.as_bytes()[..], bytes.len() as i64, mime_of(name)])?;
        let id: i64 = self.conn.query_row("SELECT id FROM attachments WHERE hash = ?1", params![&hash.as_bytes()[..]], |r| r.get(0))?;
        let meta = serde_json::to_vec(&serde_json::json!({ "attachment": name }))?;
        let record = crate::pack::encode(bytes, *hash.as_bytes(), meta, &self.compression())?;
        let at = self.packs.append(&record)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO attachment_files (attachment, pack, pack_offset, pack_len) VALUES (?1, ?2, ?3, ?4)",
            params![id, at.pack as i64, at.offset as i64, at.len as i64],
        )?;
        *stored += bytes.len() as u64;
        Ok(id)
    }

    /// Reads classic messages for their file references (new ones only), then looks for every
    /// file still missing: at its path, in each classic folder's Attach and embedded folders, in
    /// `folders` (old backup drives…), and in the message's other copies. Needs the library
    /// open for writing.
    pub fn find_old_attachments(&self, folders: &[PathBuf], progress: &dyn Progress) -> Result<FindReport> {
        let mut report = FindReport { scanned: self.read_old_references(progress)?, ..Default::default() };
        // where to look: the classic folders' own, then the user's (the classic folders as they
        // are now: often restored from a backup to another place, so the paths written in
        // messages are read relative to them)
        let mut roots: Vec<PathBuf> = Vec::new();
        let mut stmt = self.conn.prepare("SELECT source FROM accounts WHERE kind = 'eudora' AND source IS NOT NULL")?;
        for source in stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()? {
            if let Some(root) = classic_root(&source).filter(|r| r.is_dir()) {
                roots.push(root);
            }
        }
        let mut places = roots.clone();
        places.extend(folders.iter().cloned());
        let by_name = index_folders(&places, progress);
        // what's missing: (message, part, kind, path, name, the message's date)
        let mut stmt = self.conn.prepare(
            "SELECT o.message, o.part, o.kind, o.path, o.name, m.date FROM old_attachments o JOIN messages m ON m.id = o.message WHERE o.attachment IS NULL ORDER BY o.message",
        )?;
        let missing: Vec<(i64, String, String, String, String, i64)> =
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?.collect::<rusqlite::Result<_>>()?;
        let total = missing.len() as u64;
        let mut stored = 0u64;
        // A wrong attachment is worse than a missing one: the path as written names a folder on
        // a computer long gone (a folder of that name here holds other files), and names like
        // image001.jpg repeat. So a file is taken only when it's certain: the written path read
        // relative to a classic folder or a folder given, or a name exactly one file has (or
        // several with the same content); embedded pictures only from an `embedded` folder.
        let content_of = |paths: &[PathBuf]| -> Option<(Vec<u8>, String)> {
            let mut first: Option<(Vec<u8>, String)> = None;
            for p in paths {
                let bytes = std::fs::read(p).ok()?;
                match &first {
                    None => first = Some((bytes, p.display().to_string())),
                    Some((b, _)) if *b == bytes => {}
                    Some(_) => return None, // different files of that name: can't tell which
                }
            }
            first
        };
        let mut n = 0usize;
        while n < missing.len() {
            // a batch at a time, kept as it goes (stopping keeps what was found so far)
            self.conn.execute_batch("BEGIN IMMEDIATE")?;
            let end = (n + 200).min(missing.len());
            let result = (|| -> Result<()> {
                for (message, part, kind, path, name, _date) in &missing[n..end] {
                    let parts: Vec<&str> = path.split(['\\', '/']).filter(|s| !s.is_empty() && !s.ends_with(':')).collect();
                    let mut found: Option<(Vec<u8>, String)> = None;
                    if kind == "embedded" {
                        let named: Vec<PathBuf> = by_name
                            .get(&name.to_lowercase())
                            .map(|v| v.iter().filter(|p| p.parent().and_then(|d| d.file_name()).is_some_and(|d| d.eq_ignore_ascii_case("embedded"))).cloned().collect())
                            .unwrap_or_default();
                        found = content_of(&named);
                    } else {
                        // the written path under a classic folder or a folder given ("c:\internet\
                        // mail\attach\x.doc" → <folder>\internet\mail\attach\x.doc, then
                        // …\mail\attach\x.doc, then …\attach\x.doc): the deepest that's there
                        'bases: for base in roots.iter().chain(folders.iter()) {
                            for i in 0..parts.len().saturating_sub(1) {
                                let p = parts[i..].iter().fold(base.clone(), |p, s| p.join(s));
                                if p.is_file() {
                                    found = content_of(std::slice::from_ref(&p));
                                    break 'bases;
                                }
                            }
                        }
                        if found.is_none() {
                            let named = by_name.get(&name.to_lowercase()).cloned().unwrap_or_default();
                            found = content_of(&named);
                            if found.is_none() && named.len() > 1 {
                                report.ambiguous += 1;
                            }
                        }
                    }
                    if found.is_some() {
                        report.found_on_disk += 1;
                    } else if kind != "sent" {
                        // another copy of the message (Microsoft 365's): an attachment of that name
                        for raw in self.other_copies(*message)? {
                            let parsed = crate::parse::parse(&raw, Default::default(), 0);
                            if let Some(a) = parsed.attachments.iter().find(|a| a.name.eq_ignore_ascii_case(name)) {
                                if let Some((_, bytes)) = crate::compose::part_bytes(&raw, &a.part) {
                                    found = Some((bytes, "another copy of the message (from a server)".into()));
                                    report.found_in_copies += 1;
                                    break;
                                }
                            }
                        }
                    }
                    if let Some((bytes, from)) = found {
                        let id = self.store_attachment_file(name, &bytes, &mut stored)?;
                        self.conn.execute("UPDATE old_attachments SET attachment = ?3, found = ?4 WHERE message = ?1 AND part = ?2", params![message, part, id, from])?;
                    }
                }
                Ok(())
            })();
            self.packs.flush(true)?; // (the files are on disk before the database points to them)
            self.conn.execute_batch(if result.is_ok() { "COMMIT" } else { "ROLLBACK" })?;
            result?;
            n = end;
            progress.report(n as u64, total, &format!("Looking for old attachments: {} of {} ({} found so far)", n, total, report.found_on_disk + report.found_in_copies));
            if progress.canceled() {
                return Err(Error::Canceled);
            }
        }
        report.stored_bytes = stored;
        report.references = self.conn.query_row("SELECT COUNT(*) FROM old_attachments", [], |r| r.get::<_, i64>(0))? as u64;
        report.missing = self.conn.query_row("SELECT COUNT(*) FROM old_attachments WHERE attachment IS NULL", [], |r| r.get::<_, i64>(0))? as u64;
        Ok(report)
    }

    /// The message's other original copies' bytes (MIME only).
    fn other_copies(&self, message: i64) -> Result<Vec<Vec<u8>>> {
        let mut stmt = self.conn.prepare_cached("SELECT pack, pack_offset, pack_len FROM copies WHERE message = ?1 AND format = 'mime'")?;
        let locations: Vec<Location> = stmt.query_map(params![message], |r| Library::location(r, 0))?.collect::<rusqlite::Result<_>>()?;
        let own: Option<Location> = self
            .conn
            .query_row("SELECT pack, pack_offset, pack_len FROM messages WHERE id = ?1", params![message], |r| Library::location(r, 0))
            .optional()?;
        Ok(locations.into_iter().filter(|l| Some(*l) != own).filter_map(|l| self.packs.read(l).ok().map(|r| r.raw)).collect())
    }

    /// A message's classic file references: (part, name, kind, path written, size if found).
    pub fn old_attachments_of(&self, message: i64) -> Result<Vec<(String, String, String, String, Option<u64>)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT o.part, o.name, o.kind, o.path, a.size FROM old_attachments o LEFT JOIN attachments a ON a.id = o.attachment WHERE o.message = ?1 ORDER BY o.part",
        )?;
        Ok(stmt
            .query_map(params![message], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, Option<i64>>(4)?.map(|s| s as u64))))?
            .collect::<rusqlite::Result<_>>()?)
    }

    /// A found classic file's bytes (part "eudora:N"): (its type, the bytes).
    pub fn old_attachment_bytes(&self, message: i64, part: &str) -> Result<Option<(String, String, Vec<u8>)>> {
        let found: Option<(String, String, i64, Option<i64>, Option<i64>, Option<i64>)> = self
            .conn
            .query_row(
                "SELECT o.name, a.mime, a.id, f.pack, f.pack_offset, f.pack_len FROM old_attachments o JOIN attachments a ON a.id = o.attachment
                 LEFT JOIN attachment_files f ON f.attachment = a.id WHERE o.message = ?1 AND o.part = ?2",
                params![message, part],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?;
        let Some((name, mime, attachment, pack, offset, len)) = found else { return Ok(None) };
        match (pack, offset, len) {
            (Some(pack), Some(offset), Some(len)) => Ok(Some((name, mime, self.packs.read(Location { pack: pack as u32, offset: offset as u64, len: len as u32 })?.raw))),
            // kept as a file (Settings ▸ Data Files ▸ Keep attachments as files)
            _ => Ok(self.classic_file_bytes(attachment)?.map(|bytes| (name, mime, bytes))),
        }
    }

    /// Classic Eudora's files in their places in a message's HTML: the parser leaves a
    /// `classic-attachment` placeholder where each "Attachment Converted:" line was between the
    /// parts of the page (Apple Mail sends pictures and files between HTML parts). A picture
    /// found is shown there; another file as a labeled box with its name and size that opens it,
    /// one not found as a box with the path classic wrote (as classic Eudora, the message names
    /// each file only there: the attachment list leaves them out). Returns the HTML and the
    /// parts shown in it.
    pub fn classic_attachments_in(&self, message: i64, html: String) -> Result<(String, Vec<String>)> {
        use base64::Engine as _;
        const OPEN: &str = "<div class=\"classic-attachment\" data-classic-name=\"";
        let mut files: Vec<(String, String, String, Option<u64>)> =
            self.old_attachments_of(message)?.into_iter().filter(|(_, _, kind, _, _)| kind == "attached").map(|(part, name, _, path, size)| (part, name, path, size)).collect();
        files.sort_by_key(|(p, ..)| p.trim_start_matches("eudora:").parse::<u32>().unwrap_or(u32::MAX));
        let mut used = vec![false; files.len()];
        let unescape = |s: &str| s.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
        let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let size_text = |n: u64| if n >= 1 << 20 { format!("{:.1} MB", n as f64 / 1048576.0) } else { format!("{} KB", n.div_ceil(1024).max(1)) };
        const BOX: &str = "display:inline-block;border:1px solid #c8c8c8;border-radius:6px;padding:4px 10px;margin:6px 0;font:13px system-ui,sans-serif;color:#333;background:#f6f6f6";
        let mut out = String::with_capacity(html.len());
        let mut shown = Vec::new();
        let mut rest = html.as_str();
        while let Some(at) = rest.find(OPEN) {
            out.push_str(&rest[..at]);
            let after = &rest[at + OPEN.len()..];
            let Some(q) = after.find('"') else {
                out.push_str(&rest[at..]);
                rest = "";
                break;
            };
            let Some(end) = after.find("</div>") else {
                out.push_str(&rest[at..]);
                rest = "";
                break;
            };
            let name = unescape(&after[..q]);
            rest = &after[end + "</div>".len()..];
            // the next file of that name not placed yet (names can repeat: image.png twice)
            let pick = files.iter().enumerate().position(|(i, f)| !used[i] && f.1.eq_ignore_ascii_case(&name));
            let Some(i) = pick else {
                out.push_str(&format!("<div class=\"classic-attachment\" style=\"{BOX}\">📎 {}</div>", esc(&name)));
                continue;
            };
            used[i] = true;
            let (part, name, path, size) = &files[i];
            let found = size.is_some().then(|| self.old_attachment_bytes(message, part).ok().flatten()).flatten();
            match found {
                Some((_, mime, bytes)) if mime.to_ascii_lowercase().starts_with("image/") && crate::parse::could_be_picture(&bytes) => {
                    let url = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes));
                    out.push_str(&format!("<div class=\"classic-attachment\"><img src=\"{url}\" alt=\"{}\" style=\"max-width:100%;height:auto\"></div>", esc(name).replace('"', "&quot;")));
                    shown.push(part.clone());
                }
                // a file: a link that opens it, in its place as classic showed it, so the message
                // lists it only there (the window opens `#eleonora-attachment:<part>` links)
                Some((_, _, bytes)) => {
                    out.push_str(&format!(
                        "<a class=\"classic-attachment\" href=\"#eleonora-attachment:{}\" title=\"Open {}\" style=\"{BOX};text-decoration:none;cursor:pointer\">📎 {} · {}</a>",
                        esc(part).replace('"', "&quot;"),
                        esc(name).replace('"', "&quot;"),
                        esc(name),
                        size_text(bytes.len() as u64)
                    ));
                    shown.push(part.clone());
                }
                None => {
                    out.push_str(&format!("<div class=\"classic-attachment\" style=\"{BOX}\">📎 {} (not found: {})</div>", esc(name), esc(path)));
                    shown.push(part.clone());
                }
            }
        }
        out.push_str(rest);
        Ok((out, shown))
    }

    /// The full paths, as classic Eudora wrote them, of the attached files Eleonora hasn't found
    /// (files received, and files the user attached when sending), each once, in the order of the
    /// messages: a list to copy from the computer classic Eudora ran on, into a folder that
    /// Find Old Attachments then looks in. Embedded pictures are left out (classic named them
    /// only by name, in its own Embedded folder). The library's references are read first.
    pub fn missing_old_attachments(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT path FROM old_attachments WHERE attachment IS NULL AND kind IN ('attached', 'sent') ORDER BY message, part")?;
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for path in stmt.query_map([], |r| r.get::<_, String>(0))? {
            let path = path?;
            let path = path.trim().to_string();
            if !path.is_empty() && seen.insert(path.to_lowercase()) {
                out.push(path);
            }
        }
        Ok(out)
    }

    /// Writes `missing_old_attachments` to a text file, one path a line (UTF-8 with a byte-order
    /// mark and Windows line ends, as Windows PowerShell's Get-Content reads it). Returns how
    /// many paths it holds.
    pub fn write_missing_old_attachments(&self, file: &std::path::Path) -> Result<u64> {
        let paths = self.missing_old_attachments()?;
        let mut text = String::from("\u{feff}");
        for p in &paths {
            text.push_str(p);
            text.push_str("\r\n");
        }
        std::fs::write(file, text).map_err(|source| Error::Io { context: format!("writing {}", file.display()), source })?;
        Ok(paths.len() as u64)
    }

    /// Classic Eudora's pictures in a message's HTML: classic kept each picture of a
    /// multipart/related message as a file in its Embedded folder, named by an "Embedded
    /// Content:" line that carries the hash of the part's Content-ID and of its web address
    /// (`classic_hash`). Each `cid:` with no part of its own in the message gets the file whose
    /// Content-ID hash is its own, and an `http(s)` picture address the file whose address hash
    /// is its own (classic showed those from the file too), as `data:` URLs. A `cid:` no file
    /// answers stays as it is: classic didn't keep that picture (Word's file lists, a forwarded
    /// copy's pictures). Lines without the numbers (none seen) fall back to the order the
    /// pictures first appear. Returns the HTML and the parts it showed.
    pub fn classic_pictures_in(&self, message: i64, html: String) -> Result<(String, Vec<String>)> {
        use base64::Engine as _;
        let mut embedded: Vec<String> = self
            .old_attachments_of(message)?
            .into_iter()
            .filter(|(_, _, kind, _, size)| kind == "embedded" && size.is_some())
            .map(|(part, ..)| part)
            .collect();
        if embedded.is_empty() {
            return Ok((html, Vec::new()));
        }
        // (eudora:10 after eudora:9)
        let number = |p: &String| p.trim_start_matches("eudora:").parse::<usize>().unwrap_or(usize::MAX);
        embedded.sort_by_key(number);
        // each part's numbers, from the message's own lines (part eudora:N = the N-th reference)
        let refs = references(&self.raw_message(message)?);
        let hashes_of = |p: &String| number(p).checked_sub(1).and_then(|i| refs.get(i)).filter(|r| r.kind == "embedded").and_then(|r| r.hashes);
        let picture = |part: &String| -> Option<String> {
            let (_, mime, bytes) = self.old_attachment_bytes(message, part).ok().flatten()?;
            (mime.to_ascii_lowercase().starts_with("image/") && crate::parse::could_be_picture(&bytes))
                .then(|| format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes)))
        };
        let cids = cid_references(&html);
        let mut out = html.clone();
        let mut shown = Vec::new();
        if embedded.iter().all(|p| hashes_of(p).is_some()) {
            for cid in &cids {
                let want = classic_hash(cid);
                let Some(part) = embedded.iter().find(|p| hashes_of(p).is_some_and(|h| h[1] == want)) else { continue };
                if let Some(url) = picture(part) {
                    out = out.replace(&format!("cid:{cid}"), &url);
                    if !shown.contains(part) {
                        shown.push(part.clone());
                    }
                }
            }
            for address in web_picture_addresses(&html) {
                let Some(part) = embedded.iter().find(|p| hashes_of(p).is_some_and(|h| h[3] != 0 && h[3] == classic_hash(&format!("{}{address}", h[0])))) else { continue };
                if let Some(url) = picture(part) {
                    out = replace_picture_address(&out, &address, &url);
                    if !shown.contains(part) {
                        shown.push(part.clone());
                    }
                }
            }
        } else {
            for (cid, part) in cids.iter().zip(&embedded) {
                if let Some(url) = picture(part) {
                    out = out.replace(&format!("cid:{cid}"), &url);
                    shown.push(part.clone());
                }
            }
        }
        Ok((out, shown))
    }
}

/// The `http(s)` addresses a page's pictures load from (`src=`), each once.
fn web_picture_addresses(html: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(found) = lower[at..].find("src") {
        let mut i = at + found + 3;
        at = i;
        let bytes = html.as_bytes();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes.get(i) != Some(&b'=') {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let quote = match bytes.get(i) {
            Some(&q) if q == b'"' || q == b'\'' => {
                i += 1;
                Some(q as char)
            }
            _ => None,
        };
        let end = html[i..].find(|c: char| Some(c) == quote || (quote.is_none() && (c.is_whitespace() || c == '>'))).map(|e| i + e).unwrap_or(html.len());
        let address = &html[i..end];
        if (lower[i..end].starts_with("http://") || lower[i..end].starts_with("https://")) && !out.iter().any(|a| a == address) {
            out.push(address.to_string());
        }
        at = end.max(at);
    }
    out
}

/// `address` replaced by `url` wherever it's a picture's `src`, never in a link.
fn replace_picture_address(html: &str, address: &str, url: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(found) = rest.find(address) {
        let before = rest[..found].trim_end_matches(['"', '\'']).trim_end();
        let is_src = before.strip_suffix('=').map(|b| b.trim_end().to_ascii_lowercase().ends_with("src")).unwrap_or(false);
        out.push_str(&rest[..found]);
        out.push_str(if is_src { url } else { address });
        rest = &rest[found + address.len()..];
    }
    out.push_str(rest);
    out
}

/// The `cid:` addresses an HTML page names, each once, in the order they first appear.
fn cid_references(html: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(found) = lower[at..].find("cid:") {
        let start = at + found + 4;
        let end = html[start..].find(|c: char| c == '"' || c == '\'' || c == ')' || c == '>' || c.is_whitespace()).map(|e| start + e).unwrap_or(html.len());
        let cid = &html[start..end];
        if !cid.is_empty() && !out.iter().any(|c| c == cid) {
            out.push(cid.to_string());
        }
        at = end.max(start);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_pictures_are_named_in_order() {
        let html = r#"<img src="cid:5.1@pop.0" alt="a.jpg"> and <img src='cid:5.1@pop.1'> again <img src="cid:5.1@pop.0">"#;
        assert_eq!(cid_references(html), vec!["5.1@pop.0", "5.1@pop.1"]);
    }

    /// Classic's hash, checked against "Embedded Content:" lines classic wrote (the strings retyped):
    /// a Content-ID, and a picture's part number with its web address.
    #[test]
    fn classic_hashes_match_what_classic_wrote() {
        assert_eq!(classic_hash(""), 1);
        assert_eq!(classic_hash("000501c565b1$3278c700$6401a8c0@pc-example"), 0x467558f2);
        assert_eq!(classic_hash("000601c565b1$327b3800$6401a8c0@pc-example"), 0x3bf3ebb7);
        assert_eq!(classic_hash("1http://www.example.com/cards/logo15.jpg"), 0x6a9f3a2f);
        // an Outlook reply whose pictures classic listed in another order than the page uses them
        for (cid, want) in [
            ("image006.png@01DD6D5C.20FB45A0", 0x6e273ac6),
            ("image007.png@01DD6D5C.20FB45A0", 0x7687ee3c),
            ("image004.png@01DD6D5D.425FBEA0", 0x37c4f285),
            ("image001.png@01DD6D5A.7AFF5160", 0x05ba6736),
            ("image002.png@01DD6D5A.7AFF5160", 0x0e1b1aac),
            ("image003.png@01DD6D5A.7AFF5160", 0x167bce22),
        ] {
            assert_eq!(classic_hash(cid), want, "{cid}");
        }
        let refs = references(b"From: a@b\r\n\r\nHi\r\nEmbedded Content: 550-32.gif: 00000001,2638eb6f,00000000,00000000\r\n");
        assert_eq!(refs[0].hashes, Some([1, 0x2638eb6f, 0, 0]));
    }

    #[test]
    fn web_picture_addresses_are_replaced_only_in_pictures() {
        let html = r#"<a href="http://x.com/a.jpg"><IMG height=1
      src="http://x.com/a.jpg" width=2></a><img src=http://x.com/b.gif>"#;
        assert_eq!(web_picture_addresses(html), vec!["http://x.com/a.jpg", "http://x.com/b.gif"]);
        let out = replace_picture_address(html, "http://x.com/a.jpg", "data:image/jpeg;base64,AA");
        assert!(out.starts_with(r#"<a href="http://x.com/a.jpg"><IMG height=1"#), "{out}");
        assert!(out.contains(r#"src="data:image/jpeg;base64,AA""#), "{out}");
    }

    #[test]
    fn every_kind_of_classic_reference_is_read() {
        let raw = b"From: a@b\r\nX-Attachments: D:\\Docs\\Plan.doc; C:\\x\\Sheet.xls;\r\nSubject: s\r\n\r\nHi\r\nAttachment Converted: \"C:\\TEMP\\Budget 2001.xls\"\r\nAttachment Converted: c:\\eudora\\attach\\OLD.TXT\r\nEmbedded Content: image001.jpg: 00000001,09197423,00000000,00000000\r\nAttachment Converted: 1a3aaf3.jpg: 00000001,0691440c,00000000,00000000\r\n";
        let refs = references(raw);
        let got: Vec<(&str, &str)> = refs.iter().map(|r| (r.kind, r.name.as_str())).collect();
        assert_eq!(
            got,
            vec![("sent", "Plan.doc"), ("sent", "Sheet.xls"), ("attached", "Budget 2001.xls"), ("attached", "OLD.TXT"), ("embedded", "image001.jpg"), ("embedded", "1a3aaf3.jpg")]
        );
        assert_eq!(refs[2].path, "C:\\TEMP\\Budget 2001.xls");
        // an empty X-Attachments, or a bare drive letter, is nothing
        assert!(references(b"X-Attachments: A:\r\nX-Attachments: \r\n\r\nbody").is_empty());
    }

    /// Apple Mail's reply with pictures and a file between its HTML parts, as classic Eudora
    /// stored it: every picture shown in its place.
    #[test]
    fn every_picture_between_html_parts_is_shown() {
        use crate::library::Access;
        use crate::progress::Silent;
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("mail");
        std::fs::create_dir_all(old.join("attach")).unwrap();
        // a real (tiny) PNG each, different bytes
        let png = |n: u8| -> Vec<u8> {
            let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89".to_vec();
            v.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82, n]);
            v
        };
        for (name, n) in [("PastedGraphic-1169.png", 1), ("PastedGraphic-1170.png", 2), ("PastedGraphic-265.png", 3)] {
            std::fs::write(old.join("attach").join(name), png(n)).unwrap();
        }
        std::fs::write(old.join("attach").join("A+B=C_Package3.zip"), b"PK\x03\x04zip").unwrap();
        let page = |inner: &str| format!("<x-html>\r\n<html aria-label=\"message body\"><head><meta http-equiv=\"content-type\" content=\"text/html; charset=us-ascii\"></head><body style=\"overflow-wrap: break-word;\">{inner}</body></html>\r\n</x-html>\r\n");
        let conv = |name: &str| format!("Attachment Converted: \"c:\\users\\x\\mail\\attach\\{name}\"\r\n");
        let body = [
            "and I still get that message after:\r\n\r\nHere's a package:\r\n\r\n".to_string(),
            page("and I still get that message after:<div></div>"),
            conv("PastedGraphic-1169.png"),
            page("<div>and still after changing all to BulSt</div><div>Here's a package:</div>"),
            conv("A+B=C_Package3.zip"),
            page("<div><blockquote type=\"cite\"><div>On Aug 14, 2026, at 17:17, someone wrote:</div></blockquote></div>"),
            conv("PastedGraphic-1170.png"),
            page("<div><blockquote type=\"cite\"><div><br></div></blockquote></div>"),
            conv("PastedGraphic-265.png"),
            page("<div>The things you do for others remain as your legacy.</div>"),
        ]
        .concat();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let file = src.join("1.eml");
        std::fs::write(&file, format!("From: a@b.com\r\nSubject: Re: A+B=AB\r\nMessage-ID: <1@b>\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=\"us-ascii\"\r\n\r\n{body}")).unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        crate::import(&mut library, &[file], &crate::ImportOptions::default(), &Silent).unwrap();
        library.conn.execute("UPDATE accounts SET kind = 'eudora', source = ?1", [format!("{} (personalities: x@y)", old.display())]).unwrap();
        let r = library.find_old_attachments(&[], &Silent).unwrap();
        assert_eq!((r.references, r.found_on_disk, r.missing), (4, 4, 0), "{r:?}");
        let id: i64 = library.conn.query_row("SELECT id FROM messages", [], |r| r.get(0)).unwrap();
        let view = library.message_view(id).unwrap();
        let html = view.html.unwrap();
        assert_eq!(html.matches("<img src=\"data:image/png").count(), 3, "{html}");
        assert!(html.contains("A+B=C_Package3.zip"), "{html}");
        assert!(view.attachments.iter().all(|a| a.inline), "only in the message: {:?}", view.attachments.iter().map(|a| (&a.name, a.inline)).collect::<Vec<_>>());
    }

    /// Classic's Embedded files listed in another order than the pictures appear, one picture
    /// loaded from a web address classic kept, and one cid classic never kept: each file goes
    /// where its hash says, the unkept cid gets nothing.
    #[test]
    fn classic_pictures_go_where_their_hashes_say() {
        use crate::library::Access;
        use crate::progress::Silent;
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("mail");
        std::fs::create_dir_all(old.join("Embedded")).unwrap();
        let png = |n: u8| -> Vec<u8> {
            let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89".to_vec();
            v.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82, n]);
            v
        };
        for (name, n) in [("web.png", 1), ("second.png", 2), ("first.png", 3)] {
            std::fs::write(old.join("Embedded").join(name), png(n)).unwrap();
        }
        let (a, b, web) = ("first@x", "second@x", "http://x.com/logo.png");
        let line = |name: &str, cid: u32, url: u32| format!("Embedded Content: {name}: 00000001,{cid:08x},00000000,{url:08x}\r\n");
        let body = format!(
            "<x-html><html><body><img src=\"{web}\"> <img src=\"cid:{a}\"> <img src=\"cid:lost@x\"> <img src=\"cid:{b}\"></body></html></x-html>\r\n{}{}{}",
            line("web.png", 1, classic_hash(&format!("1{web}"))),
            line("second.png", classic_hash(b), 0),
            line("first.png", classic_hash(a), 0),
        );
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let file = src.join("1.eml");
        std::fs::write(&file, format!("From: a@b.com\r\nSubject: pictures\r\nMessage-ID: <1@b>\r\nMIME-Version: 1.0\r\nContent-Type: text/html\r\n\r\n{body}")).unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        crate::import(&mut library, &[file], &crate::ImportOptions::default(), &Silent).unwrap();
        library.conn.execute("UPDATE accounts SET kind = 'eudora', source = ?1", [format!("{} (personalities: x@y)", old.display())]).unwrap();
        let r = library.find_old_attachments(&[], &Silent).unwrap();
        assert_eq!(r.missing, 0, "{r:?}");
        let id: i64 = library.conn.query_row("SELECT id FROM messages", [], |r| r.get(0)).unwrap();
        let html = library.message_view(id).unwrap().html.unwrap();
        use base64::Engine as _;
        let at = |n: u8| html.find(&base64::engine::general_purpose::STANDARD.encode(png(n))).unwrap_or(usize::MAX);
        assert!(at(1) < at(3) && at(3) < at(2) && at(2) != usize::MAX, "{html}");
        assert!(html.contains("cid:lost@x"), "{html}");
        assert!(!html.contains(web), "{html}");
    }

    #[test]
    fn files_are_found_stored_once_and_the_rest_stay_missing() {
        use crate::library::Access;
        use crate::progress::Silent;
        let dir = tempfile::tempdir().unwrap();
        // an old Eudora folder with one file kept, and a "backup drive" with another
        let old = dir.path().join("mail");
        std::fs::create_dir_all(old.join("Attach")).unwrap();
        std::fs::write(old.join("Attach").join("Kept.pdf"), b"%PDF kept").unwrap();
        let drive = dir.path().join("backup drive").join("TEMP");
        std::fs::create_dir_all(&drive).unwrap();
        std::fs::write(drive.join("Budget.xls"), b"budget bytes").unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        let mail = |n: u32, body: &str| {
            let p = src.join(format!("{n}.eml"));
            std::fs::write(&p, format!("From: a@b.com\r\nSubject: m{n}\r\nMessage-ID: <{n}@b>\r\n\r\n{body}\r\n")).unwrap();
            p
        };
        let files = vec![
            mail(1, "Attachment Converted: \"C:\\TEMP\\Budget.xls\""),
            mail(2, "Attachment Converted: \"c:\\eudora\\attach\\Kept.pdf\"\r\nAttachment Converted: \"C:\\TEMP\\Lost.doc\""),
            mail(3, "Attachment Converted: \"C:\\TEMP\\Budget.xls\""),
        ];
        crate::import(&mut library, &files, &crate::ImportOptions::default(), &Silent).unwrap();
        library.conn.execute("UPDATE accounts SET kind = 'eudora', source = ?1", [format!("{} (personalities: x@y)", old.display())]).unwrap();

        // first look: only the classic folder's own Attach
        let r = library.find_old_attachments(&[], &Silent).unwrap();
        assert_eq!((r.scanned, r.references, r.found_on_disk, r.missing), (3, 4, 1, 3), "{r:?}");
        // the backup drive: Budget.xls found for both messages, stored once
        let r = library.find_old_attachments(&[dir.path().join("backup drive")], &Silent).unwrap();
        assert_eq!((r.scanned, r.found_on_disk, r.missing), (0, 2, 1), "{r:?}");
        assert_eq!(r.stored_bytes, b"budget bytes".len() as u64, "the same file twice is kept once");
        let m1: i64 = library.conn.query_row("SELECT id FROM messages WHERE subject = 'm1'", [], |r| r.get(0)).unwrap();
        let (name, mime, bytes) = library.old_attachment_bytes(m1, "eudora:1").unwrap().unwrap();
        assert_eq!((name.as_str(), mime.as_str(), bytes.as_slice()), ("Budget.xls", "application/vnd.ms-excel", &b"budget bytes"[..]));
        let m2: i64 = library.conn.query_row("SELECT id FROM messages WHERE subject = 'm2'", [], |r| r.get(0)).unwrap();
        let listed = library.old_attachments_of(m2).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[1].4, None, "Lost.doc stays listed as missing");
        // the list of what's still missing, to copy from the old computer
        assert_eq!(library.missing_old_attachments().unwrap(), vec!["C:\\TEMP\\Lost.doc".to_string()]);
        let list = dir.path().join("missing.txt");
        assert_eq!(library.write_missing_old_attachments(&list).unwrap(), 1);
        assert_eq!(std::fs::read_to_string(&list).unwrap(), "\u{feff}C:\\TEMP\\Lost.doc\r\n");
        // each file in its place in the page: found = its name and size, missing = its path
        let page = "<p>a</p><div class=\"classic-attachment\" data-classic-name=\"Kept.pdf\">x</div><p>b</p><div class=\"classic-attachment\" data-classic-name=\"Lost.doc\">y</div><p>c</p>".to_string();
        let (shown, placed) = library.classic_attachments_in(m2, page).unwrap();
        // both named only in the message (the attachment list leaves them out), the kept one a
        // link that opens it
        assert_eq!(placed.len(), 2, "{placed:?}");
        assert!(shown.contains("href=\"#eleonora-attachment:eudora:"), "{shown}");
        let (k, l) = (shown.find("📎 Kept.pdf · 1 KB").expect(&shown), shown.find("📎 Lost.doc (not found: C:\\TEMP\\Lost.doc)").expect(&shown));
        assert!(shown.find("<p>a</p>").unwrap() < k && k < shown.find("<p>b</p>").unwrap() && shown.find("<p>b</p>").unwrap() < l && l < shown.find("<p>c</p>").unwrap(), "{shown}");
        // two different files of one name: neither is taken; the same file twice: taken
        let other = dir.path().join("other drive");
        for (sub, bytes) in [("a", &b"one"[..]), ("b", &b"two"[..])] {
            std::fs::create_dir_all(other.join(sub)).unwrap();
            std::fs::write(other.join(sub).join("Lost.doc"), bytes).unwrap();
        }
        let r = library.find_old_attachments(&[other.clone()], &Silent).unwrap();
        assert_eq!((r.found_on_disk, r.ambiguous, r.missing), (0, 1, 1), "{r:?}");
        std::fs::write(other.join("b").join("Lost.doc"), b"one").unwrap();
        let r = library.find_old_attachments(&[other], &Silent).unwrap();
        assert_eq!((r.found_on_disk, r.missing), (1, 0), "{r:?}");
        // the library still checks out (the files are records the database points to)
        let v = crate::verify::verify(&library, &Silent).unwrap();
        assert_eq!(v.unreferenced, 0, "{v:?}");

        // Keep attachments as files: classic's attachments go out into the folder too, each
        // content once, and are read from there
        let in_packs = |l: &Library| -> i64 { l.conn.query_row("SELECT COUNT(*) FROM attachment_files", [], |r| r.get(0)).unwrap() };
        assert_eq!(in_packs(&library), 3, "Budget.xls, Kept.pdf, Lost.doc");
        let options = crate::detach::Options { on: true, folder: "Attach".into(), ..Default::default() };
        library.set_attachment_file_options(&options).unwrap();
        library.attachment_files_step(100).unwrap();
        assert_eq!(in_packs(&library), 0, "every one moved out");
        let kept = library.root.join("Attach").join("Budget.xls");
        assert_eq!(std::fs::read(&kept).unwrap(), b"budget bytes");
        let (_, _, bytes) = library.old_attachment_bytes(m1, "eudora:1").unwrap().unwrap();
        assert_eq!(bytes, b"budget bytes", "read from the file");
        let m3: i64 = library.conn.query_row("SELECT id FROM messages WHERE subject = 'm3'", [], |r| r.get(0)).unwrap();
        assert_eq!(library.old_attachment_bytes(m3, "eudora:1").unwrap().unwrap().2, b"budget bytes", "the same file for both");
        let files: i64 = library.conn.query_row("SELECT COUNT(*) FROM detached_files", [], |r| r.get(0)).unwrap();
        assert_eq!(files, 3);
        // found again by a later import: not stored in the packs a second time
        let r = library.find_old_attachments(&[dir.path().join("backup drive")], &Silent).unwrap();
        assert_eq!(r.stored_bytes, 0, "{r:?}");
        // a changed file is said, never passed off as the attachment
        let mut writable = std::fs::metadata(&kept).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        writable.set_readonly(false);
        std::fs::set_permissions(&kept, writable).unwrap();
        std::fs::write(&kept, b"budget BYTES").unwrap();
        assert!(matches!(library.old_attachment_bytes(m1, "eudora:1"), Err(crate::Error::AttachmentFile { .. })));
        std::fs::write(&kept, b"budget bytes").unwrap();
        // Put Attachments Back: into the packs again, and not moved out by the next round
        library.request_attachment_files("back").unwrap();
        for _ in 0..5 {
            library.attachment_files_step(100).unwrap();
        }
        assert_eq!(in_packs(&library), 3, "all back in the packs");
        assert_eq!(library.old_attachment_bytes(m1, "eudora:1").unwrap().unwrap().2, b"budget bytes");
        // Move Out again
        library.request_attachment_files("out").unwrap();
        library.attachment_files_step(100).unwrap();
        assert_eq!(in_packs(&library), 0);
    }
}
