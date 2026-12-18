//! Find Attachments (Pandora's): every file attached to mail in the library,
//! by name or kind, newest first, each with the message it came with, so it can be opened,
//! saved, or its message shown, without searching messages first. Pictures shown inside a
//! message (logos, signatures) are left out unless asked for. Mail only in the Trash and
//! messages left out of search are left out as searches leave them out.

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::library::Library;

/// What to look for.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Query {
    /// Words in the file's name (each must be there; empty = any name).
    pub name: String,
    /// A kind from `aqs::FILE_KINDS` ("document", "image"…) or an extension ("pdf").
    pub kind: String,
    /// Only files from mail since / before these days (unix seconds; 0 = any).
    pub since: i64,
    pub before: i64,
    /// Only files at least this many bytes.
    pub min_size: i64,
    /// Pictures shown inside messages too.
    pub inline: bool,
    /// At most this many (0 = 500).
    pub limit: usize,
}

/// One file found.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Found {
    pub message: i64,
    pub part: String,
    pub name: String,
    pub size: i64,
    pub mime: String,
    pub date: i64,
    pub from: String,
    pub subject: String,
}

/// The extensions a kind (or an extension itself) stands for.
pub fn extensions(kind: &str) -> Vec<String> {
    let k = kind.trim().trim_start_matches('.').to_lowercase();
    if k.is_empty() {
        return Vec::new();
    }
    crate::aqs::FILE_KINDS.iter().find(|(name, _)| *name == k).map(|(_, exts)| exts.iter().map(|e| e.to_string()).collect()).unwrap_or_else(|| vec![k])
}

impl Library {
    pub fn find_attachments(&self, q: &Query) -> Result<Vec<Found>> {
        let limit = if q.limit == 0 { 500 } else { q.limit.min(10_000) };
        let words: Vec<String> = q.name.split_whitespace().map(|w| w.to_lowercase()).collect();
        let exts = extensions(&q.kind);
        let trash = self.trash_folder_ids()?;
        let mut stmt = self.conn.prepare(
            "SELECT r.message, r.part, r.name, a.size, a.mime, m.date, m.from_display, m.subject
             FROM attachment_refs r JOIN attachments a ON a.id = r.attachment JOIN messages m ON m.id = r.message
             WHERE (?1 = 0 OR m.date >= ?1) AND (?2 = 0 OR m.date < ?2) AND a.size >= ?3
             ORDER BY m.date DESC, r.message DESC",
        )?;
        let mut rows = stmt.query(params![q.since, q.before, q.min_size])?;
        let mut out = Vec::new();
        let mut in_trash_only = self.conn.prepare_cached("SELECT COUNT(*) = 0 FROM locations WHERE message = ?1 AND folder NOT IN (SELECT value FROM json_each(?2))")?;
        let trash_json = serde_json::to_string(&trash)?;
        while let Some(r) = rows.next()? {
            let name: String = r.get(2)?;
            let lower = name.to_lowercase();
            if !words.iter().all(|w| lower.contains(w.as_str())) {
                continue;
            }
            if !exts.is_empty() && !exts.iter().any(|e| lower.ends_with(&format!(".{e}"))) {
                continue;
            }
            let mime: String = r.get(4)?;
            let message: i64 = r.get(0)?;
            let part: String = r.get(1)?;
            if !q.inline && mime.starts_with("image/") && self.attachment_is_inline(message, &part)? {
                continue;
            }
            let only_trash: bool = in_trash_only.query_row(params![message, trash_json], |r| r.get(0))?;
            if only_trash {
                continue;
            }
            out.push(Found { message, part, name, size: r.get(3)?, mime, date: r.get(5)?, from: r.get(6)?, subject: r.get(7)? });
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    /// Every Trash folder's id (Deleted Items, Trash, … and what's inside them).
    fn trash_folder_ids(&self) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare("SELECT id, path FROM folders")?;
        let rows: Vec<(i64, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(rows
            .into_iter()
            .filter(|(_, path)| {
                let top = crate::library::shown_path(path).split('/').next().unwrap_or("").to_lowercase();
                matches!(top.as_str(), "trash" | "deleted items" | "deleted messages" | "bin")
            })
            .map(|(id, _)| id)
            .collect())
    }

    /// A picture the message's HTML shows (its Content-ID used there): not counted as a file.
    fn attachment_is_inline(&self, message: i64, part: &str) -> Result<bool> {
        // (the count of real attachments leaves these out: when the message has none, every
        // picture in it is shown inside it)
        // (a message with real attachments too: its pictures are listed, since which ones its
        // HTML shows isn't kept)
        let _ = part;
        let count: i64 = self.conn.query_row("SELECT attachment_count FROM messages WHERE id = ?1", params![message], |r| r.get(0))?;
        Ok(count == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::Access;
    use crate::{ImportOptions, Silent, import};

    #[test]
    fn attachments_are_found_by_name_and_kind() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let mail = |n: u32, file: &str, mime: &str| {
            let p = dir.path().join(format!("{n}.eml"));
            let text = format!(
                "From: Ann <ann@a.com>\r\nTo: me@x.com\r\nSubject: Files {n}\r\nDate: Mon, 0{n} Jan 2024 10:00:00 +0000\r\nMessage-ID: <{n}@a>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nHi\r\n--b\r\nContent-Type: {mime}; name={file}\r\nContent-Disposition: attachment; filename={file}\r\nContent-Transfer-Encoding: base64\r\n\r\nSGVsbG8gd29ybGQ{n}\r\n--b--\r\n"
            );
            std::fs::write(&p, text).unwrap();
            p
        };
        let files = vec![mail(1, "Invoice 2024.pdf", "application/pdf"), mail(2, "photo.jpg", "image/jpeg"), mail(3, "budget.xlsx", "application/vnd.ms-excel")];
        import(&mut library, &files, &ImportOptions { destination: Some("Inbox".into()), ..Default::default() }, &Silent).unwrap();
        let names = |q: Query| library.find_attachments(&q).unwrap().into_iter().map(|f| f.name).collect::<Vec<_>>();
        assert_eq!(names(Query::default()), ["budget.xlsx", "photo.jpg", "Invoice 2024.pdf"], "newest first");
        assert_eq!(names(Query { name: "invoice".into(), ..Default::default() }), ["Invoice 2024.pdf"]);
        assert_eq!(names(Query { kind: "image".into(), ..Default::default() }), ["photo.jpg"]);
        assert_eq!(names(Query { kind: "xlsx".into(), ..Default::default() }), ["budget.xlsx"]);
        let found = library.find_attachments(&Query { kind: "document".into(), ..Default::default() }).unwrap();
        assert_eq!(found[0].subject, "Files 1");
    }
}
