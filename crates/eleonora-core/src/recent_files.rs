//! The files used most recently on this computer, newest first: the message window's Attach list.
//!
//! Each system keeps its own list, so this is per OS by nature (one function, a small part for
//! each):
//! - Windows: the shortcuts Explorer and programs leave in `%APPDATA%\Microsoft\Windows\Recent`,
//!   newest first by when the shortcut was written, each resolved by the shell's own
//!   `IShellLinkW`.
//! - The Mac: Spotlight's "last used" date (`kMDItemLastUsedDate`, what the Finder's Recents
//!   shows), through `mdfind`, for the last 30 days.
//! - Linux and the rest: the freedesktop.org list `~/.local/share/recently-used.xbel`, which GTK
//!   and KDE programs keep.
//!
//! Only regular files that still exist are listed (folders, programs, and files gone are left
//! out). Nothing leaves the computer, and the list is read only when the window asks for it.

use std::path::{Path, PathBuf};

use serde::Serialize;

/// A file used recently.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RecentFile {
    pub path: PathBuf,
    pub name: String,
    /// The folder it's in, for telling files of the same name apart.
    pub folder: String,
    pub size: u64,
    /// When it was used (Unix seconds), as the system recorded it.
    pub used: i64,
}

/// At most `limit` files used recently, newest first.
pub fn recent(limit: usize) -> Vec<RecentFile> {
    let mut found = system::used(limit * 4 + 20);
    found.sort_by(|a, b| b.1.cmp(&a.1));
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (path, used) in found {
        if out.len() >= limit {
            break;
        }
        let key = path.to_string_lossy().to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        if let Some(file) = described(&path, used) {
            out.push(file);
        }
    }
    out
}

/// A path as a `RecentFile`, when it's a regular file that's there and not a program.
fn described(path: &Path, used: i64) -> Option<RecentFile> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let name = path.file_name()?.to_string_lossy().into_owned();
    // (Windows' own shortcuts and Mac apps' insides aren't documents anyone attaches)
    let lower = name.to_lowercase();
    if lower.ends_with(".lnk") || lower.ends_with(".url") || lower == "desktop.ini" {
        return None;
    }
    Some(RecentFile {
        folder: path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        path: path.to_path_buf(),
        name,
        size: meta.len(),
        used,
    })
}

