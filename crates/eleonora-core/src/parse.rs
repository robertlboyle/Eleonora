//! Turns a raw message into what the library stores and indexes, cleaning up what
//! thirty years of mail software got wrong. The raw bytes themselves are never changed:
//! fixes only affect the fields read from them.
//!
//! Handled here: headers with raw 8-bit text (decoded as Windows-1252 when not UTF-8),
//! text with no charset, Windows-1252 text labeled ISO-8859-1 (C1 control characters),
//! uuencoded attachments (decoded), BinHex attachments (kept, noted), missing or broken
//! dates (Received, mbox "From " line, file time), missing Message-IDs (made from the
//! content, so the same message from two sources gets the same one).

use std::borrow::Cow;
use std::panic::{AssertUnwindSafe, catch_unwind};

use mail_parser::{Address, Encoding, HeaderValue, Message, MessageParser, MessagePart, MimeHeaders};

/// Body text kept for the index, per message (characters). Longer bodies are cut.
pub const INDEX_BODY_LIMIT: usize = 256 * 1024;
const SNIPPET_LEN: usize = 200;
/// Dates later than this far past "now" are treated as broken (bad clocks).
const FUTURE_SLACK_SECS: i64 = 2 * 86_400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Addr {
    pub name: String,
    pub address: String,
}

