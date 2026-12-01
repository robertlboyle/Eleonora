//! Notes when the window's main thread stops answering, and what it was doing. Every piece of work
//! the main thread does for Eleonora (a window or menu event, a change to the menu bar, dragging
//! files out) says what it is (`doing`); a watcher thread asks the main thread for a heartbeat every
//! two seconds, and when none comes for 10 seconds it writes what the main thread was in, and the
//! few things it did before, to `main-thread.log` in Eleonora's own folder. Nothing leaves the
//! computer: the file is there for the user to send with a bug report.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

/// What the main thread is in now: (what, since when, ms).
static NOW: Mutex<Option<(String, i64)>> = Mutex::new(None);
/// The last things it finished: (what, started, took ms).
static DONE: Mutex<VecDeque<(String, i64, i64)>> = Mutex::new(VecDeque::new());
/// When the main thread last answered (ms).
static BEAT: AtomicI64 = AtomicI64::new(0);

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Marks the main thread as doing `what` until the value returned is dropped.
pub struct Doing(i64);

pub fn doing(what: impl Into<String>) -> Doing {
    let at = now_ms();
    if let Ok(mut n) = NOW.lock() {
        *n = Some((what.into(), at));
    }
    Doing(at)
}

impl Drop for Doing {
    fn drop(&mut self) {
        let took = now_ms() - self.0;
        let finished = NOW.lock().ok().and_then(|mut n| n.take());
        if let (Some((what, at)), Ok(mut done)) = (finished, DONE.lock()) {
            done.push_back((what, at, took));
            while done.len() > 12 {
                done.pop_front();
            }
        }
    }
}

fn clock(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms).map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S%.3f").to_string()).unwrap_or_default()
}

fn write(line: &str) {
    let Some(dir) = eleonora_core::library::app_data_dir() else { return };
    let path = dir.join("main-thread.log");
    // (kept small: started again past 1 MB)
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

/// Starts the watcher (once, after the main window is made).
pub fn start(app: &tauri::AppHandle) {
    BEAT.store(now_ms(), Ordering::Relaxed);
    let app = app.clone();
    std::thread::Builder::new()
        .name("main-thread watch".into())
        .spawn(move || {
            let mut stuck_since: Option<i64> = None;
            loop {
                std::thread::sleep(Duration::from_secs(2));
                let _ = app.run_on_main_thread(|| BEAT.store(now_ms(), Ordering::Relaxed));
                let quiet = now_ms() - BEAT.load(Ordering::Relaxed);
                match (quiet > 10_000, stuck_since) {
                    (true, None) => {
                        stuck_since = Some(BEAT.load(Ordering::Relaxed));
                        let in_now = NOW.lock().ok().and_then(|n| n.clone());
                        let mut text = format!(
                            "{} The window's main thread hasn't answered for {} s (Eleonora {}). ",
                            clock(now_ms()),
                            quiet / 1000,
                            env!("CARGO_PKG_VERSION")
                        );
                        match in_now {
                            Some((what, at)) => text.push_str(&format!("It is in: {what} (since {}, {} s).", clock(at), (now_ms() - at) / 1000)),
                            None => text.push_str("It isn't in anything Eleonora marks (Windows, the web view, or a menu open)."),
                        }
                        text.push_str(" Before that:");
                        for (what, at, took) in DONE.lock().map(|d| d.clone()).unwrap_or_default() {
                            text.push_str(&format!("\n    {} {what} ({took} ms)", clock(at)));
                        }
                        write(&text);
                    }
                    (false, Some(since)) => {
                        write(&format!("{} The main thread answers again, after {} s.", clock(now_ms()), (now_ms() - since) / 1000));
                        stuck_since = None;
                    }
                    _ => {}
                }
            }
        })
        .ok();
}
