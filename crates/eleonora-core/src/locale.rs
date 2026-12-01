//! Dates, times, and the window's language, as this computer is set.
//!
//! **Dates and times** follow the computer's regional format: the order of day, month, and year,
//! its separators, and a 12- or 24-hour clock. Windows says exactly (its short date and short time
//! patterns, including a pattern the user changed in Settings ▸ Time & language); the Mac and
//! Linux say which region (the Mac: `AppleLocale`, and a 12 / 24-hour switch the user set;
//! Linux: `LC_ALL`, `LC_TIME`, `LANG`), and the patterns come from that region's usual ones
//! (`patterns_for`). One shared formatter (`format`) writes every pattern, so the window, the
//! command line, and what Eleonora writes into events say a date the same way. The window gets
//! the same style (`DateStyle`) and formats with it (`ui/l10n.js`).
//!
//! **Words** (weekday and month names, AM / PM where the system doesn't name them) go through the
//! language table the window chose (`set_strings`, `tr`): English unless a language file is in use.
//!
//! Per-OS code here only reads the settings (Windows' locale calls; the Mac's `defaults`); the
//! formatting is the same everywhere.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use chrono::{Datelike, Local, TimeZone, Timelike};
use serde::Serialize;

/// How this computer writes dates and times.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct DateStyle {
    /// The regional format, as a BCP 47 tag ("en-US", "de-DE", "ja-JP").
    pub locale: String,
    /// The short date pattern, in Windows' letters: d / dd day, M / MM month, yy / yyyy year,
    /// anything else as it is ("M/d/yyyy", "dd.MM.yyyy", "yyyy/MM/dd").
    pub short_date: String,
    /// The short time pattern: h / hh 12-hour, H / HH 24-hour, mm minutes, tt AM / PM ("h:mm tt",
    /// "HH:mm").
    pub time: String,
    /// A 12-hour clock.
    pub hour12: bool,
    /// The morning and afternoon marks as the system says them (empty: "AM", "PM" through the
    /// language table).
    pub am: String,
    pub pm: String,
}

static STYLE: OnceLock<DateStyle> = OnceLock::new();
static CLOCK: RwLock<Option<bool>> = RwLock::new(None);
static DATE_PATTERN: RwLock<Option<String>> = RwLock::new(None);

/// This computer's date style (read once), with the clock chosen in Settings, if one was.
pub fn date_style() -> DateStyle {
    let mut style = STYLE.get_or_init(read_style).clone();
    if let Some(twelve) = CLOCK.read().ok().and_then(|c| *c) {
        if twelve != style.hour12 {
            style.time = clock_pattern(&style.time, twelve);
            style.hour12 = twelve;
        }
    }
    if let Some(p) = DATE_PATTERN.read().ok().and_then(|p| p.clone()) {
        style.short_date = p;
    }
    style
}

/// The date format Settings chose: one of
/// `DATE_PATTERNS`, or None for the computer's own.
pub fn set_date_pattern(pattern: Option<String>) {
    if let Ok(mut p) = DATE_PATTERN.write() {
        *p = pattern.filter(|p| DATE_PATTERNS.contains(&p.as_str()));
    }
}

/// The date formats Settings offers besides the computer's own: day first (European, with dots,
/// slashes, or dashes), month first (US), year first (ISO 8601), and with the month's short name.
pub const DATE_PATTERNS: &[&str] = &["dd.MM.yyyy", "dd/MM/yyyy", "dd-MM-yyyy", "M/d/yyyy", "yyyy-MM-dd", "MMM d, yyyy", "d MMM yyyy"];

/// The computer's own short date pattern, whatever Settings chose.
pub fn system_short_date() -> String {
    STYLE.get_or_init(read_style).short_date.clone()
}

/// The computer's own clock, whatever Settings chose.
pub fn system_hour12() -> bool {
    STYLE.get_or_init(read_style).hour12
}

