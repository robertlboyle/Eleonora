//! Finds the mail inside the paths given to an import: mbox files (any extension, found by
//! their first line), EML files and .msg files (plain messages, or Outlook's own; grouped by
//! folder), Outlook's .pst and .ost files (each of their
//! mail folders a mailbox), and folders of them.

use std::path::{Path, PathBuf};

use crate::error::{IoContext, Result};
use crate::mbox::MboxFile;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceKind {
    /// One mbox file (also Eleonora .mbx, Thunderbird, Takeout).
    Mbox,
    /// The messages a classic mailbox file still holds that its .toc no longer lists (moved or
    /// deleted in classic Eudora, waiting for a Compact), brought in apart when asked
    /// (`ImportOptions::classic_unlisted`): only those the library doesn't already have.
    MboxUnlisted,
    /// EML files of one folder, one message per file.
    Eml,
    /// One mail folder of an Outlook .pst / .ost file (its node id; `items` messages).
    Pst { nid: u32, items: u64 },
    /// One folder of another Eleonora library, taken out of a backup (`backup_import`): `files[0]`
    /// is that library's folder; `items` messages, `bytes` their size.
    Library { folder: i64, items: u64, bytes: u64 },
}

#[derive(Clone, Debug)]
pub struct Source {
    pub kind: SourceKind,
    /// Folder path below the import's destination ("Clients/Acme"); "" = the destination.
    pub folder: String,
    pub files: Vec<PathBuf>,
}

/// What `discover` found, plus the files it left out and why.
pub struct Discovery {
    pub sources: Vec<Source>,
    pub skipped: Vec<(PathBuf, String)>,
}

/// Files that sit next to mailboxes but never hold mail.
const NOT_MAIL: &[&str] = &["toc", "msf", "idx", "ini", "dat", "db", "pce", "lock", "json", "sqlite", "plist", "log"];

/// Files that are attachments, pictures, programs, and documents (classic Eudora's Attach and
/// Embedded folders hold thousands): left out by their name, without opening them, so looking
/// through a big folder on a spinning disk doesn't read every one of them.
const NOT_MAIL_FILES: &[&str] = &[
    "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "rtf", "odt", "ods", "jpg", "jpeg", "png", "gif", "bmp", "tif", "tiff", "ico",
    "webp", "heic", "zip", "rar", "7z", "gz", "tgz", "exe", "dll", "msi", "sys", "cab", "wav", "mp3", "mp4", "mov", "avi", "wmv", "htm",
    "html", "css", "js", "ttf", "otf", "vcf", "ics", "p7s", "p7m", "bak", "tmp",
];

enum FileKind {
    Mbox,
    Eml,
    Pst,
    NotMail(String),
}

fn classify(path: &Path) -> Result<FileKind> {
    let ext = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    if let Some(why) = classic_backup(path) {
        return Ok(FileKind::NotMail(why));
    }
    if ext == "pst" || ext == "ost" || std::fs::File::open(path).ok().and_then(|mut f| {
        let mut head = [0u8; 4];
        std::io::Read::read_exact(&mut f, &mut head).ok().map(|_| crate::pst::looks_like_pst(&head))
    }) == Some(true)
    {
        return Ok(FileKind::Pst);
    }
    if NOT_MAIL.contains(&ext.as_str()) || NOT_MAIL_FILES.contains(&ext.as_str()) {
        return Ok(FileKind::NotMail(format!(".{ext} files don't hold messages")));
    }
    let mbox = MboxFile::open(path)?;
    if mbox.looks_like_mbox() {
        return Ok(FileKind::Mbox);
    }
    if ext == "eml" || looks_like_message(mbox.data()) {
        return Ok(FileKind::Eml);
    }
    // an Outlook .msg file (an OLE compound file; converted as it's read): by its name, else by
    // reading it as one (Word and Excel files are OLE files too)
    if crate::msg_read::looks_like_msg(mbox.data()) && (ext == "msg" || crate::msg_read::read(mbox.data()).is_ok()) {
        return Ok(FileKind::Eml);
    }
    if mbox.data().is_empty() {
        return Ok(FileKind::NotMail("empty file".into()));
    }
    Ok(FileKind::NotMail("not a mailbox or message file".into()))
}

