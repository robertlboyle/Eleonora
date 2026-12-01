/*
 * eudora_utf8_repair: UTF-8 mail that Eudora 7.1 mangled, put right.  Version 1.0.0.
 *
 * Copyright (c) 2026 Planet Networks. Licensed under the MIT license or the Apache License 2.0,
 * at your option (LICENSE-MIT, LICENSE-APACHE). Plain C99, no dependencies, no memory allocated.
 *
 * Eudora 7.1's ISOTranslate() (utils.cpp) "converts" UTF-8 text with a table of 27 byte
 * sequences, the characters UTF-8 shares with Windows-1252's 0x80-0x9F (curly quotes, dashes,
 * the euro sign...), and leaves every other UTF-8 sequence as it is. So "é" (C3 A9) is stored as
 * those two bytes and shown as "Ã©", while "’" (E2 80 99) became the single byte 0x92: what it
 * stored mixes real Windows-1252 bytes with UTF-8 sequences, byte by byte. That's why the repair
 * here works one sequence at a time, never on whole words or lines. See README.md.
 */
#include "eudora_utf8_repair.h"

/* Windows-1252's 0x80-0x9F, as Unicode (0 = unused there; Windows maps those bytes to U+0081,
   U+008D, U+008F, U+0090, U+009D, which stand for themselves below). */
static const unsigned short HIGH[32] = {
    0x20AC, 0x0081, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x008D, 0x017D, 0x008F,
    0x0090, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x009D, 0x017E, 0x0178,
};

/* The Windows-1252 byte for a character, or -1 when Windows-1252 has none. */
static int to_1252(unsigned long cp)
{
    int i;
    if (cp < 0x80 || (cp >= 0xA0 && cp <= 0xFF)) return (int)cp;
    for (i = 0; i < 32; ++i)
        if (HIGH[i] == cp) return 0x80 + i;
    return -1;
}

/* One UTF-8 sequence of two to four bytes at p (n bytes there): its length, and the character in
   *cp; 0 when it isn't one (ASCII, a lone continuation byte, cut short, overlong, a surrogate,
   past U+10FFFF). */
static int decode(const unsigned char *p, size_t n, unsigned long *cp)
{
    unsigned char b = p[0];
    int len, i;
    unsigned long c;
    if (b >= 0xC2 && b <= 0xDF) { len = 2; c = b & 0x1F; }
    else if (b >= 0xE0 && b <= 0xEF) { len = 3; c = b & 0x0F; }
    else if (b >= 0xF0 && b <= 0xF4) { len = 4; c = b & 0x07; }
    else return 0;
    if (n < (size_t)len) return 0;
    for (i = 1; i < len; ++i) {
        if ((p[i] & 0xC0) != 0x80) return 0;
        c = (c << 6) | (p[i] & 0x3F);
    }
    if ((len == 3 && c < 0x800) || (len == 4 && (c < 0x10000 || c > 0x10FFFF))) return 0; /* overlong, too big */
    /* a letter then no-break spaces (0xA0), common in old HTML mail, isn't a three- or four-byte
       character ("á" and two of them would read as a Mongolian letter) */
    if (len > 2 && p[1] == 0xA0 && p[2] == 0xA0 && (len == 3 || p[3] == 0xA0)) return 0;
    if (c >= 0xD800 && c <= 0xDFFF) return 0;                                              /* surrogate */
    *cp = c;
    return len;
}

/* Characters real text is made of: what a wrong guess gives instead (control characters, IPA
   letters and combining marks, private use, noncharacters) is not. */
static int ordinary(unsigned long cp)
{
    if (cp < 0x20 || (cp >= 0x7F && cp <= 0x9F)) return 0;
    if (cp >= 0x0250 && cp <= 0x036F) return 0;
    if (cp >= 0xD800 && cp <= 0xF8FF) return 0;
    if (cp >= 0xFFF0 && cp <= 0xFFFF) return 0;
    if (cp >= 0xF0000) return 0;
    return 1;
}

/* Where the result goes: at most cap - 1 bytes are written, n counts them all. */
typedef struct {
    unsigned char *out;
    size_t cap;
    size_t n;
} sink;

static void put(sink *s, unsigned char b)
{
    if (s->out && s->n + 1 < s->cap) s->out[s->n] = b;
    s->n++;
}

static void end(sink *s)
{
    if (s->out && s->cap > 0) s->out[s->n < s->cap ? s->n : s->cap - 1] = 0;
}

/* A character as Windows-1252, or "?" / "&#NNNN;". */
static void put_1252(sink *s, unsigned long cp, unsigned flags)
{
    int b = to_1252(cp);
    if (b >= 0) {
        put(s, (unsigned char)b);
    } else if (flags & EUR_ENTITIES) {
        char digits[12];
        int k = 0;
        put(s, '&');
        put(s, '#');
        do { digits[k++] = (char)('0' + cp % 10); cp /= 10; } while (cp && k < 11);
        while (k) put(s, (unsigned char)digits[--k]);
        put(s, ';');
    } else {
        put(s, '?');
    }
}

/* Whether text looks like UTF-8 among Windows-1252 bytes at all: its non-ASCII bytes mostly
   form ordinary UTF-8 sequences. Text in another character set (Big5, GB2312, Shift-JIS, KOI8-R…
   stored as it came) has many high bytes that don't, though some pairs happen to look like
   UTF-8: it's left alone. Real Windows-1252 text makes few or no sequences. Bytes 0x80-0x9F on
   their own don't count against it: they are what ISOTranslate's table made of curly quotes,
   dashes, and the like. */
