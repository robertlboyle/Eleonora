# eudora_utf8_repair: Eudora 7.1's mangled UTF-8, put right

Version 1.0.0. Plain C99, two files (`eudora_utf8_repair.c`, `eudora_utf8_repair.h`), no dependencies, no memory allocated. Copyright (c) 2026 Planet Networks, licensed under the MIT license or the Apache License 2.0, at your option (`LICENSE-MIT`, `LICENSE-APACHE`). Made while building Eleonora, the successor mail program at software.planet.net; Eleonora uses the same rules.

## What's wrong in Eudora 7.1

Mail written in UTF-8 shows in classic Eudora 7.1 with odd characters in place of each accented letter, curly quote, or symbol:

| Written | Shown by Eudora 7.1 |
|---|---|
| café | cafÃ© |
| it’s | itâ€™s |
| €5 — 21°C | â‚¬5 â€” 21Â°C |
| Yanıt | YanÄ±t |
| 中文 | ä¸­æ–‡ |

Why, from Eudora 7.1's source (`Eudora71/Eudora/utils.cpp`):

* Eudora 7.1 is a Windows-1252 (ANSI) program. Text in another character set goes through `ISOTranslate(szBuf, lSize, iCharsetIdx)`, called from `TextReader.cpp` (message bodies, about line 251: `if (iCharsetIdx > 2) ISOTranslate(buf, size, iCharsetIdx);`) and `lex822.cpp` (encoded words in headers, about line 544).
* For UTF-8, `ISOTranslate` only replaces the byte sequences listed in `pcXlateTable` (27 rows, `XLATE_CHARS`), meant to be the UTF-8 characters that Windows-1252 keeps in 0x80-0x9F. Every other UTF-8 sequence is left as its bytes. "é" (C3 A9) stays two bytes, which Eudora shows as the two Windows-1252 characters "Ã©".
* The table itself is incomplete and partly wrong. It lacks the curly quotes ‘ ’ “ ” (E2 80 98, 99, 9C, 9D) and ‹ › (E2 80 B9, BA), so "it’s" stays "itâ€™s". Some of its rows are characters Windows-1252 doesn't have: ſ (C5 BF), ˂ ˃ (CB 82, 83), and ′ ″ ‵ ‶ (E2 80 B2, B3, B5, B6).
* What's stored in the `.mbx` files is therefore mixed: real Windows-1252 bytes (from the table, and from other mail), with raw UTF-8 sequences among them. Any repair has to work one sequence at a time, never on whole words or lines.
* A separate bug at the caller: `TextReader::ReadIt` ignores `ISOTranslate`'s return value, the new, shorter length, and goes on using the old `size`.

## What this code does

It has three functions, one for each situation.

### 1. New mail: `eur_utf8_to_1252`

```c
size_t eur_utf8_to_1252(const unsigned char *in, size_t len, unsigned char *out, size_t cap, unsigned flags);
```

This is a real UTF-8 to Windows-1252 conversion, to use instead of `ISOTranslate`'s UTF-8 table. Every valid UTF-8 sequence becomes its Windows-1252 byte. A character that Windows-1252 lacks becomes "?", or "&#NNNN;" with `EUR_ENTITIES` (use that for HTML parts, where Eudora's viewer shows the entity as the character). Bytes that aren't valid UTF-8 are kept as they are.

### 2. Mail already stored: `eur_repair_1252`

```c
size_t eur_repair_1252(const unsigned char *in, size_t len, unsigned char *out, size_t cap, unsigned flags, size_t *repaired);
```

This works on the bytes Eudora 7.1 stored, the mixed kind described above. Each sequence that is valid UTF-8 for an ordinary character becomes its Windows-1252 byte (or "?" / "&#NNNN;"); every other byte stays. `*repaired` says how many sequences were put right (0 means nothing to do).

It is careful not to damage text that was never UTF-8:

* Real Windows-1252 text, such as "café" with é as the byte E9, doesn't form UTF-8 sequences, so it stays.
* A result that isn't ordinary text is refused: control characters, IPA letters and combining marks, private use, and noncharacters. For example, "É" followed by a no-break space would otherwise read as the IPA letter ɠ.
* A three- or four-byte sequence whose following bytes are all no-break spaces (0xA0) is refused too. Old HTML mail is full of those spaces, and "á" followed by two of them would otherwise read as a Mongolian letter.
* The whole input is measured first. When most of its non-ASCII bytes (from 0xA0 up) don't form UTF-8, it is in another character set and is copied unchanged. This protects Big5, GB2312, Shift-JIS, and KOI8-R mail that Eudora stored as it came, where a few byte pairs happen to look like UTF-8. Lone bytes from 0x80 to 0x9F don't count against the text, because those are what `ISOTranslate`'s table produced.
* **Give it one message, or better one MIME part, at a time**, and preferably only parts whose `Content-Type` says `charset=utf-8`. Eudora keeps the original headers in the `.mbx`, so that is easy to check.

