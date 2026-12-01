//! Moving the library to another folder.
//!
//! Two ways, chosen by whether the new folder is on the same drive (a test file renamed there):
//! - **Same drive:** nothing is copied. The move is noted (`move-library.txt` in Eleonora's own
//!   folder) and Eleonora starts again; the next start renames the folder before anything opens
//!   it ([`finish_move`]), the way a restore takes the open library's place.
//! - **Another drive:** the library is copied while it's open (the window's download held, the
//!   library's lock taken, so nothing else writes its message files): every file with counted
//!   progress, then the database as one consistent copy (`VACUUM INTO`, as a backup does), then
//!   whatever changed meanwhile, then checked (every file's size, SQLite's integrity check, the
//!   copy opening as a library). Only then is the move noted and Eleonora started again; the next
//!   start opens the copy and deletes the old folder. A failure or Stop deletes the copy and
//!   leaves the old library in use, untouched.
//!
//! A folder named on a command line or a shortcut that held a moved library opens the new one
//! (`library-moves.txt`: [`moved_to`]).

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::{Error, IoContext, Result};
use crate::library::{self, has_database, in_sync_folder, remember_library};
use crate::progress::{Progress, thousands};

/// A move waiting for the next start: "rename" or "copied", the old folder, the new one.
const MOVE_FILE: &str = "move-library.txt";
/// Every move made: "old<TAB>new" a line, so an old path still named somewhere opens the new one.
const MOVES_FILE: &str = "library-moves.txt";
/// An old library a copied move left, still being deleted.
const OLD_FILE: &str = "moved-library-old.txt";

/// Room kept free on the new drive beyond the library itself.
const SPARE: u64 = 1_000_000_000;

/// What moving the library to a folder would do (checked before anything changes).
#[derive(Clone, Debug, Serialize)]
pub struct MoveCheck {
    pub from: PathBuf,
    pub to: PathBuf,
    /// The same drive: renamed at the next start, nothing copied.
    pub same_drive: bool,
    /// The library's files and their size.
    pub files: u64,
    pub bytes: u64,
    /// Free space where it goes (None: the system didn't say).
    pub free: Option<u64>,
}

/// What a move copied.
#[derive(Clone, Debug, Default, Serialize)]
pub struct MoveReport {
    pub files: u64,
    pub bytes: u64,
    /// Renamed on the same drive (nothing copied).
    pub renamed: bool,
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The same path, compared without case on Windows and the Mac (their usual file systems).
fn same_or_inside(path: &Path, folder: &Path) -> bool {
    let norm = |p: &Path| -> Vec<String> {
        p.components()
            .filter(|c| !matches!(c, std::path::Component::CurDir))
            .map(|c| {
                let s = c.as_os_str().to_string_lossy().to_string();
                if cfg!(any(windows, target_os = "macos")) { s.to_lowercase() } else { s }
            })
            .collect()
    };
    let (p, f) = (norm(path), norm(folder));
    p.len() >= f.len() && p[..f.len()] == f[..]
}

fn empty_dir(p: &Path) -> bool {
    std::fs::read_dir(p).map(|mut d| d.next().is_none()).unwrap_or(false)
}

/// Why `to` can't hold a library, if it can't (whatever the library being moved): inside a sync
/// service's folder, the program's own folder, a file, or a folder with other files in it.
pub fn refused_folder(to: &Path) -> Option<String> {
    let to = absolute(to);
    if let Some(service) = in_sync_folder(&to) {
        return Some(format!("{} is inside a {service} folder. A library there gets damaged while {service} copies its files: choose a folder outside it.", to.display()));
    }
    if let Some(program) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        if !library::running_tests() && same_or_inside(&to, &program) {
            return Some(format!("{} is Eleonora's program folder: updates replace what's there. Choose a folder of its own.", to.display()));
        }
    }
    if to.is_file() {
        return Some(format!("{} is a file, not a folder.", to.display()));
    }
    if to.is_dir() && !empty_dir(&to) {
        return Some(format!("{} has other files in it. Choose an empty folder, or a new one (Eleonora makes it).", to.display()));
    }
    None
}