/// Classic Eudora's backups of In and Out ("In.mbx.001", "Out.toc.002"): before each Compact it
/// copies those mailboxes aside (fileutil.cpp `CascadeBackupFile`, setting InOutBackups, two by
/// default). They're old copies of the mailbox beside them, not more mail: importing them would
/// bring back messages deleted since as a folder of duplicates. Listed as left out, with why.
fn classic_backup(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    let (stem, number) = name.rsplit_once('.')?;
    if number.len() != 3 || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if stem.ends_with(".mbx") || stem.ends_with(".toc") {
        let mailbox = &path.file_name()?.to_string_lossy()[..stem.len()];
        return Some(format!("classic Eudora's backup of {mailbox} from before a Compact (the mailbox itself holds the mail)"));
    }
    None
}

/// Starts with "Name: value" header lines (at least two of the usual ones).
fn looks_like_message(data: &[u8]) -> bool {
    let head = &data[..data.len().min(8192)];
    let known = [&b"from:"[..], b"to:", b"subject:", b"date:", b"message-id:", b"received:", b"return-path:", b"mime-version:"];
    let mut found = 0;
    for line in head.split(|b| *b == b'\n').take(60) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            break;
        }
        let lower: Vec<u8> = line.iter().take(16).map(u8::to_ascii_lowercase).collect();
        if known.iter().any(|k| lower.starts_with(k)) {
            found += 1;
        }
    }
    found >= 2
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "Mailbox".into())
}

/// A mailbox's folder path, Pandora's layout made plain (its mailbox B is the file `B.mbc` in a
/// folder `B.mf`: "A.mf/B.mf/B" → "A/B", as `rules_pandora::pandora_folder` names it for its
/// filters); anything else joined as it is.
fn pandora_names(mut parts: Vec<String>) -> String {
    let pandora = parts.iter().rev().skip(1).any(|p| p.to_ascii_lowercase().ends_with(".mf"));
    if pandora {
        for p in parts.iter_mut() {
            if p.to_ascii_lowercase().ends_with(".mf") {
                p.truncate(p.len() - 3);
            }
        }
        if parts.len() >= 2 && parts[parts.len() - 1] == parts[parts.len() - 2] {
            parts.pop();
        }
    }
    join(&parts)
}

fn join(parts: &[String]) -> String {
    parts.iter().filter(|p| !p.is_empty()).cloned().collect::<Vec<_>>().join("/")
}

/// A classic Eudora data folder: its settings or its mailbox list are at the top.
fn is_classic_folder(path: &Path) -> bool {
    std::fs::read_dir(path).map(|d| d.filter_map(|e| e.ok()).any(|e| {
        let n = e.file_name().to_string_lossy().to_ascii_lowercase();
        n == "eudora.ini" || n == "descmap.pce"
    })).unwrap_or(false)
}

/// Classic Eudora's folders that never hold mailboxes (its mailbox folders end in ".fol").
fn classic_side_folder(name: &std::ffi::OsStr) -> bool {
    const SIDE: &[&str] = &["attach", "attachments", "embedded", "sigs", "stationery", "nickname", "plugins", "spool", "linkhistory", "audit", "filters"];
    let name = name.to_string_lossy().to_ascii_lowercase();
    // (and a copy of one: "Attach - Copy 2021-8-4", "Attach (2)", "Embedded.old": a copy of
    // Attach had come in as dozens more "mailboxes"; never "Attachmentsbox")
    SIDE.iter().any(|side| name.strip_prefix(side).is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '-', '_', '.', '(', '['])))
}