impl Addr {
    /// "Name <address>", or whichever part exists.
    pub fn display(&self) -> String {
        match (self.name.is_empty(), self.address.is_empty()) {
            (false, false) => format!("{} <{}>", self.name, self.address),
            (false, true) => self.name.clone(),
            _ => self.address.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentKind {
    Mime,
    Uuencode,
    BinHex,
}

impl AttachmentKind {
    pub fn code(self) -> &'static str {
        match self {
            AttachmentKind::Mime => "mime",
            AttachmentKind::Uuencode => "uuencode",
            AttachmentKind::BinHex => "binhex",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AttachmentInfo {
    /// Where it is in the message: MIME part number, or "uu:<n>" / "binhex:<n>" inside the text.
    pub part: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    /// BLAKE3 of the decoded bytes (BinHex: of the encoded block, not decoded yet).
    pub hash: [u8; 32],
    pub kind: AttachmentKind,
    /// A picture the message's HTML shows itself (a logo, a signature's photo: `cid:`), not a
    /// file the sender attached: no paperclip in the list for it.
    pub inline: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateSource {
    Header,
    Received,
    Envelope,
    File,
    Unknown,
}

impl DateSource {
    pub fn code(self) -> u8 {
        match self {
            DateSource::Header => 0,
            DateSource::Received => 1,
            DateSource::Envelope => 2,
            DateSource::File => 3,
            DateSource::Unknown => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseStatus {
    Ok,
    /// Parsed, but something had to be guessed or fixed (see `problems`).
    Fixed,
    /// The parser couldn't read it: stored raw, searchable as plain text.
    Failed,
}

impl ParseStatus {
    pub fn code(self) -> u8 {
        match self {
            ParseStatus::Ok => 0,
            ParseStatus::Fixed => 1,
            ParseStatus::Failed => 2,
        }
    }
}

/// Something that had to be fixed or guessed. `kind` is a short stable code.
#[derive(Clone, Debug)]
pub struct Problem {
    pub kind: &'static str,
    pub detail: String,
}

/// Where the date came from when the Date header was missing or broken.
#[derive(Clone, Copy, Debug, Default)]
pub struct DateHints {
    /// The mbox "From " line's date.
    pub envelope: Option<i64>,
    /// The file's modification time (EML files).
    pub file: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct ParsedMessage {
    pub hash: [u8; 32],
    pub raw_len: u64,
    pub message_id: String,
    pub message_id_made: bool,
    /// Unix seconds, UTC; 0 when unknown.
    pub date: i64,
    pub date_source: DateSource,
    pub from: Vec<Addr>,
    pub to: Vec<Addr>,
    pub cc: Vec<Addr>,
    pub bcc: Vec<Addr>,
    pub subject: String,
    pub snippet: String,
    pub body_text: String,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
    pub list_id: Option<String>,
    pub attachments: Vec<AttachmentInfo>,
    pub status: ParseStatus,
    pub problems: Vec<Problem>,
}

impl ParsedMessage {
    /// The attachments the sender attached: not the pictures the message shows in its text
    /// (the list's paperclip and `hasattachment:` count these).
    pub fn attached(&self) -> usize {
        self.attachments.iter().filter(|a| !a.inline).count()
    }

    pub fn from_display(&self) -> String {
        self.from.first().map(Addr::display).unwrap_or_default()
    }

    fn note(&mut self, kind: &'static str, detail: impl Into<String>) {
        if !self.problems.iter().any(|p| p.kind == kind) {
            self.problems.push(Problem { kind, detail: detail.into() });
        }
    }
}

/// Parses a raw message. Never fails: what can't be read is noted and kept as plain text.
pub fn parse(raw: &[u8], hints: DateHints, now: i64) -> ParsedMessage {
    let hash = *blake3::hash(raw).as_bytes();
    let result = catch_unwind(AssertUnwindSafe(|| parse_inner(raw, hash, hints, now)));
    match result {
        Ok(Some(parsed)) => parsed,
        Ok(None) => fallback(raw, hash, hints, now, "the message structure couldn't be read"),
        Err(_) => fallback(raw, hash, hints, now, "the mail parser stopped on this message"),
    }
}

fn empty(raw: &[u8], hash: [u8; 32]) -> ParsedMessage {
    ParsedMessage {
        hash,
        raw_len: raw.len() as u64,
        message_id: String::new(),
        message_id_made: false,
        date: 0,
        date_source: DateSource::Unknown,
        from: Vec::new(),
        to: Vec::new(),
        cc: Vec::new(),
        bcc: Vec::new(),
        subject: String::new(),
        snippet: String::new(),
        body_text: String::new(),
        in_reply_to: Vec::new(),
        references: Vec::new(),
        list_id: None,
        attachments: Vec::new(),
        status: ParseStatus::Ok,
        problems: Vec::new(),
    }
}

fn parse_inner(raw: &[u8], hash: [u8; 32], hints: DateHints, now: i64) -> Option<ParsedMessage> {
    let mut out = empty(raw, hash);
    let fixed = fix_header_block(raw);
    // (the headers' own bytes only: a classic message read with its MIME headers replaced is
    // rewritten too, and that had said this of plain ASCII headers)
    if matches!(fix_header_block_as_is(raw), Cow::Owned(_)) {
        // (headers are 7-bit ASCII by RFC 5322, other characters encoded by RFC 2047)
        out.note("header-8bit", "the headers hold unencoded 8-bit characters, which RFC 5322 doesn't allow (headers are 7-bit ASCII, other characters encoded as RFC 2047 says); they were read as Windows-1252, what the sending program most likely meant");
    }
    let message = MessageParser::default().parse(fixed.as_ref())?;
    if message.parts.is_empty() {
        return None;
    }

    out.subject = clean_line(&fix_c1(message.subject().unwrap_or_default(), &mut out));
    out.from = addresses(message.from(), &mut out);
    out.to = addresses(message.to(), &mut out);
    out.cc = addresses(message.cc(), &mut out);
    out.bcc = addresses(message.bcc(), &mut out);
    out.in_reply_to = ids(message.in_reply_to());
    out.references = ids(message.references());
    out.list_id = message.list_id().as_text().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());

    let (date, source) = best_date(&message, hints, now, &mut out);
    out.date = date;
    out.date_source = source;

    let mut body = String::new();
    let mut uu_count = 0;
    for &part_id in &message.text_body {
        let Some(part) = message.parts.get(part_id as usize) else { continue };
        let text = part_text(fixed.as_ref(), part, &mut out);
        let text = if part.is_text_html() { Cow::Owned(mail_parser::decoders::html::html_to_text(&text)) } else { text };
        let text = extract_inline_attachments(&text, &mut out, &mut uu_count);
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(&text);
    }
    // a plain-text version left empty beside the real HTML one (Walgreens' receipts, 2026-10-17:
    // no preview, nothing to search, no Receipt): the text comes from the HTML then
    if body.trim().is_empty() {
        for &part_id in &message.html_body {
            let Some(part) = message.parts.get(part_id as usize) else { continue };
            if !part.is_text_html() {
                continue;
            }
            let html = part_text(fixed.as_ref(), part, &mut out);
            let text = mail_parser::decoders::html::html_to_text(&html);
            if !body.is_empty() {
                body.push_str("\n\n");
            }
            body.push_str(&text);
        }
    }
    out.snippet = snippet(&body);
    out.body_text = cap(body, INDEX_BODY_LIMIT);

    // the Content-IDs the HTML shows (`cid:`): those pictures are part of the message
    let html: String = message.parts.iter().filter(|p| p.is_text_html()).filter_map(|p| p.text_contents()).collect();
    for (n, &part_id) in message.attachments.iter().enumerate() {
        let Some(part) = message.parts.get(part_id as usize) else { continue };
        let mut a = mime_attachment(part, part_id, n);
        a.inline = a.mime.starts_with("image/")
            && part.content_id().map(|cid| cid.trim().trim_matches(['<', '>'])).is_some_and(|cid| !cid.is_empty() && html.contains(&format!("cid:{cid}")));
        out.attachments.push(a);
    }

    match message.message_id().map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => out.message_id = normalize_id(id),
        None => {
            out.message_id = made_message_id(&out);
            out.message_id_made = true;
            out.note("no-message-id", "no Message-ID: one was made from the content");
        }
    }
    if !out.problems.is_empty() {
        out.status = ParseStatus::Fixed;
    }
    Some(out)
}

/// A message ready to show: the same reading the index got (`parsed`: addresses, date, problems,
/// attachments), plus its bodies in full.
#[derive(Clone, Debug)]
pub struct DisplayMessage {
    pub parsed: ParsedMessage,
    /// The HTML body, with `cid:` pictures turned into `data:` URLs. Not cleaned: show it only
    /// in a sandbox that runs no scripts and loads nothing from the network.
    pub html: Option<String>,
    /// The text body (from the HTML when there's no text part), uuencoded blocks taken out.
    pub text: String,
    /// The header block as written.
    pub headers: String,
    /// The attachments the HTML shows itself (pictures it names by `cid:`): their part numbers.
    pub inline: Vec<String>,
}

/// Reads a message for display. Never fails, like [`parse`].
pub fn display(raw: &[u8], now: i64) -> DisplayMessage {
    let parsed = parse(raw, DateHints::default(), now);
    let end = header_end(raw);
    let headers = decode_8bit(&raw[..end]).trim_end().to_string();
    let bodies = catch_unwind(AssertUnwindSafe(|| display_bodies(raw))).ok().flatten();
    let (html, text, inline) = bodies.unwrap_or_else(|| (None, decode_8bit(&raw[end..]).trim_start().to_string(), Vec::new()));
    DisplayMessage { parsed, html, text, headers, inline }
}

fn display_bodies(raw: &[u8]) -> Option<(Option<String>, String, Vec<String>)> {
    let fixed = fix_header_block(raw);
    let message = MessageParser::default().parse(fixed.as_ref())?;
    let mut scratch = empty(raw, [0; 32]);
    let (html, placed) = html_in_order(&message, fixed.as_ref(), &mut scratch);
    let html = html.map(|h| inline_pictures(&message, h));
    let (html, inline) = match html {
        Some((h, mut parts)) => {
            parts.extend(placed);
            (Some(h), parts)
        }
        None => (None, Vec::new()),
    };
    let mut text = String::new();
    let mut uu_count = 0;
    for &part_id in &message.text_body {
        let Some(part) = message.parts.get(part_id as usize) else { continue };
        let body = part_text(fixed.as_ref(), part, &mut scratch);
        let body = if part.is_text_html() { Cow::Owned(mail_parser::decoders::html::html_to_text(&body)) } else { body };
        let body = extract_inline_attachments(&body, &mut scratch, &mut uu_count);
        // Apple Mail marks where a pasted picture or file sat with U+FFFC (object replacement)
        let body = if body.contains('\u{FFFC}') { Cow::Owned(body.replace('\u{FFFC}', "[attachment]")) } else { body };
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&body);
    }
    Some((html, text, inline))
}

/// Every text part of a message as text: the plain parts and the HTML ones (made into text),
/// each once. For reading facts out of a message (amounts), where the HTML part often holds
/// what the plain one leaves out. Never fails: an unreadable message gives "".
pub fn all_text(raw: &[u8]) -> String {
    let fixed = fix_header_block(raw);
    let raw = fixed.as_ref();
    let Some(message) = catch_unwind(AssertUnwindSafe(|| MessageParser::default().parse(raw))).ok().flatten() else { return String::new() };
    let mut out = String::new();
    for part in message.parts.iter() {
        let text = match &part.body {
            mail_parser::PartType::Text(t) => t.to_string(),
            mail_parser::PartType::Html(h) => mail_parser::decoders::html::html_to_text(h),
            _ => continue,
        };
        out.push_str(&text);
        out.push('\n');
        if out.len() > 200_000 {
            break;
        }
    }
    out
}

/// The message's HTML as its sender laid it out. Usually one HTML part; but Apple Mail sends a
/// message with pasted pictures or files as multipart/mixed pieces in order (HTML, a picture,
/// HTML, a file, HTML…), each piece a page of its own, and reading only the first lost all
/// the rest. Every HTML piece's body is put inside the first piece's page, in order, a plain
/// text piece as text, and a picture between them where it was (a `data:` picture); a file
/// that isn't a picture stays in the attachment list. With the part numbers of the pictures
/// placed this way.
fn html_in_order(message: &Message, raw: &[u8], scratch: &mut ParsedMessage) -> (Option<String>, Vec<String>) {
    use base64::Engine as _;
    let ids: Vec<usize> = message.html_body.iter().map(|&id| id as usize).collect();
    let Some(first) = ids.iter().position(|&id| message.parts.get(id).is_some_and(|p| p.is_text_html())) else { return (None, Vec::new()) };
    let page = part_text(raw, &message.parts[ids[first]], scratch).into_owned();
    let mut more = String::new();
    let mut placed = Vec::new();
    for &id in &ids[first + 1..] {
        let Some(part) = message.parts.get(id) else { continue };
        if part.is_text_html() {
            let piece = part_text(raw, part, scratch);
            more.push_str(body_inside(&piece));
        } else if part.is_text() {
            let piece = part_text(raw, part, scratch);
            more.push_str("<div style=\"white-space: pre-wrap\">");
            more.push_str(&escape_text(&piece));
            more.push_str("</div>");
        } else if let Some(ct) = part.content_type().filter(|ct| ct.ctype().eq_ignore_ascii_case("image")) {
            // a picture the HTML names by cid: is put in where it's named, not here
            if part.content_id().is_some_and(|cid| {
                let reference = format!("cid:{}", cid.trim().trim_matches(['<', '>']));
                page.contains(&reference) || more.contains(&reference)
            }) || part.content_disposition().is_some_and(|d| d.ctype().eq_ignore_ascii_case("attachment"))
                || !could_be_picture(part.contents())
            {
                continue;
            }
            let mime = format!("image/{}", ct.subtype().unwrap_or("png")).to_ascii_lowercase();
            let name = escape_text(part.attachment_name().unwrap_or(""));
            more.push_str(&format!(
                "<div><img src=\"data:{mime};base64,{}\" alt=\"{name}\" style=\"max-width: 100%\"></div>",
                base64::engine::general_purpose::STANDARD.encode(part.contents())
            ));
            placed.push(id.to_string());
        }
    }
    if more.is_empty() {
        return (Some(page), placed);
    }
    // inside the first page's body, before its last </body> (else at the end)
    let lower = page.to_ascii_lowercase();
    let html = match lower.rfind("</body") {
        Some(at) => format!("{}{more}{}", &page[..at], &page[at..]),
        None => format!("{page}{more}"),
    };
    (Some(html), placed)
}

/// What's between an HTML page's `<body …>` and `</body>` (the whole text when it has none).
fn body_inside(page: &str) -> &str {
    let lower = page.to_ascii_lowercase();
    let start = lower.find("<body").and_then(|at| lower[at..].find('>').map(|end| at + end + 1)).unwrap_or(0);
    let end = lower.rfind("</body").filter(|&e| e >= start).unwrap_or(page.len());
    &page[start..end]
}

fn escape_text(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Points `cid:` references at the pictures themselves (`data:` URLs); with the part numbers
/// of the pictures it showed that way.
fn inline_pictures(message: &Message, mut html: String) -> (String, Vec<String>) {
    use base64::Engine as _;
    let mut shown = Vec::new();
    if !html.contains("cid:") {
        return (html, shown);
    }
    // a picture is shown when the text names it, also when another part has the same Content-ID
    // and was put in first
    let named = html.clone();
    for (n, part) in message.parts.iter().enumerate() {
        let (Some(cid), Some(ct)) = (part.content_id(), part.content_type()) else { continue };
        if !ct.ctype().eq_ignore_ascii_case("image") {
            continue;
        }
        let mime = format!("image/{}", ct.subtype().unwrap_or("png")).to_ascii_lowercase();
        if !could_be_picture(part.contents()) {
            continue;
        }
        let url = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(part.contents()));
        let reference = format!("cid:{}", cid.trim().trim_matches(['<', '>']));
        if named.contains(&reference) {
            if html.contains(&reference) {
                html = html.replace(&reference, &url);
            }
            shown.push(n.to_string());
        }
    }
    (html, shown)
}

/// Whether bytes said to be a picture could be one: not a web page.
pub fn could_be_picture(bytes: &[u8]) -> bool {
    let start = bytes.trim_ascii_start();
    let head = &start[..start.len().min(16)];
    let lower = head.to_ascii_lowercase();
    !(lower.starts_with(b"<!doctype") || lower.starts_with(b"<html") || lower.starts_with(b"<head") || lower.starts_with(b"<body"))
}

/// What's kept when the parser can't read a message: the header lines we can find and the
/// whole thing as text, so it can still be found.
fn fallback(raw: &[u8], hash: [u8; 32], hints: DateHints, now: i64, why: &str) -> ParsedMessage {
    let mut out = empty(raw, hash);
    out.status = ParseStatus::Failed;
    out.note("unreadable", why);
    let text = decode_8bit(raw);
    out.subject = raw_header(raw, "subject").map(|s| clean_line(&decode_8bit(&s))).unwrap_or_default();
    out.snippet = snippet(&text);
    out.body_text = cap(text.into_owned(), INDEX_BODY_LIMIT);
    let (date, source) = hint_date(hints, now);
    out.date = date;
    out.date_source = source;
    out.message_id = made_message_id(&out);
    out.message_id_made = true;
    out
}

fn hint_date(hints: DateHints, now: i64) -> (i64, DateSource) {
    let plausible = |t: &i64| (0..=now + FUTURE_SLACK_SECS).contains(t);
    if let Some(t) = hints.envelope.filter(plausible) {
        (t, DateSource::Envelope)
    } else if let Some(t) = hints.file.filter(plausible) {
        (t, DateSource::File)
    } else {
        (0, DateSource::Unknown)
    }
}

fn best_date(message: &Message, hints: DateHints, now: i64, out: &mut ParsedMessage) -> (i64, DateSource) {
    let plausible = |t: i64| (0..=now + FUTURE_SLACK_SECS).contains(&t);
    if let Some(dt) = message.date().filter(|d| d.is_valid()) {
        let t = dt.to_timestamp();
        if plausible(t) {
            return (t, DateSource::Header);
        }
        out.note("bad-date", format!("Date header out of range ({})", dt.to_rfc3339()));
    } else if let Some(text) = message.header_raw("Date") {
        match lenient_date(text).filter(|t| plausible(*t)) {
            Some(t) => {
                out.note("loose-date", format!("Date header in an old format read loosely ({})", text.trim()));
                return (t, DateSource::Header);
            }
            None => out.note("bad-date", format!("Date header couldn't be read ({})", text.trim())),
        }
    } else {
        out.note("no-date", "no Date header");
    }
    // The newest Received line is the first one; the oldest (last) is closest to sending.
    let received = message
        .received_all()
        .filter_map(|r| r.date())
        .filter(|d| d.is_valid())
        .map(|d| d.to_timestamp())
        .filter(|t| plausible(*t))
        .last();
    if let Some(t) = received {
        return (t, DateSource::Received);
    }
    hint_date(hints, now)
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// Zone names old mail used, in minutes east of UTC.
fn zone_minutes(name: &str) -> Option<i64> {
    Some(match name.to_ascii_uppercase().as_str() {
        "GMT" | "UT" | "UTC" | "Z" | "WET" => 0,
        "BST" | "CET" | "MET" | "MEZ" | "WEST" => 60,
        "CEST" | "MEST" | "MESZ" | "EET" => 120,
        "EEST" => 180,
        "IST" => 330,
        "JST" | "KST" => 540,
        "AEST" | "EAST" => 600,
        "AST" | "EDT" => -240,
        "EST" => -300,
        "CDT" => -300,
        "CST" => -360,
        "MDT" => -360,
        "MST" => -420,
        "PDT" => -420,
        "PST" => -480,
        "AKST" => -540,
        "HST" => -600,
        _ => return None,
    })
}

/// Reads the dates old mail software wrote that strict RFC 822 parsing refuses: no seconds,
/// no weekday, two-digit years ("95" = 1995, "03" = 2003), three-digit Y2K-bug years ("100" =
/// 2000), zone names, "1995-02-01 09:00", words in any order. Unix seconds UTC.
pub fn lenient_date(text: &str) -> Option<i64> {
    // drop comments: "(EST)"
    let mut cleaned = String::with_capacity(text.len());
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => cleaned.push(if c == ',' { ' ' } else { c }),
            _ => {}
        }
    }
    let tokens: Vec<&str> = cleaned.split_whitespace().collect();
    let (mut year, mut month, mut day) = (None::<i64>, None::<u32>, None::<u32>);
    let (mut h, mut m, mut s) = (0u32, 0u32, 0u32);
    let mut offset = 0i64;
    let mut numbers: Vec<i64> = Vec::new();
    for token in &tokens {
        let lower = token.to_ascii_lowercase();
        if let Some((y, mo, d)) = iso_date(token) {
            (year, month, day) = (Some(y), Some(mo), Some(d));
        } else if lower.len() >= 3 && MONTHS.contains(&&lower[..3]) && lower.chars().all(|c| c.is_ascii_alphabetic() || c == '.') {
            month = MONTHS.iter().position(|x| *x == &lower[..3]).map(|i| i as u32 + 1);
        } else if token.contains(':') {
            let mut parts = token.split(':').map(|p| p.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<u32>());
            h = parts.next()?.ok()?;
            m = parts.next().and_then(|p| p.ok()).unwrap_or(0);
            s = parts.next().and_then(|p| p.ok()).unwrap_or(0);
        } else if (token.starts_with('+') || token.starts_with('-')) && token.len() == 5 && token[1..].bytes().all(|b| b.is_ascii_digit()) {
            let v: i64 = token[1..].parse().ok()?;
            offset = (v / 100 * 60 + v % 100) * if token.starts_with('-') { -1 } else { 1 };
        } else if let Some(z) = zone_minutes(token) {
            offset = z;
        } else if let Ok(n) = token.parse::<i64>() {
            numbers.push(n);
        }
    }
    // Numbers left: the day and the year, in either order.
    for n in numbers {
        if day.is_none() && (1..=31).contains(&n) {
            day = Some(n as u32);
        } else if year.is_none() {
            year = Some(match n {
                0..=49 => 2000 + n,
                50..=99 => 1900 + n,
                100..=199 => 1900 + n, // the Y2K bug: years counted from 1900
                _ => n,
            });
        }
    }
    let date = chrono::NaiveDate::from_ymd_opt(year? as i32, month?, day?)?.and_hms_opt(h.min(23), m.min(59), s.min(59))?;
    Some(date.and_utc().timestamp() - offset * 60)
}

fn iso_date(token: &str) -> Option<(i64, u32, u32)> {
    let parts: Vec<&str> = token.split(['-', '/']).collect();
    if parts.len() != 3 || parts[0].len() != 4 {
        return None;
    }
    Some((parts[0].parse().ok()?, parts[1].parse().ok()?, parts[2].get(..2).unwrap_or(parts[2]).parse().ok()?))
}

fn addresses(address: Option<&Address>, out: &mut ParsedMessage) -> Vec<Addr> {
    let Some(address) = address else { return Vec::new() };
    address
        .iter()
        .map(|a| Addr {
            name: clean_line(&fix_c1(a.name().unwrap_or_default(), out)),
            address: a.address().unwrap_or_default().trim().to_string(),
        })
        .filter(|a| !a.name.is_empty() || !a.address.is_empty())
        .collect()
}

fn ids(value: &HeaderValue) -> Vec<String> {
    let list: Vec<&str> = match value {
        HeaderValue::Text(t) => vec![t.as_ref()],
        HeaderValue::TextList(l) => l.iter().map(|s| s.as_ref()).collect(),
        _ => Vec::new(),
    };
    list.into_iter().map(normalize_id).filter(|s| !s.is_empty()).collect()
}

/// Message-IDs without angle brackets and spaces (case kept: the left part is case-sensitive).
pub fn normalize_id(id: &str) -> String {
    id.trim().trim_start_matches('<').trim_end_matches('>').chars().filter(|c| !c.is_whitespace()).collect()
}

/// A Message-ID made from what doesn't change between copies of a message (not the raw
/// bytes: another copy may have more Received lines).
fn made_message_id(m: &ParsedMessage) -> String {
    let mut h = blake3::Hasher::new();
    h.update(&m.date.to_le_bytes());
    for a in &m.from {
        h.update(a.address.to_lowercase().as_bytes());
    }
    h.update(b"\0");
    h.update(m.subject.as_bytes());
    h.update(b"\0");
    let body_start: String = m.body_text.chars().take(4096).collect();
    h.update(body_start.as_bytes());
    let hex = h.finalize().to_hex();
    format!("{}@made.eudora", &hex[..32])
}

fn mime_attachment(part: &MessagePart, part_id: u32, n: usize) -> AttachmentInfo {
    let contents = part.contents();
    let mime = part
        .content_type()
        .map(|ct| match ct.subtype() {
            Some(sub) => format!("{}/{}", ct.ctype(), sub),
            None => ct.ctype().to_string(),
        })
        .unwrap_or_else(|| "application/octet-stream".into())
        .to_ascii_lowercase();
    let name = part
        .attachment_name()
        .map(|s| clean_line(s))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| if part.is_message() { format!("message-{}.eml", n + 1) } else { format!("attachment-{}", n + 1) });
    AttachmentInfo {
        part: part_id.to_string(),
        name,
        mime,
        size: contents.len() as u64,
        hash: *blake3::hash(contents).as_bytes(),
        kind: AttachmentKind::Mime,
        inline: false,
    }
}

/// A text part's text, re-read from its bytes when it had no charset and wasn't UTF-8.
fn part_text<'a>(raw: &[u8], part: &'a MessagePart, out: &mut ParsedMessage) -> Cow<'a, str> {
    let text = part.text_contents().unwrap_or_default();
    let charset = part.content_type().and_then(|c| c.attribute("charset")).map(|c| c.to_ascii_lowercase());
    let unlabeled = matches!(charset.as_deref(), None | Some("us-ascii") | Some("ascii"));
    if text.contains('\u{FFFD}') && unlabeled && part.encoding == Encoding::None {
        let start = part.raw_body_offset() as usize;
        let end = (part.raw_end_offset() as usize).min(raw.len());
        if let Some(bytes) = raw.get(start..end) {
            if std::str::from_utf8(bytes).is_err() {
                out.note("charset-guessed", "the text holds 8-bit characters but names no character set (without one it should be US-ASCII); read as Windows-1252, what the sending program most likely meant");
                return Cow::Owned(decode_8bit(bytes).into_owned());
            }
        }
    }
    match fix_c1(text, out) {
        Cow::Owned(s) => Cow::Owned(s),
        Cow::Borrowed(_) => Cow::Borrowed(text),
    }
}

/// Bytes as UTF-8 when they are, else as Windows-1252 (what old mail without a charset
/// almost always was).
pub fn decode_8bit(bytes: &[u8]) -> Cow<'_, str> {
    match std::str::from_utf8(bytes) {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => encoding_rs::WINDOWS_1252.decode_without_bom_handling(bytes).0,
    }
}

/// C1 control characters (U+0080-U+009F) never occur in real text: they're Windows-1252
/// bytes (curly quotes, dashes, €) decoded as ISO-8859-1.
fn fix_c1<'a>(text: &'a str, out: &mut ParsedMessage) -> Cow<'a, str> {
    if !text.chars().any(|c| ('\u{80}'..='\u{9f}').contains(&c)) {
        return Cow::Borrowed(text);
    }
    out.note("c1-fixed", "Windows-1252 characters labeled as ISO-8859-1");
    let fixed = text
        .chars()
        .map(|c| {
            if ('\u{80}'..='\u{9f}').contains(&c) {
                let byte = [c as u32 as u8];
                encoding_rs::WINDOWS_1252.decode_without_bom_handling(&byte).0.chars().next().unwrap_or(c)
            } else {
                c
            }
        })
        .collect();
    Cow::Owned(fixed)
}