static int mostly_utf8(const unsigned char *in, size_t len)
{
    size_t i = 0, sequences = 0, others = 0;
    while (i < len) {
        unsigned long cp;
        int k;
        if (in[i] < 0x80) { i++; continue; }
        k = decode(in + i, len - i, &cp);
        if (k && ordinary(cp)) { sequences++; i += (size_t)k; }
        else {
            /* (0x80-0x9F alone are what ISOTranslate's table made of UTF-8 punctuation: not
               counted against it) */
            if (in[i] >= 0xA0) others++;
            i++;
        }
    }
    return sequences > 0 && others <= sequences;
}

static size_t to_1252_text(const unsigned char *in, size_t len, unsigned char *out, size_t cap, unsigned flags, int strict, size_t *repaired)
{
    sink s = { out, cap, 0 };
    size_t i = 0, count = 0;
    if (strict && !mostly_utf8(in, len)) {
        /* (another character set, or nothing to do: copied as it is) */
        for (i = 0; i < len; ++i) put(&s, in[i]);
        end(&s);
        if (repaired) *repaired = 0;
        return s.n;
    }
    while (i < len) {
        unsigned long cp;
        int k;
        if (in[i] < 0x80) { put(&s, in[i++]); continue; }
        k = decode(in + i, len - i, &cp);
        if (k && (!strict || ordinary(cp))) {
            put_1252(&s, cp, flags);
            i += (size_t)k;
            count++;
        } else {
            put(&s, in[i++]);
        }
    }
    end(&s);
    if (repaired) *repaired = count;
    return s.n;
}

size_t eur_utf8_to_1252(const unsigned char *in, size_t len, unsigned char *out, size_t cap, unsigned flags)
{
    return to_1252_text(in, len, out, cap, flags, 0, 0);
}

size_t eur_repair_1252(const unsigned char *in, size_t len, unsigned char *out, size_t cap, unsigned flags, size_t *repaired)
{
    return to_1252_text(in, len, out, cap, flags, 1, repaired);
}

/* ---- UTF-8 text that was read as Windows-1252 ------------------------------------------------ */

/* Writes a character as UTF-8; its length. */
static size_t put_utf8(unsigned char *o, unsigned long c)
{
    if (c < 0x80) { o[0] = (unsigned char)c; return 1; }
    if (c < 0x800) { o[0] = (unsigned char)(0xC0 | (c >> 6)); o[1] = (unsigned char)(0x80 | (c & 0x3F)); return 2; }
    if (c < 0x10000) { o[0] = (unsigned char)(0xE0 | (c >> 12)); o[1] = (unsigned char)(0x80 | ((c >> 6) & 0x3F)); o[2] = (unsigned char)(0x80 | (c & 0x3F)); return 3; }
    o[0] = (unsigned char)(0xF0 | (c >> 18)); o[1] = (unsigned char)(0x80 | ((c >> 12) & 0x3F)); o[2] = (unsigned char)(0x80 | ((c >> 6) & 0x3F)); o[3] = (unsigned char)(0x80 | (c & 0x3F));
    return 4;
}

/* One UTF-8 character at p: its length (1 to 4) and *cp; 0 if not valid UTF-8. */
static int next_char(const unsigned char *p, size_t n, unsigned long *cp)
{
    if (p[0] < 0x80) { *cp = p[0]; return 1; }
    return decode(p, n, cp);
}

/* One pass over UTF-8 in buf (in place): each run of characters whose Windows-1252 bytes make an
   ordinary UTF-8 character becomes that character. The new length. */
static size_t one_pass(unsigned char *buf, size_t len, size_t *count)
{
    size_t r = 0, w = 0;
    while (r < len) {
        unsigned long c;
        int k = next_char(buf + r, len - r, &c);
        int lead = (k > 1) ? to_1252(c) : -1;
        int need = lead >= 0xC2 && lead <= 0xDF ? 2 : lead >= 0xE0 && lead <= 0xEF ? 3 : lead >= 0xF0 && lead <= 0xF4 ? 4 : 0;
        if (need) {
            /* the next need - 1 characters, as Windows-1252 bytes, must continue the sequence */
            unsigned char bytes[4];
            size_t at = r + (size_t)k;
            int got = 1, ok = 1;
            bytes[0] = (unsigned char)lead;
            while (got < need) {
                unsigned long c2;
                int k2, b2;
                if (at >= len) { ok = 0; break; }
                k2 = next_char(buf + at, len - at, &c2);
                b2 = k2 ? to_1252(c2) : -1;
                if (b2 < 0x80 || b2 > 0xBF) { ok = 0; break; }
                bytes[got++] = (unsigned char)b2;
                at += (size_t)k2;
            }
            if (ok) {
                unsigned long fixed;
                if (decode(bytes, (size_t)need, &fixed) == need && ordinary(fixed)) {
                    /* (never longer than what it replaces, so writing behind r is safe) */
                    w += put_utf8(buf + w, fixed);
                    r = at;
                    (*count)++;
                    continue;
                }
            }
        }
        /* as it is */
        if (k == 0) k = 1;
        while (k--) buf[w++] = buf[r++];
    }
    return w;
}

size_t eur_repair_utf8(const char *in, size_t len, char *out, size_t *repaired)
{
    unsigned char *buf = (unsigned char *)out;
    size_t i, n = len, total = 0;
    int pass;
    if (out != in)
        for (i = 0; i < len; ++i) out[i] = in[i];
    /* input that isn't UTF-8: left as it is */
    for (i = 0; i < len;) {
        unsigned long c;
        int k = next_char(buf + i, len - i, &c);
        if (!k) { out[len] = 0; if (repaired) *repaired = 0; return len; }
        i += (size_t)k;
    }
    for (pass = 0; pass < 3; ++pass) {
        size_t count = 0;
        n = one_pass(buf, n, &count);
        total += count;
        if (!count) break;
    }
    out[n] = 0;
    if (repaired) *repaired = total;
    return n;
}
