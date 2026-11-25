//! Online meeting links: found in an event's place or notes (a Zoom or Webex meeting typed into
//! an Outlook appointment has no "online meeting" of its own), and Zoom links opened in the Zoom
//! app when it's installed, else in the browser. Webex documents no link that opens its app
//! directly: its links open its join page in the browser, which offers to open the Webex app
//! when it's installed.
//!
//! A Zoom link `https://<host>.zoom.us/j/<id>?pwd=<passcode>` becomes the Zoom app's own
//! `zoommtg://<host>/join?action=join&confno=<id>&pwd=<passcode>`, which the app opens straight
//! into the meeting, without the browser page that asks to open Zoom. Whether the app is there is
//! asked of the system each time (Windows: who opens `zoommtg:` links; the Mac: zoom.us.app;
//! Linux: the desktop's handler for `zoommtg:`), so a link never goes to a program that isn't
//! there.

/// The hosts of meeting services whose links are taken as a meeting's link.
fn meeting_host(host: &str, path: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let under = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    let path = path.to_ascii_lowercase();
    ((under("zoom.us") || under("zoomgov.com") || under("zoom.com")) && (path.starts_with("/j/") || path.starts_with("/w/") || path.starts_with("/my/")))
        || (under("teams.microsoft.com") && path.starts_with("/l/meetup-join"))
        || (under("teams.live.com") && path.starts_with("/meet"))
        || (host == "meet.google.com" && path.len() > 4)
        || (under("webex.com") && (path.starts_with("/meet") || path.starts_with("/join") || path.contains("j.php") || path.starts_with("/wbxmjs/joinservice") || path.starts_with("/webappng/sites/")))
}

