//! Stationery (Pandora's and classic Eudora's): messages kept to start from, a
//! subject and formatted text with fill-ins the message window puts in when one is chosen:
//! {to-name}, {to-first}, {my-name}, {date}, {time}, {subject}, {original-sender}. Kept in the
//! settings item `stationery` (synced). Classic Eudora's Stationery folder (.sta files, each a
//! message: a few header lines, then the text, `<x-html>` for formatted text) comes in too.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Result;
use crate::library::Library;

const SETTING: &str = "stationery";

/// One piece of stationery.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Stationery {
    pub name: String,
    pub subject: String,
    /// The text, as HTML (fill-ins as written: "{to-first}").
    pub html: String,
}

impl Library {
    pub fn stationery(&self) -> Result<Vec<Stationery>> {
        Ok(self.setting(SETTING)?.and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default())
    }

    /// Replaces the list (names kept once: a later one with the same name wins).
    pub fn set_stationery(&self, list: &[Stationery]) -> Result<()> {
        let mut out: Vec<Stationery> = Vec::new();
        for s in list {
            let name = s.name.trim();
            if name.is_empty() {
                continue;
            }
            out.retain(|o| !o.name.eq_ignore_ascii_case(name));
            out.push(Stationery { name: name.to_string(), ..s.clone() });
        }
        self.set_setting(SETTING, &serde_json::to_string(&out)?)
    }

    /// Brings in classic Eudora's stationery from its folder (`dir`: the folder holding
    /// eudora.ini, or the Stationery folder itself); a name already here is left as it is.
    /// Returns how many came in.
    pub fn import_classic_stationery(&self, dir: &Path) -> Result<usize> {
        let found = read_classic(dir);
        let mut list = self.stationery()?;
        let mut added = 0;
        for s in found {
            if !list.iter().any(|o| o.name.eq_ignore_ascii_case(&s.name)) {
                list.push(s);
                added += 1;
            }
        }
        self.set_stationery(&list)?;
        Ok(added)
    }
}

/// Classic Eudora's stationery files in `dir` (or its Stationery / Stat folder).
pub fn read_classic(dir: &Path) -> Vec<Stationery> {
    let folder = ["Stationery", "Stat", "stationery"].iter().map(|n| dir.join(n)).find(|p| p.is_dir()).unwrap_or_else(|| dir.to_path_buf());
    let Ok(entries) = std::fs::read_dir(&folder) else { return Vec::new() };
    let mut out: Vec<Stationery> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("sta")))
        .filter_map(|p| {
            let bytes = std::fs::read(&p).ok()?;
            // (UTF-8 when it is, else classic's Windows-1252)
            let text = match String::from_utf8(bytes) {
                Ok(t) => t,
                Err(e) => encoding_rs::WINDOWS_1252.decode_without_bom_handling(e.as_bytes()).0.into_owned(),
            };
            Some(parse_classic(p.file_stem()?.to_string_lossy().as_ref(), &text))
        })
        .collect();
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// One .sta file: header lines up to the first blank one (its Subject kept), then the text.
pub fn parse_classic(name: &str, text: &str) -> Stationery {
    let text = text.replace("\r\n", "\n");
    let (head, body) = match text.find("\n\n") {
        Some(i) if text[..i].lines().all(|l| l.contains(':') || l.trim().is_empty()) => (&text[..i], &text[i + 2..]),
        _ => ("", text.as_str()),
    };
    let subject = head.lines().find_map(|l| l.strip_prefix("Subject:").map(|s| s.trim().to_string())).unwrap_or_default();
    let html = if let (Some(a), Some(b)) = (body.find("<x-html>"), body.rfind("</x-html>")) {
        body[a + 8..b].trim().to_string()
    } else {
        let plain = body.replace("<x-flowed>", "").replace("</x-flowed>", "").replace("<x-rich>", "").replace("</x-rich>", "");
        plain.trim_end().split('\n').map(|l| format!("<div>{}</div>", if l.is_empty() { "<br>".to_string() } else { escape(l) })).collect::<Vec<_>>().join("")
    };
    Stationery { name: name.to_string(), subject, html }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_stationery_reads_and_merges() {
        let s = parse_classic("Thanks", "To: \r\nSubject: Thank you\r\n\r\nDear {to-first},\r\n\r\nThanks <a lot>.\r\n");
        assert_eq!(s.subject, "Thank you");
        assert_eq!(s.html, "<div>Dear {to-first},</div><div><br></div><div>Thanks &lt;a lot&gt;.</div>");
        let h = parse_classic("Fancy", "Subject: Hi\n\n<x-html><b>Hello</b></x-html>\n");
        assert_eq!(h.html, "<b>Hello</b>");
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Stationery")).unwrap();
        std::fs::write(dir.path().join("Stationery").join("Thanks.sta"), "Subject: Thank you\r\n\r\nThanks!\r\n").unwrap();
        let library = Library::open(&dir.path().join("lib"), crate::library::Access::Write, &crate::Silent).unwrap();
        assert_eq!(library.import_classic_stationery(dir.path()).unwrap(), 1);
        assert_eq!(library.import_classic_stationery(dir.path()).unwrap(), 0, "a name already here is left alone");
        assert_eq!(library.stationery().unwrap()[0].subject, "Thank you");
    }
}