/// End of the header block (index of the blank line's first byte), or the whole message.
fn header_end(raw: &[u8]) -> usize {
    let mut i = 0;
    while i < raw.len() {
        match memchr::memchr(b'\n', &raw[i..]) {
            Some(n) => {
                let line_start = i + n + 1;
                if raw.get(line_start) == Some(&b'\n') {
                    return line_start;
                }
                if raw.get(line_start..line_start + 2) == Some(b"\r\n") {
                    return line_start;
                }
                i = line_start;
            }
            None => break,
        }
    }
    raw.len()
}

/// When the header block holds raw 8-bit text that isn't UTF-8, a copy with the headers
/// converted from Windows-1252 to UTF-8 (the body untouched) for the parser to read.
fn fix_header_block(raw: &[u8]) -> Cow<'_, [u8]> {
    match classic_converted(raw) {
        Some(fixed) => Cow::Owned(fix_header_block_as_is(&fixed).into_owned()),
        None => fix_header_block_as_is(raw),
    }
}

/// Classic Eudora stores a message it received already converted: the body decoded, its HTML
/// between `<x-html>` tags, attachments saved apart ("Attachment Converted:" lines), while the
/// original `Content-Type` header stays, often multipart with a boundary that no longer appears
/// in the body. Read that way the body was one unnamed attachment and the message showed
/// "(no text)". Such a message is read with its MIME headers
/// replaced: HTML when it holds `<x-html>`, else plain text. The stored bytes never change, so
/// messages imported before read right with no new import.
fn classic_converted(raw: &[u8]) -> Option<Vec<u8>> {
    let end = header_end(raw);
    let body = &raw[end..];
    // (the last Content-Type, the one the parser goes by: an old mailer wrote "text/plain" and
    // then "multipart/mixed", and read by the first the text was lost)
    let content_type = last_header(raw, "Content-Type").map(|v| String::from_utf8_lossy(&v).into_owned()).unwrap_or_default();
    let ct = content_type.to_ascii_lowercase();
    let head = String::from_utf8_lossy(&body[..body.len().min(256 * 1024)]).to_ascii_lowercase();
    // (on a line of its own, closed again: a message that only talks about the tag isn't one)
    // (or its first line, even unclosed: a damaged mailbox)
    let first_line = head.lines().find(|l| !l.trim().is_empty()).map(str::trim).unwrap_or("");
    let has_html = first_line == "<x-html>" || ((head.starts_with("<x-html>") || head.contains("\n<x-html>")) && head.contains("</x-html>"));
    let lost_boundary = ct.starts_with("multipart/")
        && match boundary_of(&content_type) {
            Some(b) => !String::from_utf8_lossy(body).contains(&format!("--{b}")),
            None => true,
        };
    // classic's flowed text (format=flowed, RFC 3676) between <x-flowed> lines: the tags showed
    // as words and its lines stayed broken
    // (its first line; the closing tag can be missing in a damaged mailbox)
    // (classic sometimes wrote the first words on the tag's own line: "<x-flowed>At 9:06 AM…")
    let has_flowed = head.lines().find(|l| !l.trim().is_empty()).is_some_and(|l| l.trim_start().starts_with("<x-flowed>"));
    // classic's own sent mail written in HTML: the page as it is, with no Content-Type and no
    // <x-html> tags, so it showed as its source
    let bare_html = content_type.trim().is_empty()
        && !has_html
        && (first_line.starts_with("<html") || first_line.starts_with("<!doctype html"))
        && (head.contains("</html>") || head.contains("</body>"));
    if bare_html {
        let charset = if std::str::from_utf8(body).is_ok() { "utf-8" } else { "windows-1252" };
        let mut out = Vec::with_capacity(raw.len() + 80);
        out.extend_from_slice(raw[..end].trim_ascii_end());
        out.extend_from_slice(format!("\r\nContent-Type: text/html; charset={charset}\r\nContent-Transfer-Encoding: 8bit\r\n\r\n").as_bytes());
        out.extend_from_slice(body.strip_prefix(b"\r\n").or_else(|| body.strip_prefix(b"\n")).unwrap_or(body));
        return Some(out);
    }
    // classic's styled text (text/enriched, RFC 1896) between <x-rich> tags: shown as nothing,
    // the parser not reading enriched text
    let has_rich = !has_html && first_line.starts_with("<x-rich>");
    if !lost_boundary && !has_flowed && !has_rich && !(has_html && !ct.starts_with("multipart/")) {
        return None;
    }
    let charset = if std::str::from_utf8(body).is_ok() { "utf-8" } else { "windows-1252" };
    let kind = if has_html { "text/html" } else { "text/plain" };
    let mut out = Vec::with_capacity(raw.len() + 80);
    let mut skipping = false;
    for line in raw[..end].split_inclusive(|b| *b == b'\n') {
        if line.trim_ascii().is_empty() {
            continue;
        }
        if line.first().is_some_and(|b| *b == b' ' || *b == b'\t') {
            if !skipping {
                out.extend_from_slice(line);
            }
            continue;
        }
        let name = line.iter().position(|b| *b == b':').map(|c| line[..c].trim_ascii().to_ascii_lowercase());
        skipping = matches!(name.as_deref(), Some(b"content-type" | b"content-transfer-encoding"));
        if !skipping {
            out.extend_from_slice(line);
        }
    }
    out.extend_from_slice(format!("Content-Type: {kind}; charset={charset}\r\nContent-Transfer-Encoding: 8bit\r\n\r\n").as_bytes());
    // (the body as stored begins with the header block's blank line)
    let body = body.strip_prefix(b"\r\n").or_else(|| body.strip_prefix(b"\n")).unwrap_or(body);
    let shown = classic_body(body, has_html);
    out.extend_from_slice(&if has_rich { enriched_to_text(&shown) } else { shown });
    Some(out)
}

