//! Classic Eudora Spelling Importer: puts the words classic Eudora learned (Add to Dictionary,
//! Ignore All) and its "always change" pairs into Windows' own spelling dictionary, so Word,
//! Edge, Outlook, Eleonora, and every other program using Windows' spell checker know them.
//!
//! Double-clicked, it shows Windows' own dialogs; run in a command window, it's a command (run
//! without arguments, it prints its manual). Classic Eudora 7 (Wintertree's Sentry engine) kept
//! the user's dictionary as text lexicons in its folder, read the same way Eleonora's import reads
//! them (`eleonora-core/src/spell_words.rs`): `uignore.tlx` (words), `UCHANGE.TLX` and
//! `usuggest.tlx` (word:replacement pairs), each starting with a `#LID <language> <kind> <count>`
//! line; `AUTOCORR.TLX` is the typo list classic came with, added only when asked.

#[cfg(not(windows))]
fn main() {
    eprintln!("The Classic Eudora Spelling Importer runs on Windows only: it adds words to Windows' own spelling dictionary.");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(win::run());
}

/// What was found in classic Eudora's folder.
#[derive(Default, Debug)]
pub struct Found {
    pub words: Vec<String>,
    pub pairs: Vec<(String, String)>,
    pub typos: Vec<(String, String)>,
    /// The files read (paths).
    pub files: Vec<std::path::PathBuf>,
    /// The language the files say they're in (Windows' language number, from `#LID`).
    pub lid: Option<u32>,
}

/// Reads the folder (and the folders right inside it: the dictionary is sometimes beside the
/// program rather than the mail).
pub fn read_folder(dir: &std::path::Path) -> std::io::Result<Found> {
    let mut found = Found::default();
    let mut places = vec![dir.to_path_buf()];
    for e in std::fs::read_dir(dir)?.flatten() {
        if e.path().is_dir() {
            places.push(e.path());
        }
    }
    let mut seen_words = std::collections::HashSet::new();
    let mut seen_pairs = std::collections::HashSet::new();
    for place in places {
        let Ok(entries) = std::fs::read_dir(&place) else { continue };
        let mut files: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
        files.sort();
        for path in files {
            let name = path.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            let mine = name.starts_with('u') && name.ends_with(".tlx");
            let typos = name == "autocorr.tlx";
            if !mine && !typos {
                continue;
            }
            let Ok(bytes) = std::fs::read(&path) else { continue };
            if bytes.len() > 16 * 1_048_576 {
                continue;
            }
            let text = decode(&bytes);
            found.files.push(path.clone());
            for line in text.lines() {
                let line = line.trim();
                if let Some(rest) = line.strip_prefix("#LID") {
                    if found.lid.is_none() {
                        found.lid = rest.split_whitespace().next().and_then(|n| n.parse().ok()).filter(|&n: &u32| n != 0);
                    }
                    continue;
                }
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if line.contains(':') {
                    if let Some(pair) = pair_of(line) {
                        if typos {
                            found.typos.push(pair);
                        } else if seen_pairs.insert(pair.clone()) {
                            found.pairs.push(pair);
                        }
                    }
                    continue;
                }
                if typos {
                    continue;
                }
                let word = line.split('\t').next().unwrap_or("").trim();
                if !word.is_empty() && !word.contains(char::is_whitespace) && seen_words.insert(word.to_string()) {
                    found.words.push(word.to_string());
                }
            }
        }
    }
    Ok(found)
}

/// A lexicon's "wrong:right" line.
fn pair_of(line: &str) -> Option<(String, String)> {
    let (from, to) = line.split_once(':')?;
    let (from, to) = (from.trim(), to.split('\t').next().unwrap_or("").trim());
    (!from.is_empty() && !to.is_empty() && !from.contains(char::is_whitespace)).then(|| (from.to_string(), to.to_string()))
}

/// UTF-8 when it is, else Windows-1252 (what classic Eudora wrote).
fn decode(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.trim_start_matches('\u{feff}').to_string();
    }
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š',
        '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
    ];
    bytes.iter().map(|&b| if (0x80..0xa0).contains(&b) { HIGH[(b - 0x80) as usize] } else { b as char }).collect()
}