pub fn discover(paths: &[PathBuf]) -> Result<Discovery> {
    discover_with(paths, &crate::progress::Silent)
}

/// A file that can't be read (in use, no permission, damaged) is left out with why, never the end
/// of the whole import.
fn classify_or_skip(path: &Path) -> FileKind {
    classify(path).unwrap_or_else(|e| FileKind::NotMail(format!("couldn't be read: {e}")))
}

/// `discover`, saying how far it is: the files found, then each one looked at.
pub fn discover_with(paths: &[PathBuf], progress: &dyn crate::Progress) -> Result<Discovery> {
    let mut sources: Vec<Source> = Vec::new();
    let mut skipped = Vec::new();
    for path in paths {
        let meta = std::fs::metadata(path).context(|| format!("reading {}", path.display()))?;
        if meta.is_file() {
            match classify_or_skip(path) {
                FileKind::Mbox => sources.push(Source { kind: SourceKind::Mbox, folder: stem(path), files: vec![path.clone()] }),
                FileKind::Eml => push_eml(&mut sources, String::new(), path.clone()),
                // (a .pst chosen by itself: its folders at the top of where it goes)
                FileKind::Pst => push_pst(&mut sources, &mut skipped, "", path, progress),
                FileKind::NotMail(why) => skipped.push((path.clone(), why)),
            }
            continue;
        }
        let mut entries: Vec<PathBuf> = Vec::new();
        let mut folders = 0u64;
        // classic Eudora's own folders beside its mailboxes (attachments, pictures, signatures…)
        // are left out whole: a saved attachment that's a mailbox or a git patch ("From <hash>
        // Mon Sep 17 …") had come in as a mailbox of its own ("Attach/0001-…" mailboxes);
        // quietly, as they're meant to be
        let classic = is_classic_folder(path);
        let walker = walkdir::WalkDir::new(path).sort_by_file_name().into_iter().filter_entry(|e| {
            !(classic && e.depth() == 1 && e.file_type().is_dir() && classic_side_folder(e.file_name()))
        });
        for e in walker.filter_map(|e| e.ok()) {
            if e.file_type().is_dir() {
                folders += 1;
                if folders % 20 == 0 {
                    progress.report(0, 0, &format!("Looking through {}: {} folders and {} files so far", path.display(), folders, entries.len()));
                }
            } else if e.file_type().is_file() {
                entries.push(e.into_path());
                if entries.len() % 200 == 0 {
                    progress.report(0, 0, &format!("Looking through {}: {} folders and {} files so far", path.display(), folders, entries.len()));
                }
            }
        }
        entries.sort();
        let total = entries.len() as u64;
        for (n, file) in entries.into_iter().enumerate() {
            if n % 20 == 0 {
                let found = sources.iter().filter(|s| s.kind == SourceKind::Mbox).count();
                progress.report(n as u64, total, &format!("Looking for mailboxes: file {} of {}, {} mailboxes found so far", n + 1, total, found));
            }
            let relative = file.strip_prefix(path).unwrap_or(&file);
            let dirs: Vec<String> = relative
                .parent()
                .map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect())
                .unwrap_or_default();
            match classify_or_skip(&file) {
                FileKind::Mbox => {
                    let mut parts = dirs.clone();
                    parts.push(stem(&file));
                    sources.push(Source { kind: SourceKind::Mbox, folder: pandora_names(parts), files: vec![file] });
                }
                FileKind::Eml => push_eml(&mut sources, join(&dirs), file),
                FileKind::Pst => {
                    let mut parts = dirs.clone();
                    parts.push(stem(&file));
                    push_pst(&mut sources, &mut skipped, &join(&parts), &file, progress);
                }
                FileKind::NotMail(why) => skipped.push((file, why)),
            }
        }
    }
    Ok(Discovery { sources, skipped })
}