/// The first online meeting's link (Zoom, Teams, Google Meet, Webex) in a text, if any.
pub fn find_join_link(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    while let Some(at) = lower[from..].find("https://").map(|i| i + from) {
        let end = text[at..].find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`')).map_or(text.len(), |i| i + at);
        let link = text[at..end].trim_end_matches(['.', ',', ';', ':', ')', ']', '}', '!', '?']);
        if let Ok(url) = url::Url::parse(link) {
            if url.host_str().is_some_and(|h| meeting_host(h, url.path())) {
                return Some(link.to_string());
            }
        }
        from = end.max(at + 8);
    }
    None
}

/// A Zoom meeting link as the Zoom app's own link, or None when it isn't one the app can join
/// directly (a personal link by name, `/my/…`, is left to Zoom's web page).
pub fn zoom_app_link(link: &str) -> Option<String> {
    let url = url::Url::parse(link.trim()).ok()?;
    if url.scheme() != "https" {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if !["zoom.us", "zoomgov.com", "zoom.com"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}"))) {
        return None;
    }
    let mut parts = url.path_segments()?;
    if !matches!(parts.next(), Some("j" | "w")) {
        return None;
    }
    let id = parts.next()?;
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut app = url::Url::parse(&format!("zoommtg://{host}/join")).ok()?;
    {
        let mut q = app.query_pairs_mut();
        q.append_pair("action", "join").append_pair("confno", id);
        // (the passcode and a registration's token, when the link carries them)
        for (key, value) in url.query_pairs() {
            if matches!(key.as_ref(), "pwd" | "tk") && !value.is_empty() {
                q.append_pair(&key, &value);
            }
        }
    }
    Some(app.to_string())
}

/// Whether the Zoom app is installed on this computer (it opens `zoommtg:` links).
pub fn zoom_app_installed() -> bool {
    #[cfg(windows)]
    {
        use windows::core::{w, PWSTR};
        use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_IS_PROTOCOL, ASSOCSTR_EXECUTABLE};
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: the buffer and its length are ours and stay alive for the call.
        let ok = unsafe { AssocQueryStringW(ASSOCF_IS_PROTOCOL, ASSOCSTR_EXECUTABLE, w!("zoommtg"), None, Some(PWSTR(buf.as_mut_ptr())), &mut len) }.is_ok();
        let exe = String::from_utf16_lossy(&buf[..(len as usize).saturating_sub(1).min(buf.len())]);
        ok && !exe.trim().is_empty() && std::path::Path::new(exe.trim()).exists()
    }
    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
        std::path::Path::new("/Applications/zoom.us.app").exists() || home.is_some_and(|h| h.join("Applications/zoom.us.app").exists())
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android"), not(target_os = "ios")))]
    {
        std::process::Command::new("xdg-mime")
            .args(["query", "default", "x-scheme-handler/zoommtg"])
            .output()
            .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty())
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        // (a phone hands zoom.us links to its Zoom app by itself)
        false
    }
}

/// Opens a web link: a Zoom meeting in the Zoom app when it's installed, anything else (or Zoom
/// without the app) in the browser. Says which: "Zoom" or "browser".
pub fn open(link: &str) -> std::io::Result<&'static str> {
    if let Some(app) = zoom_app_link(link).filter(|_| zoom_app_installed()) {
        crate::graph::open_browser(&app)?;
        return Ok("Zoom");
    }
    crate::graph::open_browser(link)?;
    Ok("browser")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoom_link_becomes_the_apps_own() {
        assert_eq!(
            zoom_app_link("https://us02web.zoom.us/j/85512345678?pwd=AbC123.1&from=addon").as_deref(),
            Some("zoommtg://us02web.zoom.us/join?action=join&confno=85512345678&pwd=AbC123.1")
        );
        assert_eq!(zoom_app_link("https://zoom.us/w/99887766?tk=t0k").as_deref(), Some("zoommtg://zoom.us/join?action=join&confno=99887766&tk=t0k"));
        assert_eq!(zoom_app_link("https://zoomgov.com/j/1234567890").as_deref(), Some("zoommtg://zoomgov.com/join?action=join&confno=1234567890"));
        // (not a meeting, or not Zoom's)
        assert_eq!(zoom_app_link("https://zoom.us/my/someone"), None);
        assert_eq!(zoom_app_link("https://zoom.us/pricing"), None);
        assert_eq!(zoom_app_link("https://notzoom.us/j/123"), None);
        assert_eq!(zoom_app_link("https://zoom.us.evil.example/j/123"), None);
        assert_eq!(zoom_app_link("http://zoom.us/j/123"), None);
        assert_eq!(zoom_app_link("https://zoom.us/j/12a"), None);
    }

    #[test]
    fn a_meeting_link_is_found_in_a_place_or_notes() {
        assert_eq!(find_join_link("https://us06web.zoom.us/j/81234567890?pwd=xyz").as_deref(), Some("https://us06web.zoom.us/j/81234567890?pwd=xyz"));
        assert_eq!(
            find_join_link("Join Zoom Meeting\r\nhttps://zoom.us/j/123456789 (Meeting ID: 123 456 789).").as_deref(),
            Some("https://zoom.us/j/123456789")
        );
        assert_eq!(find_join_link("See https://example.com/agenda then <https://meet.google.com/abc-defg-hij>").as_deref(), Some("https://meet.google.com/abc-defg-hij"));
        // (Webex: a Personal Room, a scheduled meeting)
        assert_eq!(find_join_link("Location: https://acme.webex.com/meet/jdoe").as_deref(), Some("https://acme.webex.com/meet/jdoe"));
        assert_eq!(
            find_join_link("Join meeting https://acme.webex.com/acme/j.php?MTID=m0123456789abcdef Meeting number: 2551 123 4567").as_deref(),
            Some("https://acme.webex.com/acme/j.php?MTID=m0123456789abcdef")
        );
        assert_eq!(find_join_link("https://www.webex.com/pricing"), None);
        assert_eq!(find_join_link("Room 4B, https://zoom.us/pricing"), None);
        assert_eq!(find_join_link("Conference room"), None);
    }

    /// Whether this computer has the Zoom app (run by hand: `cargo test -p eleonora-core zoom_here -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn zoom_here() {
        println!("Zoom app installed: {}", zoom_app_installed());
    }
}
