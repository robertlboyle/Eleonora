//! Editing a received message (Pandora's): its text changed, attachments taken
//! out or added, as classic Eudora allowed. The original stays byte for byte: the edited
//! message is stored as another copy (format "edited") and shown, searched, and exported in its
//! place, while "Show the Original" puts the original back in front (the edited copy is kept).
//! The window can't write the message store (the download is its only writer), so an edit is
//! left in `spool/edited` and the download's writer files it within seconds. Nothing changes on
//! the mail server.

use std::path::PathBuf;

use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::compose::NewAttachment;
use crate::error::{Error, IoContext, Result};
use crate::fts::{Part, bytes_part, disposition, multipart, text_part};
use crate::library::{Library, now};

pub const SPOOL: &str = "spool/edited";

/// What the user made of a message.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Edit {
    /// The text as edited (HTML) and as plain text.
    pub html: String,
    pub text: String,
    /// The message's attachments (their part numbers) to keep.
    pub keep: Vec<String>,
    /// Files to add.
    pub add: Vec<NewAttachment>,
}

/// The original's header block without its MIME structure lines (they're the new message's).
fn header_block(raw: &[u8]) -> String {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 2).or_else(|| raw.windows(2).position(|w| w == b"\n\n").map(|i| i + 1)).unwrap_or(raw.len());
    let head = String::from_utf8_lossy(&raw[..end]).replace("\r\n", "\n");
    let mut out = String::new();
    let mut skipping = false;
    for line in head.lines() {
        if line.starts_with([' ', '\t']) {
            if !skipping {
                out.push_str(line);
                out.push_str("\r\n");
            }
            continue;
        }
        let name = line.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
        skipping = matches!(name.as_str(), "content-type" | "content-transfer-encoding" | "mime-version" | "x-eleonora-edited");
        if !skipping && !line.is_empty() {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    out
}

/// The edited message: the original's headers, the new text, the attachments kept and added.
pub fn edited_mime(raw: &[u8], names: &[(String, String)], edit: &Edit) -> Result<Vec<u8>> {
    use base64::Engine as _;
    let mut counter = 0u32;
    let text = multipart("alternative", vec![text_part("text/plain", &edit.text), text_part("text/html", &edit.html)], &mut counter);
    let mut parts: Vec<Part> = vec![text];
    for part in &edit.keep {
        let Some((mime, bytes)) = crate::compose::part_bytes(raw, part) else { continue };
        let name = names.iter().find(|(p, _)| p == part).map(|(_, n)| n.as_str());
        parts.push(bytes_part(&mime, None, &bytes, Some(vec![disposition("attachment", name)])));
    }
    for a in &edit.add {
        let bytes = base64::engine::general_purpose::STANDARD.decode(a.data.as_bytes()).map_err(|e| Error::Other(format!("{} couldn't be read: {e}", a.name)))?;
        let mime = if a.mime.contains('/') { a.mime.as_str() } else { "application/octet-stream" };
        parts.push(bytes_part(mime, None, &bytes, Some(vec![disposition("attachment", Some(&a.name))])));
    }
    let body = if parts.len() == 1 { parts.pop().unwrap() } else { multipart("mixed", parts, &mut counter) };
    let mut out = header_block(raw);
    out.push_str("MIME-Version: 1.0\r\n");
    out.push_str(&format!("X-Eleonora-Edited: {}\r\n", chrono::Utc::now().to_rfc2822()));
    for h in &body.headers {
        out.push_str(h);
        out.push_str("\r\n");
    }
    out.push_str("\r\n");
    out.push_str(&body.body);
    Ok(out.into_bytes())
}

impl Library {
    /// Saves an edit of message `id` (filed by the download within seconds).
    pub fn edit_message(&self, id: i64, edit: &Edit) -> Result<()> {
        let raw = self.raw_message(id)?;
        let names: Vec<(String, String)> = {
            let mut stmt = self.conn.prepare("SELECT part, name FROM attachment_refs WHERE message = ?1")?;
            stmt.query_map(params![id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?
        };
        let bytes = edited_mime(&raw, &names, edit)?;
        self.spool_edit(id, &format!("{}.eml", now()), &bytes)
    }

    /// Puts the original back in front of an edited message (the edit is kept as a copy).
    pub fn show_original(&self, id: i64) -> Result<()> {
        self.spool_edit(id, "original", b"")
    }

    /// Whether message `id` is shown from an edit (its current bytes are an "edited" copy).
    pub fn message_edited(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM copies c JOIN messages m ON m.id = c.message AND m.content_hash = c.content_hash WHERE m.id = ?1 AND c.format = 'edited')",
                params![id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    fn spool_edit(&self, id: i64, what: &str, bytes: &[u8]) -> Result<()> {
        let dir: PathBuf = self.root.join(SPOOL);
        std::fs::create_dir_all(&dir).context(|| format!("making {}", dir.display()))?;
        let name = format!("{id}-{what}");
        let part = dir.join(format!("{name}.part"));
        std::fs::write(&part, bytes).context(|| format!("writing {}", part.display()))?;
        std::fs::rename(&part, dir.join(&name)).context(|| format!("saving {name}"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_keeps_the_headers_and_chosen_attachments() {
        let raw = b"From: Ann <ann@a.com>\r\nTo: me@x.com\r\nSubject: Report\r\nMessage-ID: <1@a>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nOld text\r\n--b\r\nContent-Type: application/pdf; name=a.pdf\r\nContent-Disposition: attachment; filename=a.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERg==\r\n--b\r\nContent-Type: text/plain; name=b.txt\r\nContent-Disposition: attachment; filename=b.txt\r\n\r\nhello\r\n--b--\r\n";
        let parsed = crate::parse::parse(raw, Default::default(), 0);
        let names: Vec<(String, String)> = parsed.attachments.iter().map(|a| (a.part.clone(), a.name.clone())).collect();
        let pdf = names.iter().find(|(_, n)| n == "a.pdf").unwrap().0.clone();
        let edit = Edit { html: "<p>New text</p>".into(), text: "New text".into(), keep: vec![pdf], add: vec![NewAttachment { name: "c.txt".into(), mime: "text/plain".into(), data: "aGk=".into() }] };
        let out = edited_mime(raw, &names, &edit).unwrap();
        let shown = crate::parse::parse(&out, Default::default(), 0);
        assert_eq!(shown.subject, "Report");
        assert!(shown.body_text.contains("New text") && !shown.body_text.contains("Old text"));
        let kept: Vec<&str> = shown.attachments.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(kept, ["a.pdf", "c.txt"], "b.txt taken out, c.txt added");
        assert!(String::from_utf8_lossy(&out).contains("X-Eleonora-Edited:"));
    }
}
