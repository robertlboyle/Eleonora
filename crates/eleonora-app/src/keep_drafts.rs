//! Messages being written kept across a close for an upgrade.
//!
//! Whatever is about to close Eleonora (`scripts\install-dev.ps1`, Setup, Restart Now for an
//! update) first writes `keep-drafts-now` in Eleonora's folder (or, from inside, the window does
//! it itself). The window saves every message being written as a draft, notes their ids in
//! `reopen-drafts.json`, and writes `drafts-kept`, which the closer waits for (15 s at most). The
//! next start opens those drafts again, where they were being written.

use std::path::PathBuf;

fn file(name: &str) -> Option<PathBuf> {
    eleonora_core::library::app_data_dir().map(|d| d.join(name))
}

/// The request a closer leaves for the window.
pub fn asked() -> Option<PathBuf> {
    file("keep-drafts-now")
}

/// Notes the drafts to open at the next start (added to any noted before and not opened yet),
/// then says they're kept.
pub fn kept(ids: &[i64]) -> Result<(), String> {
    let path = file("reopen-drafts.json").ok_or("Eleonora's folder wasn't found")?;
    let mut all = take_from(&path);
    for id in ids {
        if !all.contains(id) {
            all.push(*id);
        }
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if !all.is_empty() {
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(&all).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    }
    if let Some(done) = file("drafts-kept") {
        std::fs::write(done, ids.len().to_string()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The drafts to open again at this start (and forgets them).
pub fn take() -> Vec<i64> {
    file("reopen-drafts.json").map(|p| take_from(&p)).unwrap_or_default()
}

fn take_from(path: &std::path::Path) -> Vec<i64> {
    let ids = std::fs::read(path).ok().and_then(|b| serde_json::from_slice::<Vec<i64>>(&b).ok()).unwrap_or_default();
    let _ = std::fs::remove_file(path);
    ids
}
