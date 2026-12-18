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

/// What the clipboard holds as text: its HTML (a copied web page or message keeps its formatting)
/// and its plain words. For the message window's Edit ▸ Paste: a web view refuses a page reading
/// the clipboard when the command comes from the menu bar, so Eleonora reads it.
#[derive(Debug, Default, serde::Serialize)]
pub struct ClipText {
    pub html: Option<String>,
    pub text: Option<String>,
    /// A picture on the clipboard (a screenshot, a picture copied from a web page or a program),
    /// as a PNG `data:` address, so the menu's Paste can put it in the message as Ctrl+V does.
    pub picture: Option<String>,
}

/// A PNG as a `data:` address.
#[allow(dead_code)]
fn png_data_url(png: &[u8]) -> String {
    use base64::Engine;
    format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png))
}

/// Windows' device-independent bitmap (CF_DIB: a BITMAPINFOHEADER, its colors, then the pixels)
/// as a PNG: a file header put in front so the BMP reader takes it, then written as PNG.
#[allow(dead_code)]
fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let u32_at = |i: usize| u32::from_le_bytes([dib[i], dib[i + 1], dib[i + 2], dib[i + 3]]) as usize;
    let header = u32_at(0);
    let bits = u16::from_le_bytes([dib[14], dib[15]]) as usize;
    let compression = u32_at(16);
    let used = u32_at(32);
    let colors = 4 * if bits <= 8 && used == 0 { 1usize << bits } else { used };
    // (BI_BITFIELDS with the old header: three color masks follow it)
    let masks = if compression == 3 && header == 40 { 12 } else { 0 };
    let offset = 14 + header + masks + colors;
    if offset > 14 + dib.len() {
        return None;
    }
    let mut file = Vec::with_capacity(14 + dib.len());
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    file.extend_from_slice(&[0, 0, 0, 0]);
    file.extend_from_slice(&(offset as u32).to_le_bytes());
    file.extend_from_slice(dib);
    let picture = image::load_from_memory_with_format(&file, image::ImageFormat::Bmp).ok()?;
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

pub fn read_text() -> Result<ClipText> {
    system::read_text()
}

/// The files on the clipboard (copied in Explorer or the Finder, or with Eleonora's own Copy on
/// an attachment), for the message window's Paste from a menu, which attaches them as Ctrl+V
/// does. Folders are left out. None = nothing copied as files.
pub fn read_files() -> Result<Vec<PathBuf>> {
    Ok(system::read_files()?.into_iter().filter(|p| p.is_file()).collect())
}

/// The fragment of Windows' "HTML Format" (a header of byte offsets, then UTF-8).
#[allow(dead_code)]
fn html_fragment(raw: &[u8]) -> Option<String> {
    let head = String::from_utf8_lossy(&raw[..raw.len().min(400)]).into_owned();
    let at = |name: &str| head.lines().find_map(|l| l.strip_prefix(name)).and_then(|v| v.trim().parse::<usize>().ok());
    let (start, end) = match (at("StartFragment:"), at("EndFragment:")) {
        (Some(s), Some(e)) if s <= e && e <= raw.len() => (s, e),
        _ => match (at("StartHTML:"), at("EndHTML:")) {
            (Some(s), Some(e)) if s <= e && e <= raw.len() => (s, e),
            _ => return None,
        },
    };
    Some(String::from_utf8_lossy(&raw[start..end]).into_owned()).filter(|s| !s.trim().is_empty())
}