/// Every file of the library under `root` (paths relative to it), with its size; the lock left out.
fn files_of(root: &Path) -> Result<Vec<(PathBuf, u64)>> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let dir = root.join(&rel);
        for entry in std::fs::read_dir(&dir).context(|| format!("reading {}", dir.display()))? {
            let entry = entry.context(|| format!("reading {}", dir.display()))?;
            let kind = entry.file_type().context(|| format!("reading {}", entry.path().display()))?;
            let name = rel.join(entry.file_name());
            if kind.is_dir() {
                stack.push(name);
            } else if name != Path::new("library.lock") {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                out.push((name, size));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The database's files (copied whole and consistent at the end, never file by file).
fn database_part(rel: &Path) -> bool {
    let name = rel.to_string_lossy();
    rel.parent().is_some_and(|p| p.as_os_str().is_empty())
        && ["eleonora.db", "eudora.db"].iter().any(|db| name == *db || name == format!("{db}-wal") || name == format!("{db}-shm") || name == format!("{db}-journal"))
}

/// Whether `from` and `to` are on the same drive: a test file renamed from one into the other.
/// (`to` is made for it when it isn't there, and removed again.)
fn same_drive(from: &Path, to: &Path) -> Result<bool> {
    let made = !to.exists();
    std::fs::create_dir_all(to).context(|| format!("making {}", to.display()))?;
    let probe = from.join(format!("move-probe-{}.tmp", std::process::id()));
    std::fs::write(&probe, b"").context(|| format!("writing in {}", from.display()))?;
    let there = to.join(probe.file_name().expect("named just now"));
    let same = std::fs::rename(&probe, &there).is_ok();
    let _ = std::fs::remove_file(&probe);
    let _ = std::fs::remove_file(&there);
    if made {
        let _ = std::fs::remove_dir(to);
    }
    Ok(same)
}

/// Checks a move of the library at `from` into `to` before anything changes: refused folders
/// (`refused_folder`), the library itself or a folder inside it, and room enough on another drive.
pub fn check(from: &Path, to: &Path) -> Result<MoveCheck> {
    let (from, to) = (absolute(from), absolute(to));
    if !has_database(&from) {
        return Err(Error::NotALibrary(from));
    }
    if same_or_inside(&to, &from) {
        return Err(Error::Other(format!("{} is the library itself, or a folder inside it: choose a folder elsewhere.", to.display())));
    }
    if let Some(why) = refused_folder(&to) {
        return Err(Error::Other(why));
    }
    let files = files_of(&from)?;
    let bytes: u64 = files.iter().map(|(_, s)| s).sum();
    let same = same_drive(&from, &to)?;
    let free = crate::phone_sync::free_space(&to);
    if !same {
        if let Some(free) = free.filter(|f| *f < bytes + SPARE) {
            return Err(Error::Other(format!(
                "There isn't room for the library there: it takes {}, and that drive has {} free (Eleonora keeps {} spare).",
                gb(bytes),
                gb(free),
                gb(SPARE)
            )));
        }
    }
    Ok(MoveCheck { from, to, same_drive: same, files: files.len() as u64, bytes, free })
}

/// Takes the library's lock (nothing else may write while it's copied).
fn lock(root: &Path) -> Result<File> {
    let path = root.join("library.lock");
    let file = File::create(&path).context(|| format!("opening {}", path.display()))?;
    if file.try_lock().is_err() {
        return Err(Error::Other("the library is being written (a download is running): stop it, or let Eleonora pause it, and try again".into()));
    }
    Ok(file)
}

/// Copies one file, adding what it copied to `done` and saying so (file N of M, GB of total).
fn copy_file(from: &Path, to: &Path, n: usize, of: usize, done: &mut u64, total: u64, progress: &dyn Progress) -> Result<u64> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).context(|| format!("making {}", dir.display()))?;
    }
    let mut input = File::open(from).context(|| format!("reading {}", from.display()))?;
    let mut output = File::create(to).context(|| format!("writing {}", to.display()))?;
    let mut buf = vec![0u8; 8 * 1024 * 1024];
    let mut copied = 0u64;
    loop {
        if progress.canceled() {
            return Err(Error::Canceled);
        }
        let read = input.read(&mut buf).context(|| format!("reading {}", from.display()))?;
        if read == 0 {
            break;
        }
        output.write_all(&buf[..read]).context(|| format!("writing {}", to.display()))?;
        copied += read as u64;
        *done += read as u64;
        progress.report(*done / 1_000_000, total / 1_000_000, &format!("Copying file {} of {} ({} of {})…", thousands(n as u64), thousands(of as u64), gb(*done), gb(total)));
    }
    output.sync_all().context(|| format!("writing {}", to.display()))?;
    Ok(copied)
}