/// The clock Settings chose: None = as the computer is set, Some(true) = 12-hour, Some(false) =
/// 24-hour.
pub fn set_clock(twelve: Option<bool>) {
    if let Ok(mut c) = CLOCK.write() {
        *c = twelve;
    }
}

/// A time pattern turned to the other clock, keeping its separators ("HH:mm" = "h:mm tt",
/// "h:mm tt" = "H:mm", "tt h:mm" = "H:mm").
pub fn clock_pattern(pattern: &str, twelve: bool) -> String {
    if twelve {
        let p = pattern.replace("HH", "h").replace('H', "h");
        if p.contains('t') { p } else { format!("{p} tt") }
    } else {
        let p = pattern.replace("hh", "HH").replace('h', "H").replace("tt", "").replace('t', "");
        let p = p.trim().to_string();
        if p.starts_with('H') { p } else { p.trim_start_matches(|c: char| !c.is_alphanumeric()).to_string() }
    }
}

#[cfg(windows)]
fn read_style() -> DateStyle {
    use windows::core::PCWSTR;
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_S1159, LOCALE_S2359, LOCALE_SNAME, LOCALE_SSHORTDATE, LOCALE_SSHORTTIME};
    let get = |what: u32| -> String {
        let mut buf = [0u16; 128];
        // (null = the user's own regional format, with their changes)
        let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), what, Some(&mut buf)) };
        if n <= 1 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..(n as usize - 1)])
    };
    let locale = get(LOCALE_SNAME);
    let usual = patterns_for(&locale);
    let short_date = Some(get(LOCALE_SSHORTDATE)).filter(|p| !p.trim().is_empty()).unwrap_or(usual.short_date);
    let time = Some(get(LOCALE_SSHORTTIME)).filter(|p| !p.trim().is_empty()).unwrap_or(usual.time);
    DateStyle { hour12: twelve_hour(&time), short_date, time, am: get(LOCALE_S1159), pm: get(LOCALE_S2359), locale: if locale.is_empty() { usual.locale } else { locale } }
}

#[cfg(target_os = "macos")]
fn read_style() -> DateStyle {
    let read = |key: &str| -> Option<String> {
        let out = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", key]).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    // ("en_US", or "en_US@rg=gbzzzz": a region chosen apart from the language)
    let raw = read("AppleLocale").unwrap_or_else(|| "en_US".into());
    let (base, region) = match raw.split_once("@rg=") {
        Some((b, rg)) => (b.to_string(), rg.get(..2).map(|r| r.to_uppercase())),
        None => (raw.clone(), None),
    };
    let mut tag = bcp47(&base);
    if let Some(r) = region {
        tag = format!("{}-{r}", tag.split('-').next().unwrap_or("en"));
    }
    let mut style = patterns_for(&tag);
    if read("AppleICUForce24HourTime").as_deref() == Some("1") {
        style.time = "HH:mm".into();
        style.hour12 = false;
    } else if read("AppleICUForce12HourTime").as_deref() == Some("1") {
        style.time = "h:mm tt".into();
        style.hour12 = true;
    }
    style
}

#[cfg(not(any(windows, target_os = "macos")))]
fn read_style() -> DateStyle {
    let var = ["LC_ALL", "LC_TIME", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty() && v != "C" && v != "POSIX"));
    patterns_for(&bcp47(&var.unwrap_or_else(|| "en_US".into())))
}

/// "de_DE.UTF-8" / "en_US@euro" / "zh-Hant-TW" as a BCP 47 tag ("de-DE").
pub fn bcp47(name: &str) -> String {
    let name = name.split(['.', '@']).next().unwrap_or("").replace('_', "-");
    if name.is_empty() { "en-US".into() } else { name }
}

fn twelve_hour(time: &str) -> bool {
    // (a pattern's letters outside its quoted text)
    let mut quoted = false;
    for c in time.chars() {
        match c {
            '\'' => quoted = !quoted,
            'h' | 't' if !quoted => return true,
            _ => {}
        }
    }
    false
}