/// A URL's path with its %XX escapes turned back into characters.
#[allow(dead_code)]
fn percent_decoded(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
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

    /// Opens the clipboard, waiting a little while another program has it.
    unsafe fn open() -> Result<()> {
        for _ in 0..10 {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(());
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        Err(Error::Other("Another program is using the clipboard; try again.".into()))
    }

    pub fn read_files() -> Result<Vec<PathBuf>> {
        use windows::Win32::System::DataExchange::{GetClipboardData, IsClipboardFormatAvailable};
        use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
        let mut out = Vec::new();
        unsafe {
            if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_err() {
                return Ok(out);
            }
            open()?;
            if let Ok(h) = GetClipboardData(CF_HDROP.0 as u32) {
                let drop = HDROP(h.0);
                let count = DragQueryFileW(drop, u32::MAX, None);
                for i in 0..count {
                    let len = DragQueryFileW(drop, i, None) as usize;
                    let mut name = vec![0u16; len + 1];
                    let got = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                    out.push(PathBuf::from(String::from_utf16_lossy(&name[..got.min(len)])));
                }
            }
            let _ = CloseClipboard();
        }
        Ok(out)
    }

    pub fn read_text() -> Result<super::ClipText> {
        use windows::Win32::Foundation::HGLOBAL;
        use windows::Win32::System::DataExchange::{GetClipboardData, IsClipboardFormatAvailable};
        use windows::Win32::System::Memory::GlobalSize;
        const CF_UNICODETEXT: u32 = 13;
        let mut out = super::ClipText::default();
        unsafe {
            open()?;
            // (a format's bytes, read while the clipboard is open)
            let bytes = |format: u32| -> Option<Vec<u8>> {
                IsClipboardFormatAvailable(format).ok()?;
                let h = GetClipboardData(format).ok()?;
                let g = HGLOBAL(h.0);
                let size = GlobalSize(g);
                let p = GlobalLock(g) as *const u8;
                if p.is_null() {
                    return None;
                }
                let v = std::slice::from_raw_parts(p, size).to_vec();
                let _ = GlobalUnlock(g);
                Some(v)
            };
            let html = RegisterClipboardFormatW(w!("HTML Format"));
            if html != 0 {
                out.html = bytes(html).and_then(|b| super::html_fragment(&b));
            }
            out.text = bytes(CF_UNICODETEXT).map(|b| {
                let units: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|u| *u != 0).collect();
                String::from_utf16_lossy(&units)
            });
            // a picture: the PNG programs put there (browsers, Office), else the bitmap every
            // picture on Windows' clipboard has (screenshots), made a PNG
            const CF_DIB: u32 = 8;
            let png = RegisterClipboardFormatW(w!("PNG"));
            let picture = if png != 0 { bytes(png).filter(|b| b.starts_with(b"\x89PNG")) } else { None };
            let picture = picture.or_else(|| bytes(CF_DIB).and_then(|b| super::dib_to_png(&b)));
            out.picture = picture.map(|p| super::png_data_url(&p));
            let _ = CloseClipboard();
        }
        Ok(out)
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

    pub fn read_text() -> Result<super::ClipText> {
        use objc2_app_kit::{NSPasteboardTypeHTML, NSPasteboardTypePNG, NSPasteboardTypeString};
        #[allow(unused_unsafe)]
        let (html, text, png) = unsafe {
            let board = NSPasteboard::generalPasteboard();
            (
                board.stringForType(NSPasteboardTypeHTML).map(|s| s.to_string()),
                board.stringForType(NSPasteboardTypeString).map(|s| s.to_string()),
                board.dataForType(NSPasteboardTypePNG).map(|d| d.to_vec()),
            )
        };
        Ok(super::ClipText { html, text, picture: png.map(|p| super::png_data_url(&p)) })
    }

    /// The first file the Finder copied (its file URL; several copied files: the first only, for
    /// now: Cmd+V attaches them all).
    pub fn read_files() -> Result<Vec<PathBuf>> {
        use objc2_app_kit::NSPasteboardTypeFileURL;
        #[allow(unused_unsafe)]
        let url = unsafe { NSPasteboard::generalPasteboard().stringForType(NSPasteboardTypeFileURL).map(|s| s.to_string()) };
        Ok(url.and_then(|u| u.strip_prefix("file://").map(super::percent_decoded)).map(PathBuf::from).into_iter().collect())
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use std::path::PathBuf;

    use crate::error::{Error, Result};

    pub fn copy_files(_paths: &[PathBuf]) -> Result<()> {
        Err(Error::Other("Copying a file to the clipboard isn't built for this system yet: drag it out, or use Save.".into()))
    }

    pub fn read_text() -> Result<super::ClipText> {
        Err(Error::Other("Reading the clipboard from the menu isn't built for this system yet: paste with Ctrl+V.".into()))
    }

    pub fn read_files() -> Result<Vec<PathBuf>> {
        Ok(Vec::new())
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

#[cfg(test)]
mod picture_tests {
    /// A 2×1 24-bit bitmap as Windows puts it on the clipboard (CF_DIB) becomes a PNG of it.
    #[test]
    fn a_clipboard_bitmap_becomes_a_png() {
        let mut dib = Vec::new();
        for v in [40u32, 2, 1] {
            dib.extend_from_slice(&v.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        dib.extend_from_slice(&[0u8; 24]);
        // one row: blue, then red (BGR), padded to 4 bytes
        dib.extend_from_slice(&[255, 0, 0, 0, 0, 255, 0, 0]);
        let png = super::dib_to_png(&dib).expect("a PNG");
        let picture = image::load_from_memory(&png).unwrap().to_rgb8();
        assert_eq!(picture.dimensions(), (2, 1));
        assert_eq!(picture.get_pixel(0, 0).0, [0, 0, 255]);
        assert_eq!(picture.get_pixel(1, 0).0, [255, 0, 0]);
        assert!(super::png_data_url(&png).starts_with("data:image/png;base64,iVBOR"));
    }

    #[test]
    fn file_urls_are_decoded() {
        assert_eq!(super::percent_decoded("/Users/a/My%20Files/caf%C3%A9.pdf"), "/Users/a/My Files/café.pdf");
        assert_eq!(super::percent_decoded("/odd%2"), "/odd%2");
    }
}