/// An HTML page's words, its tags (and what's inside `<style>` / `<head>` markup) taken out.
fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// Enriched text (RFC 1896) as plain text: `<param>` contents dropped, other tags taken out,
/// "<<" a "<", a lone line break a space and n line breaks n - 1 (the RFC's rule).
fn enriched_to_text(body: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(body).replace("\r\n", "\n");
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut param = 0usize;
    let mut breaks = 0usize;
    while let Some(c) = chars.next() {
        if c == '\n' {
            breaks += 1;
            continue;
        }
        if breaks > 0 {
            if param == 0 {
                if breaks == 1 {
                    out.push(' ');
                } else {
                    out.extend(std::iter::repeat_n('\n', breaks - 1));
                }
            }
            breaks = 0;
        }
        if c == '<' {
            if chars.peek() == Some(&'<') {
                chars.next();
                if param == 0 {
                    out.push('<');
                }
                continue;
            }
            let tag: String = chars.by_ref().take_while(|c| *c != '>').collect();
            match tag.trim().to_ascii_lowercase().as_str() {
                "param" => param += 1,
                "/param" => param = param.saturating_sub(1),
                _ => {}
            }
            continue;
        }
        if param == 0 {
            out.push(c);
        }
    }
    if breaks > 1 {
        out.extend(std::iter::repeat_n('\n', breaks - 1));
    }
    out.replace('\n', "\r\n").into_bytes()
}

