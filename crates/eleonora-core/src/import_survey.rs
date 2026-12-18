//! Looking through what an import would bring in, before it does: what kinds of mail are there
//! (classic Eudora mailboxes, mbox files, message files, Outlook data files), how many messages,
//! and how many of them the library already has.
//!
//! Only each message's Message-ID is read (its header block, or Outlook's property for it), so a
//! look through a big folder is quick; messages are matched by that ID with the library's (those
//! it made itself for mail without one never count). Messages without an ID can't be told apart
//! this way: they're counted apart, and the import itself recognizes any that are byte-for-byte
//! the same as one already stored.

use std::collections::HashSet;
use std::path::PathBuf;

use serde::Serialize;

use crate::error::{Error, IoContext, Result};
use crate::library::Library;
use crate::mbox::MboxFile;
use crate::sources::{self, SourceKind};
use crate::Progress;

/// One kind of mail found.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Kind {
    /// "classic Eudora mailboxes", "mbox files", "message files", "Outlook data files".
    pub kind: String,
    /// Files of that kind.
    pub files: u64,
    /// Mailboxes they make (an Outlook data file makes one per mail folder).
    pub mailboxes: u64,
    pub messages: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Survey {
    pub kinds: Vec<Kind>,
    pub mailboxes: u64,
    pub messages: u64,
    /// Their size on disk, bytes.
    pub bytes: u64,
    /// Messages the library already has (the same Message-ID).
    pub already: u64,
    /// Messages found more than once in what was looked through (after the first).
    pub repeated: u64,
    /// Messages without a Message-ID (can't be matched before importing).
    pub without_id: u64,
    /// Messages to come in: neither already here nor repeated.
    pub new: u64,
    /// The classic Eudora folder's owner, when it's one (its address).
    pub classic_owner: Option<String>,
    /// Files that aren't mail, with why.
    pub skipped: Vec<(String, String)>,
    pub elapsed_secs: f64,
}

/// The Message-ID in a message's header block (without the angle brackets), else None.
pub(crate) fn header_message_id(raw: &[u8]) -> Option<String> {
    let head = &raw[..raw.len().min(64 * 1024)];
    let mut lines = head.split(|b| *b == b'\n').peekable();
    while let Some(line) = lines.next() {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            break;
        }
        if line.len() >= 11 && line[..11].eq_ignore_ascii_case(b"message-id:") {
            let mut value = String::from_utf8_lossy(&line[11..]).into_owned();
            // (folded onto the next line)
            while let Some(next) = lines.peek() {
                if next.first().is_some_and(|b| *b == b' ' || *b == b'\t') {
                    value.push_str(&String::from_utf8_lossy(next).trim_end_matches('\r').to_string());
                    lines.next();
                } else {
                    break;
                }
            }
            return clean_id(&value);
        }
    }
    None
}

/// A Message-ID as the library keeps it: trimmed, without its angle brackets.
pub(crate) fn clean_id(value: &str) -> Option<String> {
    let v = value.trim();
    let v = v.strip_prefix('<').unwrap_or(v);
    let v = v.split('>').next().unwrap_or(v).trim();
    (!v.is_empty() && !v.contains(char::is_whitespace)).then(|| v.to_string())
}

