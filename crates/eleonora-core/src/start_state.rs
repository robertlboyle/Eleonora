//! How the system asked for the program's first window to be shown: a Windows shortcut set to
//! Run: Maximized (Properties ▸ Shortcut ▸ Run) passes SW_SHOWMAXIMIZED in the process's start-up
//! information, which a window made by Tauri doesn't follow by itself.

/// The shortcut or program that started this one asked for a maximized window.
#[cfg(windows)]
pub fn asked_maximized() -> bool {
    use windows::Win32::System::Threading::{GetStartupInfoW, STARTF_USESHOWWINDOW, STARTUPINFOW};
    let mut info = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    // SAFETY: fills the structure given, sized above
    unsafe { GetStartupInfoW(&mut info) };
    // (SW_SHOWMAXIMIZED = 3)
    (info.dwFlags.0 & STARTF_USESHOWWINDOW.0) != 0 && info.wShowWindow == 3
}

/// Other systems have no such setting.
#[cfg(not(windows))]
pub fn asked_maximized() -> bool {
    false
}