/// A classic body made readable: a part header classic left at its start dropped; HTML = what's
/// between the `<x-html>` tags, the words outside them ("Attachment Converted" lines, text before
/// the HTML) added after it as text (they were outside the page, so the page showed alone, or
/// nothing, with `<x-html>` before its DOCTYPE); text = `<x-flowed>` blocks joined at their soft
/// line breaks and the tags taken out. Line ends stay as stored.
fn classic_body(body: &[u8], html: bool) -> Vec<u8> {
    // classic's tags on lines of their own (it sometimes wrote "<x-flowed>At 9:06 AM, Ann
    // wrote:" or "-Pat</x-flowed>")
    let mut owned: Vec<Vec<u8>> = Vec::new();
    const TAGS: [&[u8]; 6] = [b"<x-flowed>", b"</x-flowed>", b"<x-html>", b"</x-html>", b"<x-rich>", b"</x-rich>"];
    for l in body.split_inclusive(|b| *b == b'\n') {
        let mut rest = l;
        loop {
            let lower = rest.to_ascii_lowercase();
            let found = TAGS.iter().filter_map(|t| lower.windows(t.len()).position(|w| w == *t).map(|at| (at, t.len()))).min();
            let Some((at, len)) = found else {
                if !rest.is_empty() {
                    owned.push(rest.to_vec());
                }
                break;
            };
            if !rest[..at].trim_ascii().is_empty() {
                let mut before = rest[..at].to_vec();
                before.extend_from_slice(b"\r\n");
                owned.push(before);
            }
            let mut t = rest[at..at + len].to_vec();
            t.extend_from_slice(b"\r\n");
            owned.push(t);
            rest = &rest[at + len..];
            if rest.trim_ascii().is_empty() {
                break;
            }
        }
    }
    let mut lines: Vec<&[u8]> = owned.iter().map(Vec::as_slice).collect();
    // ("Content-Type: text/html;" and a blank line, left from the part classic took apart)
    let mut start = 0;
    while lines.get(start).is_some_and(|l| l.len() > 8 && l[..8].eq_ignore_ascii_case(b"content-")) || (start > 0 && lines.get(start).is_some_and(|l| l.first().is_some_and(|b| *b == b' ' || *b == b'\t'))) {
        start += 1;
    }
    if start > 0 && lines.get(start).is_some_and(|l| l.trim_ascii().is_empty()) {
        lines.drain(..=start);
    }
    let tag = |l: &[u8]| String::from_utf8_lossy(l.trim_ascii()).to_ascii_lowercase();
    let mut out = Vec::with_capacity(body.len() + 64);
    if html {
        let (mut page, mut outside, mut before) = (Vec::new(), Vec::<&[u8]>::new(), Vec::<&[u8]>::new());
        let (mut inside, mut pages) = (false, 0usize);
        for l in &lines {
            match tag(l).as_str() {
                "<x-html>" => {
                    inside = true;
                    pages += 1;
                }
                "</x-html>" => inside = false,
                "<x-flowed>" | "</x-flowed>" | "<x-rich>" | "</x-rich>" => {}
                _ if inside => page.extend_from_slice(l),
                _ => {
                    // a file classic saved apart, between the parts of the page (Apple Mail
                    // sends a picture or file between two HTML parts): kept in its place, for
                    // the message view to show there (`classic_attachments_in`)
                    let mut one = b"\r\n".to_vec();
                    one.extend_from_slice(l);
                    let found = crate::old_attachments::references(&one);
                    match found.first() {
                        Some(r) if r.kind == "attached" => {
                            let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
                            page.extend_from_slice(
                                format!("\r\n<div class=\"classic-attachment\" data-classic-name=\"{}\">Attachment Converted: &quot;{}&quot;</div>\r\n", esc(&r.name), esc(&r.path)).as_bytes(),
                            );
                        }
                        _ if pages == 0 => before.push(l),
                        _ => outside.push(l),
                    }
                }
            }
        }
        // the text version classic kept before the HTML (a message sent as text and HTML): the
        // same words again under the page, so left out when the page has nearly all of them
        if !before.is_empty() {
            let words = |s: &str| -> Vec<String> { s.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 3).map(str::to_lowercase).collect() };
            let text: Vec<String> = before.iter().flat_map(|l| words(&String::from_utf8_lossy(l))).collect();
            let shown: std::collections::HashSet<String> = words(&strip_tags(&String::from_utf8_lossy(&page))).into_iter().collect();
            let have = text.iter().filter(|w| shown.contains(*w)).count();
            if text.is_empty() || (text.len() >= 3 && have * 10 >= text.len() * 8) {
                before.clear();
            }
            before.append(&mut outside);
            outside = before;
        }
        out.extend_from_slice(&page);
        let words: Vec<String> = outside.iter().map(|l| String::from_utf8_lossy(l).trim_end().to_string()).collect();
        let first = words.iter().position(|w| !w.is_empty());
        if let Some(first) = first {
            let last = words.iter().rposition(|w| !w.is_empty()).unwrap_or(first);
            out.extend_from_slice(b"\r\n<div class=\"classic-outside\" style=\"white-space: pre-wrap; margin-top: 1em\">");
            for (i, w) in words[first..=last].iter().enumerate() {
                if i > 0 {
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(w.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").as_bytes());
            }
            out.extend_from_slice(b"</div>\r\n");
        }
        return out;
    }
    let mut flowed = false;
    let mut pending: Option<(usize, Vec<u8>)> = None; // a flowed paragraph being joined: its quote depth
    let flush = |pending: &mut Option<(usize, Vec<u8>)>, out: &mut Vec<u8>| {
        if let Some((_, p)) = pending.take() {
            out.extend_from_slice(&p);
            out.extend_from_slice(b"\r\n");
        }
    };
    for l in &lines {
        match tag(l).as_str() {
            "<x-flowed>" => {
                flowed = true;
                continue;
            }
            "</x-flowed>" => {
                flush(&mut pending, &mut out);
                flowed = false;
                continue;
            }
            _ => {}
        }
        if !flowed {
            flush(&mut pending, &mut out);
            out.extend_from_slice(l);
            continue;
        }
        let text = l.strip_suffix(b"\n").unwrap_or(l);
        let text = text.strip_suffix(b"\r").unwrap_or(text);
        let depth = text.iter().take_while(|b| **b == b'>').count();
        // (the quote marks stay on the paragraph's first line; a space after them is stuffing)
        let rest = &text[depth..];
        let soft = text.ends_with(b" ") && text != b"-- ";
        match &mut pending {
            Some((d, p)) if *d == depth => p.extend_from_slice(if depth > 0 { rest.strip_prefix(b" ").unwrap_or(rest) } else { rest }),
            _ => {
                flush(&mut pending, &mut out);
                pending = Some((depth, text.to_vec()));
            }
        }
        if !soft {
            flush(&mut pending, &mut out);
        }
    }
    flush(&mut pending, &mut out);
    out
}

/// A Content-Type's boundary parameter.
fn boundary_of(content_type: &str) -> Option<String> {
    let at = content_type.to_ascii_lowercase().find("boundary=")?;
    let rest = content_type[at + 9..].trim_start();
    let value = match rest.strip_prefix('"') {
        Some(q) => q.split('"').next().unwrap_or(""),
        None => rest.split([';', ' ', '\t', '\r', '\n']).next().unwrap_or(""),
    };
    (!value.is_empty()).then(|| value.to_string())
}

fn fix_header_block_as_is(raw: &[u8]) -> Cow<'_, [u8]> {
    let end = header_end(raw);
    let headers = &raw[..end];
    if headers.is_ascii() || std::str::from_utf8(headers).is_ok() {
        return Cow::Borrowed(raw);
    }
    let decoded = encoding_rs::WINDOWS_1252.decode_without_bom_handling(headers).0;
    let mut fixed = Vec::with_capacity(raw.len() + 64);
    fixed.extend_from_slice(decoded.as_bytes());
    fixed.extend_from_slice(&raw[end..]);
    Cow::Owned(fixed)
}

/// A header's raw value (folded lines joined), for messages the parser couldn't read. UTF-8
/// that was read as Windows-1252 and kept that way ("Ã©" for "é", "â€™" for "’"), as classic
/// Eudora 7.1 stored many messages, put right. None when nothing needed it (`classic_utf8`).
pub fn repair_utf8_read_as_1252(text: &str) -> Option<String> {
    crate::classic_utf8::repair(text)
}

pub fn raw_header(raw: &[u8], name: &str) -> Option<Vec<u8>> {
    let end = header_end(raw);
    let mut value: Option<Vec<u8>> = None;
    for line in raw[..end].split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if let Some(v) = value.as_mut() {
            if line.first().is_some_and(|b| *b == b' ' || *b == b'\t') {
                v.push(b' ');
                v.extend_from_slice(line.trim_ascii());
                continue;
            }
            return value;
        }
        if let Some(colon) = line.iter().position(|b| *b == b':') {
            if line[..colon].trim_ascii().eq_ignore_ascii_case(name.as_bytes()) {
                value = Some(line[colon + 1..].trim_ascii().to_vec());
            }
        }
    }
    value
}

/// A header's last value (folded lines joined), when a message names it more than once.
fn last_header(raw: &[u8], name: &str) -> Option<Vec<u8>> {
    let end = header_end(raw);
    let mut last = None;
    let mut at = 0;
    while at < end {
        let rest = &raw[at..end];
        if let Some(v) = raw_header(rest, name) {
            last = Some(v);
        }
        // the next header line that starts with the name
        let lower = rest.to_ascii_lowercase();
        let key = format!("
{}:", name.to_ascii_lowercase());
        match lower.windows(key.len()).skip(1).position(|w| w == key.as_bytes()) {
            Some(i) => at += i + 2,
            None => break,
        }
    }
    last
}

/// Finds uuencoded and BinHex blocks inside text, records them as attachments and
/// returns the text without them (encoded data would only clutter the index).
fn extract_inline_attachments<'a>(text: &'a str, out: &mut ParsedMessage, count: &mut usize) -> Cow<'a, str> {
    if !text.contains("begin ") && !text.contains("BinHex") {
        return Cow::Borrowed(text);
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut kept = String::with_capacity(text.len());
    let mut i = 0;
    let mut changed = false;
    while i < lines.len() {
        let line = lines[i].trim_end_matches('\r');
        if let Some(name) = uu_begin(line) {
            if let Some((data, next)) = uudecode(&lines, i + 1) {
                *count += 1;
                out.attachments.push(AttachmentInfo {
                    part: format!("uu:{count}"),
                    name: name.to_string(),
                    mime: "application/octet-stream".into(),
                    size: data.len() as u64,
                    hash: *blake3::hash(&data).as_bytes(),
                    kind: AttachmentKind::Uuencode,
                    inline: false,
                });
                kept.push_str(&format!("[uuencoded attachment: {name}]\n"));
                i = next;
                changed = true;
                continue;
            }
        }
        if line.contains("(This file must be converted with BinHex") {
            if let Some((block, next)) = binhex_block(&lines, i + 1) {
                *count += 1;
                out.attachments.push(AttachmentInfo {
                    part: format!("binhex:{count}"),
                    name: format!("binhex-{count}.hqx"),
                    mime: "application/mac-binhex40".into(),
                    size: block.len() as u64,
                    hash: *blake3::hash(block.as_bytes()).as_bytes(),
                    kind: AttachmentKind::BinHex,
                    inline: false,
                });
                out.note("binhex", "BinHex attachment kept as it was (not decoded yet)");
                kept.push_str("[BinHex attachment]\n");
                i = next;
                changed = true;
                continue;
            }
        }
        kept.push_str(lines[i]);
        if i + 1 < lines.len() {
            kept.push('\n');
        }
        i += 1;
    }
    if changed { Cow::Owned(kept) } else { Cow::Borrowed(text) }
}

/// "begin 644 report.doc" → "report.doc".
fn uu_begin(line: &str) -> Option<&str> {
    let rest = line.strip_prefix("begin ")?;
    let (mode, name) = rest.split_once(' ')?;
    (mode.len() >= 3 && mode.len() <= 4 && mode.bytes().all(|b| (b'0'..=b'7').contains(&b)) && !name.trim().is_empty())
        .then(|| name.trim())
}