/// Copies the library at `from` into `to` (empty or new) and checks the copy; the library may be
/// open (read by the window) but nothing may write its files: this holds its lock throughout.
/// A failure or Stop deletes the copy, leaving `to` as it was.
pub fn copy_library(from: &Path, to: &Path, progress: &dyn Progress) -> Result<MoveReport> {
    let (from, to) = (absolute(from), absolute(to));
    if let Some(why) = refused_folder(&to) {
        return Err(Error::Other(why));
    }
    let _lock = lock(&from)?;
    let existed = to.exists();
    std::fs::create_dir_all(&to).context(|| format!("making {}", to.display()))?;
    let result = copy_into(&from, &to, progress);
    if result.is_err() {
        progress.report(0, 0, "Deleting the unfinished copy…");
        let _ = std::fs::remove_dir_all(&to);
        if existed {
            let _ = std::fs::create_dir_all(&to);
        }
    }
    result
}

fn copy_into(from: &Path, to: &Path, progress: &dyn Progress) -> Result<MoveReport> {
    let files: Vec<(PathBuf, u64)> = files_of(from)?.into_iter().filter(|(rel, _)| !database_part(rel)).collect();
    let db_size = std::fs::metadata(library::database_file(from)).map(|m| m.len()).unwrap_or(0);
    let total: u64 = files.iter().map(|(_, s)| s).sum::<u64>() + db_size;
    let mut done = 0u64;
    let mut report = MoveReport::default();
    for (i, (rel, _)) in files.iter().enumerate() {
        report.bytes += copy_file(&from.join(rel), &to.join(rel), i + 1, files.len(), &mut done, total, progress)?;
        report.files += 1;
    }
    // the database, whole and consistent (the window may have changed it meanwhile)
    if progress.canceled() {
        return Err(Error::Canceled);
    }
    progress.report(done / 1_000_000, total / 1_000_000, &format!("Copying the database ({})…", gb(db_size)));
    let db_to = to.join(crate::library::DB_FILE);
    {
        let conn = rusqlite::Connection::open_with_flags(library::database_file(from), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.execute("VACUUM INTO ?1", [db_to.to_string_lossy()])?;
    }
    done += db_size;
    report.files += 1;
    report.bytes += std::fs::metadata(&db_to).map(|m| m.len()).unwrap_or(0);
    // what changed while it was copied (attachments the window saved, pictures it kept…)
    progress.report(done / 1_000_000, total / 1_000_000, "Copying what changed meanwhile…");
    let now: Vec<(PathBuf, u64)> = files_of(from)?.into_iter().filter(|(rel, _)| !database_part(rel)).collect();
    for (rel, size) in &now {
        let there = std::fs::metadata(to.join(rel)).map(|m| m.len()).ok();
        if there != Some(*size) {
            let mut extra = 0;
            copy_file(&from.join(rel), &to.join(rel), 1, 1, &mut extra, *size, progress)?;
        }
    }
    let wanted: std::collections::HashSet<&PathBuf> = now.iter().map(|(r, _)| r).collect();
    for (rel, _) in files_of(to)? {
        if !database_part(&rel) && !wanted.contains(&rel) {
            let _ = std::fs::remove_file(to.join(&rel));
        }
    }
    // the copy checked: every file at its size, the database whole, the library opening
    progress.report(0, now.len() as u64, "Checking the copy…");
    for (i, (rel, size)) in now.iter().enumerate() {
        let there = std::fs::metadata(to.join(rel)).map(|m| m.len()).ok();
        if there != Some(*size) {
            return Err(Error::Other(format!("The copy of {} isn't the same size as the original.", rel.display())));
        }
        if i % 1000 == 0 {
            progress.report(i as u64, now.len() as u64, &format!("Checking the copy: file {} of {}…", thousands(i as u64 + 1), thousands(now.len() as u64)));
        }
    }
    progress.report(0, 0, &format!("Checking the database copy ({}; SQLite's integrity check, a few minutes on a large library)…", gb(db_size)));
    {
        let conn = rusqlite::Connection::open_with_flags(&db_to, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let said: String = conn.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
        if said != "ok" {
            return Err(Error::Other(format!("The database copy didn't pass SQLite's integrity check: {said}")));
        }
    }
    crate::library::Library::open(to, crate::Access::Read, &crate::Silent).map_err(|e| Error::Other(format!("The copy didn't open as a library: {e}")))?;
    Ok(report)
}

/// Moves a library nothing has open (the command line; the API without the window): renamed on
/// the same drive, else copied, checked, and the old one deleted. It becomes the library Eleonora
/// opens.
pub fn move_closed(from: &Path, to: &Path, progress: &dyn Progress) -> Result<(MoveCheck, MoveReport)> {
    let check = check(from, to)?;
    // (only the library Eleonora opens is remembered in its new place: moving another one, a
    // scratch library say, leaves that alone)
    let usual = library::usual_library().is_some_and(|u| same_or_inside(&absolute(&u), &check.from) && same_or_inside(&check.from, &absolute(&u)));
    let report = if check.same_drive {
        drop(lock(&check.from).map_err(|_| Error::Other(format!("{} is in use (Eleonora's window or its download): close Eleonora first, or move it from Settings ▸ Data Files.", check.from.display())))?);
        progress.report(0, 0, "Moving the folder…");
        rename_into(&check.from, &check.to)?;
        MoveReport { files: check.files, bytes: check.bytes, renamed: true }
    } else {
        let report = copy_library(&check.from, &check.to, progress)?;
        progress.report(0, 0, &format!("Deleting the old library ({})…", gb(check.bytes)));
        std::fs::remove_dir_all(&check.from).context(|| format!("deleting the old library in {}", check.from.display()))?;
        report
    };
    if let Some(dir) = library::app_data_dir() {
        record_move(&dir, &check.from, &check.to);
    }
    if usual {
        remember_library(&check.to);
    }
    Ok((check, report))
}

/// Renames the library folder into `to` (absent or empty), trying again for a while (an antivirus
/// or the search indexer can hold a file a moment).
fn rename_into(from: &Path, to: &Path) -> Result<()> {
    if to.is_dir() && empty_dir(to) {
        std::fs::remove_dir(to).context(|| format!("removing the empty {}", to.display()))?;
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).context(|| format!("making {}", parent.display()))?;
    }
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(_) if tries < 60 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            Err(e) => return Err(Error::Other(format!("{} couldn't be moved to {}: {e}", from.display(), to.display()))),
        }
    }
}