/// An Outlook .pst / .ost file's mail folders, each a mailbox under `under`; its other folders
/// (calendar, contacts, tasks, notes) and a file that can't be read are listed as left out.
fn push_pst(sources: &mut Vec<Source>, skipped: &mut Vec<(PathBuf, String)>, under: &str, file: &Path, progress: &dyn crate::Progress) {
    progress.report(0, 0, &format!("Reading the folders of {}", file.display()));
    let folders = match crate::pst::Pst::open(file).and_then(|p| p.folders()) {
        Ok(f) => f,
        Err(e) => {
            skipped.push((file.to_path_buf(), format!("couldn't be read: {e}")));
            return;
        }
    };
    for f in folders {
        let folder = if under.is_empty() { f.path.clone() } else { format!("{under}/{}", f.path) };
        if !f.is_mail() {
            if f.items > 0 {
                let kind = match f.class.to_ascii_lowercase().trim_start_matches("ipf.").split('.').next().unwrap_or("") {
                    "appointment" => "calendar",
                    "contact" => "contact",
                    "task" => "task",
                    "stickynote" => "note",
                    "journal" => "journal",
                    _ => "non-mail",
                };
                let count = if f.items == 1 { format!("1 {kind} item") } else { format!("{} {kind} items", f.items) };
                skipped.push((file.to_path_buf(), format!("its folder \"{}\" holds {count}: only mail is imported from .pst and .ost files", f.path)));
            }
            continue;
        }
        if f.items == 0 {
            continue;
        }
        sources.push(Source { kind: SourceKind::Pst { nid: f.nid, items: f.items }, folder, files: vec![file.to_path_buf()] });
    }
}

