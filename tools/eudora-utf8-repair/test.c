/* Tests for eudora_utf8_repair. Build and run:
 *   cc -std=c99 -Wall -Wextra -o test test.c eudora_utf8_repair.c && ./test
 *   (Windows: cl /W4 test.c eudora_utf8_repair.c && test.exe)
 * The strings below are written as bytes, so this file reads the same in any editor. */
#include <stdio.h>
#include <string.h>
#include "eudora_utf8_repair.h"

static int failures = 0;

static void check(const char *name, const char *got, size_t got_len, const char *want)
{
    if (got_len != strlen(want) || memcmp(got, want, got_len) != 0) {
        printf("FAIL %s\n  got:  ", name);
        fwrite(got, 1, got_len, stdout);
        printf("\n  want: %s\n", want);
        failures++;
    } else {
        printf("ok   %s\n", name);
    }
}

static void utf8(const char *name, const char *in, const char *want)
{
    char buf[256];
    size_t n = eur_repair_utf8(in, strlen(in), buf, 0);
    check(name, buf, n, want);
    /* in place too */
    memcpy(buf, in, strlen(in) + 1);
    n = eur_repair_utf8(buf, strlen(buf), buf, 0);
    check(name, buf, n, want);
}

static void w1252(const char *name, const char *in, unsigned flags, int repair, const char *want)
{
    unsigned char buf[256];
    size_t n = repair ? eur_repair_1252((const unsigned char *)in, strlen(in), buf, sizeof buf, flags, 0)
                      : eur_utf8_to_1252((const unsigned char *)in, strlen(in), buf, sizeof buf, flags);
    check(name, (const char *)buf, n, want);
}

int main(void)
{
    size_t count = 9;
    char buf[64];

    /* UTF-8 text read as Windows-1252 ("Ã©" as characters) */
    utf8("cafe", "Caf\xC3\x83\xC2\xA9 au lait", "Caf\xC3\xA9 au lait");                                     /* CafÃ© -> Café */
    utf8("quote", "it\xC3\xA2\xE2\x82\xAC\xE2\x84\xA2s", "it\xE2\x80\x99s");                                 /* itâ€™s -> it’s */
    utf8("euro, degrees", "\xC3\xA2\xE2\x80\x9A\xC2\xAC" "5, 21\xC3\x82\xC2\xB0" "C", "\xE2\x82\xAC" "5, 21\xC2\xB0" "C"); /* â‚¬5, 21Â°C */
    utf8("twice", "caf\xC3\x83\xC6\x92\xC3\x82\xC2\xA9", "caf\xC3\xA9");                                     /* cafÃƒÂ© -> café */
    utf8("chinese", "\xC3\xA4\xC2\xB8\xC2\xAD\xC3\xA6\xE2\x80\x93\xE2\x80\xA1", "\xE4\xB8\xAD\xE6\x96\x87"); /* ä¸­æ–‡ -> 中文 */
    utf8("mixed with real 1252", "\xE2\x80\x99" "Caf\xC3\x83\xC2\xA9", "\xE2\x80\x99" "Caf\xC3\xA9");        /* ’CafÃ© -> ’Café */
    utf8("real text stays", "Caf\xC3\xA9 na\xC3\xAF" "ve \xE2\x82\xAC", "Caf\xC3\xA9 na\xC3\xAF" "ve \xE2\x82\xAC");
    utf8("E-acute before no-break space stays", "\xC3\x89\xC2\xA0", "\xC3\x89\xC2\xA0");                       /* would be an IPA letter */
    utf8("a-acute and no-break spaces stay", "\xC3\xA1\xC2\xA0\xC2\xA0 Caf\xC3\x83\xC2\xA9", "\xC3\xA1\xC2\xA0\xC2\xA0 Caf\xC3\xA9");
    eur_repair_utf8("plain", 5, buf, &count);
    if (count != 0) { printf("FAIL plain counted %u\n", (unsigned)count); failures++; }

    /* bytes as Eudora 7.1 stored them: UTF-8 sequences among Windows-1252 bytes */
    w1252("stored: e-acute", "Caf\xC3\xA9 \x92" "ok\x92", 0, 1, "Caf\xE9 \x92" "ok\x92");                    /* C3 A9 -> E9; 0x92 stays */
    w1252("stored: real 1252 stays", "Caf\xE9 na\xEFve", 0, 1, "Caf\xE9 na\xEFve");
    w1252("stored: Chinese as ?", "x\xE4\xB8\xAD" "y", 0, 1, "x?y");
    w1252("stored: Chinese as entity", "x\xE4\xB8\xAD" "y", EUR_ENTITIES, 1, "x&#20013;y");
    /* Big5 Chinese stored as it came: some pairs look like UTF-8, most bytes don't: left alone */
    w1252("stored: Big5 stays", "\xB1\x7A\xA6\x6E\xA1\x41\xB5\xD8\xB0\xEA\xBD\xB3\xA4\xE5\xBC\xD0\xB7\xC7", 0, 1,
          "\xB1\x7A\xA6\x6E\xA1\x41\xB5\xD8\xB0\xEA\xBD\xB3\xA4\xE5\xBC\xD0\xB7\xC7");
    w1252("new: curly quote", "it\xE2\x80\x99s", 0, 0, "it\x92s");
    w1252("new: broken byte kept", "a\xFF" "b", 0, 0, "a\xFF" "b");

    /* measuring, and a small buffer */
    {
        const char *in = "x\xE4\xB8\xAD" "y";
        unsigned char small[4];
        size_t need = eur_utf8_to_1252((const unsigned char *)in, strlen(in), 0, 0, EUR_ENTITIES);
        size_t n = eur_utf8_to_1252((const unsigned char *)in, strlen(in), small, sizeof small, EUR_ENTITIES);
        if (need != 10 || n != 10 || memcmp(small, "x&#", 4) != 0) { printf("FAIL measure %u %u\n", (unsigned)need, (unsigned)n); failures++; }
        else printf("ok   measure and cut short\n");
    }

    printf(failures ? "%d FAILED\n" : "all passed\n", failures);
    return failures != 0;
}