/// Notes a move for the next start: `copied` (the copy is made and checked: the next start opens
/// it and deletes `from`), else a rename on the same drive.
pub fn move_at_next_start(from: &Path, to: &Path, copied: bool) -> Result<()> {
    let dir = library::app_data_dir().ok_or_else(|| Error::Other("This computer has no folder for Eleonora's own files.".into()))?;
    note_move(&dir, from, to, copied)
}

fn note_move(dir: &Path, from: &Path, to: &Path, copied: bool) -> Result<()> {
    std::fs::create_dir_all(dir).context(|| format!("creating {}", dir.display()))?;
    let file = dir.join(MOVE_FILE);
    let mode = if copied { "copied" } else { "rename" };
    std::fs::write(&file, format!("{mode}\n{}\n{}\n", absolute(from).display(), absolute(to).display())).context(|| format!("writing {}", file.display()))
}

fn record_move(dir: &Path, from: &Path, to: &Path) {
    use std::io::Write as _;
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(MOVES_FILE)) {
        let _ = writeln!(f, "{}\t{}", absolute(from).display(), absolute(to).display());
    }
}

/// Where a library once at `path` was moved to, when it isn't there any more (a shortcut or a
/// command line naming the old folder).
pub fn moved_to(path: &Path) -> Option<PathBuf> {
    moved_to_in(&library::app_data_dir()?, path)
}

fn moved_to_in(dir: &Path, path: &Path) -> Option<PathBuf> {
    // (an old library still being deleted counts as gone)
    let leaving = std::fs::read_to_string(dir.join(OLD_FILE)).is_ok_and(|old| {
        let old = Path::new(old.trim());
        same_or_inside(&absolute(path), old) && same_or_inside(old, &absolute(path))
    });
    if has_database(path) && !leaving {
        return None;
    }
    let text = std::fs::read_to_string(dir.join(MOVES_FILE)).ok()?;
    let mut at = absolute(path);
    // (followed through later moves: A → B, then B → C)
    for _ in 0..20 {
        let next = text.lines().rev().filter_map(|l| l.split_once('\t')).find(|(old, _)| same_or_inside(&at, Path::new(old)) && same_or_inside(Path::new(old), &at)).map(|(_, new)| PathBuf::from(new))?;
        if has_database(&next) {
            return Some(next);
        }
        at = next;
    }
    None
}

