//! Eudora 7.1's mangled UTF-8, put right for showing classic Eudora's mail: "cafÃ©" for "café",
//! "itâ€™s" for "it’s".
//!
//! Why it happened (classic 7.1's source, utils.cpp `ISOTranslate`): mail labeled UTF-8 went
//! through a table of only 27 byte sequences, those UTF-8 shares with Windows-1252's 0x80-0x9F
//! (curly quotes, dashes, the euro sign…), and every other UTF-8 sequence stayed as its bytes.
//! So stored mail mixes real Windows-1252 bytes ("’" as 0x92) with UTF-8 sequences ("é" as
//! C3 A9), and Eleonora, reading it as Windows-1252, gets "Ã©". The repair works one sequence at
//! a time: a character whose Windows-1252 byte starts a UTF-8 sequence, followed by characters
//! whose bytes continue it, becomes that UTF-8 character when it's an ordinary one. Up to three
//! passes (mail mangled twice). Text whose non-ASCII bytes mostly don't form UTF-8 (another
//! character set read as Windows-1252, such as Big5) is left alone.
//!
//! The same rules in C, for a newer version of classic Eudora, are `tools/eudora-utf8-repair`.
//! Change both together.

/// Text mangled as Eudora 7.1 did, put right; `None` when nothing in it needed that.
pub fn repair(text: &str) -> Option<String> {
    if !mostly_utf8(text) {
        return None;
    }
    let mut current: Option<String> = None;
    for _ in 0..3 {
        match one_pass(current.as_deref().unwrap_or(text)) {
            Some(next) => current = Some(next),
            None => break,
        }
    }
    current
}

/// Whether the text's non-ASCII characters, as Windows-1252 bytes, mostly form ordinary UTF-8
/// sequences (bytes 0x80-0x9F alone don't count against it: ISOTranslate made those).
fn mostly_utf8(text: &str) -> bool {
    let bytes: Vec<Option<u8>> = text.chars().map(windows_1252_byte).collect();
    let (mut sequences, mut others, mut i) = (0usize, 0usize, 0usize);
    while i < bytes.len() {
        match bytes[i] {
            Some(b) if b < 0x80 => i += 1,
            Some(_) => match sequence_at(&bytes, i) {
                Some((_, n)) => {
                    sequences += 1;
                    i += n;
                }
                None => {
                    if bytes[i].is_some_and(|b| b >= 0xA0) {
                        others += 1;
                    }
                    i += 1;
                }
            },
            // (a character Windows-1252 lacks: really text in some other set, not counted)
            None => i += 1,
        }
    }
    sequences > 0 && others <= sequences
}

/// The ordinary UTF-8 character the bytes at `i` make, and how many characters it takes.
fn sequence_at(bytes: &[Option<u8>], i: usize) -> Option<(char, usize)> {
    let lead = bytes[i]?;
    let n = match lead {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return None,
    };
    let mut seq = [0u8; 4];
    for (k, slot) in seq.iter_mut().enumerate().take(n) {
        *slot = (*bytes.get(i + k)?)?;
    }
    // (a letter then no-break spaces, common in old HTML mail, isn't a three- or four-byte
    // character: "á" + two of them would read as a Mongolian letter)
    if n > 2 && seq[1..n].iter().all(|&b| b == 0xA0) {
        return None;
    }
    let c = std::str::from_utf8(&seq[..n]).ok()?.chars().next()?;
    ordinary(c).then_some((c, n))
}

fn one_pass(text: &str) -> Option<String> {
    // (quick: such text always holds a Latin-1 lead character, U+00C2 to U+00F4)
    if !text.chars().any(|c| ('\u{C2}'..='\u{F4}').contains(&c)) {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let bytes: Vec<Option<u8>> = chars.iter().map(|&c| windows_1252_byte(c)).collect();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut changed) = (0, false);
    while i < chars.len() {
        if !chars[i].is_ascii()
            && let Some((c, n)) = sequence_at(&bytes, i)
        {
            out.push(c);
            i += n;
            changed = true;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    changed.then_some(out)
}

/// Characters real text is made of (what a wrong guess gives instead: control characters, IPA
/// letters and combining marks, private use, noncharacters, is not).
fn ordinary(c: char) -> bool {
    let u = c as u32;
    !(u < 0x20 || (0x7F..=0x9F).contains(&u) || (0x0250..=0x036F).contains(&u) || (0xE000..=0xF8FF).contains(&u) || (0xFFF0..=0xFFFF).contains(&u) || u >= 0xF0000)
}

/// The Windows-1252 byte for a character (as Windows and the web decode it: the five unused
/// bytes 0x81, 0x8D, 0x8F, 0x90, 0x9D stand for themselves).
fn windows_1252_byte(c: char) -> Option<u8> {
    let u = c as u32;
    if u < 0x80 || (0xA0..=0xFF).contains(&u) {
        return Some(u as u8);
    }
    Some(match u {
        0x20AC => 0x80,
        0x0081 => 0x81,
        0x201A => 0x82,
        0x0192 => 0x83,
        0x201E => 0x84,
        0x2026 => 0x85,
        0x2020 => 0x86,
        0x2021 => 0x87,
        0x02C6 => 0x88,
        0x2030 => 0x89,
        0x0160 => 0x8A,
        0x2039 => 0x8B,
        0x0152 => 0x8C,
        0x008D => 0x8D,
        0x017D => 0x8E,
        0x008F => 0x8F,
        0x0090 => 0x90,
        0x2018 => 0x91,
        0x2019 => 0x92,
        0x201C => 0x93,
        0x201D => 0x94,
        0x2022 => 0x95,
        0x2013 => 0x96,
        0x2014 => 0x97,
        0x02DC => 0x98,
        0x2122 => 0x99,
        0x0161 => 0x9A,
        0x203A => 0x9B,
        0x0153 => 0x9C,
        0x009D => 0x9D,
        0x017E => 0x9E,
        0x0178 => 0x9F,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mangled_text_is_put_right() {
        assert_eq!(repair("CafÃ© au lait, itâ€™s â‚¬5 â€” naÃ¯ve, 21Â°C").as_deref(), Some("Café au lait, it’s €5 — naïve, 21°C"));
        assert_eq!(repair("YanÄ±t").as_deref(), Some("Yanıt"));
        assert_eq!(repair("Patâ€¦").as_deref(), Some("Pat…"));
        assert_eq!(repair("cafÃƒÂ©").as_deref(), Some("café"));
        assert_eq!(repair("ä¸­æ–‡").as_deref(), Some("中文"));
        // classic's own translation (’ as 0x92) beside an untranslated é: each sequence alone
        assert_eq!(repair("’CafÃ©").as_deref(), Some("’Café"));
    }

    #[test]
    fn real_text_is_left_alone() {
        assert_eq!(repair("Café naïve déjà vu, 5 € — “quotes”"), None);
        assert_eq!(repair("Hello, world"), None);
        assert_eq!(repair("Ã and é"), None);
        // "É" before a no-break space would read as an IPA letter: left alone
        assert_eq!(repair("É\u{A0}"), None);
        // ("Ã" + a no-break space is "à")
        assert_eq!(repair("á\u{A0}\u{A0} and CafÃ©, naÃ¯ve, dÃ©jÃ\u{A0} vu").as_deref(), Some("á\u{A0}\u{A0} and Café, naïve, déjà vu"));
        // Big5 read as Windows-1252: a pair looks like UTF-8, most bytes don't
        assert_eq!(repair("±z¦n¡AµØ°ê½³¤å¼Ð·Ç"), None);
    }
}