/// A JSON string.
fn json(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

const MANUAL: &str = r#"CLASSIC EUDORA SPELLING IMPORTER  (eudora-spelling, version 1.0.0)
Planet Networks, free to use (MIT or Apache-2.0). Questions: software@planet.net

WHAT IT DOES
  Classic Eudora (versions 6 and 7) kept the words you taught its spell checker in
  text files in its folder. This program reads them and adds them to Windows' own
  spelling dictionary, so Word, Outlook, Edge, Eleonora, and every other program
  that uses Windows' spell checker stops flagging them.

  It reads, in the folder you name and the folders right inside it:
    uignore.tlx     the words you added (Add to Dictionary) or ignored (Ignore All)
    UCHANGE.TLX     your "always change this word to that one" pairs
    usuggest.tlx    more replacement pairs
    (any other u*.tlx file is read the same way)
    AUTOCORR.TLX    the typo list classic Eudora came with ("teh" to "the"): only
                    with --typos, since those aren't words you chose
  It never reads american.tlx or british.tlx (classic's own dictionaries) and never
  changes anything in the Eudora folder.

  It writes through Windows' Spell Checking API (Windows 8 and later), never by
  editing Windows' files itself:
    words  go into Windows' user dictionary for the language chosen
    pairs  go into Windows' autocorrect list for that language
  A word Windows already knows is skipped. Running it again adds nothing twice.

USAGE
  eudora-spelling                      this manual (in a command window), or the
                                       program's window (double-clicked)
  eudora-spelling FOLDER [OPTIONS]     import from classic Eudora's FOLDER
  eudora-spelling --gui [FOLDER]       the window, from a command window
  eudora-spelling --list-languages     the languages Windows can check here

  FOLDER is classic Eudora's own folder: the one with eudora.ini, In.mbx, and the
  .tlx files. Usual places: C:\Program Files (x86)\Qualcomm\Eudora,
  %APPDATA%\Qualcomm\Eudora, C:\Eudora, or wherever you restored an old backup.

OPTIONS
  --language TAG   the dictionary to add to, as Windows names it (en-US, en-GB,
                   it-IT, ...). Without it: the language the files say they're in,
                   when Windows has it, else Windows' own language.
  --typos          also add classic Eudora's own typo list (AUTOCORR.TLX)
  --dry-run        show what would be added and change nothing
  --json           print the result as JSON (for scripts)
  --quiet          print only the summary line
  --help, -h, /?   this manual

EXAMPLES
  eudora-spelling "C:\Program Files (x86)\Qualcomm\Eudora" --dry-run
  eudora-spelling D:\OldMail\Eudora --language en-GB
  eudora-spelling C:\Eudora --typos --json > result.json

EXIT CODES
  0  done (or, with --dry-run, everything read)
  1  no classic Eudora spelling files in that folder
  2  the command line wasn't understood
  3  the folder can't be found or read
  4  Windows has no spell checker for that language (add the language's basic
     typing in Settings > Time & language > Language & region)
  5  Windows refused to add a word or pair (the message says which)

UNDOING IT
  Windows keeps what was added in plain text files you can open in Notepad:
    %APPDATA%\Microsoft\Spelling\<language>\default.dic   added words
    %APPDATA%\Microsoft\Spelling\<language>\default.acl   autocorrect pairs
  Delete a line to take one word out, or delete the file to clear the list. Windows
  11 also clears the whole user dictionary from Settings > Privacy & security >
  Inking & typing personalization.

NOTES
  * One user at a time: the words go into the dictionary of the Windows user who
    runs it. Run it as each user who wants them.
  * Nothing is sent anywhere; it doesn't go online.
  * Windows 10 or 11, 64-bit (eudora-spelling.exe) or 32-bit
    (eudora-spelling-win32.exe).
"#;

#[cfg(windows)]
mod win {
    use std::path::{Path, PathBuf};

    use windows::Win32::Foundation::HWND;
    use windows::Win32::Globalization::{
        GetLocaleInfoEx, GetUserDefaultLocaleName, ISpellChecker, ISpellCheckerFactory, LCIDToLocaleName, LOCALE_SLOCALIZEDDISPLAYNAME, SpellCheckerFactory,
    };
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
    use windows::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    use windows::Win32::UI::Controls::{
        TASKDIALOG_BUTTON, TASKDIALOG_COMMON_BUTTON_FLAGS, TASKDIALOGCONFIG, TD_ERROR_ICON, TD_INFORMATION_ICON, TD_WARNING_ICON, TDCBF_CANCEL_BUTTON,
        TDCBF_CLOSE_BUTTON, TDF_ALLOW_DIALOG_CANCELLATION, TDF_USE_COMMAND_LINKS, TaskDialogIndirect,
    };
    use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
    use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH};
    use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};

    use super::{Found, MANUAL, json, read_folder};

    const TITLE: &str = "Classic Eudora Spelling Importer";

    pub fn run() -> i32 {
        let args: Vec<String> = std::env::args().skip(1).collect();
        // double-clicked (the console is this program's alone), or dropped a folder on: the window
        let own_console = unsafe {
            let mut list = [0u32; 4];
            GetConsoleProcessList(&mut list) <= 1
        };
        if args.iter().any(|a| a == "--gui") || own_console {
            if own_console {
                unsafe {
                    let _ = FreeConsole();
                }
            }
            let folder = args.iter().find(|a| !a.starts_with("--")).map(PathBuf::from);
            return gui(folder);
        }
        cli(&args)
    }

    // ------------------------------------------------------------------ Windows' spell checker

    struct Speller {
        factory: ISpellCheckerFactory,
    }

    impl Speller {
        fn new() -> Result<Speller, String> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let factory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("Windows' spell checker isn't available here ({e}). It needs Windows 8 or later."))?;
                Ok(Speller { factory })
            }
        }

        fn languages(&self) -> Vec<String> {
            let mut out = Vec::new();
            unsafe {
                if let Ok(e) = self.factory.SupportedLanguages() {
                    let mut one = [PWSTR::null()];
                    loop {
                        let mut got = 0u32;
                        if e.Next(&mut one, Some(&mut got)).is_err() || got == 0 {
                            break;
                        }
                        out.push(take(one[0]));
                    }
                }
            }
            out
        }

        fn supports(&self, tag: &str) -> bool {
            unsafe { self.factory.IsSupported(&HSTRING::from(tag)).map(|b| b.as_bool()).unwrap_or(false) }
        }

        /// The language to add to: the one named, else the files' own, else Windows' own.
        fn choose(&self, asked: Option<&str>, lid: Option<u32>) -> Result<String, String> {
            if let Some(tag) = asked {
                return if self.supports(tag) {
                    Ok(tag.to_string())
                } else {
                    Err(format!("Windows has no spell checker for \"{tag}\" here. These it has: {}.", self.languages().join(", ")))
                };
            }
            let installed = self.languages();
            let mut wanted = Vec::new();
            if let Some(tag) = lid.and_then(tag_of_lid) {
                wanted.push(tag);
            }
            wanted.push(user_language());
            for tag in &wanted {
                if self.supports(tag) {
                    return Ok(tag.clone());
                }
                // ("en" from a neutral #LID 0009: the first installed English)
                let base = tag.split('-').next().unwrap_or("").to_lowercase();
                if let Some(t) = installed.iter().find(|t| t.to_lowercase().split('-').next() == Some(base.as_str())) {
                    return Ok(t.clone());
                }
            }
            installed.first().cloned().ok_or_else(|| "Windows has no spell checker installed (Settings > Time & language > Language & region: add a language's basic typing).".to_string())
        }

        fn checker(&self, tag: &str) -> Result<ISpellChecker, String> {
            unsafe { self.factory.CreateSpellChecker(&HSTRING::from(tag)).map_err(|e| format!("Windows' spell checker for {tag}: {e}")) }
        }
    }

    fn take(p: PWSTR) -> String {
        if p.is_null() {
            return String::new();
        }
        unsafe {
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as *const _));
            s
        }
    }

    fn user_language() -> String {
        unsafe {
            let mut buffer = [0u16; 85];
            let n = GetUserDefaultLocaleName(&mut buffer);
            String::from_utf16_lossy(&buffer[..(n.max(1) as usize - 1)])
        }
    }

    fn tag_of_lid(lid: u32) -> Option<String> {
        unsafe {
            let mut buffer = [0u16; 85];
            let n = LCIDToLocaleName(lid, Some(&mut buffer), 0);
            (n > 1).then(|| String::from_utf16_lossy(&buffer[..n as usize - 1]))
        }
    }

    /// "English (United States)" for "en-US", in Windows' own language.
    fn language_name(tag: &str) -> String {
        unsafe {
            let mut buffer = [0u16; 128];
            let n = GetLocaleInfoEx(&HSTRING::from(tag), LOCALE_SLOCALIZEDDISPLAYNAME, Some(&mut buffer));
            if n > 1 { String::from_utf16_lossy(&buffer[..n as usize - 1]) } else { tag.to_string() }
        }
    }

    /// Whether Windows already takes the word as spelled right.
    fn known(checker: &ISpellChecker, word: &str) -> bool {
        unsafe {
            let Ok(errors) = checker.Check(&HSTRING::from(word)) else { return false };
            let mut next = None;
            let hr = errors.Next(&mut next);
            !(hr.is_ok() && next.is_some())
        }
    }

    // ------------------------------------------------------------------ the import itself

    #[derive(Default)]
    struct Outcome {
        language: String,
        added: Vec<String>,
        already: Vec<String>,
        pairs: Vec<(String, String)>,
        typos: usize,
    }

    fn import(speller: &Speller, found: &Found, language: &str, with_typos: bool, dry_run: bool) -> Result<Outcome, (i32, String)> {
        let checker = speller.checker(language).map_err(|e| (4, e))?;
        let mut out = Outcome { language: language.to_string(), ..Default::default() };
        for word in &found.words {
            if known(&checker, word) {
                out.already.push(word.clone());
                continue;
            }
            if !dry_run {
                unsafe { checker.Add(&HSTRING::from(word.as_str())) }.map_err(|e| (5, format!("Windows refused to add \"{word}\": {e}")))?;
            }
            out.added.push(word.clone());
        }
        let typos: &[(String, String)] = if with_typos { &found.typos } else { &[] };
        for (from, to) in found.pairs.iter().chain(typos) {
            if !dry_run {
                unsafe { checker.AutoCorrect(&HSTRING::from(from.as_str()), &HSTRING::from(to.as_str())) }
                    .map_err(|e| (5, format!("Windows refused the pair \"{from}\" to \"{to}\": {e}")))?;
            }
            out.pairs.push((from.clone(), to.clone()));
        }
        out.typos = typos.len();
        Ok(out)
    }

    // ------------------------------------------------------------------ command line

    fn cli(args: &[String]) -> i32 {
        if args.is_empty() || args.iter().any(|a| a == "--help" || a == "-h" || a == "/?" || a == "-?") {
            print!("{MANUAL}");
            return 0;
        }
        let (mut folder, mut language, mut typos, mut dry, mut as_json, mut quiet, mut list) = (None, None, false, false, false, false, false);
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "--typos" => typos = true,
                "--dry-run" => dry = true,
                "--json" => as_json = true,
                "--quiet" => quiet = true,
                "--list-languages" => list = true,
                "--language" => {
                    i += 1;
                    let Some(tag) = args.get(i) else {
                        eprintln!("--language needs a language tag, such as en-US. Run eudora-spelling --help for the manual.");
                        return 2;
                    };
                    language = Some(tag.clone());
                }
                a if a.starts_with("--language=") => language = Some(a["--language=".len()..].to_string()),
                a if a.starts_with('-') => {
                    eprintln!("Unknown option \"{a}\". Run eudora-spelling --help for the manual.");
                    return 2;
                }
                a => {
                    if folder.is_some() {
                        eprintln!("Only one folder at a time (\"{a}\" too). Put a folder with spaces in quotes.");
                        return 2;
                    }
                    folder = Some(PathBuf::from(a));
                }
            }
            i += 1;
        }
        let speller = match Speller::new() {
            Ok(s) => s,
            Err(e) => {
                eprintln!("{e}");
                return 4;
            }
        };
        if list {
            let mine = user_language();
            for tag in speller.languages() {
                println!("{tag}\t{}{}", language_name(&tag), if tag == mine { "  (Windows' own language)" } else { "" });
            }
            if folder.is_none() {
                return 0;
            }
        }
        let Some(folder) = folder else {
            eprintln!("Name classic Eudora's folder. Run eudora-spelling --help for the manual.");
            return 2;
        };
        if !folder.is_dir() {
            eprintln!("The folder \"{}\" can't be found.", folder.display());
            return 3;
        }
        let found = match read_folder(&folder) {
            Ok(f) => f,
            Err(e) => {
                eprintln!("The folder \"{}\" can't be read: {e}", folder.display());
                return 3;
            }
        };
        if !quiet && !as_json {
            println!("Reading {}", folder.display());
            for f in &found.files {
                println!("  read {}", f.display());
            }
        }
        if found.words.is_empty() && found.pairs.is_empty() && (!typos || found.typos.is_empty()) {
            if as_json {
                println!("{{\"folder\":{},\"found\":false,\"files\":[]}}", json(&folder.display().to_string()));
            } else {
                eprintln!(
                    "No classic Eudora spelling words in \"{}\" or the folders right inside it (looked for uignore.tlx, UCHANGE.TLX, and usuggest.tlx).",
                    folder.display()
                );
            }
            return 1;
        }
        let tag = match speller.choose(language.as_deref(), found.lid) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("{e}");
                return 4;
            }
        };
        let total = found.words.len();
        if !quiet && !as_json {
            println!(
                "{} {} {} words and {} pairs to Windows' {} dictionary ({tag})",
                if dry { "Would add" } else { "Adding" },
                "up to",
                total,
                found.pairs.len() + if typos { found.typos.len() } else { 0 },
                language_name(&tag)
            );
        }
        let outcome = match import(&speller, &found, &tag, typos, dry) {
            Ok(o) => o,
            Err((code, e)) => {
                eprintln!("{e}");
                return code;
            }
        };
        if as_json {
            let list = |v: &[String]| v.iter().map(|w| json(w)).collect::<Vec<_>>().join(",");
            let pairs = outcome.pairs.iter().map(|(f, t)| format!("[{},{}]", json(f), json(t))).collect::<Vec<_>>().join(",");
            let files = found.files.iter().map(|f| json(&f.display().to_string())).collect::<Vec<_>>().join(",");
            println!(
                "{{\"folder\":{},\"found\":true,\"files\":[{files}],\"language\":{},\"dry_run\":{dry},\"added\":[{}],\"already_known\":[{}],\"pairs\":[{pairs}],\"typos\":{}}}",
                json(&folder.display().to_string()),
                json(&outcome.language),
                list(&outcome.added),
                list(&outcome.already),
                outcome.typos
            );
            return 0;
        }
        if !quiet {
            for w in &outcome.added {
                println!("  {} {w}", if dry { "would add" } else { "added    " });
            }
            for w in &outcome.already {
                println!("  known     {w}");
            }
            for (f, t) in &outcome.pairs {
                println!("  {} {f} -> {t}", if dry { "would set" } else { "set      " });
            }
        }
        println!("{}", summary(&outcome, dry));
        0
    }

    fn summary(o: &Outcome, dry: bool) -> String {
        let s = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        format!(
            "{} {} to Windows' {} dictionary; {} already there; {}{}.",
            if dry { "Would add" } else { "Added" },
            s(o.added.len(), "word", "words"),
            language_name(&o.language),
            s(o.already.len(), "was", "were"),
            s(o.pairs.len(), "always-change pair", "always-change pairs"),
            if dry { " would be set (nothing was changed)" } else { " set" }
        )
    }

    // ------------------------------------------------------------------ the window

    struct Dialog<'a> {
        main: &'a str,
        content: &'a str,
        icon: PCWSTR,
        buttons: &'a [(i32, &'a str)],
        common: TASKDIALOG_COMMON_BUTTON_FLAGS,
        radios: &'a [(i32, String)],
        radio: i32,
        check: Option<&'a str>,
        expanded: Option<&'a str>,
        footer: Option<&'a str>,
    }

    /// Windows' task dialog: (button, radio button, check box).
    fn show(d: &Dialog) -> (i32, i32, bool) {
        let h = |s: &str| HSTRING::from(s);
        let title = h(TITLE);
        let main = h(d.main);
        let content = h(d.content);
        let labels: Vec<HSTRING> = d.buttons.iter().map(|(_, l)| h(l)).collect();
        let buttons: Vec<TASKDIALOG_BUTTON> = d.buttons.iter().zip(&labels).map(|((id, _), l)| TASKDIALOG_BUTTON { nButtonID: *id, pszButtonText: PCWSTR(l.as_ptr()) }).collect();
        let radio_labels: Vec<HSTRING> = d.radios.iter().map(|(_, l)| h(l)).collect();
        let radios: Vec<TASKDIALOG_BUTTON> =
            d.radios.iter().zip(&radio_labels).map(|((id, _), l)| TASKDIALOG_BUTTON { nButtonID: *id, pszButtonText: PCWSTR(l.as_ptr()) }).collect();
        let check = d.check.map(h);
        let expanded = d.expanded.map(h);
        let footer = d.footer.map(h);
        let (show_more, show_less) = (h("Show the words"), h("Hide the words"));
        let ptr = |s: &Option<HSTRING>| s.as_ref().map(|s| PCWSTR(s.as_ptr())).unwrap_or(PCWSTR::null());
        unsafe {
            let mut config: TASKDIALOGCONFIG = std::mem::zeroed();
            config.cbSize = std::mem::size_of::<TASKDIALOGCONFIG>() as u32;
            config.hwndParent = HWND::default();
            config.dwFlags = TDF_ALLOW_DIALOG_CANCELLATION | if buttons.is_empty() { Default::default() } else { TDF_USE_COMMAND_LINKS };
            config.dwCommonButtons = d.common;
            config.pszWindowTitle = PCWSTR(title.as_ptr());
            config.Anonymous1.pszMainIcon = d.icon;
            config.pszMainInstruction = PCWSTR(main.as_ptr());
            config.pszContent = PCWSTR(content.as_ptr());
            config.cButtons = buttons.len() as u32;
            config.pButtons = if buttons.is_empty() { std::ptr::null() } else { buttons.as_ptr() };
            config.nDefaultButton = d.buttons.first().map(|(id, _)| *id).unwrap_or(0);
            config.cRadioButtons = radios.len() as u32;
            config.pRadioButtons = if radios.is_empty() { std::ptr::null() } else { radios.as_ptr() };
            config.nDefaultRadioButton = d.radio;
            config.pszVerificationText = ptr(&check);
            config.pszExpandedInformation = ptr(&expanded);
            if expanded.is_some() {
                config.pszExpandedControlText = PCWSTR(show_less.as_ptr());
                config.pszCollapsedControlText = PCWSTR(show_more.as_ptr());
            }
            config.pszFooter = ptr(&footer);
            let (mut button, mut radio, mut checked) = (0i32, 0i32, BOOL(0));
            if TaskDialogIndirect(&config, Some(&mut button), Some(&mut radio), Some(&mut checked)).is_err() {
                return (2, 0, false);
            }
            (button, radio, checked.as_bool())
        }
    }

    fn tell(main: &str, content: &str, icon: PCWSTR) {
        show(&Dialog { main, content, icon, buttons: &[], common: TDCBF_CLOSE_BUTTON, radios: &[], radio: 0, check: None, expanded: None, footer: None });
    }

    /// Where classic Eudora usually lived, to open the folder dialog there.
    fn usual_folder() -> Option<PathBuf> {
        let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
        let mut places = Vec::new();
        if let Some(a) = env("APPDATA") {
            places.push(a.join("Qualcomm").join("Eudora"));
        }
        for p in ["ProgramFiles(x86)", "ProgramW6432", "ProgramFiles"] {
            if let Some(a) = env(p) {
                places.push(a.join("Qualcomm").join("Eudora"));
            }
        }
        places.push(PathBuf::from(r"C:\Eudora"));
        places.into_iter().find(|p| p.is_dir())
    }

    fn pick_folder(start: Option<&Path>) -> Option<PathBuf> {
        unsafe {
            let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let options = dialog.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM;
            dialog.SetOptions(options).ok()?;
            dialog.SetTitle(&HSTRING::from("Choose classic Eudora's folder (the one with eudora.ini and the .tlx files)")).ok()?;
            if let Some(start) = start {
                if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(start.as_os_str()), None) {
                    let _ = dialog.SetFolder(&item);
                }
            }
            dialog.Show(None).ok()?;
            let item = dialog.GetResult().ok()?;
            let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = PathBuf::from(name.to_string().unwrap_or_default());
            CoTaskMemFree(Some(name.0 as *const _));
            Some(path)
        }
    }

    const CHOOSE: i32 = 100;
    const IMPORT: i32 = 101;
    const ANOTHER: i32 = 102;

    fn gui(mut folder: Option<PathBuf>) -> i32 {
        unsafe {
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let speller = match Speller::new() {
            Ok(s) => s,
            Err(e) => {
                tell("Windows' spell checker isn't available", &e, TD_ERROR_ICON);
                return 4;
            }
        };
        if folder.is_none() {
            let (b, _, _) = show(&Dialog {
                main: "Add classic Eudora's spelling words to Windows",
                content: "Classic Eudora kept the words you taught its spell checker (Add to Dictionary, Ignore All) and your \"always change\" pairs in its folder. \
                          This adds them to Windows' own spelling dictionary, which Word, Outlook, Edge, Eleonora, and other programs use.\n\n\
                          Nothing in the Eudora folder is changed, and nothing is sent anywhere.",
                icon: TD_INFORMATION_ICON,
                buttons: &[(CHOOSE, "Choose classic Eudora's folder…\nThe folder with eudora.ini, In.mbx, and the .tlx files")],
                common: TDCBF_CANCEL_BUTTON,
                radios: &[],
                radio: 0,
                check: None,
                expanded: None,
                footer: Some("Run it in a command window with --help for the command-line manual."),
            });
            if b != CHOOSE {
                return 0;
            }
        }
        loop {
            let chosen = match folder.take() {
                Some(f) => f,
                None => match pick_folder(usual_folder().as_deref()) {
                    Some(f) => f,
                    None => return 0,
                },
            };
            let found = match read_folder(&chosen) {
                Ok(f) => f,
                Err(e) => {
                    tell("The folder can't be read", &format!("{}\n\n{e}", chosen.display()), TD_ERROR_ICON);
                    continue;
                }
            };
            if found.words.is_empty() && found.pairs.is_empty() && found.typos.is_empty() {
                let (b, _, _) = show(&Dialog {
                    main: "No classic Eudora spelling words in that folder",
                    content: &format!(
                        "{}\n\nLooked for uignore.tlx, UCHANGE.TLX, and usuggest.tlx there and in the folders right inside it. Classic Eudora's folder is the one with eudora.ini and In.mbx.",
                        chosen.display()
                    ),
                    icon: TD_WARNING_ICON,
                    buttons: &[(ANOTHER, "Choose another folder…")],
                    common: TDCBF_CLOSE_BUTTON,
                    radios: &[],
                    radio: 0,
                    check: None,
                    expanded: None,
                    footer: None,
                });
                if b == ANOTHER {
                    continue;
                }
                return 1;
            }
            let start = match speller.choose(None, found.lid) {
                Ok(t) => t,
                Err(e) => {
                    tell("Windows has no spell checker installed", &e, TD_ERROR_ICON);
                    return 4;
                }
            };
            let languages = speller.languages();
            let radios: Vec<(i32, String)> = languages.iter().enumerate().map(|(i, t)| (200 + i as i32, format!("{} ({t})", language_name(t)))).collect();
            let radio = 200 + languages.iter().position(|t| *t == start).unwrap_or(0) as i32;
            // what Windows already knows, in the language it starts on
            let preview = import(&speller, &found, &start, false, true).unwrap_or_default();
            let mut listing = String::new();
            if !found.words.is_empty() {
                listing.push_str(&format!("Words ({}): {}", found.words.len(), found.words.join(", ")));
            }
            if !found.pairs.is_empty() {
                let pairs: Vec<String> = found.pairs.iter().map(|(f, t)| format!("{f} → {t}")).collect();
                listing.push_str(&format!("\n\nAlways change ({}): {}", pairs.len(), pairs.join(", ")));
            }
            let files: Vec<String> = found.files.iter().map(|f| f.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect();
            let main = format!(
                "Found {} {} and {} always-change {}",
                found.words.len(),
                if found.words.len() == 1 { "word" } else { "words" },
                found.pairs.len(),
                if found.pairs.len() == 1 { "pair" } else { "pairs" }
            );
            let content = format!(
                "In {} ({}).\n\n{} of the words are new to Windows' {} dictionary; {} it knows already. Choose the dictionary to add them to:",
                chosen.display(),
                files.join(", "),
                preview.added.len(),
                language_name(&start),
                preview.already.len()
            );
            let typos_label = format!("Also add the {} typo corrections classic Eudora came with (AUTOCORR.TLX: \"teh\" to \"the\")", found.typos.len());
            let (b, r, with_typos) = show(&Dialog {
                main: &main,
                content: &content,
                icon: TD_INFORMATION_ICON,
                buttons: &[(IMPORT, "Add them to Windows\nWindows keeps them for your user on this computer"), (ANOTHER, "Choose another folder…")],
                common: TDCBF_CANCEL_BUTTON,
                radios: &radios,
                radio,
                check: (!found.typos.is_empty()).then_some(typos_label.as_str()),
                expanded: Some(&listing),
                footer: None,
            });
            match b {
                ANOTHER => continue,
                IMPORT => {}
                _ => return 0,
            }
            let tag = languages.get((r - 200).max(0) as usize).cloned().unwrap_or(start);
            return match import(&speller, &found, &tag, with_typos, false) {
                Ok(o) => {
                    let dic = format!(r"%APPDATA%\Microsoft\Spelling\{tag}");
                    tell(
                        "Done",
                        &format!(
                            "{}\n\nWord, Outlook, Edge, Eleonora, and the other programs using Windows' spell checker know them now (a program already open may need restarting).\n\n\
                             To take one out later: the words are in default.dic and the pairs in default.acl, in {dic} (plain text: open them in Notepad).",
                            summary(&o, false)
                        ),
                        TD_INFORMATION_ICON,
                    );
                    0
                }
                Err((code, e)) => {
                    tell("Windows refused", &e, TD_ERROR_ICON);
                    code
                }
            };
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_classic_lexicons() {
        let dir = std::env::temp_dir().join(format!("eudora-spelling-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Sub")).unwrap();
        std::fs::write(dir.join("uignore.tlx"), b"#LID 1033 1 3\r\nEleonora\r\nblackholed\tI\r\n\r\nEleonora\r\n").unwrap();
        std::fs::write(dir.join("UCHANGE.TLX"), b"#LID 1033 0 1\r\nrecieve:receive\r\n").unwrap();
        std::fs::write(dir.join("AUTOCORR.TLX"), b"#LID 1033 2 1\r\nteh:the\r\n").unwrap();
        std::fs::write(dir.join("american.tlx"), b"#LID 1033 1 1\r\nshould-not-come\r\n").unwrap();
        std::fs::write(dir.join("Sub").join("usuggest.tlx"), b"#LID 9 2 1\r\ncaf\xe9:caf\xe9s\r\n").unwrap();
        let f = read_folder(&dir).unwrap();
        assert_eq!(f.words, vec!["Eleonora", "blackholed"]);
        assert_eq!(f.pairs, vec![("recieve".into(), "receive".into()), ("café".into(), "cafés".into())]);
        assert_eq!(f.typos, vec![("teh".into(), "the".into())]);
        assert_eq!(f.lid, Some(1033));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_escapes() {
        assert_eq!(json("a\"b\\c\n"), "\"a\\\"b\\\\c\\n\"");
    }
}
