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

/// The meeting service a link joins, by its host and path, or None when it isn't a meeting's
/// link (a service's home page, sign-in, or help page isn't). Services that have shut down
/// (BlueJeans, Skype, Amazon Chime, Microsoft Live Meeting) are left out: their links lead
/// nowhere. The window's `meetingKind` (calendar.js) names the same services by host.
pub fn meeting_service(host: &str, path: &str) -> Option<&'static str> {
    let host = host.to_ascii_lowercase();
    let under = |domain: &str| host == domain || host.ends_with(&format!(".{domain}"));
    let path = path.to_ascii_lowercase();
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let starts = |prefixes: &[&str]| prefixes.iter().any(|p| path.starts_with(p));
    // something after the host (a room or meeting), not the service's own pages
    let room = !segments.is_empty() && !matches!(segments[0], "about" | "blog" | "help" | "support" | "pricing" | "login" | "signin" | "signup" | "download" | "features" | "install" | "privacy" | "terms" | "legal" | "contact");
    Some(match () {
        _ if (under("zoom.us") || under("zoomgov.com") || under("zoom.com")) && starts(&["/j/", "/w/", "/my/", "/wc/join/"]) => "Zoom",
        _ if (under("teams.microsoft.com") || under("teams.cloud.microsoft")) && starts(&["/l/meetup-join", "/meet/"]) => "Microsoft Teams",
        _ if under("teams.live.com") && path.starts_with("/meet") => "Microsoft Teams",
        _ if host == "meet.google.com" && path.len() > 4 => "Google Meet",
        _ if under("webex.com") && (starts(&["/meet", "/join", "/wbxmjs/joinservice", "/webappng/sites/"]) || path.contains("j.php")) => "Webex",
        _ if (under("gotomeeting.com") && starts(&["/join/", "/install/"])) || (host == "meet.goto.com" && room) || (host == "app.goto.com" && path.starts_with("/meeting/")) || (under("gotomeet.me") && room) => "GoTo Meeting",
        _ if under("gotowebinar.com") && path.starts_with("/join/") => "GoTo Webinar",
        _ if (host == "meetings.ringcentral.com" && starts(&["/j/", "/join"])) || (matches!(host.as_str(), "v.ringcentral.com" | "video.ringcentral.com") && path.starts_with("/join/")) => "RingCentral Video",
        _ if (host.starts_with("meet.zoho.") || host.starts_with("meeting.zoho.")) && room => "Zoho Meeting",
        _ if host == "join.me" && room => "join.me",
        _ if host == "meet.jit.si" && room => "Jitsi Meet",
        _ if host == "8x8.vc" && room => "8x8 Meet",
        _ if under("whereby.com") && segments.len() == 1 && room && !matches!(segments[0], "information" | "user" | "org") => "Whereby",
        _ if host == "app.slack.com" && path.starts_with("/huddle/") => "Slack huddle",
        _ if under("pexip.me") && room => "Pexip",
        _ if under("daily.co") && !matches!(host.as_str(), "daily.co" | "www.daily.co" | "docs.daily.co" | "dashboard.daily.co") && room => "Daily",
        _ if under("bigmarker.com") && segments.len() >= 2 && room => "BigMarker",
        _ if under("streamyard.com") && segments.len() == 1 && (8..=12).contains(&segments[0].len()) && segments[0].bytes().all(|b| b.is_ascii_alphanumeric()) => "StreamYard",
        _ if host == "meetings.dialpad.com" && room => "Dialpad Meetings",
        _ if host == "call.lifesizecloud.com" && room => "Lifesize",
        _ if under("livestorm.co") && path.contains("/live") => "Livestorm",
        _ if under("adobeconnect.com") && !matches!(host.as_str(), "adobeconnect.com" | "www.adobeconnect.com") && room => "Adobe Connect",
        _ if under("clickmeeting.com") && !matches!(host.as_str(), "clickmeeting.com" | "www.clickmeeting.com" | "knowledge.clickmeeting.com") && room => "ClickMeeting",
        _ if under("join.gong.io") && room => "Gong",
        _ if host == "join.freeconferencecall.com" && room => "FreeConferenceCall",
        _ if host == "app.gather.town" && path.starts_with("/app/") => "Gather",
        _ if under("riverside.fm") && path.starts_with("/studio/") => "Riverside",
        _ if (host == "event.demio.com" || host == "my.demio.com") && path.starts_with("/ref/") => "Demio",
        _ if under("airmeet.com") && path.starts_with("/e/") => "Airmeet",
        _ if host == "event.on24.com" && path.starts_with("/wcc/r/") => "ON24",
        _ => return None,
    })
}