/// What the start did with a move waiting.
#[derive(Clone, Debug)]
pub struct Moved {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// At start, before a library opens: carries out a move noted by [`move_at_next_start`] (renames
/// the folder, or takes the checked copy), remembers the new place, and deletes an old library a
/// copied move left (on a thread of its own). Waits up to 2 minutes for the Eleonora that asked
/// (and its download) to let the library go. Ok(None): nothing waited. An error leaves the old
/// library where it was, in use.
pub fn finish_move() -> Result<Option<Moved>> {
    match library::app_data_dir() {
        Some(dir) => finish_move_in(&dir),
        None => Ok(None),
    }
}

fn finish_move_in(dir: &Path) -> Result<Option<Moved>> {
    delete_old(dir);
    let file = dir.join(MOVE_FILE);
    let Ok(text) = std::fs::read_to_string(&file) else { return Ok(None) };
    // (Setup writes it, with a byte-order mark, for an upgrade that chose another folder)
    let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty());
    let (Some(mode), Some(from), Some(to)) = (lines.next(), lines.next().map(PathBuf::from), lines.next().map(PathBuf::from)) else {
        let _ = std::fs::remove_file(&file);
        return Ok(None);
    };
    let _ = std::fs::remove_file(&file); // (tried once: a failure isn't tried at every start)
    let remember = library::app_data_dir().as_deref() == Some(dir);
    if mode == "copied" {
        if !has_database(&to) {
            return Err(Error::Other(format!("The library's copy in {} isn't there any more; the library stays in {}.", to.display(), from.display())));
        }
        record_move(dir, &from, &to);
        if remember {
            remember_library(&to);
        }
        let _ = std::fs::write(dir.join(OLD_FILE), from.display().to_string());
        delete_old(dir);
        return Ok(Some(Moved { from, to }));
    }
    if !has_database(&from) {
        return Err(Error::Other(format!("There's no library in {} to move any more.", from.display())));
    }
    if to.exists() && !(to.is_dir() && empty_dir(&to)) {
        return Err(Error::Other(format!("{} isn't empty any more, so the library stays in {}.", to.display(), from.display())));
    }
    // the library must be free: the Eleonora that restarted, and its download, are closing
    let lock_path = from.join("library.lock");
    let started = std::time::Instant::now();
    if lock_path.exists() {
        loop {
            let free = std::fs::OpenOptions::new().write(true).open(&lock_path).map(|f| f.try_lock().is_ok()).unwrap_or(true);
            if free {
                break;
            }
            if started.elapsed() > std::time::Duration::from_secs(120) {
                return Err(Error::Other(format!("{} is still in use (another Eleonora or its download), so it wasn't moved. Close every Eleonora and move it again.", from.display())));
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }
    rename_into(&from, &to)?;
    record_move(dir, &from, &to);
    if remember {
        remember_library(&to);
    }
    Ok(Some(Moved { from, to }))
}

/// Deletes the old library a copied move left, on a thread of its own (only a folder that is a
/// library; tried again at the next start if a file is held).
fn delete_old(dir: &Path) {
    let file = dir.join(OLD_FILE);
    let Ok(old) = std::fs::read_to_string(&file) else { return };
    let old = PathBuf::from(old.trim());
    std::thread::spawn(move || {
        if has_database(&old) || old.join("packs").is_dir() {
            if std::fs::remove_dir_all(&old).is_err() {
                return;
            }
        }
        let _ = std::fs::remove_file(file);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{Access, Library};

    /// A small library with a few messages in it.
    fn scratch(root: &Path) {
        let mut lib = Library::open(root, Access::Write, &crate::Silent).unwrap();
        let mbox = root.parent().unwrap().join("in.mbox");
        let mut text = String::new();
        for i in 0..5 {
            text.push_str(&format!("From a@b Mon Jan  1 00:00:00 2024\nFrom: Ann <ann@example.com>\nTo: bob@example.com\nSubject: Note {i}\nMessage-ID: <n{i}@example.com>\nDate: Mon, 1 Jan 2024 10:0{i}:00 +0000\n\nHello number {i}.\n\n"));
        }
        std::fs::write(&mbox, text).unwrap();
        crate::import(&mut lib, &[mbox], &crate::ImportOptions::default(), &crate::Silent).unwrap();
        lib.close(&crate::Silent).unwrap();
    }

    fn subjects(root: &Path) -> Vec<String> {
        let lib = Library::open(root, Access::Read, &crate::Silent).unwrap();
        let mut s: Vec<String> = lib.list(&[], None, 100).unwrap().into_iter().map(|r| r.subject).collect();
        s.sort();
        s
    }

    #[test]
    fn a_library_copied_elsewhere_reads_the_same() {
        let tmp = tempfile::tempdir().unwrap();
        let from = tmp.path().join("Library");
        scratch(&from);
        let before = subjects(&from);
        assert_eq!(before.len(), 5);
        let to = tmp.path().join("Elsewhere").join("Mail");
        let r = copy_library(&from, &to, &crate::Silent).unwrap();
        assert!(r.files > 0 && r.bytes > 0);
        assert_eq!(subjects(&to), before);
        assert_eq!(subjects(&from), before); // (the old one untouched until the next start)
        // the next start takes the copy and deletes the old one
        let dir = tmp.path().join("app");
        note_move(&dir, &from, &to, true).unwrap();
        let moved = finish_move_in(&dir).unwrap().unwrap();
        assert_eq!(moved.to, absolute(&to));
        assert_eq!(moved_to_in(&dir, &from), Some(absolute(&to)), "the old folder, even while it's being deleted");
        for _ in 0..100 {
            if !from.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!from.exists(), "the old library is deleted");
        assert_eq!(moved_to_in(&dir, &from), Some(absolute(&to)));
    }

    #[test]
    fn a_rename_at_the_next_start_moves_the_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let from = tmp.path().join("Library");
        scratch(&from);
        let before = subjects(&from);
        let to = tmp.path().join("New place");
        let c = check(&from, &to).unwrap();
        assert!(c.same_drive);
        assert!(!to.exists(), "the check leaves nothing behind");
        let dir = tmp.path().join("app");
        // (as Setup writes it for an upgrade: UTF-8 with a byte-order mark, CR LF)
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MOVE_FILE), format!("\u{feff}rename\r\n{}\r\n{}\r\n", from.display(), to.display())).unwrap();
        finish_move_in(&dir).unwrap().unwrap();
        assert!(!from.exists());
        assert_eq!(subjects(&to), before);
        assert!(finish_move_in(&dir).unwrap().is_none(), "done once");
    }

    #[test]
    fn folders_that_cant_hold_the_library_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let from = tmp.path().join("Library");
        scratch(&from);
        // other files there
        let busy = tmp.path().join("Busy");
        std::fs::create_dir_all(&busy).unwrap();
        std::fs::write(busy.join("notes.txt"), "mine").unwrap();
        assert!(check(&from, &busy).is_err());
        assert!(copy_library(&from, &busy, &crate::Silent).is_err());
        assert_eq!(std::fs::read_to_string(busy.join("notes.txt")).unwrap(), "mine");
        // inside the library, the library itself, a sync folder
        assert!(check(&from, &from.join("inside")).is_err());
        assert!(check(&from, &from).is_err());
        assert!(check(&from, &tmp.path().join("Dropbox").join("Mail")).is_err());
        assert!(!tmp.path().join("Dropbox").exists());
    }

    #[test]
    fn a_stopped_copy_leaves_the_old_library_and_no_copy() {
        struct StopSoon(std::sync::atomic::AtomicU32);
        impl Progress for StopSoon {
            fn report(&self, _: u64, _: u64, _: &str) {}
            fn canceled(&self) -> bool {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed) > 2
            }
        }
        let tmp = tempfile::tempdir().unwrap();
        let from = tmp.path().join("Library");
        scratch(&from);
        let before = subjects(&from);
        let to = tmp.path().join("Copy");
        let r = copy_library(&from, &to, &StopSoon(Default::default()));
        assert!(matches!(r, Err(Error::Canceled)), "{r:?}");
        assert!(!to.exists(), "the unfinished copy is deleted");
        assert_eq!(subjects(&from), before);
        // and a library in use can't be copied
        let held = Library::open(&from, Access::Write, &crate::Silent).unwrap();
        assert!(copy_library(&from, &tmp.path().join("Copy2"), &crate::Silent).is_err());
        drop(held);
    }
}