impl Library {
    /// Looks through `paths` as an import would, reading only each message's Message-ID.
    pub fn import_survey(&self, paths: &[PathBuf], progress: &dyn Progress) -> Result<Survey> {
        let started = std::time::Instant::now();
        if paths.is_empty() {
            return Err(Error::Other("nothing to look through".into()));
        }
        progress.report(0, 0, "Looking for mailboxes…");
        let found = sources::discover_with(paths, progress)?;
        let mut survey = Survey {
            skipped: found.skipped.iter().map(|(p, w)| (p.display().to_string(), w.clone())).collect(),
            classic_owner: paths.iter().find(|p| p.is_dir()).and_then(|p| crate::import::eudora_identity(p)).map(|e| e.address),
            ..Default::default()
        };
        let total: u64 = found
            .sources
            .iter()
            .map(|s| match s.kind {
                SourceKind::Eml => s.files.len() as u64,
                SourceKind::Pst { items, .. } | SourceKind::Library { items, .. } => items,
                SourceKind::Mbox | SourceKind::MboxUnlisted => 0,
            })
            .sum();
        let mut seen: HashSet<String> = HashSet::new();
        let mut known = self.conn.prepare_cached("SELECT EXISTS (SELECT 1 FROM messages WHERE message_id = ?1 AND message_id_made = 0)")?;
        let mut pst: Option<crate::pst::Pst> = None;
        let mut files_seen: HashSet<PathBuf> = HashSet::new();
        let mut done = 0u64;
        let mut tally = |survey: &mut Survey, id: Option<String>, known: &mut rusqlite::CachedStatement| -> Result<()> {
            survey.messages += 1;
            match id {
                None => survey.without_id += 1,
                Some(id) => {
                    if !seen.insert(id.clone()) {
                        survey.repeated += 1;
                    } else if known.query_row([&id], |r| r.get::<_, bool>(0))? {
                        survey.already += 1;
                    }
                }
            }
            Ok(())
        };
        for (n, source) in found.sources.iter().enumerate() {
            if progress.canceled() {
                return Err(Error::Canceled);
            }
            let (kind_name, files) = match source.kind {
                SourceKind::Mbox | SourceKind::MboxUnlisted if source.files[0].with_extension("toc").exists() => ("classic Eudora mailboxes", 1),
                SourceKind::Mbox | SourceKind::MboxUnlisted => ("mbox files", 1),
                SourceKind::Eml => ("message files (.eml, .msg)", source.files.len() as u64),
                SourceKind::Pst { .. } => ("Outlook data files", if files_seen.contains(&source.files[0]) { 0 } else { 1 }),
                SourceKind::Library { .. } => ("Eleonora backups", 0),
            };
            let before = survey.messages;
            match source.kind {
                SourceKind::Mbox | SourceKind::MboxUnlisted => {
                    let mbox = MboxFile::open(&source.files[0])?;
                    survey.bytes += mbox.data().len() as u64;
                    let listed = crate::classic_settings::ClassicListed::of(&source.files[0], &mbox);
                    for span in mbox.spans(0) {
                        if listed.as_ref().is_some_and(|l| !l.keeps(span.from_line)) {
                            continue;
                        }
                        let m = mbox.message(span);
                        tally(&mut survey, header_message_id(&m.raw), &mut known)?;
                        done += 1;
                        if done % 2000 == 0 {
                            progress.report(done, total.max(done), &format!("Looking through mailbox {} of {}: {} messages so far", n + 1, found.sources.len(), survey.messages));
                            if progress.canceled() {
                                return Err(Error::Canceled);
                            }
                        }
                    }
                }
                SourceKind::Eml => {
                    for file in &source.files {
                        let raw = std::fs::read(file).context(|| format!("reading {}", file.display()))?;
                        survey.bytes += raw.len() as u64;
                        let id = if crate::msg_read::looks_like_msg(&raw) {
                            crate::msg_read::read(&raw).ok().and_then(|item| item.props.text(0x1035).and_then(clean_id))
                        } else {
                            header_message_id(&raw)
                        };
                        tally(&mut survey, id, &mut known)?;
                        done += 1;
                        if done % 200 == 0 {
                            progress.report(done, total, &format!("Looking through mailbox {} of {}: {} messages so far", n + 1, found.sources.len(), survey.messages));
                        }
                    }
                }
                // (never found by looking through files: a backup's mailboxes come only from
                // `backup_import`)
                SourceKind::Library { .. } => {}
                SourceKind::Pst { nid, .. } => {
                    let path = &source.files[0];
                    if pst.as_ref().is_none_or(|p| p.path() != path.as_path()) {
                        pst = Some(crate::pst::Pst::open(path)?);
                    }
                    if files_seen.insert(path.clone()) {
                        survey.bytes += std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                    }
                    let Some(file) = pst.as_ref() else { continue };
                    for message in file.messages(nid)? {
                        tally(&mut survey, file.message_id(message), &mut known)?;
                        done += 1;
                        if done % 500 == 0 {
                            progress.report(done, total, &format!("Looking through mailbox {} of {}: {} messages so far", n + 1, found.sources.len(), survey.messages));
                            if progress.canceled() {
                                return Err(Error::Canceled);
                            }
                        }
                    }
                }
            }
            match survey.kinds.iter_mut().find(|k| k.kind == kind_name) {
                Some(k) => {
                    k.files += files;
                    k.mailboxes += 1;
                    k.messages += survey.messages - before;
                }
                None => survey.kinds.push(Kind { kind: kind_name.into(), files, mailboxes: 1, messages: survey.messages - before }),
            }
            survey.mailboxes += 1;
        }
        survey.new = survey.messages - survey.already - survey.repeated;
        survey.elapsed_secs = started.elapsed().as_secs_f64();
        Ok(survey)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::Silent;
    use crate::{Access, ImportOptions};

    #[test]
    fn message_ids_are_read_from_the_headers() {
        assert_eq!(header_message_id(b"From: a@b\r\nMessage-ID: <x1@y.com>\r\n\r\nbody Message-ID: <no@no>\r\n").as_deref(), Some("x1@y.com"));
        assert_eq!(header_message_id(b"From: a@b\r\nMessage-Id:\r\n <x2@y.com>\r\n\r\n").as_deref(), Some("x2@y.com"));
        assert_eq!(header_message_id(b"From: a@b\r\n\r\nMessage-ID: <x3@y.com>\r\n"), None);
    }

    /// A folder looked through: what's already here, what's in it twice, and what's new; then
    /// importing only what's new leaves the library's messages where they were.
    #[test]
    fn a_survey_counts_what_is_new_and_the_import_takes_only_that() {
        let dir = tempfile::tempdir().unwrap();
        let mut library = Library::open(&dir.path().join("lib"), Access::Write, &Silent).unwrap();
        let mail = |n: u32| format!("From: Ann <ann@example.com>\r\nTo: bob@example.com\r\nSubject: Note {n}\r\nDate: Mon, 2 Mar 2026 10:00:00 +0000\r\nMessage-ID: <n{n}@example.com>\r\n\r\nHello {n}\r\n");
        let first = dir.path().join("first");
        std::fs::create_dir_all(&first).unwrap();
        for n in 1..=3 {
            std::fs::write(first.join(format!("{n}.eml")), mail(n)).unwrap();
        }
        crate::import(&mut library, &[first], &ImportOptions { destination: Some("Old".into()), ..Default::default() }, &Silent).unwrap();
        // the folder: 2 and 3 again (one of them twice), 4 and 5 new, one without an ID
        let folder = dir.path().join("folder");
        std::fs::create_dir_all(folder.join("Sub")).unwrap();
        for n in [2, 3, 4, 5] {
            std::fs::write(folder.join(format!("{n}.eml")), mail(n)).unwrap();
        }
        std::fs::write(folder.join("Sub/3.eml"), mail(3)).unwrap();
        std::fs::write(folder.join("Sub/noid.eml"), "From: c@d.com\r\nSubject: no id\r\n\r\nhi\r\n").unwrap();
        std::fs::write(folder.join("notes.txt"), "just notes").unwrap();
        let s = library.import_survey(&[folder.clone()], &Silent).unwrap();
        assert_eq!((s.messages, s.already, s.repeated, s.without_id, s.new), (6, 2, 1, 1, 3), "{s:?}");
        assert_eq!(s.mailboxes, 2);
        assert_eq!(s.skipped.len(), 1);
        let options = ImportOptions { destination: Some("New".into()), only_new: true, ..Default::default() };
        let report = crate::import(&mut library, &[folder], &options, &Silent).unwrap();
        assert_eq!(report.counts.imported, 3, "{:?}", report.counts);
        assert_eq!(report.counts.already_here, 3);
        // 2 and 3 stay only in Old; 4, 5 and the one without an ID are in New
        let places: i64 = library.conn.query_row("SELECT COUNT(*) FROM locations l JOIN folders f ON f.id = l.folder WHERE f.path LIKE 'New%'", [], |r| r.get(0)).unwrap();
        assert_eq!(places, 3);
    }
}
