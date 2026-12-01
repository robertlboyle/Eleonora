//! The main window opens where it was last closed: its size and place, and maximized when it was.
//! Kept in `window.json` in Eleonora's own folder (this computer's, never in the library: another
//! computer has other screens). A Windows shortcut set to Run: Maximized opens it maximized too.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{Manager, PhysicalPosition, PhysicalSize, WebviewWindow};

/// The window as last seen: its place and size when neither maximized nor minimized (what
/// un-maximizing goes back to), and whether it's maximized. Physical pixels.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

/// The place seen last while Eleonora runs (saved when it closes).
static LAST: Mutex<Option<Place>> = Mutex::new(None);

fn file() -> Option<std::path::PathBuf> {
    eleonora_core::library::app_data_dir().map(|d| d.join("window.json"))
}

fn saved() -> Option<Place> {
    serde_json::from_slice(&std::fs::read(file()?).ok()?).ok()
}

/// How much of `place` a screen shows (in square pixels).
fn overlap(place: &Place, x: i32, y: i32, width: u32, height: u32) -> i64 {
    let left = place.x.max(x) as i64;
    let top = place.y.max(y) as i64;
    let right = (place.x as i64 + place.width as i64).min(x as i64 + width as i64);
    let bottom = (place.y as i64 + place.height as i64).min(y as i64 + height as i64);
    if right <= left || bottom <= top { 0 } else { (right - left) * (bottom - top) }
}

/// `place` moved and sized to be seen: kept as it is when a screen shows its title bar (a strip
/// across its top, 200 pixels at least), else put on the screen showing most of it (or the first),
/// no bigger than that screen and centered on it. `screens` = (x, y, width, height).
pub fn on_screen(place: Place, screens: &[(i32, i32, u32, u32)]) -> Place {
    if screens.is_empty() {
        return place;
    }
    let title = Place { height: 40.min(place.height), width: place.width.min(200.max(place.width / 3)), ..place };
    let shown = screens.iter().any(|&(x, y, w, h)| overlap(&title, x, y, w, h) >= i64::from(title.width) * i64::from(title.height) / 2);
    if shown {
        return place;
    }
    let &(x, y, w, h) = screens.iter().max_by_key(|&&(x, y, w, h)| overlap(&place, x, y, w, h)).unwrap();
    let width = place.width.min(w);
    let height = place.height.min(h);
    Place { x: x + ((w - width) / 2) as i32, y: y + ((h - height) / 2) as i32, width, height, maximized: place.maximized }
}

/// Puts the new main window (made hidden) where it was, then shows it.
pub fn restore(window: &WebviewWindow) {
    let screens: Vec<(i32, i32, u32, u32)> = window
        .available_monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| {
            let a = m.work_area();
            (a.position.x, a.position.y, a.size.width, a.size.height)
        })
        .collect();
    let mut maximize = eleonora_core::start_state::asked_maximized();
    if let Some(place) = saved() {
        let place = on_screen(place, &screens);
        let _ = window.set_size(PhysicalSize::new(place.width.max(400), place.height.max(300)));
        let _ = window.set_position(PhysicalPosition::new(place.x, place.y));
        maximize |= place.maximized;
        *LAST.lock().unwrap() = Some(place);
    }
    if maximize {
        let _ = window.maximize();
    }
    let _ = window.show();
    let _ = window.set_focus();
}

/// The window moved or changed size: remembered (its normal place only while it's neither
/// maximized nor minimized).
pub fn seen(window: &tauri::Window) {
    if window.is_minimized().unwrap_or(false) || !window.is_visible().unwrap_or(true) {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    let mut last = LAST.lock().unwrap();
    let mut place = last.unwrap_or_default();
    place.maximized = maximized;
    if !maximized {
        if let (Ok(at), Ok(size)) = (window.outer_position(), window.inner_size()) {
            place.x = at.x;
            place.y = at.y;
            place.width = size.width;
            place.height = size.height;
        }
    }
    if place.width > 0 && place.height > 0 {
        *last = Some(place);
    }
}

/// Saves where the window was (Eleonora closing).
pub fn save(app: &tauri::AppHandle) {
    if let Some(window) = app.get_webview_window("main").map(|w| w.as_ref().window()) {
        seen(&window);
    }
    let (Some(place), Some(file)) = (*LAST.lock().unwrap(), file()) else { return };
    if let Ok(bytes) = serde_json::to_vec_pretty(&place) {
        let _ = std::fs::write(file, bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: (i32, i32, u32, u32) = (0, 0, 1920, 1040);

    #[test]
    fn a_window_on_the_screen_stays_where_it_was() {
        let p = Place { x: 100, y: 80, width: 1200, height: 800, maximized: false };
        assert_eq!(on_screen(p, &[SCREEN]), p);
    }

    #[test]
    fn a_window_on_a_screen_gone_comes_back_centered_and_no_bigger_than_the_screen() {
        // (a second screen on the right, unplugged since)
        let p = Place { x: 2500, y: 100, width: 2400, height: 900, maximized: true };
        let q = on_screen(p, &[SCREEN]);
        assert_eq!((q.width, q.height), (1920, 900));
        assert_eq!((q.x, q.y), (0, 70));
        assert!(q.maximized);
    }

    #[test]
    fn a_title_bar_above_the_top_of_the_screen_is_brought_down() {
        let p = Place { x: 100, y: -500, width: 800, height: 600, maximized: false };
        let q = on_screen(p, &[SCREEN]);
        assert!(q.y >= 0);
    }
}