/// Decodes uuencoded lines from `start` up to "end"; returns the bytes and the line after "end".
fn uudecode(lines: &[&str], start: usize) -> Option<(Vec<u8>, usize)> {
    let mut data = Vec::new();
    for (i, line) in lines.iter().enumerate().skip(start) {
        let line = line.trim_end_matches('\r');
        if line == "end" {
            return Some((data, i + 1));
        }
        let bytes = line.as_bytes();
        let Some(&len_char) = bytes.first() else { continue };
        let n = (len_char.wrapping_sub(b' ') & 0x3F) as usize;
        if n == 0 {
            continue;
        }
        let quad = |b: u8| (b.wrapping_sub(b' ')) & 0x3F;
        let mut out = Vec::with_capacity(n + 3);
        for chunk in bytes[1..].chunks(4) {
            let mut c = [0u8; 4];
            for (k, b) in chunk.iter().enumerate() {
                c[k] = quad(*b);
            }
            out.push((c[0] << 2) | (c[1] >> 4));
            out.push((c[1] << 4) | (c[2] >> 2));
            out.push((c[2] << 6) | c[3]);
        }
        if out.len() < n {
            return None;
        }
        data.extend_from_slice(&out[..n]);
        if i - start > 2_000_000 {
            return None;
        }
    }
    None
}

/// A BinHex 4.0 block: from the line starting with ':' to the line ending with ':'.
fn binhex_block(lines: &[&str], start: usize) -> Option<(String, usize)> {
    let mut i = start;
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    if !lines.get(i)?.trim_start().starts_with(':') {
        return None;
    }
    let mut block = String::new();
    for (j, line) in lines.iter().enumerate().skip(i) {
        let line = line.trim_end_matches('\r');
        block.push_str(line);
        block.push('\n');
        if j > i && line.ends_with(':') || (j == i && line.len() > 1 && line.ends_with(':')) {
            return Some((block, j + 1));
        }
    }
    None
}

