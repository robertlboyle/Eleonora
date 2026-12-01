/*
 * eudora_utf8_repair: UTF-8 mail that Eudora 7.1 mangled, put right.  Version 1.0.0.
 *
 * Copyright (c) 2026 Planet Networks. Licensed under the MIT license or the Apache License 2.0,
 * at your option (LICENSE-MIT, LICENSE-APACHE). Plain C99, no dependencies, no memory allocated.
 * Made for Eleonora (software.planet.net); see README.md for what it does and how to use it.
 */
#ifndef EUDORA_UTF8_REPAIR_H
#define EUDORA_UTF8_REPAIR_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Flags. */
#define EUR_ENTITIES 1u /* a character Windows-1252 lacks becomes "&#NNNN;" (for HTML text);
                           without it, "?" */

/*
 * UTF-8 to Windows-1252, for mail that says it is UTF-8 (a replacement for ISOTranslate()'s
 * 27-entry UTF-8 table). Every valid UTF-8 sequence becomes its Windows-1252 byte, or "?" /
 * "&#NNNN;" when Windows-1252 has no such character; bytes that aren't valid UTF-8 are kept as
 * they are (they are taken as Windows-1252 already).
 *
 * Writes at most cap - 1 bytes and a NUL to out (when cap > 0) and returns the length the whole
 * result needs (without the NUL): call with out = NULL, cap = 0 to measure. Without EUR_ENTITIES
 * the result is never longer than the input, and out may be the same buffer as in (in place).
 */
size_t eur_utf8_to_1252(const unsigned char *in, size_t len, unsigned char *out, size_t cap, unsigned flags);

/*
 * Mail Eudora 7.1 already stored: Windows-1252 bytes with UTF-8 sequences left inside them
 * ("Ã©" on screen for é). Each sequence that is valid UTF-8 for an ordinary character becomes its
 * Windows-1252 byte (or "?" / "&#NNNN;"); every other byte, real Windows-1252 text included, stays.
 * Text whose non-ASCII bytes mostly aren't UTF-8 (another character set, such as Big5 stored as
 * it came) is copied unchanged. Give it one message or one MIME part at a time, ideally only parts
 * that declared charset=utf-8 (see README.md).
 * *repaired (when not NULL) is set to how many sequences were put right (0: nothing to do).
 *
 * Output and in-place rules as eur_utf8_to_1252.
 */
size_t eur_repair_1252(const unsigned char *in, size_t len, unsigned char *out, size_t cap, unsigned flags, size_t *repaired);

/*
 * For programs that already read such mail as Windows-1252 into UTF-8 text (the characters
 * "Ã©" in UTF-8): put right, UTF-8 in, UTF-8 out. Up to three passes, for text mangled more
 * than once ("cafÃƒÂ©" -> "café"). Returns the result's length (without the NUL), which is never
 * longer than the input; out may be in (in place); out needs len + 1 bytes. *repaired as above.
 * Input that isn't valid UTF-8 is copied unchanged.
 */
size_t eur_repair_utf8(const char *in, size_t len, char *out, size_t *repaired);

#ifdef __cplusplus
}
#endif

#endif /* EUDORA_UTF8_REPAIR_H */
