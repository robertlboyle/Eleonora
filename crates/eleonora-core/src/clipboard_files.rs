//! Putting files on the system's clipboard, so Paste in a folder, a message being written, Slack,
//! or Teams pastes the file itself. One call, `copy_files`, with a small part per system (the
//! clipboard's file formats are each system's own; no new library):
//!
//! - Windows: `CF_HDROP` (the list Explorer's Copy makes) plus "Preferred DropEffect" = copy.
//! - The Mac: the general pasteboard with each file's URL (what the Finder's Copy writes).
//! - Linux and the rest: not yet (the clipboard there belongs to the window toolkit); said plainly.

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// Puts these files on the clipboard (replacing what was there).
pub fn copy_files(paths: &[PathBuf]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    for p in paths {
        if !p.exists() {
            return Err(Error::Other(format!("{} isn't there to copy.", p.display())));
        }
    }
    system::copy_files(paths)
}

#[allow(dead_code)]
fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

#[cfg(windows)]
mod system {
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;

    use windows::core::w;
    use windows::Win32::Foundation::{HANDLE, POINT};
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::CF_HDROP;
    use windows::Win32::UI::Shell::DROPFILES;

    use crate::error::{Error, Result};

    /// A block of global memory holding `bytes` (the clipboard takes it over once set).
    fn global(bytes: &[u8]) -> Result<HANDLE> {
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).map_err(|e| Error::Other(format!("No memory for the clipboard: {e}")))?;
            let p = GlobalLock(h) as *mut u8;
            if p.is_null() {
                return Err(Error::Other("The clipboard's memory couldn't be used.".into()));
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
            let _ = GlobalUnlock(h);
            Ok(HANDLE(h.0))
        }
    }

    pub fn copy_files(paths: &[PathBuf]) -> Result<()> {
        // DROPFILES, then each path in UTF-16 ending in a zero, then one more zero
        let head = std::mem::size_of::<DROPFILES>();
        let mut names: Vec<u16> = Vec::new();
        for p in paths {
            names.extend(super::absolute(p).as_os_str().encode_wide());
            names.push(0);
        }
        names.push(0);
        let drop = DROPFILES { pFiles: head as u32, pt: POINT { x: 0, y: 0 }, fNC: false.into(), fWide: true.into() };
        let mut bytes = vec![0u8; head + names.len() * 2];
        unsafe { std::ptr::copy_nonoverlapping(&drop as *const DROPFILES as *const u8, bytes.as_mut_ptr(), head) };
        for (i, c) in names.iter().enumerate() {
            bytes[head + i * 2..head + i * 2 + 2].copy_from_slice(&c.to_le_bytes());
        }
        unsafe {
            // (another program may hold the clipboard for a moment)
            let mut opened = false;
            for _ in 0..10 {
                if OpenClipboard(None).is_ok() {
                    opened = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
            if !opened {
                return Err(Error::Other("Another program is using the clipboard; try again.".into()));
            }
            let done = (|| -> Result<()> {
                EmptyClipboard().map_err(|e| Error::Other(format!("The clipboard couldn't be cleared: {e}")))?;
                SetClipboardData(CF_HDROP.0 as u32, Some(global(&bytes)?)).map_err(|e| Error::Other(format!("The files couldn't be put on the clipboard: {e}")))?;
                // copy, not move, when pasted in Explorer
                let effect = RegisterClipboardFormatW(w!("Preferred DropEffect"));
                if effect != 0 {
                    let _ = SetClipboardData(effect, Some(global(&1u32.to_le_bytes())?));
                }
                Ok(())
            })();
            let _ = CloseClipboard();
            done
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use std::path::PathBuf;

    use objc2::rc::Retained;
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{NSPasteboard, NSPasteboardWriting};
    use objc2_foundation::{NSArray, NSString, NSURL};

    use crate::error::{Error, Result};

    pub fn copy_files(paths: &[PathBuf]) -> Result<()> {
        let urls: Vec<Retained<ProtocolObject<dyn NSPasteboardWriting>>> = paths
            .iter()
            .map(|p| ProtocolObject::from_retained(NSURL::fileURLWithPath(&NSString::from_str(&super::absolute(p).to_string_lossy()))))
            .collect();
        let list = NSArray::from_retained_slice(&urls);
        #[allow(unused_unsafe)]
        let ok = unsafe {
            let board = NSPasteboard::generalPasteboard();
            board.clearContents();
            board.writeObjects(&list)
        };
        if ok {
            Ok(())
        } else {
            Err(Error::Other("The files couldn't be put on the clipboard.".into()))
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use std::path::PathBuf;

    use crate::error::{Error, Result};

    pub fn copy_files(_paths: &[PathBuf]) -> Result<()> {
        Err(Error::Other("Copying a file to the clipboard isn't built for this system yet: drag it out, or use Save.".into()))
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_file_goes_on_the_clipboard_as_a_file_list() {
        use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard};
        use windows::Win32::System::Ole::CF_HDROP;
        let dir = std::env::temp_dir().join(format!("eleonora-clip-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("report.pdf");
        std::fs::write(&f, b"x").unwrap();
        copy_files(&[f.clone()]).unwrap();
        unsafe {
            assert!(IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok());
            OpenClipboard(None).unwrap();
            assert!(GetClipboardData(CF_HDROP.0 as u32).is_ok());
            let _ = CloseClipboard();
        }
        assert!(copy_files(&[dir.join("missing.pdf")]).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
