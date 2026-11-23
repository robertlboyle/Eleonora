//! Moving a file to the system's Recycle Bin / Trash, so it can still be restored. One call,
//! `to_trash`, with a small part for each system (per OS by nature: each keeps its own trash):
//!
//! - Windows: the shell's own Recycle Bin (`SHFileOperationW` with "allow undo", no dialogs).
//! - The Mac: the user's Trash folder, `~/.Trash` (a name already there gets " (2)", " (3)"…).
//! - Linux and the rest: the freedesktop.org trash, `$XDG_DATA_HOME/Trash` (else
//!   `~/.local/share/Trash`): the file in `files/` and its `.trashinfo` in `info/`, so file
//!   managers list it and can put it back.
//!
//! A file that's gone already counts as done. A file the trash can't take (another drive than the
//! trash on the Mac or Linux) is an error: nothing is ever deleted outright here.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Moves `path` to the trash. Ok when it's there (or was gone already).
pub fn to_trash(path: &Path) -> Result<()> {
    if std::fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    // (a read-only file is still moved: the flag goes with it; Windows' Recycle Bin takes it as is)
    system::to_trash(path)
}

/// A free name for `name` in `dir`: itself, else "stem (2).ext", "stem (3).ext"…
#[cfg_attr(windows, allow(dead_code))]
fn free_name(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = name.rsplit_once('.').filter(|(s, _)| !s.is_empty()).map(|(s, e)| (s.to_string(), format!(".{e}"))).unwrap_or((name.to_string(), String::new()));
    (1..)
        .map(|n| dir.join(if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") }))
        .find(|p| std::fs::symlink_metadata(p).is_err())
        .unwrap_or_else(|| dir.join(name))
}

#[cfg_attr(windows, allow(dead_code))]
fn io(what: &str, path: &Path, e: std::io::Error) -> Error {
    Error::Other(format!("{what} {}: {e}", path.display()))
}

#[cfg(windows)]
mod system {
    use super::*;
    use windows::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW};
    use windows::core::PCWSTR;

    pub fn to_trash(path: &Path) -> Result<()> {
        use std::os::windows::ffi::OsStrExt;
        let full = std::path::absolute(path).map_err(|e| io("finding", path, e))?;
        // a list of names, each ended by a 0, the list by another 0
        let mut from: Vec<u16> = full.as_os_str().encode_wide().collect();
        from.extend([0, 0]);
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: PCWSTR(from.as_ptr()),
            fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_SILENT.0 | FOF_NOERRORUI.0) as u16,
            ..Default::default()
        };
        let code = unsafe { SHFileOperationW(&mut op) };
        if code != 0 || op.fAnyOperationsAborted.as_bool() {
            return Err(Error::Other(format!("{} couldn't be moved to the Recycle Bin (Windows answered {code:#x})", full.display())));
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::*;

    pub fn to_trash(path: &Path) -> Result<()> {
        let home = std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| Error::Other("there's no home folder for the Trash".into()))?;
        let trash = home.join(".Trash");
        std::fs::create_dir_all(&trash).map_err(|e| io("making", &trash, e))?;
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let to = free_name(&trash, &name);
        std::fs::rename(path, &to).map_err(|e| io("moving to the Trash", path, e))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use super::*;

    /// `$XDG_DATA_HOME/Trash`, else `~/.local/share/Trash`.
    fn trash_dir() -> Result<PathBuf> {
        if let Some(d) = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()) {
            return Ok(PathBuf::from(d).join("Trash"));
        }
        let home = std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| Error::Other("there's no home folder for the trash".into()))?;
        Ok(home.join(".local/share/Trash"))
    }

    pub fn to_trash(path: &Path) -> Result<()> {
        let trash = trash_dir()?;
        let (files, info) = (trash.join("files"), trash.join("info"));
        for d in [&files, &info] {
            std::fs::create_dir_all(d).map_err(|e| io("making", d, e))?;
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
        let to = free_name(&files, &name);
        let stored = to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(name);
        let full = std::path::absolute(path).map_err(|e| io("finding", path, e))?;
        // where it was, percent-encoded as the spec asks, and when (local time, no zone)
        let original: String = full
            .to_string_lossy()
            .bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect();
        let when = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
        let info_file = info.join(format!("{stored}.trashinfo"));
        std::fs::write(&info_file, format!("[Trash Info]\nPath={original}\nDeletionDate={when}\n")).map_err(|e| io("writing", &info_file, e))?;
        if let Err(e) = std::fs::rename(path, &to) {
            let _ = std::fs::remove_file(&info_file);
            return Err(io("moving to the trash", path, e));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_free_name_numbers_from_two() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(free_name(dir.path(), "a.jpg"), dir.path().join("a.jpg"));
        std::fs::write(dir.path().join("a.jpg"), "x").unwrap();
        assert_eq!(free_name(dir.path(), "a.jpg"), dir.path().join("a (2).jpg"));
    }

    #[test]
    fn a_file_already_gone_is_done() {
        assert!(to_trash(Path::new("this file is not there.txt")).is_ok());
    }

    // (moves a real file to this computer's Recycle Bin / Trash: run by hand)
    #[test]
    #[ignore]
    fn a_file_goes_to_the_trash() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Eleonora recycle test.txt");
        std::fs::write(&file, "a test file from Eleonora's recycle.rs: delete me").unwrap();
        to_trash(&file).unwrap();
        assert!(!file.exists());
    }
}