/// A file's modified time in Unix seconds.
#[cfg_attr(not(windows), allow(dead_code))]
fn modified(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

#[cfg(windows)]
mod system {
    use super::*;
    use windows::Win32::Foundation::MAX_PATH;
    use windows::Win32::Storage::FileSystem::WIN32_FIND_DATAW;
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, SLGP_RAWPATH, ShellLink};
    use windows::core::{HSTRING, Interface};

    /// The Recent folder's shortcuts, newest first, resolved to their files.
    pub fn used(limit: usize) -> Vec<(PathBuf, i64)> {
        let Some(appdata) = std::env::var_os("APPDATA") else { return Vec::new() };
        let folder = PathBuf::from(appdata).join(r"Microsoft\Windows\Recent");
        let Ok(entries) = std::fs::read_dir(&folder) else { return Vec::new() };
        let mut links: Vec<(PathBuf, i64)> = entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
            .filter_map(|e| Some((e.path(), modified(&e.metadata().ok()?))))
            .collect();
        links.sort_by(|a, b| b.1.cmp(&a.1));
        links.truncate(limit);
        // (COM on a thread of its own: the caller's thread may already have chosen another model)
        std::thread::spawn(move || {
            let started = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            let out = links.into_iter().filter_map(|(link, when)| Some((target(&link)?, when))).collect();
            if started {
                unsafe { CoUninitialize() };
            }
            out
        })
        .join()
        .unwrap_or_default()
    }

    /// Where a shortcut points (a file on this computer or the network), without searching for
    /// a moved target (no UI, no waiting on a missing drive).
    fn target(link: &Path) -> Option<PathBuf> {
        unsafe {
            let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let file: IPersistFile = shell.cast().ok()?;
            file.Load(&HSTRING::from(link.as_os_str()), STGM_READ).ok()?;
            let mut buf = [0u16; MAX_PATH as usize * 4];
            let mut data = WIN32_FIND_DATAW::default();
            shell.GetPath(&mut buf, &mut data, SLGP_RAWPATH.0 as u32).ok()?;
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            if len == 0 {
                return None;
            }
            let raw = String::from_utf16_lossy(&buf[..len]);
            // (a raw path may hold %USERPROFILE% and the like)
            Some(PathBuf::from(expand(&raw)))
        }
    }

    /// `%NAME%` replaced by the environment's value.
    fn expand(path: &str) -> String {
        let mut out = String::new();
        let mut rest = path;
        while let Some(start) = rest.find('%') {
            let Some(len) = rest[start + 1..].find('%') else { break };
            let name = &rest[start + 1..start + 1 + len];
            out.push_str(&rest[..start]);
            match std::env::var(name) {
                Ok(v) if !name.is_empty() => out.push_str(&v),
                _ => out.push_str(&rest[start..start + len + 2]),
            }
            rest = &rest[start + len + 2..];
        }
        out.push_str(rest);
        out
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::*;

    /// Spotlight's files used in the last 30 days, with when.
    pub fn used(_limit: usize) -> Vec<(PathBuf, i64)> {
        let query = "kMDItemLastUsedDate >= $time.today(-30) && kMDItemContentTypeTree != \"public.folder\" && kMDItemContentTypeTree != \"com.apple.application\"";
        let Ok(out) = std::process::Command::new("/usr/bin/mdfind").args(["-onlyin", &home(), "-attr", "kMDItemLastUsedDate", query]).output() else { return Vec::new() };
        String::from_utf8_lossy(&out.stdout).lines().filter_map(line).collect()
    }

    fn home() -> String {
        std::env::var("HOME").unwrap_or_else(|_| "/".into())
    }

    /// `<path>   kMDItemLastUsedDate = 2026-11-24 15:03:22 +0000`
    pub(super) fn line(l: &str) -> Option<(PathBuf, i64)> {
        let (path, rest) = l.rsplit_once("kMDItemLastUsedDate = ")?;
        let when = chrono::DateTime::parse_from_str(rest.trim(), "%Y-%m-%d %H:%M:%S %z").ok()?.timestamp();
        let path = path.trim_end();
        // (the Library and hidden folders are the system's own)
        if path.contains("/Library/") || path.split('/').any(|p| p.starts_with('.') && p.len() > 1) || path.contains(".app/") {
            return None;
        }
        Some((PathBuf::from(path), when))
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use super::*;

    /// The freedesktop.org recently used list.
    pub fn used(_limit: usize) -> Vec<(PathBuf, i64)> {
        let file = std::env::var_os("XDG_DATA_HOME")
            .filter(|d| !d.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .map(|d| d.join("recently-used.xbel"));
        let Some(text) = file.and_then(|f| std::fs::read_to_string(f).ok()) else { return Vec::new() };
        super::xbel(&text)
    }
}

/// The `<bookmark href="file:///…" modified="…" visited="…">` entries of an XBEL list, each with
/// its newest date.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn xbel(text: &str) -> Vec<(PathBuf, i64)> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_str(text);
    let mut out = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if e.local_name().into_inner() == "bookmark" => {
                let mut href = None;
                let mut when = 0;
                for a in e.attributes().flatten() {
                    let value = a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map(|v| v.to_string()).unwrap_or_default();
                    match a.key.local_name().into_inner() {
                        "href" => href = Some(value),
                        "added" | "modified" | "visited" => {
                            if let Ok(t) = chrono::DateTime::parse_from_rfc3339(&value) {
                                when = when.max(t.timestamp());
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(path) = href.as_deref().and_then(file_url_path) {
                    out.push((path, when));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// `file:///home/ann/My%20Notes.txt` → `/home/ann/My Notes.txt` (other kinds of address: none).
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn file_url_path(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?, 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    Some(PathBuf::from(String::from_utf8(out).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_xbel_list_gives_files_and_their_newest_dates() {
        let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<xbel version="1.0" xmlns:bookmark="http://www.freedesktop.org/standards/desktop-bookmarks">
  <bookmark href="file:///home/ann/My%20Notes.txt" added="2026-11-20T10:00:00Z" modified="2026-11-21T10:00:00Z" visited="2026-11-22T09:30:00.123456Z">
    <info/>
  </bookmark>
  <bookmark href="https://example.com/page" added="2026-11-20T10:00:00Z"/>
</xbel>"#;
        let found = xbel(text);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, PathBuf::from("/home/ann/My Notes.txt"));
        assert_eq!(found[0].1, chrono::DateTime::parse_from_rfc3339("2026-11-22T09:30:00Z").unwrap().timestamp());
    }

    #[test]
    fn only_files_that_are_there_are_listed() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("report.pdf");
        std::fs::write(&file, b"%PDF").unwrap();
        let d = described(&file, 5).unwrap();
        assert_eq!((d.name.as_str(), d.size, d.used), ("report.pdf", 4, 5));
        assert!(described(dir.path(), 5).is_none(), "a folder");
        assert!(described(&dir.path().join("gone.txt"), 5).is_none());
    }

    // (this computer's own list: run by hand to see it)
    #[test]
    #[ignore]
    fn this_computers_recent_files() {
        for f in recent(20) {
            println!("{}  {}  {}", f.used, f.size, f.path.display());
        }
    }
}
