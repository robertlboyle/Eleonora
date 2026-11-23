"""Builds Eleonora's icon files from the vector originals in crates/eleonora-app/icons/.

The SVGs are rendered by a headless Chromium-family browser (Edge, Chrome or Chromium: whichever
this computer has, on Windows, the Mac or Linux) with a transparent background (no SVG library
needed), then scaled down: the full falcon (eleonora.svg) for 32 px and up, the bold white
silhouette (eleonora-small.svg) for 16-24 px (the full drawing turns to mush that small). Classic
Eudora's redrawn icons (eudora.svg, eudora-small.svg) stay for the Classic look. Writes:
  icons/icon.ico        every Windows size (16, 20, 24, 32, 40, 48, 64, 96, 128, 256)
  icons/icon.png        1024 px (macOS, Linux and anything else that wants a big picture)
  icons/32x32.png, 128x128.png, 128x128@2x.png
  icons/tray-eleonora-newmail.png, tray-eleonora-nomail.png   (64 px: the tray in every look)
  icons/tray-newmail.png, tray-nomail.png   (64 px: classic Eudora's in-tray, the Classic look only)
  icons/classic-256.png   (classic Eudora's icon: the window's in the Classic look only)
  gen/apple/Assets.xcassets/AppIcon.appiconset/*.png   (the iPhone's: below)
The iPhone's icons are the falcon with its sky filling the whole square, opaque: iOS rounds the
corners itself and refuses icons with transparency, so the rounded square with its margin would show
a white rim (2026-11-18: until then the phone still had Eudora's icon). Each file there is redrawn at
its own size.
Android's (gen/android/app/src/main/res): an adaptive icon (mipmap-anydpi-v26: the falcon and
letter as its foreground, the blue sky as its background, so each phone's launcher shapes it), the
plain and round icons for older phones, and a white silhouette for the status bar (drawable-*dpi/
ic_notification.png: Android shows only a small icon's shape, and an adaptive icon there crashes
Android 8.0's system UI). Until 2026-11-18 Android had Tauri's placeholder icon.
Run: python scripts/make_icons.py   (needs Pillow; --ios-only / --android-only redraw only the phone's)
"""
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from PIL import Image

HERE = Path(__file__).resolve().parent.parent / "crates" / "eleonora-app" / "icons"
IOS_ICONS = HERE.parent / "gen" / "apple" / "Assets.xcassets" / "AppIcon.appiconset"
ANDROID_RES = HERE.parent / "gen" / "android" / "app" / "src" / "main" / "res"
SKY = '<rect x="8" y="8" width="496" height="496" rx="112" fill="url(#sky)"/>'


def browser() -> Path:
    """A Chromium-family browser on this computer (ELEONORA_BROWSER overrides)."""
    if os.environ.get("ELEONORA_BROWSER"):
        return Path(os.environ["ELEONORA_BROWSER"])
    places = [
        Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Microsoft/Edge/Application/msedge.exe",
        Path(os.environ.get("ProgramFiles", r"C:\Program Files")) / "Microsoft/Edge/Application/msedge.exe",
        Path(os.environ.get("ProgramFiles", r"C:\Program Files")) / "Google/Chrome/Application/chrome.exe",
        Path("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"),
        Path("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
        Path("/Applications/Chromium.app/Contents/MacOS/Chromium"),
    ]
    places += [Path(p) for p in (shutil.which(n) for n in ("microsoft-edge", "google-chrome", "google-chrome-stable", "chromium", "chromium-browser")) if p]
    found = next((p for p in places if p.is_file()), None)
    if not found:
        sys.exit("No Edge, Chrome or Chromium found (or set ELEONORA_BROWSER to one)")
    return found


def stop(proc: subprocess.Popen) -> None:
    """Stops the browser and the helper processes it started."""
    if os.name == "nt":
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(proc.pid)], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    else:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass


def render(svg: Path, size: int, work: Path) -> Image.Image:
    """The SVG at size x size, transparent where it's empty."""
    edge = browser()
    page = work / f"{svg.stem}-{size}.html"
    page.write_text(
        f"<!doctype html><html><body style='margin:0;background:transparent'>"
        f"<img src='{svg.as_uri()}' width={size} height={size} style='display:block'></body></html>",
        encoding="utf-8",
    )
    out = work / f"{svg.stem}-{size}.png"
    # the browser leaves helper processes behind: never wait for it to exit (they keep it
    # "running"), wait for the picture, then stop it and its helpers. A fresh profile each time.
    edge_proc = subprocess.Popen(
        [str(edge), "--headless", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1",
         "--default-background-color=00000000", f"--user-data-dir={work / f'profile-{svg.stem}-{size}'}",
         f"--screenshot={out}", f"--window-size={size},{size}", page.as_uri()],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        **({} if os.name == "nt" else {"start_new_session": True}),
    )
    deadline = time.time() + 60
    last = -1
    while time.time() < deadline:
        size_now = out.stat().st_size if out.exists() else -1
        if size_now > 0 and size_now == last:
            break
        last = size_now
        time.sleep(0.5)
    stop(edge_proc)
    if not out.exists():
        sys.exit(f"The browser didn't render {svg.name}")
    return Image.open(out).convert("RGBA").crop((0, 0, size, size))


def variant(name: str, sky: str, work: Path, source: str = "eleonora.svg") -> Path:
    """eleonora.svg (or another) with its rounded sky swapped for `sky` ('' leaves it out)."""
    text = (HERE / source).read_text(encoding="utf-8")
    if SKY not in text:
        sys.exit(f"{source}'s sky isn't the rounded square this expects: update make_icons.py")
    out = work / f"{name}.svg"
    out.write_text(text.replace(SKY, sky), encoding="utf-8")
    return out


def full_bleed(work: Path) -> Image.Image:
    """The falcon with its sky filling the whole square, opaque, 1024 px."""
    big = render(variant("eleonora-full", '<rect x="0" y="0" width="512" height="512" fill="url(#sky)"/>', work), 1024, work)
    flat = Image.new("RGB", big.size, (10, 95, 216))
    flat.paste(big, mask=big.getchannel("A"))
    return flat


def sky_only(work: Path) -> Path:
    """Only the sky, filling the square (the adaptive icon's background)."""
    text = (HERE / "eleonora.svg").read_text(encoding="utf-8")
    defs = text[text.index("<defs>"):text.index("</defs>") + len("</defs>")]
    out = work / "eleonora-sky.svg"
    out.write_text('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512">' + defs
                   + '<rect x="0" y="0" width="512" height="512" fill="url(#sky)"/></svg>', encoding="utf-8")
    return out