### 3. Text already read into UTF-8: `eur_repair_utf8`

```c
size_t eur_repair_utf8(const char *in, size_t len, char *out, size_t *repaired);
```

This is for a program that already decoded the stored bytes as Windows-1252 into UTF-8 text, so its text holds the characters "Ã©". The result is UTF-8 again, now with the real characters, Chinese included. It makes up to three passes, so text mangled twice ("cafÃƒÂ©") comes out as "café". The output is never longer than the input, `out` needs `len + 1` bytes, and it may be the same buffer as `in`.

### Buffers and sizes

`eur_utf8_to_1252` and `eur_repair_1252` write at most `cap - 1` bytes plus a NUL, and return the length the whole result needs. To measure first, call them with `out = NULL, cap = 0`. Without `EUR_ENTITIES` the result is never longer than the input, so `out` may equal `in` (in place, as `ISOTranslate` works). With `EUR_ENTITIES` the result can be longer, so use a separate buffer.

## How to put it into a newer classic Eudora

1. **Add the files.** Put `eudora_utf8_repair.c` and `.h` in the Eudora project, compiled as C (or rename the file to `.cpp`; the header has `extern "C"`).
2. **Fix new mail.** In `ISOTranslate` (utils.cpp), when `iCharsetIdx` is UTF-8's index, call `eur_utf8_to_1252(szBuf, lSize, szBuf, lSize + 1, 0)` and return its result, instead of the `pcXlateTable` loop. The buffer has room for the NUL, as the comment in `TextReader.cpp` says. Keep the table loop for ISO-8859-15 (Latin-9). For HTML parts, the call with `EUR_ENTITIES` needs a separate, larger buffer.
3. **Make `TextReader::ReadIt` use the length `ISOTranslate` returns:** `size = ISOTranslate(buf, size, iCharsetIdx);`.
4. **Watch for split characters.** `TextReader` hands over a line at a time, so a UTF-8 character can only be split across two calls inside a very long line. If that matters, hold back up to three trailing bytes that start an unfinished sequence and put them in front of the next buffer. A sequence that is cut off is otherwise just kept as bytes, never lost.
5. **Repair mail already stored, when it's shown.** Where a message's text is loaded for display, call `eur_repair_1252` on each part that says `charset=utf-8`. Pass `EUR_ENTITIES` for HTML parts. Doing it at display time changes nothing on disk.
6. **Or as a command that rewrites a mailbox.** If you add a "Repair accented letters" command that rewrites `.mbx` files, every message that changes gets shorter. The mailbox's `.toc` (message offsets and lengths) must then be rebuilt, the way Compact rebuilds it. Back up first, and never touch a mailbox open in another program.
7. **A Unicode build, or a later move to UTF-8 inside,** shouldn't go through Windows-1252 at all. Convert the stored bytes from Windows-1252 to UTF-8 (`MultiByteToWideChar(1252, …)` then `WideCharToMultiByte(CP_UTF8, …)`), then call `eur_repair_utf8`. That way characters Windows-1252 lacks, such as Chinese or Turkish ı, survive instead of becoming "?".

## Tested

* `test.c` covers each case above, including in-place use, measuring, a cut-off buffer, and Big5 left alone. Build and run it:
  `cc -std=c99 -Wall -Wextra -o test test.c eudora_utf8_repair.c && ./test`
  (Windows: `cl /W4 test.c eudora_utf8_repair.c` then `test.exe`). It builds with no warnings under clang `-Wall -Wextra -Wpedantic`.
* It was run over a real Eudora 6/7 mail folder, read-only: 374 mailboxes, 427,943 messages. Called message by message, `eur_repair_1252` changed 298 messages, 88 of them among the 6,029 that declare UTF-8. Before the whole-text check was added, it would have damaged thousands of Big5 spam messages. With the check it leaves them alone.
* Eleonora's own Rust version of these rules was checked over the same folder, against all 467,058 of its messages, as Eleonora reads them.