/// A region's usual short date and time, where the system names only the region (the Mac,
/// Linux): the order of day, month, and year, the separator, and the clock.
pub fn patterns_for(locale: &str) -> DateStyle {
    let mut parts = locale.split('-');
    let lang = parts.next().unwrap_or("en").to_lowercase();
    let region = parts.filter(|p| p.len() == 2).last().map(|r| r.to_uppercase()).unwrap_or_default();
    let twelve = matches!(region.as_str(), "US" | "AU" | "NZ" | "IN" | "PH" | "PK" | "EG" | "SA" | "TW" | "MX" | "CO")
        || (lang == "en" && region == "CA")
        || matches!(lang.as_str(), "hi" | "ar" | "ko" | "bn" | "ur");
    let short_date = match (lang.as_str(), region.as_str()) {
        (_, "US") | (_, "PH") => "M/d/yyyy",
        ("en", "CA") | ("fr", "CA") | ("sv", _) | ("lt", _) | ("fr-CA", _) => "yyyy-MM-dd",
        ("ja", _) | ("zh", _) => "yyyy/MM/dd",
        ("ko", _) | ("hu", _) => "yyyy. MM. dd.",
        ("nl", _) => "dd-MM-yyyy",
        ("de" | "nb" | "nn" | "no" | "da" | "fi" | "ru" | "pl" | "cs" | "sk" | "tr" | "uk" | "ro" | "hr" | "sl" | "sr" | "bg" | "et" | "lv" | "is", _) => "dd.MM.yyyy",
        _ => "dd/MM/yyyy",
    };
    let time = if twelve { "h:mm tt" } else { "HH:mm" };
    let locale = if region.is_empty() { lang.clone() } else { format!("{lang}-{region}") };
    DateStyle { locale, short_date: short_date.into(), time: time.into(), hour12: twelve, am: String::new(), pm: String::new() }
}

// ---- the language table ----

static STRINGS: RwLock<Option<HashMap<String, String>>> = RwLock::new(None);

/// The window's language table (English text → the language's), or none for English.
pub fn set_strings(table: Option<HashMap<String, String>>) {
    if let Ok(mut s) = STRINGS.write() {
        *s = table.filter(|t| !t.is_empty());
    }
}

/// `english` in the chosen language; English when the table has no entry for it.
pub fn tr(english: &str) -> String {
    STRINGS.read().ok().and_then(|s| s.as_ref().and_then(|t| t.get(english).cloned())).unwrap_or_else(|| english.to_string())
}

const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

// ---- formatting ----

/// `t` written with `pattern` (Windows' letters: d dd ddd dddd, M MM MMM MMMM, y yy yyyy,
/// h hh H HH, m mm, s ss, t tt; text in 'quotes' as it is; other characters as they are).
pub fn format<T: Datelike + Timelike>(t: &T, pattern: &str) -> String {
    write(t, (t.hour(), t.minute(), t.second()), pattern)
}

/// A date with no time of day (`chrono::NaiveDate`) written with `pattern`.
pub fn format_date<T: Datelike>(t: &T, pattern: &str) -> String {
    write(t, (0, 0, 0), pattern)
}