def android_icons(work: Path) -> None:
    """Android's launcher icons (adaptive, plain, round) and the status bar's silhouette."""
    rounded = render(HERE / "eleonora.svg", 1024, work)
    full = full_bleed(work)
    # adaptive: 108 dp layers, of which launchers show about the middle 72 dp
    front = render(variant("eleonora-front", "", work), 1024, work)
    back = render(sky_only(work), 1024, work)
    circle = Image.new("L", (1024, 1024), 0)
    from PIL import ImageDraw
    ImageDraw.Draw(circle).ellipse((0, 0, 1023, 1023), fill=255)
    round_icon = Image.new("RGBA", (1024, 1024), (0, 0, 0, 0))
    round_icon.paste(full, mask=circle)
    # the status bar: the small drawing's shapes in white, nothing else
    small = render(variant("eleonora-small-front", "", work, "eleonora-small.svg"), 1024, work)
    alpha = small.getchannel("A").point(lambda v: 255 if v > 96 else 0)  # (no soft shadow: a status-bar icon is one shape)
    alpha = alpha.crop(alpha.getbbox())
    side = max(alpha.size) * 24 // 22  # (Android's 24 dp with 1 dp of space around)
    white = Image.new("RGBA", (side, side), (255, 255, 255, 0))
    shape = Image.new("L", (side, side), 0)
    shape.paste(alpha, ((side - alpha.width) // 2, (side - alpha.height) // 2))
    white.putalpha(shape)
    densities = {"mdpi": 1, "hdpi": 1.5, "xhdpi": 2, "xxhdpi": 3, "xxxhdpi": 4}
    n = 0
    for name, scale in densities.items():
        folder = ANDROID_RES / f"mipmap-{name}"
        folder.mkdir(parents=True, exist_ok=True)
        icon = round(48 * scale)
        layer = round(108 * scale)
        rounded.resize((icon, icon), Image.LANCZOS).save(folder / "ic_launcher.png")
        round_icon.resize((icon, icon), Image.LANCZOS).save(folder / "ic_launcher_round.png")
        inner = round(72 * scale)
        fg = Image.new("RGBA", (layer, layer), (0, 0, 0, 0))
        fg.paste(front.resize((inner, inner), Image.LANCZOS), ((layer - inner) // 2,) * 2)
        fg.save(folder / "ic_launcher_foreground.png")
        back.convert("RGB").resize((layer, layer), Image.LANCZOS).save(folder / "ic_launcher_background.png")
        drawable = ANDROID_RES / f"drawable-{name}"
        drawable.mkdir(parents=True, exist_ok=True)
        white.resize((round(24 * scale),) * 2, Image.LANCZOS).save(drawable / "ic_notification.png")
        n += 1
        print(f"Android icons for {name}: {n} of {len(densities)}")
    adaptive = ANDROID_RES / "mipmap-anydpi-v26"
    adaptive.mkdir(exist_ok=True)
    for name in ("ic_launcher", "ic_launcher_round"):
        (adaptive / f"{name}.xml").write_text(
            '<?xml version="1.0" encoding="utf-8"?>\n'
            '<!-- Eleonora\'s adaptive icon, made by scripts/make_icons.py: the falcon and letter in front of the sky. -->\n'
            '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
            '    <background android:drawable="@mipmap/ic_launcher_background"/>\n'
            '    <foreground android:drawable="@mipmap/ic_launcher_foreground"/>\n'
            '    <monochrome android:drawable="@mipmap/ic_launcher_foreground"/>\n'
            '</adaptive-icon>\n', encoding="utf-8")


def ios_icons(work: Path) -> None:
    """The iPhone's app icons: the falcon full-bleed (its sky to the edges, square corners), opaque."""
    flat = full_bleed(work)
    files = sorted(IOS_ICONS.glob("*.png"))
    for n, png in enumerate(files, 1):
        size = Image.open(png).size
        flat.resize(size, Image.LANCZOS).save(png)
        print(f"iPhone icon {n} of {len(files)}: {png.name} ({size[0]} px)")


def main() -> None:
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        work = Path(tmp)
        if "--android-only" not in sys.argv:
            ios_icons(work)
        if "--ios-only" not in sys.argv:
            android_icons(work)
        if "--ios-only" in sys.argv or "--android-only" in sys.argv:
            return
        big = render(HERE / "eleonora.svg", 1024, work)
        small = render(HERE / "eleonora-small.svg", 256, work)
        if big.getpixel((0, 0))[3] != 0:
            sys.exit("the render isn't transparent (Edge ignored the background color)")
        sizes = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
        frames = [(small if s <= 24 else big).resize((s, s), Image.LANCZOS) for s in sizes]
        frames[-1].save(HERE / "icon.ico", format="ICO", sizes=[(s, s) for s in sizes], append_images=frames[:-1])
        big.save(HERE / "icon.png")
        big.resize((32, 32), Image.LANCZOS).save(HERE / "32x32.png")
        big.resize((128, 128), Image.LANCZOS).save(HERE / "128x128.png")
        big.resize((256, 256), Image.LANCZOS).save(HERE / "128x128@2x.png")
        for tray in ("tray-eleonora-newmail", "tray-eleonora-nomail", "tray-newmail", "tray-nomail"):
            render(HERE / f"{tray}.svg", 256, work).resize((64, 64), Image.LANCZOS).save(HERE / f"{tray}.png")
        render(HERE / "eudora.svg", 256, work).save(HERE / "classic-256.png")
    check = Image.open(HERE / "icon.ico")
    print("icon.ico sizes:", sorted(check.info.get("sizes", [])))


if __name__ == "__main__":
    main()