/// One line, whitespace collapsed.
pub fn clean_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn snippet(body: &str) -> String {
    let mut out = String::with_capacity(SNIPPET_LEN + 8);
    for word in body.split_whitespace() {
        if out.len() + word.len() + 1 > SNIPPET_LEN {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn cap(mut s: String, limit: usize) -> String {
    if s.len() > limit {
        let mut cut = limit;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_790_000_000; // 2026-09

    fn p(raw: &[u8]) -> ParsedMessage {
        parse(raw, DateHints::default(), NOW)
    }

    fn kinds(m: &ParsedMessage) -> Vec<&'static str> {
        m.problems.iter().map(|p| p.kind).collect()
    }

    #[test]
    fn ordinary_mime_message() {
        let m = p(b"From: \"Ann Lee\" <ann@example.com>\r\nTo: bob@example.com, Carl <carl@example.org>\r\n\
Subject: =?utf-8?q?Caf=C3=A9_plans?=\r\nDate: Tue, 3 Mar 1998 10:00:00 -0500\r\nMessage-ID: <abc@example.com>\r\n\
In-Reply-To: <parent@example.com>\r\nReferences: <root@example.com> <parent@example.com>\r\nMIME-Version: 1.0\r\n\
Content-Type: text/plain; charset=utf-8\r\n\r\nSee you at the caf\xc3\xa9.\r\n");
        assert_eq!(m.status, ParseStatus::Ok, "{:?}", m.problems);
        assert_eq!(m.subject, "Café plans");
        assert_eq!(m.from[0].display(), "Ann Lee <ann@example.com>");
        assert_eq!(m.to.len(), 2);
        assert_eq!(m.message_id, "abc@example.com");
        assert_eq!(m.in_reply_to, vec!["parent@example.com"]);
        assert_eq!(m.references, vec!["root@example.com", "parent@example.com"]);
        assert_eq!(m.date, 888_937_200);
        assert_eq!(m.date_source, DateSource::Header);
        assert!(m.body_text.contains("café"));
    }

    #[test]
    fn raw_8bit_headers_and_body_without_charset() {
        let m = p(b"From: Jos\xe9 P\xe9rez <jose@example.es>\nSubject: Ma\xf1ana\nDate: 1 Feb 95 09:00 GMT\n\nHasta ma\xf1ana \x93amigo\x94\n");
        assert_eq!(m.from[0].name, "José Pérez");
        assert_eq!(m.subject, "Mañana");
        assert!(m.body_text.contains("Hasta mañana \u{201c}amigo\u{201d}"), "{}", m.body_text);
        assert!(kinds(&m).contains(&"header-8bit"));
        assert!(kinds(&m).contains(&"charset-guessed"));
        assert_eq!(m.status, ParseStatus::Fixed);
        // Two-digit year.
        assert_eq!(m.date, 791_629_200);
    }

    #[test]
    fn windows_1252_labeled_latin1() {
        let m = p(b"From: a@b.com\nSubject: =?iso-8859-1?q?=93Quoted=94?=\nMIME-Version: 1.0\n\
Content-Type: text/plain; charset=iso-8859-1\nContent-Transfer-Encoding: 8bit\n\nIt\x92s \x96 fine\n");
        assert_eq!(m.subject, "\u{201c}Quoted\u{201d}");
        assert!(m.body_text.contains("It\u{2019}s \u{2013} fine"), "{}", m.body_text);
    }

    #[test]
    fn c1_controls_become_windows_1252_characters() {
        // (mail-parser already reads ISO-8859-1 the Windows way; this catches other decoders)
        let mut m = p(b"From: a@b.com\n\nx\n");
        assert_eq!(fix_c1("\u{93}Hi\u{94} \u{80}5", &mut m), "\u{201c}Hi\u{201d} \u{20ac}5");
        assert!(kinds(&m).contains(&"c1-fixed"));
        assert!(matches!(fix_c1("plain", &mut m), Cow::Borrowed(_)));
    }

    #[test]
    fn old_date_formats() {
        let t = |s: &str| lenient_date(s);
        assert_eq!(t("1 Feb 95 09:00 GMT"), Some(791_629_200));
        assert_eq!(t("Wed, 1 Feb 1995 09:00 GMT"), Some(791_629_200));
        assert_eq!(t("Feb 1 95 04:00 EST"), Some(791_629_200));
        assert_eq!(t("1 Feb 1995 10:00:00 +0100 (CET)"), Some(791_629_200));
        assert_eq!(t("1995-02-01 09:00"), Some(791_629_200));
        assert_eq!(t("Sat, 1 Jan 100 00:00:00 GMT"), Some(946_684_800)); // Y2K bug: 100 = 2000
        assert_eq!(t("1 Jan 03 00:00"), Some(1_041_379_200)); // 03 = 2003
        assert_eq!(t("tomorrow"), None);
    }

    #[test]
    fn missing_message_id_is_made_from_content_not_bytes() {
        let a = p(b"From: a@b.com\nSubject: Hi\nDate: Mon, 1 Jan 1996 00:00:00 +0000\n\nSame body\n");
        let b = p(b"Received: from x by y; Mon, 1 Jan 1996 00:00:05 +0000\nFrom: a@b.com\nSubject: Hi\nDate: Mon, 1 Jan 1996 00:00:00 +0000\n\nSame body\n");
        assert!(a.message_id_made);
        assert_eq!(a.message_id, b.message_id);
        assert_ne!(a.hash, b.hash);
    }

    #[test]
    fn date_fallbacks() {
        let m = p(b"Received: from a by b; Wed, 5 Jun 1996 12:00:00 +0000\nFrom: a@b.com\nSubject: x\n\nbody\n");
        assert_eq!(m.date_source, DateSource::Received);
        assert_eq!(m.date, 833_976_000);
        let m = parse(b"From: a@b.com\nSubject: x\nDate: garbage\n\nbody\n", DateHints { envelope: Some(800_000_000), file: None }, NOW);
        assert_eq!((m.date, m.date_source), (800_000_000, DateSource::Envelope));
        assert!(kinds(&m).contains(&"bad-date"));
        let m = parse(b"From: a@b.com\nDate: Thu, 1 Jan 2099 00:00:00 +0000\n\nx\n", DateHints { envelope: None, file: Some(900_000_000) }, NOW);
        assert_eq!((m.date, m.date_source), (900_000_000, DateSource::File));
        let m = p(b"From: a@b.com\n\nx\n");
        assert_eq!((m.date, m.date_source), (0, DateSource::Unknown));
    }

    #[test]
    fn uuencoded_attachment_is_decoded_and_removed_from_text() {
        let m = p(b"From: a@b.com\nSubject: file\n\nHere it is:\n\nbegin 644 cat.txt\n#0V%T\n`\nend\n\nBye\n");
        assert_eq!(m.attachments.len(), 1);
        let a = &m.attachments[0];
        assert_eq!((a.name.as_str(), a.size, a.kind), ("cat.txt", 3, AttachmentKind::Uuencode));
        assert_eq!(a.hash, *blake3::hash(b"Cat").as_bytes());
        assert!(!m.body_text.contains("#0V%T"));
        assert!(m.body_text.contains("Bye"));
    }

    #[test]
    fn binhex_is_noted() {
        let m = p(b"From: a@b.com\nSubject: mac file\n\n(This file must be converted with BinHex 4.0)\n:$f*TEQKPH#jdCA0d,R0TG!\"6594%8dP8)3#3\"!&m!*!%EMa6593K!!%!!!&mFNa\n!!!!:\n\nThanks\n");
        assert_eq!(m.attachments.len(), 1);
        assert_eq!(m.attachments[0].kind, AttachmentKind::BinHex);
        assert!(kinds(&m).contains(&"binhex"));
        assert!(m.body_text.contains("Thanks"));
    }

    #[test]
    fn an_empty_plain_text_version_takes_the_text_from_the_html() {
        // Walgreens' e-receipts (2026-10-17): text/plain empty, the receipt in text/html
        let raw = "From: Walgreens <walgreens@mktx.walgreens.com>\r\nSubject: Thank you for shopping at Walgreens.\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n \r\n--b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body><p>Your purchase receipt</p><p>Purchase summary Total: $6.70</p></body></html>\r\n--b--\r\n";
        let p = parse(raw.as_bytes(), DateHints::default(), 0);
        assert!(p.snippet.contains("Your purchase receipt"), "{:?}", p.snippet);
        assert!(p.body_text.contains("Total: $6.70"), "{:?}", p.body_text);
    }

    #[test]
    fn mime_attachments_and_html_body() {
        let m = p(b"From: a@b.com\nSubject: pics\nMIME-Version: 1.0\nContent-Type: multipart/mixed; boundary=XX\n\n--XX\n\
Content-Type: text/html; charset=utf-8\n\n<p>Hello <b>there</b></p>\n--XX\nContent-Type: application/pdf; name=report.pdf\n\
Content-Disposition: attachment; filename=report.pdf\nContent-Transfer-Encoding: base64\n\nJVBERi0xLjQK\n--XX--\n");
        assert!(m.body_text.contains("Hello there"), "{}", m.body_text);
        assert_eq!(m.attachments.len(), 1);
        assert_eq!(m.attachments[0].name, "report.pdf");
        assert_eq!(m.attachments[0].mime, "application/pdf");
        assert_eq!(m.attachments[0].hash, *blake3::hash(b"%PDF-1.4\n").as_bytes());
    }

    #[test]
    fn unreadable_input_is_kept_as_text() {
        let m = p(b"");
        assert!(matches!(m.status, ParseStatus::Failed | ParseStatus::Ok | ParseStatus::Fixed));
        let m = p(b"\x00\x01\x02 just bytes, no headers at all");
        assert!(!m.message_id.is_empty());
    }

    #[test]
    fn classic_attachments_stay_between_the_parts_of_the_page() {
        // a message sent as several HTML parts with files between them (Apple Mail), as classic
        // keeps it: the text version first, then each part in <x-html>, each file's line between
        let raw = b"From: Ann <ann@example.com>\r\nSubject: Re: the package\r\nContent-Type: multipart/alternative;\r\n\tboundary=\"Apple-Mail=_X\"\r\nMime-Version: 1.0\r\n\r\n\
and I still get that message after:\r\n\xef\xbf\xbc\r\nHere's a package:\r\n\xef\xbf\xbc\r\n\r\n\
<x-html>\r\n<html><body>and I still get that message after:<div></div></body></html>\r\n</x-html>\r\n\r\n\
Attachment Converted: \"c:\\users\\ann\\mail\\attach\\PastedGraphic-12.png\"\r\n\
<x-html>\r\n<html><body><div>Here's a package:</div></body></html>\r\n</x-html>\r\n\r\n\
Attachment Converted: \"c:\\users\\ann\\mail\\attach\\Package & Notes.zip\"\r\n\
<x-html>\r\n<html><body><div>Thanks, Ann</div></body></html>\r\n</x-html>\r\n";
        let html = display(raw, 0).html.unwrap();
        let at = |s: &str| html.find(s).unwrap_or_else(|| panic!("{s} missing in {html}"));
        // in order: the first part, the picture, the second part, the file, the last part
        assert!(at("still get") < at("PastedGraphic-12.png") && at("PastedGraphic-12.png") < at("a package") && at("a package") < at("Package &amp; Notes.zip") && at("Package &amp; Notes.zip") < at("Thanks, Ann"), "{html}");
        assert_eq!(html.matches("class=\"classic-attachment\" data-classic-name=").count(), 2, "{html}");
        // the text version isn't shown again under the page
        assert_eq!(html.matches("still get").count(), 1, "{html}");
        assert!(!html.contains("classic-outside"), "{html}");
    }

    #[test]
    fn display_shows_apple_mail_s_pieces_in_order() {
        // Apple Mail's pasted pictures: multipart/alternative of text and a multipart/mixed of
        // HTML, picture, HTML, file, HTML; only the first HTML piece had been shown
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";
        let raw = format!("From: a@b.c\r\nSubject: pics\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=\"A\"\r\n\r\n\
--A\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nfirst\r\n=EF=BF=BC\r\nsecond\r\n\
--A\r\nContent-Type: multipart/mixed; boundary=\"M\"\r\n\r\n\
--M\r\nContent-Type: text/html\r\n\r\n<html><body><div>first</div></body></html>\r\n\
--M\r\nContent-Disposition: inline; filename=Pasted.png\r\nContent-Type: image/png; name=Pasted.png\r\nContent-Transfer-Encoding: base64\r\n\r\n{png}\r\n\
--M\r\nContent-Type: text/html\r\n\r\n<html><body><div>second</div></body></html>\r\n\
--M\r\nContent-Disposition: attachment; filename=a.zip\r\nContent-Type: application/zip\r\nContent-Transfer-Encoding: base64\r\n\r\nUEsFBgAAAAAAAAAAAAAAAAAAAAAAAA==\r\n\
--M\r\nContent-Type: text/html\r\n\r\n<html><body><div>third</div></body></html>\r\n--M--\r\n--A--\r\n");
        let d = display(raw.as_bytes(), 2_000_000_000);
        let html = d.html.unwrap();
        let (a, img, b, c) = (html.find("first").unwrap(), html.find("<img src=\"data:image/png").unwrap(), html.find("second").unwrap(), html.find("third").unwrap());
        assert!(a < img && img < b && b < c, "{html}");
        assert_eq!(html.matches("</body>").count(), 1, "one page: {html}");
        assert_eq!(d.inline.len(), 1, "the picture is shown, not listed");
        assert!(d.text.contains("[attachment]") && !d.text.contains('\u{FFFC}'));
    }

    #[test]
    fn display_keeps_bodies_and_inlines_pictures() {
        let raw = b"From: A <a@example.com>\r\nSubject: Pic\r\nMIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=b\r\n\r\n\
--b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Hi <img src=\"cid:p1@x\"></p>\r\n\
--b\r\nContent-Type: image/png\r\nContent-ID: <p1@x>\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0K\r\n--b--\r\n";
        let d = display(raw, 0);
        assert_eq!(d.parsed.subject, "Pic");
        let html = d.html.unwrap();
        assert!(html.contains("src=\"data:image/png;base64,iVBORw0K\""), "{html}");
        assert!(d.text.contains("Hi"));
        assert!(d.headers.starts_with("From: A"));
        // the picture is shown in the message: the attachment list leaves it out there
        let picture = d.parsed.attachments.iter().find(|a| a.mime == "image/png").expect("the picture is an attachment");
        assert_eq!(d.inline, vec![picture.part.clone()]);
        assert!(picture.inline, "a picture the HTML shows isn't a paperclip");

        // two parts with one Content-ID (a reply from Apple Mail): both belong to the text
        let twice = b"From: A <a@example.com>\r\nSubject: Logo\r\nMIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=b\r\n\r\n\
--b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Hi <img src=\"cid:p1@x\"></p>\r\n\
--b\r\nContent-Type: image/png\r\nContent-ID: <p1@x>\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0K\r\n\
--b\r\nContent-Type: image/png\r\nContent-ID: <p1@x>\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0K\r\n--b--\r\n";
        let d = display(twice, 0);
        let pictures: Vec<_> = d.parsed.attachments.iter().filter(|a| a.mime == "image/png").collect();
        assert_eq!(pictures.len(), 2);
        assert_eq!(d.inline.len(), 2, "both copies are shown in the text, neither listed: {:?}", d.inline);

        let old = b"From: b@example.com\nSubject: caf\xe9\n\nNa\xefve text\n";
        let d = display(old, 0);
        assert_eq!(d.parsed.subject, "caf\u{e9}");
        assert!(d.html.is_none());
        assert_eq!(d.text.trim(), "Na\u{ef}ve text");
    }

    #[test]
    fn classic_eudora_converted_bodies_are_read_as_text() {
        // classic kept the multipart header but stored the body converted, with no boundary
        let raw = b"From: SSA <info@update.ssa.gov>\r\nSubject: Tax documents\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative;\r\n\tboundary=\"----=_Part_1\"\r\nContent-Transfer-Encoding: 7bit\r\n\r\n<x-html>\r\n<html><body><h1>Get Ready for Tax Season</h1><p>Beginning in early January</p></body></html>\r\n</x-html>\r\n";
        let m = parse(raw, DateHints::default(), 0);
        assert!(m.attachments.is_empty(), "{:?}", m.attachments);
        assert!(m.snippet.contains("Get Ready for Tax Season"), "{}", m.snippet);
        let d = display(raw, 0);
        assert!(d.html.as_deref().is_some_and(|h| h.contains("Beginning in early January")));
        assert!(d.headers.contains("multipart/alternative"), "the headers shown are the stored ones");
        // plain text the same way
        let plain = b"From: a@b.c\r\nContent-Type: multipart/mixed; boundary=\"xyz\"\r\n\r\nJust words.\r\nAttachment Converted: \"c:\\eudora\\attach\\a.pdf\"\r\n";
        let m = parse(plain, DateHints::default(), 0);
        assert!(m.attachments.is_empty() && m.snippet.contains("Just words."), "{}", m.snippet);
        let d = display(plain, 0);
        assert!(d.text.contains("Just words."), "shown: {:?} / {:?}", d.text, d.html);
        // as classic wrote it to the .mbx: CR LF, the boundary on its own folded line
        let crlf = b"From: a@b.c\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed;\r\n\tboundary=\"part0_892516560_boundary\"\r\n\r\n1957 Speedster Replica, stunning factory car.\r\n\r\nAttachment Converted: \"C:\\TEMP\\CAR3.BMP\"\r\n\r\n";
        let d = display(crlf, 0);
        assert!(d.text.contains("1957 Speedster"), "shown: {:?} / {:?}", d.text, d.html);
        // HTML with an attachment: the page without classic's tags, the words outside it after it
        let html = b"From: a@b.c\r\nContent-Type: multipart/mixed; boundary=\"q\"\r\n\r\nContent-Type: text/html;\r\n\r\n<x-html>\r\n<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.0//EN\">\r\n<HTML><BODY><DIV>Bob, here it is.</DIV></BODY></HTML>\r\n</x-html>\r\n\r\nAttachment Converted: \"C:\\TEMP\\resume.doc\"\r\n";
        let d = display(html, 0);
        let h = d.html.unwrap();
        assert!(!h.contains("x-html") && !h.contains("Content-Type") && h.trim_start().starts_with("<!DOCTYPE"), "{h}");
        assert!(h.contains("Bob, here it is.") && h.contains("data-classic-name=\"resume.doc\">Attachment Converted: &quot;C:\\TEMP\\resume.doc&quot;"), "{h}");
        assert!(mail_parser::decoders::html::html_to_text(&h).contains("Bob, here it is."));
        // flowed text: tags gone, soft breaks joined, quotes kept apart
        let flowed = b"From: a@b.c\r\nContent-Type: text/plain; charset=\"us-ascii\"; format=flowed\r\n\r\n<x-flowed>\r\nThis account only has web hosting, no emergency \r\naccess so it can wait.\r\n\r\n>Service: Cable \r\n>Company: Frantasy\r\n-- \r\nVinny\r\n</x-flowed>\r\n";
        let d = display(flowed, 0);
        assert!(!d.text.contains("x-flowed"), "{:?}", d.text);
        assert!(d.text.contains("no emergency access so it can wait."), "{:?}", d.text);
        assert!(d.text.contains(">Service: Cable Company: Frantasy"), "{:?}", d.text);
        assert!(d.text.contains("-- \r\nVinny") || d.text.contains("-- \nVinny"), "{:?}", d.text);
        // the tags on the text's own lines
        let same = b"From: a@b.c\r\nContent-Type: text/plain; format=flowed\r\n\r\n<x-flowed>At 9:06 AM, Ann wrote:\r\n>Pay me.\r\n\r\nCheck went \r\nout.\r\n-Pat</x-flowed>\r\n";
        let d = display(same, 0);
        assert!(!d.text.contains("x-flowed") && d.text.contains("At 9:06 AM, Ann wrote:") && d.text.contains("Check went out.") && d.text.contains("-Pat"), "{:?}", d.text);
        // classic's enriched text: tags and their parameters gone, lines joined as RFC 1896 says
        let rich = b"From: a@b.c\r\nContent-Type: text/enriched; charset=\"us-ascii\"\r\n\r\n<x-rich><fontfamily><param>Arial</param>If you haven't taken your hood off\r\nyet, there are two <<small> holes.\r\n\r\n-RSH-</fontfamily>\r\n</x-rich>\r\n";
        let d = display(rich, 0);
        assert!(d.text.contains("If you haven't taken your hood off yet, there are two <small> holes.") && d.text.contains("-RSH-") && !d.text.contains("Arial") && !d.text.contains("x-rich"), "{:?}", d.text);
        // two Content-Type lines (an old mailer's): the parser goes by the last, multipart, so the
        // text classic kept is read as text, not lost as a preamble
        let twice = b"From: kevin@example.com\r\nSubject: Software (3 of 3)\r\nContent-Type: text/plain; charset=\"us-ascii\"\r\nContent-Type: multipart/mixed; boundary=\"====x===_1==_\"\r\nMime-Version: 1.0\r\n\r\n\r\nThanks for signing up!\r\nPlease find attached the software.\r\n\r\nAttachment Converted: \"C:\\TEMP\\aspm.zip\"\r\n";
        let d = display(twice, 0);
        assert!(d.text.contains("Thanks for signing up!"), "{:?} / {:?}", d.text, d.html);
        // classic's own sent HTML: no Content-Type, no <x-html> tags; shown as a page, and its
        // plain ASCII headers draw no note about 8-bit characters
        let sent = b"To: \"Smith, Ann\" <ann@example.edu>\r\nFrom: Bob <bob@example.org>\r\nSubject: v1.47\r\nCc: \r\nBcc: \r\nX-Attachments: \r\nMessage-Id: <7.1.0.9.2.20260722214624.09544258@example.org>\r\nX-Persona: <Bob>\r\n\r\n<html>\r\n<body>\r\n<font size=3>Ann -<br><br>\r\nI have uploaded <b>v147.zip</b>.</font></body>\r\n</html>\r\n";
        let d = display(sent, 0);
        assert!(d.html.as_deref().is_some_and(|h| h.contains("I have uploaded")), "{:?} / {:?}", d.html, d.text);
        assert!(!d.parsed.problems.iter().any(|p| p.kind == "header-8bit"), "{:?}", d.parsed.problems);
        let converted = parse(html, DateHints::default(), 0);
        assert!(!converted.problems.iter().any(|p| p.kind == "header-8bit"), "{:?}", converted.problems);
        // a real multipart message, and one that only mentions the tag, stay as they are
        let real = b"From: a@b.c\r\nContent-Type: multipart/mixed; boundary=\"xyz\"\r\n\r\n--xyz\r\nContent-Type: text/plain\r\n\r\nWe talk about <x-html> here.\r\n--xyz\r\nContent-Type: application/pdf; name=a.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\nAAAA\r\n--xyz--\r\n";
        assert!(classic_converted(real).is_none());
        assert_eq!(parse(real, DateHints::default(), 0).attachments.len(), 1);
    }

    /// Every message of a real classic folder read for display: those showing no text listed.
    /// `ELEONORA_CLASSIC_DIR=C:\OldMail cargo test -p eleonora-core --lib real_classic_display -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_classic_display() {
        let Ok(dir) = std::env::var("ELEONORA_CLASSIC_DIR") else { return };
        let (mut all, mut empty, mut flowed, mut repaired) = (0, 0, 0, 0);
        let mut stack = vec![std::path::PathBuf::from(dir)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("mbx")) {
                    continue;
                }
                let data = std::fs::read(&p).unwrap();
                let mark = b"From ???@???";
                let mut starts: Vec<usize> = (0..data.len().saturating_sub(mark.len())).filter(|&i| (i == 0 || data[i - 1] == b'\n') && data[i..].starts_with(mark)).collect();
                starts.push(data.len());
                for w in starts.windows(2) {
                    let msg = &data[w[0]..w[1]];
                    let Some(nl) = msg.iter().position(|b| *b == b'\n') else { continue };
                    let msg = &msg[nl + 1..];
                    all += 1;
                    let d = display(msg, 0);
                    let shown = d.text.clone();
                    if let Some(fixed) = repair_utf8_read_as_1252(&shown) {
                        repaired += 1;
                        if repaired <= 6 {
                            // the first word that changed, before and after
                            let (a, b) = shown.split_whitespace().zip(fixed.split_whitespace()).find(|(a, b)| a != b).unwrap_or(("", ""));
                            println!("REPAIRED: {} {a:?} -> {b:?}", p.display());
                        }
                    }
                    if shown.contains("<x-flowed>") || d.html.as_deref().is_some_and(|h| h.contains("<x-flowed>") || h.contains("<x-html>")) {
                        if p.to_string_lossy().contains("Copy of In") {
                            continue; // (a damaged copy: messages cut off mid-line)
                        }
                        flowed += 1;
                        if flowed <= 4 {
                            let ct = raw_header(msg, "Content-Type").map(|v| String::from_utf8_lossy(&v).into_owned()).unwrap_or_default();
                            let body = &msg[header_end(msg)..];
                            println!("TAGS LEFT: {} [{ct}] {:?}", p.display(), String::from_utf8_lossy(&body[..body.len().min(400)]));
                        }
                    }
                    let words = shown.split("Attachment Converted:").map(|s| s.split('"').skip(2).collect::<String>() + s.split('"').next().unwrap_or("")).filter(|s| s.chars().any(|c| c.is_alphanumeric())).count();
                    let body = &msg[header_end(msg)..];
                    let has_words = String::from_utf8_lossy(body).lines().filter(|l| !l.trim().is_empty() && !l.contains("Attachment Converted") && !l.starts_with('<')).count();
                    if words == 0 && has_words > 0 {
                        empty += 1;
                        if empty <= 3 && std::env::var("SHOW").is_ok() {
                            println!("HTML: {:?}\nTEXT: {:?}", d.html.as_deref().map(|h| &h[..h.len().min(400)]), &d.text[..d.text.len().min(300)]);
                        }
                        if empty <= 8 {
                            let ct = raw_header(msg, "Content-Type").map(|v| String::from_utf8_lossy(&v).into_owned()).unwrap_or_default();
                            println!("NO TEXT: {} [{ct}] {:?}", p.display(), String::from_utf8_lossy(&body[..body.len().min(300)]));
                        }
                    }
                }
            }
        }
        println!("{all} messages; {empty} show no text though they have some; {flowed} show <x-flowed>; {repaired} with UTF-8 read as Windows-1252 put right");
    }

    #[test]
    fn utf8_read_as_windows_1252_is_put_right() {
        assert_eq!(repair_utf8_read_as_1252("CafÃ© au lait, itâ€™s â‚¬5 â€” naÃ¯ve").as_deref(), Some("Café au lait, it’s €5 — naïve"));
        // text really in Windows-1252, or plain, is left alone
        assert_eq!(repair_utf8_read_as_1252("Café naïve déjà vu, 5 €"), None);
        assert_eq!(repair_utf8_read_as_1252("Hello"), None);
        // a word that only looks like it stays ("Ã" then a space)
        assert_eq!(repair_utf8_read_as_1252("Ã and é"), None);
    }

    #[test]
    fn raw_header_unfolds() {
        let raw = b"Subject: one\r\n two\r\nFrom: x\r\n\r\nbody";
        assert_eq!(raw_header(raw, "subject").unwrap(), b"one two");
        assert_eq!(raw_header(raw, "date"), None);
    }
}
