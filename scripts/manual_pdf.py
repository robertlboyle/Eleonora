"""Makes the user manual as one PDF, to download and read offline.

    py -3 scripts\\manual_pdf.py              # dist\\Eleonora-Manual.pdf (and dist\\manual-pdf\\Eleonora-Manual.html)
    python3 scripts/manual_pdf.py --html-only  # only the one-page HTML (to look at, or print by hand)

The manual's chapters (crates/eleonora-app/ui/help, in the order of CHAPTERS in help.js) are put
into one page: a title page with the version, the contents, every section on a page of its own,
and an A to Z index made from each section's title and data-index terms, as Help's own index is.
Links between sections stay links in the PDF. Printed by a Chromium browser already on the
computer, headless (Microsoft Edge on Windows; Google Chrome, Chromium, or Edge on the Mac and
Linux; ELEONORA_PDF_BROWSER names another): nothing to install, only Python's standard library.

scripts/upload_release.py uploads dist/Eleonora-Manual.pdf with the website, to
public_html/eleonora-manual/Eleonora-Manual.pdf, where Help ▸ The Manual as a PDF… opens it.
"""

from __future__ import annotations

import argparse
import html
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from datetime import date
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HELP = ROOT / "crates" / "eleonora-app" / "ui" / "help"
DIST = ROOT / "dist"
OUT_DIR = DIST / "manual-pdf"
PDF = DIST / "Eleonora-Manual.pdf"
# where Help ▸ The Manual as a PDF… finds it (MANUAL_PDF_URL in ui/app.js)
URL = "https://software.planet.net/eleonora-manual/Eleonora-Manual.pdf"

STYLE = """
@page { size: Letter; margin: 18mm 16mm 18mm 16mm; }
:root { color-scheme: light; }
body { font: 10.5pt/1.5 "Segoe UI", -apple-system, BlinkMacSystemFont, Roboto, "Helvetica Neue", Arial, sans-serif; color: #1d1f23; background: #fff; margin: 0; }
a { color: #1a5fb4; text-decoration: none; }
h1 { font-size: 19pt; margin: 0 0 10px; }
h2 { font-size: 14pt; margin: 20px 0 6px; break-after: avoid; }
h2 .when { font-size: 10pt; font-weight: 400; color: #5d636d; }
h3 { font-size: 11.5pt; margin: 14px 0 4px; break-after: avoid; }
kbd { font: 9pt ui-monospace, Consolas, Menlo, monospace; border: 1px solid #c4c9d0; border-bottom-width: 2px; border-radius: 4px; padding: 0 4px; background: #f7f8fa; }
code { font: 9pt ui-monospace, Consolas, Menlo, monospace; background: #f1f3f5; padding: 1px 3px; border-radius: 3px; }
pre { background: #f1f3f5; padding: 8px 10px; border-radius: 6px; white-space: pre-wrap; }
pre code { padding: 0; background: none; }
table { border-collapse: collapse; margin: 8px 0; width: 100%; }
th, td { border: 1px solid #dde1e6; padding: 4px 6px; text-align: left; vertical-align: top; }
th { background: #f5f6f8; }
tr { break-inside: avoid; }
.ui { font-weight: 600; }
.note, .warn, .tip { padding: 8px 12px; border-radius: 6px; margin: 10px 0; break-inside: avoid; }
.note, .tip { background: #eef4fc; }
.warn { background: #fff4e5; }
.sr-only { display: none; }
section { break-before: page; }
.cover { height: 230mm; display: flex; flex-direction: column; justify-content: center; text-align: center; }
.cover h1 { font-size: 34pt; margin-bottom: 6px; }
.cover p { color: #5d636d; font-size: 12pt; margin: 4px 0; }
.part { break-before: page; font-size: 24pt; border-bottom: 2px solid #1a5fb4; padding-bottom: 6px; margin-top: 60mm; }
.part + section { break-before: avoid; margin-top: 18px; }
.toc ol { list-style: none; padding-left: 0; }
.toc > ol > li { margin: 8px 0 2px; font-weight: 600; }
.toc ol ol { padding-left: 16px; font-weight: 400; columns: 2; column-gap: 20px; }
.toc ol ol li { break-inside: avoid; }
.az { columns: 2; column-gap: 24px; font-size: 9.5pt; }
.az h2 { font-size: 12pt; margin: 10px 0 2px; }
.az p { margin: 0 0 1px; }
"""


def chapters() -> list[tuple[str, str]]:
    """help.js's CHAPTERS: (file, part name), in reading order."""
    src = (HELP / "help.js").read_text(encoding="utf-8")
    block = src[src.index("const CHAPTERS") : src.index("];", src.index("const CHAPTERS"))]
    return re.findall(r'\["([\w.-]+\.html)",\s*"((?:[^"\\]|\\.)*)"\]', block)