fn push_eml(sources: &mut Vec<Source>, folder: String, file: PathBuf) {
    if let Some(source) = sources.iter_mut().rev().find(|s| s.kind == SourceKind::Eml && s.folder == folder) {
        source.files.push(file);
    } else {
        sources.push(Source { kind: SourceKind::Eml, folder, files: vec![file] });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pandora_mailboxes_get_plain_names() {
        let v = |p: &[&str]| pandora_names(p.iter().map(|s| s.to_string()).collect());
        assert_eq!(v(&["In.mf", "In"]), "In");
        assert_eq!(v(&["Clients.mf", "Acme.mf", "Acme"]), "Clients/Acme");
        assert_eq!(v(&["Clients", "Acme"]), "Clients/Acme");
        assert_eq!(v(&["Acme"]), "Acme");
    }

    #[test]
    fn finds_mailboxes_and_eml_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Clients/Acme")).unwrap();
        std::fs::write(root.join("In.mbx"), b"From a@b Sat Jan  3 01:05:34 1996\nSubject: x\n\ny\n").unwrap();
        std::fs::write(root.join("In.toc"), b"\x00\x01binary").unwrap();
        std::fs::write(root.join("Clients/Acme/1.eml"), b"From: a@b.com\nSubject: one\n\nhi\n").unwrap();
        std::fs::write(root.join("Clients/Acme/2.eml"), b"From: a@b.com\nSubject: two\n\nhi\n").unwrap();
        std::fs::write(root.join("Clients/notes.txt"), b"just some notes").unwrap();
        let found = discover(&[root.to_path_buf()]).unwrap();
        let summary: Vec<(SourceKind, String, usize)> = found.sources.iter().map(|s| (s.kind.clone(), s.folder.clone(), s.files.len())).collect();
        assert_eq!(summary, vec![(SourceKind::Eml, "Clients/Acme".into(), 2), (SourceKind::Mbox, "In".into(), 1)]);
        assert_eq!(found.skipped.len(), 2);
    }

    #[test]
    fn classic_attachment_folders_are_never_mailboxes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mail = b"From ???@??? Sat Jan 03 01:05:34 1996\r\nSubject: x\r\n\r\ny\r\n";
        std::fs::write(root.join("eudora.ini"), b"[Settings]\r\n").unwrap();
        std::fs::write(root.join("In.mbx"), mail).unwrap();
        std::fs::create_dir_all(root.join("Attach")).unwrap();
        std::fs::create_dir_all(root.join("Work.fol")).unwrap();
        std::fs::write(root.join("Work.fol/Acme.mbx"), mail).unwrap();
        // a git patch someone mailed: it looks like a mailbox
        std::fs::write(root.join("Attach/0001-Fix-heap-use-after-free"), b"From 3f1a2b Mon Sep 17 00:00:00 2001\nFrom: a@b.c\nSubject: [PATCH] fix\n\n---\n").unwrap();
        // and a copy of it someone made
        std::fs::create_dir_all(root.join("Attach - Copy 2021-8-4")).unwrap();
        std::fs::write(root.join("Attach - Copy 2021-8-4/0001-Fix-heap-use-after-free"), b"From 3f1a2b Mon Sep 17 00:00:00 2001\nFrom: a@b.c\nSubject: [PATCH] fix\n\n---\n").unwrap();
        let found = discover(&[root.to_path_buf()]).unwrap();
        assert_eq!(found.sources.iter().map(|s| s.folder.as_str()).collect::<Vec<_>>(), vec!["In", "Work.fol/Acme"]);
        assert!(!found.skipped.iter().any(|(p, _)| p.to_string_lossy().contains("Attach")), "nothing said of them: {:?}", found.skipped);
        // outside a classic folder an Attach folder is looked through as usual
        std::fs::remove_file(root.join("eudora.ini")).unwrap();
        assert_eq!(discover(&[root.to_path_buf()]).unwrap().sources.len(), 4);
    }

    #[test]
    fn msg_files_of_either_kind_are_messages() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // a 1995 .MSG that's a plain internet message, an Outlook .msg, and a Word file
        std::fs::write(root.join("123965.MSG"), b"Received: from a by b; Tue, 3 Jan 95 01:26:09 -0500\r\nFrom: a@b.com\r\nSubject: aak\r\n\r\nhi\r\n").unwrap();
        let outlook = crate::msg::write(&crate::msg::from_mime(
            b"From: Ann <ann@example.com>\r\nTo: bob@example.com\r\nSubject: Outlook's own\r\nDate: Mon, 2 Mar 2026 10:00:00 +0000\r\nMessage-ID: <o1@example.com>\r\n\r\nHello\r\n",
        ))
        .unwrap();
        std::fs::write(root.join("saved.msg"), &outlook).unwrap();
        std::fs::write(root.join("letter.doc"), &outlook[..512]).unwrap();
        let found = discover(&[root.to_path_buf()]).unwrap();
        assert_eq!(found.sources.len(), 1);
        assert_eq!(found.sources[0].files.len(), 2, "{:?}", found.sources[0].files);
        assert_eq!(found.skipped.len(), 1);
    }

    #[test]
    fn classic_backups_of_in_and_out_are_left_out_and_said() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mail = b"From ???@??? Sat Jan 03 01:05:34 1996\r\nSubject: x\r\n\r\ny\r\n";
        std::fs::write(root.join("In.mbx"), mail).unwrap();
        std::fs::write(root.join("In.mbx.001"), mail).unwrap();
        std::fs::write(root.join("In.toc.001"), b"\x31\x00").unwrap();
        std::fs::write(root.join("Out.mbx.002"), mail).unwrap();
        let found = discover(&[root.to_path_buf()]).unwrap();
        assert_eq!(found.sources.iter().map(|s| s.folder.as_str()).collect::<Vec<_>>(), vec!["In"]);
        let why: Vec<&str> = found.skipped.iter().map(|(_, w)| w.as_str()).collect();
        assert_eq!(why.iter().filter(|w| w.contains("backup of In.mbx")).count(), 1);
        assert!(why.iter().any(|w| w.contains("backup of Out.mbx")));
        assert!(why.iter().any(|w| w.contains("backup of In.toc")));
    }
}
