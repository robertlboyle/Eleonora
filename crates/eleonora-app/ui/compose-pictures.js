// Pictures in the message being written: a click on one selects it, with a handle at each corner
// to drag it smaller or larger (its shape kept) and a small bar to make it smaller, larger, its
// own size, or turn it left or right. Turning a picture turns its pixels (the picture is drawn
// again turned), so it arrives turned in every mail program; the size is written as the
// picture's width, which every mail program follows. Nothing here is part of the message: the
// frame and the bar sit over it. Undo takes back each change.
"use strict";

(() => {
  const body = $("c-body");
  const box = document.createElement("div");
  box.className = "pic-box";
  box.hidden = true;
  for (const corner of ["nw", "ne", "sw", "se"]) {
    const h = document.createElement("span");
    h.className = `pic-handle pic-${corner}`;
    h.dataset.corner = corner;
    h.title = tx("Drag to resize the picture");
    box.append(h);
  }
  const size = document.createElement("span");
  size.className = "pic-size";
  box.append(size);

  const bar = document.createElement("div");
  bar.className = "pic-bar";
  bar.setAttribute("role", "toolbar");
  bar.setAttribute("aria-label", tx("Picture"));
  bar.hidden = true;
  const BUTTONS = [
    ["smaller", "minus", tx("Smaller")],
    ["larger", "plus", tx("Larger")],
    ["actual", null, tx("Actual Size")],
    ["left", "rotate-left", tx("Rotate Left")],
    ["right", "rotate-right", tx("Rotate Right")],
  ];
  for (const [act, icon, label] of BUTTONS) {
    const b = document.createElement("button");
    b.type = "button";
    b.dataset.act = act;
    b.title = label;
    b.setAttribute("aria-label", label);
    if (icon) {
      const s = document.createElement("span");
      s.dataset.icon = icon;
      s.className = "icon";
      s.setAttribute("aria-hidden", "true");
      s.style.setProperty("--icon", `url("icons/${window.ICON_SET || "free"}/${icon}.svg")`);
      b.append(s);
    } else {
      b.textContent = "100%";
    }
    bar.append(b);
  }
  document.body.append(box, bar);

  let pic = null;

  /** The picture's width as shown, in CSS pixels. */
  const shownWidth = (img) => Math.round(img.getBoundingClientRect().width);

  function place() {
    if (!pic || !body.contains(pic)) { unselect(); return; }
    const r = pic.getBoundingClientRect();
    const view = body.getBoundingClientRect();
    // scrolled out of the text's view: the frame goes away until it's back
    const away = r.bottom < view.top || r.top > view.bottom;
    box.hidden = away;
    bar.hidden = away;
    if (away) return;
    Object.assign(box.style, { left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px` });
    size.textContent = `${Math.round(r.width)} × ${Math.round(r.height)}`;
    const bw = bar.offsetWidth || 180;
    const left = Math.max(4, Math.min(r.left, window.innerWidth - bw - 4));
    const above = r.top - 36;
    const top = above >= view.top ? above : Math.min(r.bottom + 6, window.innerHeight - 36);
    Object.assign(bar.style, { left: `${left}px`, top: `${top}px` });
  }

  function select(img) {
    pic = img;
    box.hidden = false;
    bar.hidden = false;
    place();
    say(tx("Picture selected: drag a corner to resize it, or use the buttons to resize or rotate it. Esc to finish."));
  }

  function unselect() {
    pic = null;
    box.hidden = true;
    bar.hidden = true;
  }

  /** Sets the picture's width (its height follows, so its shape stays). */
  function setWidth(img, w) {
    const natural = img.naturalWidth || w;
    const max = Math.max(24, body.clientWidth - 40);
    w = Math.round(Math.max(16, Math.min(w, max, natural * 4)));
    img.setAttribute("width", String(w));
    img.removeAttribute("height");
    img.style.width = `${w}px`;
    img.style.height = "auto";
    img.style.maxWidth = "100%";
    state.dirty = true;
  }

  /** Turns the picture's pixels a quarter turn (1 = right, -1 = left). */
  async function rotate(img, dir) {
    const src = img.getAttribute("src") || "";
    if (!src.startsWith("data:")) {
      say(tx("Only a picture pasted or dropped into this message can be rotated here."), true);
      return;
    }
    const wasWidth = img.hasAttribute("width") ? shownWidth(img) : 0;
    const wasHeight = Math.round(img.getBoundingClientRect().height);
    const source = new Image();
    source.src = src;
    await source.decode();
    const canvas = document.createElement("canvas");
    canvas.width = source.naturalHeight;
    canvas.height = source.naturalWidth;
    const g = canvas.getContext("2d");
    g.translate(canvas.width / 2, canvas.height / 2);
    g.rotate(dir * Math.PI / 2);
    g.drawImage(source, -source.naturalWidth / 2, -source.naturalHeight / 2);
    // a photo stays a JPEG (small), anything else a PNG (sharp, keeps see-through parts)
    const jpeg = /^data:image\/jpe?g/i.test(src);
    const turned = jpeg ? canvas.toDataURL("image/jpeg", 0.92) : canvas.toDataURL("image/png");
    textHistory.keep();
    img.src = turned;
    await img.decode().catch(() => {});
    // a picture sized by hand keeps its height as its new width (it looks the same size turned)
    if (wasWidth) setWidth(img, wasHeight);
    state.dirty = true;
    place();
    say(dir > 0 ? tx("Picture rotated right.") : tx("Picture rotated left."));
  }

  function act(what) {
    if (!pic) return;
    const img = pic;
    if (what === "left" || what === "right") { rotate(img, what === "right" ? 1 : -1); return; }
    textHistory.keep();
    const w = shownWidth(img);
    if (what === "smaller") setWidth(img, w * 0.8);
    else if (what === "larger") setWidth(img, w * 1.25);
    else if (what === "actual") {
      img.removeAttribute("width");
      img.removeAttribute("height");
      img.style.width = "";
      img.style.height = "";
      img.style.maxWidth = "100%";
      state.dirty = true;
    }
    requestAnimationFrame(place);
    say(tx("Picture {n} pixels wide.", { n: shownWidth(img) }));
  }

  body.addEventListener("click", (e) => {
    const img = e.target.closest?.("img");
    if (img && body.contains(img)) {
      if (pic !== img) { unselect(); select(img); }
      // the picture selected as text too, so Delete and Cut take it as they always did
      const sel = getSelection();
      const r = document.createRange();
      r.selectNode(img);
      sel.removeAllRanges();
      sel.addRange(r);
    } else {
      unselect();
    }
  });
  bar.addEventListener("mousedown", (e) => e.preventDefault()); // keeps the text's selection
  bar.addEventListener("click", (e) => {
    const b = e.target.closest("button");
    if (b) act(b.dataset.act);
  });

  // dragging a corner: the corner opposite stays where it is, the shape is kept
  box.addEventListener("pointerdown", (e) => {
    const corner = e.target.dataset?.corner;
    if (!corner || !pic) return;
    e.preventDefault();
    const handle = e.target;
    handle.setPointerCapture(e.pointerId);
    textHistory.keep();
    const startX = e.clientX;
    const startW = shownWidth(pic);
    const sign = corner.includes("e") ? 1 : -1;
    document.body.classList.add("pic-dragging");
    const move = (ev) => {
      setWidth(pic, startW + sign * (ev.clientX - startX));
      place();
    };
    const up = () => {
      handle.removeEventListener("pointermove", move);
      handle.removeEventListener("pointerup", up);
      handle.removeEventListener("pointercancel", up);
      document.body.classList.remove("pic-dragging");
      if (pic) say(tx("Picture {n} pixels wide.", { n: shownWidth(pic) }));
    };
    handle.addEventListener("pointermove", move);
    handle.addEventListener("pointerup", up);
    handle.addEventListener("pointercancel", up);
  });

  // with a picture selected: Esc finishes, + and - resize, [ and ] rotate (a key that types
  // anything else lets the picture go and types as usual)
  document.addEventListener("keydown", (e) => {
    if (!pic || e.ctrlKey || e.metaKey || e.altKey) return;
    const keys = { Escape: null, "+": "larger", "=": "larger", "-": "smaller", "[": "left", "]": "right" };
    if (!(e.key in keys)) { if (e.key.length === 1 || e.key === "Enter") unselect(); return; }
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") { unselect(); say(""); return; }
    act(keys[e.key]);
  }, true);

  // from the keyboard: Shift+arrow over a picture selects it, and its tools come up
  document.addEventListener("selectionchange", () => {
    const sel = getSelection();
    if (!sel.rangeCount) return;
    const r = sel.getRangeAt(0);
    const only = r.startContainer === r.endContainer && r.endOffset - r.startOffset === 1 ? r.startContainer.childNodes[r.startOffset] : null;
    if (only && only.tagName === "IMG" && body.contains(only)) {
      if (pic !== only) { unselect(); select(only); }
    } else if (pic && !box.contains(document.activeElement) && !bar.contains(document.activeElement) && !r.intersectsNode(pic)) {
      unselect();
    }
  });

  body.addEventListener("scroll", place);
  window.addEventListener("resize", place);
  body.addEventListener("input", () => { if (pic) requestAnimationFrame(place); });
  // a picture taken out (Delete, Undo, Cut) takes its frame with it
  new MutationObserver(() => { if (pic && !body.contains(pic)) unselect(); }).observe(body, { childList: true, subtree: true });
})();
