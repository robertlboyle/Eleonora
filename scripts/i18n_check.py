#!/usr/bin/env python3
"""What each language file still lacks.

Finds the English text the window shows: the menus (crates/eleonora-app/src/lib.rs), the pages'
own text and their title / placeholder / aria-label (ui/*.html), and plain strings the scripts
put on screen (ui/*.js: el(…, "text"), tx("text"), textContent = "text", title = "text",
status("text"), tell / ask… ("text")). Text with ${…} in it is left out (it changes as it's
shown; give it a tx("… {n} …") key to translate it).

    python scripts/i18n_check.py                 counts for every language
    python scripts/i18n_check.py de              what languages/de.json lacks
    python scripts/i18n_check.py --menus de      only the menus
    python scripts/i18n_check.py --keys FILE     every English text, one JSON list
    python scripts/i18n_check.py --unused de     keys in de.json nothing shows any more

Exit code 0 always (a report); --strict: 1 when a language lacks a menu text.
"""
import html.parser
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
APP = ROOT / "crates" / "eleonora-app"
UI = APP / "ui"
LANGS = UI / "languages"

STR = r'"((?:[^"\\]|\\.)*)"'


def unescape(s):
    return s.replace('\\"', '"').replace("\\\\", "\\").replace("\\n", "\n")


DATE_WORDS = ["AM", "PM", "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
              "Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat",
              "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December",
              "Jan", "Feb", "Mar", "Apr", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]


def plain_menu(text):
    """A menu text as its table key: no key letter ("&File" = "File"), "&&" = "&", no shortcut."""
    return text.split("\t")[0].replace("&&", "\0").replace("&", "").replace("\0", "&")


def menus():
    src = (APP / "src" / "lib.rs").read_text(encoding="utf-8")
    start = src.find("fn menu_bar_plain(")
    end = src.find("fn build_menus(", start)
    body = src[start:end]
    # (and the window list's own lines)
    found = set()
    for pat in [
        r'(?:item|check|plain)\("[^"]*",\s*' + STR,
        r'(?:Do|Check)\("[^"]*",\s*' + STR,
        r'later\(' + STR,
        r'say\(' + STR + r',\s*' + STR,
        r'i18n::tr\(' + STR,
        r'\(' + STR + r',\s*vec!\[',
        r'Sub\(' + STR,
        r'if classic \{ ' + STR + r' \} else \{ ' + STR + r' \}',
        r'help\(' + STR,
        r'edit_entries\(\(' + STR,
        r'\),\s*\(' + STR + r',\s*"[^"]*"\),',
    ]:
        for m in re.finditer(pat, body):
            for g in m.groups():
                if g:
                    found.add(plain_menu(unescape(g)))
    for m in re.finditer(r'i18n::tr\(' + STR, src):
        found.add(plain_menu(unescape(m.group(1))))
    # (the words the core writes dates with: locale.rs)
    found |= set(DATE_WORDS)
    return {f for f in found if f and re.search(r"[A-Za-z]", f) and not re.fullmatch(r"[\w-]+:[\w-]+", f)}


class Page(html.parser.HTMLParser):
    SKIP = {"script", "style", "code", "pre", "textarea"}

    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.found = set()
        self.skip = 0

    def handle_starttag(self, tag, attrs):
        if tag in self.SKIP:
            self.skip += 1
        for k, v in attrs:
            if k in ("title", "placeholder", "aria-label") and v and v.strip():
                self.found.add(v.strip())

    def handle_endtag(self, tag):
        if tag in self.SKIP and self.skip:
            self.skip -= 1

    def handle_data(self, data):
        t = data.strip()
        if not self.skip and t and re.search(r"[A-Za-z]", t):
            self.found.add(t)


def pages():
    found = set()
    for f in ["index.html", "compose.html", "msgview.html", "ics.html", "vcf.html"]:
        p = Page()
        p.feed((UI / f).read_text(encoding="utf-8"))
        found |= p.found
    return found


def scripts():
    found = set()
    pats = [
        r'\bel\("[^"]*",\s*"[^"]*",\s*' + STR,
        r'\btx\(' + STR,
        r'\.(?:textContent|title|placeholder|innerText)\s*=\s*' + STR,
        r'\b(?:status|tell|askYesNo|ask|askText|askTyped|announce)\(' + STR,
        r'\bnew Option\(' + STR,
        r'\b(?:label|title|tip|text|name|help):\s*' + STR,
        r'aria-label",\s*' + STR,
        # Settings' categories and pages: cat("id", "Name", …), page("id", "Name", [...], "about")
        r'\b(?:cat|page)\("[^"]*",\s*' + STR,
        r'\bpage\("[^"]*",\s*"[^"]*",\s*\[[^\]]*\],\s*' + STR,
        # choices kept as [value, "Label"] pairs (the rule editor's verbs and actions…)
        r'\["[a-z0-9_-]*",\s*' + STR + r'\]',
        # text put in as a node of its own
        r'\bcreateTextNode\(' + STR,
        # the layouts' own names: ["Outlook", LAYOUT_…]
        r'\[' + STR + r',\s*LAYOUT_',
    ]
    for f in sorted(UI.glob("*.js")):
        if f.name == "l10n.js":
            continue
        src = f.read_text(encoding="utf-8")
        for pat in pats:
            for m in re.finditer(pat, src):
                s = unescape(m.group(1)).strip()
                # (not code: identifiers like replyAllOrMany, CSS like minmax(80px, 12%))
                code = re.fullmatch(r"[a-z]+[A-Z]\w*", s) or re.search(r"\d(px|%|fr)\b", s)
                if s and re.search(r"[A-Za-z]{2}", s) and "${" not in s and not re.fullmatch(r"[a-z0-9_.:-]+", s) and not code:
                    found.add(s)
    return found


# words the user types to confirm something: checked as they are, so never translated
NEVER = {"I agree", "REMOVE"}


def every():
    return (menus() | pages() | scripts()) - NEVER


def table(code):
    return json.loads((LANGS / f"{code}.json").read_text(encoding="utf-8")).get("strings", {})


def main(argv):
    strict = "--strict" in argv
    only_menus = "--menus" in argv
    args = [a for a in argv if not a.startswith("--")]
    if "--keys" in argv:
        keys = sorted(menus() if only_menus else every())
        Path(args[0]).write_text(json.dumps(keys, ensure_ascii=False, indent=1), encoding="utf-8")
        print(f"{len(keys):,} English texts written to {args[0]}")
        return 0
    wanted = menus() if only_menus else every()
    menu_set = menus()
    codes = args or sorted(p.stem for p in LANGS.glob("*.json"))
    bad = False
    for code in codes:
        t = table(code)
        if "--unused" in argv:
            unused = sorted(k for k in t if k not in every())
            print(f"{code}: {len(unused)} keys nothing shows any more")
            for k in unused:
                print("   ", k)
            continue
        # a text naming a word to type keeps that word in English ("Type I agree…": the box takes only "I agree")
        for k, v in t.items():
            for w in NEVER:
                if w in k and w not in v:
                    bad = True
                    print(f"    {code}: keeps no {w!r}: {k!r} = {v!r}")
        missing = sorted(k for k in wanted if k not in t)
        menus_missing = [k for k in missing if k in menu_set]
        bad |= bool(menus_missing)
        print(f"{code}: {len(wanted) - len(missing):,} of {len(wanted):,} translated; {len(missing):,} missing ({len(menus_missing)} in the menus)")
        if args:
            for k in missing:
                print("   ", ("[menu] " if k in menu_set else "") + k.replace("\n", "\\n"))
    return 1 if strict and bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