fn meeting_host(host: &str, path: &str) -> bool {
    meeting_service(host, path).is_some()
}

/// Google Meet's phone link (`tel.meet/abc-defg-hij?pin=…`, in Google's invitations) as the
/// meeting's own link.
fn google_meet_from_phone_link(url: &url::Url) -> Option<String> {
    if !url.host_str()?.eq_ignore_ascii_case("tel.meet") {
        return None;
    }
    let code = url.path().trim_matches('/');
    let parts: Vec<&str> = code.split('-').collect();
    (parts.len() == 3 && [3, 4, 3] == [parts[0].len(), parts[1].len(), parts[2].len()] && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'-'))
        .then(|| format!("https://meet.google.com/{code}"))
}

/// The first online meeting's link (Zoom, Teams, Google Meet, Webex, and the others
/// `meeting_service` knows) in a text, if any. A link
/// written without its `https://` counts too: Google's invitations show the Meet link as plain
/// `meet.google.com/abc-defg-hij`, and that's all an event's text preview carries of it.
pub fn find_join_link(text: &str) -> Option<String> {
    let stop = |c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`' | '(' | '[' | '{' | '|');
    // (Google Meet's phone link only when no meeting link is there)
    let mut phone = None;
    for word in text.split(stop) {
        let word = word.trim_end_matches(['.', ',', ';', ':', ')', ']', '}', '!', '?']);
        if word.len() < 8 {
            continue;
        }
        let lower = word.to_ascii_lowercase();
        let candidate = if lower.starts_with("https://") {
            word.to_string()
        } else if lower.starts_with("http") || !word.starts_with(|c: char| c.is_ascii_alphanumeric()) || !word.contains('/') {
            continue;
        } else {
            // (a bare address: only a meeting service's host, never just any word with a slash)
            format!("https://{word}")
        };
        if let Ok(url) = url::Url::parse(&candidate) {
            if url.host_str().is_some_and(|h| meeting_host(h, url.path())) {
                return Some(candidate);
            }
            if phone.is_none() {
                phone = google_meet_from_phone_link(&url);
            }
        }
    }
    phone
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
        // (Google's invitations show the Meet link without its https://)
        assert_eq!(
            find_join_link("Join with Google Meet meet.google.com/abc-defg-hij Join by phone (US) +1 555-0100").as_deref(),
            Some("https://meet.google.com/abc-defg-hij")
        );
        assert_eq!(find_join_link("see example.com/meet.google.com and http://zoom.us/j/1"), None);
        assert_eq!(find_join_link("Room 4B, https://zoom.us/pricing"), None);
        assert_eq!(find_join_link("Conference room"), None);
    }

    #[test]
    fn other_meeting_services_are_known_by_their_join_links() {
        let kind = |link: &str| {
            let url = url::Url::parse(link).unwrap();
            meeting_service(url.host_str().unwrap(), url.path())
        };
        assert_eq!(kind("https://global.gotomeeting.com/join/975672205"), Some("GoTo Meeting"));
        assert_eq!(kind("https://meet.goto.com/975672205"), Some("GoTo Meeting"));
        assert_eq!(kind("https://www.gotomeet.me/SomeName"), Some("GoTo Meeting"));
        assert_eq!(kind("https://global.gotowebinar.com/join/4627044451390534747/273"), Some("GoTo Webinar"));
        assert_eq!(kind("https://meetings.ringcentral.com/j/4709586806"), Some("RingCentral Video"));
        assert_eq!(kind("https://meet.zoho.com/As0cFYLHF2"), Some("Zoho Meeting"));
        assert_eq!(kind("https://teams.microsoft.com/meet/2471234567?p=abc"), Some("Microsoft Teams"));
        assert_eq!(kind("https://meet.jit.si/TeamStandup"), Some("Jitsi Meet"));
        assert_eq!(kind("https://whereby.com/acme-room"), Some("Whereby"));
        assert_eq!(kind("https://pexip.me/teams/3i.onpexip.com/12731847"), Some("Pexip"));
        assert_eq!(kind("https://mentor.daily.co/jKmrPTBJw8orzGYl6hMS"), Some("Daily"));
        assert_eq!(kind("https://www.bigmarker.com/the-thursday-process/A-Process"), Some("BigMarker"));
        assert_eq!(kind("https://us-54304.join.gong.io/acme/dan/421610400"), Some("Gong"));
        assert_eq!(kind("https://join.me/someone"), Some("join.me"));
        assert_eq!(kind("https://app.slack.com/huddle/T012/C034"), Some("Slack huddle"));
        // (a service's own pages aren't meetings)
        assert_eq!(kind("https://meet.goto.com/install"), None);
        assert_eq!(kind("https://www.bigmarker.com/features"), None);
        assert_eq!(kind("https://whereby.com/information/pricing"), None);
        assert_eq!(kind("https://www.daily.co/pricing"), None);
        assert_eq!(kind("https://www.zoho.com/meeting/"), None);
        assert_eq!(kind("https://dialin.bluejeans.com/teams"), None);
        // Google Meet's phone link stands for the meeting only when no meeting link is there
        assert_eq!(find_join_link("Join by phone tel.meet/jkx-mcfi-tyq?pin=123").as_deref(), Some("https://meet.google.com/jkx-mcfi-tyq"));
        assert_eq!(find_join_link("https://tel.meet/jkx-mcfi-tyq?pin=1 https://meet.google.com/abc-defg-hij").as_deref(), Some("https://meet.google.com/abc-defg-hij"));
    }

    /// Whether this computer has the Zoom app (run by hand: `cargo test -p eleonora-core zoom_here -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn zoom_here() {
        println!("Zoom app installed: {}", zoom_app_installed());
    }

    /// The web addresses' hosts in a real library's meetings and invitation files, counted, to see
    /// which meeting services turn up (read-only:
    /// `ELEONORA_TEST_LIBRARY=<folder> cargo test -p eleonora-core meeting_hosts_in -- --ignored --nocapture`).
    #[test]
    #[ignore]
    fn meeting_hosts_in_a_library() {
        use std::collections::BTreeMap;
        let Some(dir) = std::env::var_os("ELEONORA_TEST_LIBRARY") else { return };
        let library = crate::library::Library::open(std::path::Path::new(&dir), crate::library::Access::Read, &crate::Silent).unwrap();
        let mut hosts: BTreeMap<String, (usize, String)> = BTreeMap::new();
        let mut count = |text: &str| {
            let mut seen = std::collections::HashSet::new();
            for word in text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '(' | ')' | '[' | ']')) {
                let lower = word.to_ascii_lowercase();
                let Some(at) = lower.find("https://").or_else(|| lower.find("http://")) else { continue };
                let Ok(url) = url::Url::parse(&word[at..]) else { continue };
                let Some(host) = url.host_str() else { continue };
                let host = host.to_ascii_lowercase();
                // (the last two labels, or three for country domains like co.uk)
                let parts: Vec<&str> = host.split('.').collect();
                let keep = if parts.len() > 2 && parts[parts.len() - 2].len() <= 3 && parts[parts.len() - 1].len() == 2 { 3 } else { 2 };
                let domain = parts[parts.len().saturating_sub(keep)..].join(".");
                if seen.insert(domain.clone()) {
                    let e = hosts.entry(domain).or_insert((0, String::new()));
                    e.0 += 1;
                    if e.1.is_empty() {
                        e.1 = format!("{host}{}", url.path().chars().take(30).collect::<String>());
                    }
                }
            }
        };
        let notes: Vec<String> = {
            let mut stmt = library.conn.prepare("SELECT coalesce(json_extract(event, '$.notes'), '') || ' ' || coalesce(json_extract(event, '$.preview'), '') || ' ' || coalesce(json_extract(event, '$.location'), '') || ' ' || coalesce(json_extract(event, '$.join_url'), '') FROM events").unwrap();
            stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
        };
        for n in &notes {
            count(n);
        }
        let ids: Vec<i64> = {
            let mut stmt = library
                .conn
                .prepare("SELECT DISTINCT r.message FROM attachment_refs r JOIN attachments a ON a.id = r.attachment WHERE lower(a.mime) LIKE '%calendar%' OR lower(r.name) LIKE '%.ics' OR lower(r.name) LIKE '%.vcs'")
                .unwrap();
            stmt.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
        };
        for id in &ids {
            if let Ok(raw) = library.raw_message(*id) {
                for t in crate::invites::calendar_texts(&raw) {
                    count(&t);
                }
            }
        }
        println!("{} events, {} invitation emails", notes.len(), ids.len());
        let mut list: Vec<_> = hosts.into_iter().collect();
        list.sort_by(|a, b| b.1.0.cmp(&a.1.0));
        for (domain, (n, example)) in list.iter().take(250) {
            println!("{n:6}  {domain:30}  {example}");
        }
    }
}