def version() -> str:
    m = re.search(r'^version\s*=\s*"([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M)
    return m.group(1) if m else "?"


SECTION = re.compile(r'<section\s+id="([^"]+)"([^>]*)>(.*?)</section>', re.S)


def attr(attrs: str, name: str) -> str:
    m = re.search(rf'{name}="([^"]*)"', attrs)
    return html.unescape(m.group(1)) if m else ""


def build_html() -> tuple[str, int]:
    """The whole manual as one page, and how many sections it has."""
    parts = []
    toc = []
    index: dict[str, list[tuple[str, str]]] = {}
    count = 0
    for file, part in chapters():
        text = (HELP / file).read_text(encoding="utf-8")
        found = SECTION.findall(text)
        if not found:
            continue
        part_id = "part-" + file.removesuffix(".html")
        entries = []
        parts.append(f'<h1 class="part" id="{part_id}">{html.escape(part)}</h1>')
        for sid, attrs, body in found:
            title = attr(attrs, "data-title") or re.sub(r"<[^>]+>", "", (re.search(r"<h1>(.*?)</h1>", body, re.S) or [None, sid])[1])
            parts.append(f'<section id="{sid}">{body}</section>')
            entries.append(f'<li><a href="#{sid}">{html.escape(title)}</a></li>')
            for term in [title, *[t.strip() for t in attr(attrs, "data-index").split(";")]]:
                if term:
                    index.setdefault(term, []).append((sid, title))
            count += 1
        toc.append(f'<li><a href="#{part_id}">{html.escape(part)}</a><ol>{"".join(entries)}</ol></li>')
    # the A to Z index: each term, and the sections it's in
    letters: dict[str, list[str]] = {}
    for term in sorted(index, key=lambda t: (t.casefold(), t)):
        seen = []
        for sid, title in index[term]:
            if sid not in [s for s, _ in seen]:
                seen.append((sid, title))
        where = ", ".join(f'<a href="#{s}">{html.escape(t)}</a>' for s, t in seen)
        first = term[0].upper() if term[0].isalpha() else "#"
        letters.setdefault(first, []).append(f"<p>{html.escape(term)}: {where}</p>")
    az = "".join(f"<h2>{html.escape(k)}</h2>{''.join(v)}" for k, v in sorted(letters.items(), key=lambda kv: (kv[0] != "#", kv[0])))
    today = date.today()
    page = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Eleonora User Manual, version {version()}</title>
<style>{STYLE}</style>
</head>
<body>
<div class="cover">
<h1>Eleonora</h1>
<p>User Manual</p>
<p>Version {version()} · {today.strftime("%B")} {today.day}, {today.year}</p>
<p>Free and open source · software.planet.net</p>
</div>
<section id="contents" class="toc"><h1>Contents</h1><ol>{"".join(toc)}<li><a href="#a-to-z">Index</a></li></ol></section>
{"".join(parts)}
<section id="a-to-z"><h1>Index</h1><div class="az">{az}</div></section>
</body>
</html>
"""
    return page, count


def browser() -> str | None:
    """A Chromium browser that can print a page to PDF without a window."""
    named = os.environ.get("ELEONORA_PDF_BROWSER")
    if named:
        return named
    candidates = []
    if sys.platform == "win32":
        for base in filter(None, [os.environ.get("ProgramFiles(x86)"), os.environ.get("ProgramFiles"), os.environ.get("LOCALAPPDATA")]):
            candidates += [Path(base) / "Microsoft" / "Edge" / "Application" / "msedge.exe", Path(base) / "Google" / "Chrome" / "Application" / "chrome.exe"]
    elif sys.platform == "darwin":
        for app in ["Google Chrome", "Chromium", "Microsoft Edge"]:
            candidates.append(Path("/Applications") / f"{app}.app" / "Contents" / "MacOS" / app)
    for c in candidates:
        if c.is_file():
            return str(c)
    for name in ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "microsoft-edge", "msedge", "chrome"]:
        found = shutil.which(name)
        if found:
            return found
    return None


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--html-only", action="store_true", help="only the one-page HTML, no PDF")
    parser.add_argument("--out", default=str(PDF), help=f"the PDF (default {PDF})")
    args = parser.parse_args()
    page, sections = build_html()
    OUT_DIR.mkdir(parents=True, exist_ok=True)
    one = OUT_DIR / "Eleonora-Manual.html"
    one.write_text(page, encoding="utf-8")
    print(f"The manual as one page: {sections} sections in {len(chapters())} chapters, {one}")
    if args.html_only:
        return 0
    exe = browser()
    if not exe:
        sys.exit("No Chromium browser found to print the PDF (Edge, Chrome, or Chromium); set ELEONORA_PDF_BROWSER to one.")
    out = Path(args.out).resolve()
    out.parent.mkdir(parents=True, exist_ok=True)
    if out.exists():
        out.unlink()
    print(f"Printing its {sections} sections to {out} with {Path(exe).name}…")
    with tempfile.TemporaryDirectory() as profile:
        subprocess.run(
            [exe, "--headless", "--disable-gpu", "--no-first-run", "--no-default-browser-check", f"--user-data-dir={profile}",
             "--no-pdf-header-footer", "--print-to-pdf-no-header", f"--print-to-pdf={out}", one.resolve().as_uri()],
            check=False, timeout=600, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        # (Edge on Windows hands the page to a process of its own and returns at once: the PDF
        # comes a few seconds later; done when its size stops changing)
        last, steady = -1, 0
        for second in range(180):
            size = out.stat().st_size if out.is_file() else -1
            steady = steady + 1 if size == last and size > 0 else 0
            if steady >= 3:
                break
            if second and second % 15 == 0:
                print(f"  waiting for the browser: {second} of up to 180 seconds…")
            last = size
            time.sleep(1)
    if not out.is_file() or out.stat().st_size < 10_000:
        sys.exit(f"The browser didn't make the PDF ({out}).")
    data = out.read_bytes()
    pages = len(re.findall(rb"/Type\s*/Page[^s]", data))
    print(f"Made {out.name}: {pages} pages, {out.stat().st_size / 1e6:.1f} MB. Uploaded with the website by scripts/upload_release.py --website, to {URL}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