fn write<T: Datelike>(t: &T, (hour, minute, second): (u32, u32, u32), pattern: &str) -> String {
    let style = date_style();
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        let mut n = 1;
        while i + n < chars.len() && chars[i + n] == c {
            n += 1;
        }
        let h12 = match hour % 12 {
            0 => 12,
            h => h,
        };
        let pm = hour >= 12;
        let text = match (c, n) {
            ('d', 1) => t.day().to_string(),
            ('d', 2) => format!("{:02}", t.day()),
            ('d', 3) => short_name(&tr(WEEKDAYS[t.weekday().num_days_from_sunday() as usize]), WEEKDAYS[t.weekday().num_days_from_sunday() as usize]),
            ('d', _) => tr(WEEKDAYS[t.weekday().num_days_from_sunday() as usize]),
            ('M', 1) => t.month().to_string(),
            ('M', 2) => format!("{:02}", t.month()),
            ('M', 3) => short_name(&tr(MONTHS[t.month0() as usize]), MONTHS[t.month0() as usize]),
            ('M', _) => tr(MONTHS[t.month0() as usize]),
            ('y', 1 | 2) => format!("{:02}", t.year().rem_euclid(100)),
            ('y', _) => t.year().to_string(),
            ('g', _) => String::new(),
            ('h', 1) => h12.to_string(),
            ('h', _) => format!("{h12:02}"),
            ('H', 1) => hour.to_string(),
            ('H', _) => format!("{hour:02}"),
            ('m', 1) => minute.to_string(),
            ('m', _) => format!("{minute:02}"),
            ('s', 1) => second.to_string(),
            ('s', _) => format!("{second:02}"),
            ('t', n) => {
                let mark = if pm { if style.pm.is_empty() { tr("PM") } else { style.pm.clone() } } else if style.am.is_empty() { tr("AM") } else { style.am.clone() };
                if n == 1 { mark.chars().take(1).collect() } else { mark }
            }
            _ => std::iter::repeat_n(c, n).collect(),
        };
        out.push_str(&text);
        i += n;
    }
    out.trim().to_string()
}

/// A weekday's or month's short name: the language table's "Mon" / "Jan" when it has one, else
/// its first three letters.
fn short_name(translated: &str, english: &str) -> String {
    let key = &english[..3];
    let short = tr(key);
    if short != key || translated == english { short } else { translated.chars().take(3).collect() }
}

fn local(seconds: i64) -> Option<chrono::DateTime<Local>> {
    Local.timestamp_opt(seconds, 0).single()
}

/// The short date ("11/30/2026", "30.11.2026"), in this computer's time.
pub fn date(seconds: i64) -> String {
    local(seconds).map(|t| format(&t, &date_style().short_date)).unwrap_or_default()
}

/// The time ("3:05 PM", "15:05"), in this computer's time.
pub fn time(seconds: i64) -> String {
    local(seconds).map(|t| time_of(&t)).unwrap_or_default()
}

/// The time of any date and time.
pub fn time_of<T: Datelike + Timelike>(t: &T) -> String {
    format(t, &date_style().time)
}

/// A time of day with no date (`chrono::NaiveTime`).
pub fn clock<T: Timelike>(t: &T) -> String {
    write(&chrono::NaiveDate::default(), (t.hour(), t.minute(), t.second()), &date_style().time)
}

/// The short date of any date and time.
pub fn date_of<T: Datelike>(t: &T) -> String {
    format_date(t, &date_style().short_date)
}

/// The short date and the time ("11/30/2026 3:05 PM").
pub fn date_time(seconds: i64) -> String {
    local(seconds).map(|t| date_time_of(&t)).unwrap_or_default()
}

pub fn date_time_of<T: Datelike + Timelike>(t: &T) -> String {
    format!("{} {}", date_of(t), time_of(t))
}

/// The weekday and the short date ("Mon 11/30/2026").
pub fn day(seconds: i64) -> String {
    local(seconds).map(|t| day_of(&t)).unwrap_or_default()
}

pub fn day_of<T: Datelike>(t: &T) -> String {
    format!("{} {}", format_date(t, "ddd"), date_of(t))
}

/// The weekday, the short date, and the time ("Mon 11/30/2026 3:05 PM").
pub fn day_time(seconds: i64) -> String {
    local(seconds).map(|t| day_time_of(&t)).unwrap_or_default()
}

pub fn day_time_of<T: Datelike + Timelike>(t: &T) -> String {
    format!("{} {}", day_of(t), time_of(t))
}

/// The languages this computer's user reads, most wanted first, as BCP 47 tags (Windows' display
/// languages; the Mac's `AppleLanguages`; Linux's `LANGUAGE`, `LC_ALL`, `LC_MESSAGES`, `LANG`).
pub fn ui_languages() -> Vec<String> {
    let found = system_languages();
    if found.is_empty() { vec!["en-US".into()] } else { found }
}

#[cfg(windows)]
fn system_languages() -> Vec<String> {
    use windows::core::PWSTR;
    use windows::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let mut count = 0u32;
    let mut len = 0u32;
    unsafe {
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut len).is_err() || len == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u16; len as usize];
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, Some(PWSTR(buf.as_mut_ptr())), &mut len).is_err() {
            return Vec::new();
        }
        String::from_utf16_lossy(&buf).split('\0').filter(|s| !s.is_empty()).map(|s| s.to_string()).collect()
    }
}

#[cfg(target_os = "macos")]
fn system_languages() -> Vec<String> {
    let Ok(out) = std::process::Command::new("/usr/bin/defaults").args(["read", "-g", "AppleLanguages"]).output() else { return Vec::new() };
    // ("(\n    \"en-US\",\n    de\n)")
    String::from_utf8_lossy(&out.stdout)
        .split(['\n', ','])
        .map(|l| l.trim().trim_matches(['"', '(', ')']).trim().to_string())
        .filter(|l| !l.is_empty())
        .map(|l| bcp47(&l))
        .collect()
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_languages() -> Vec<String> {
    let mut out = Vec::new();
    if let Ok(list) = std::env::var("LANGUAGE") {
        out.extend(list.split(':').filter(|s| !s.is_empty()).map(bcp47));
    }
    for k in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(k) {
            if !v.is_empty() && v != "C" && v != "POSIX" {
                out.push(bcp47(&v));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_write_dates_and_times_as_each_region_does() {
        let t = chrono::Utc.with_ymd_and_hms(2026, 3, 7, 15, 5, 9).unwrap();
        assert_eq!(format(&t, "M/d/yyyy"), "3/7/2026");
        assert_eq!(format(&t, "dd.MM.yyyy"), "07.03.2026");
        assert_eq!(format(&t, "yyyy/MM/dd"), "2026/03/07");
        assert_eq!(format(&t, "HH:mm"), "15:05");
        assert_eq!(format(&t, "H'h'mm"), "15h05");
        assert!(format(&t, "h:mm tt").starts_with("3:05 "));
        assert_eq!(format(&t, "ddd d MMM yy"), "Sat 7 Mar 26");
        assert_eq!(format(&t, "dddd, MMMM d"), "Saturday, March 7");
        let midnight = chrono::Utc.with_ymd_and_hms(2026, 3, 7, 0, 30, 0).unwrap();
        assert!(format(&midnight, "h:mm tt").starts_with("12:30 "));
    }

    #[test]
    fn a_region_gives_its_usual_order_and_clock() {
        assert_eq!(patterns_for("en-US").short_date, "M/d/yyyy");
        assert!(patterns_for("en-US").hour12);
        assert_eq!(patterns_for("en-GB").short_date, "dd/MM/yyyy");
        assert!(!patterns_for("en-GB").hour12);
        assert_eq!(patterns_for("de-DE").short_date, "dd.MM.yyyy");
        assert_eq!(patterns_for("nb-NO").short_date, "dd.MM.yyyy");
        assert_eq!(patterns_for("nl-NL").short_date, "dd-MM-yyyy");
        assert_eq!(patterns_for("ja-JP").short_date, "yyyy/MM/dd");
        assert_eq!(patterns_for("pt-BR").short_date, "dd/MM/yyyy");
        assert_eq!(bcp47("de_DE.UTF-8"), "de-DE");
        assert!(twelve_hour("h:mm tt") && !twelve_hour("HH:mm") && !twelve_hour("HH'h'mm"));
        assert_eq!(clock_pattern("HH:mm", true), "h:mm tt");
        assert_eq!(clock_pattern("h:mm tt", false), "H:mm");
        assert_eq!(clock_pattern("tt h:mm", false), "H:mm");
    }
}
