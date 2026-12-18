// Text size and large buttons in every Eleonora window. The size is kept in the shared storage
// ("eudora.textSize": 1 = usual, up to 3), applied to each window as it opens; Ctrl+plus /
// Ctrl+minus / Ctrl+0 change it in every window at once (Settings ▸ General ▸ Text size too).
// Pages inside the main window (an inner message window) are drawn at its size.
//
// The window's web view is zoomed (so everything, the message's own frame too, grows). Where that
// doesn't take, the page is scaled by CSS
// instead: seen by the screen's pixel ratio not changing after a zoom.

"use strict";

(() => {
  if (window.parent !== window) {
    // (drawn at the window's own size; its zoom keys go to the window, a message opened inside
    // Eleonora's window included)
    document.addEventListener("keydown", (e) => {
      if (!(e.ctrlKey || e.metaKey) || e.altKey || !["=", "+", "-", "_", "0"].includes(e.key)) return;
      e.preventDefault();
      try { window.parent.document.dispatchEvent(new KeyboardEvent("keydown", { key: e.key, ctrlKey: e.ctrlKey, metaKey: e.metaKey, bubbles: true })); } catch { /* (another page's) */ }
    });
    return;
  }
  const invoke = window.__TAURI__?.core?.invoke;
  if (!invoke) return;
  const STEPS = [0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3];
  const read = (key, fallback) => { try { const v = localStorage.getItem(`eudora.${key}`); return v === null ? fallback : JSON.parse(v); } catch { return fallback; } };
  const size = () => Number(read("textSize", 1)) || 1;
  let viewZoom = 1; // what the web view was last zoomed to (1 when the window opens)
  let byCss = false; // the web view's zoom didn't take here: scaled by CSS

  function zoomTo(s) {
    if (byCss) {
      document.documentElement.style.zoom = s === 1 ? "" : String(s);
      return;
    }
    if (Math.abs(s - viewZoom) < 0.001) return;
    const before = window.devicePixelRatio;
    const was = viewZoom;
    invoke("zoom_this", { scale: s })
      .then(() => setTimeout(() => {
        if (Math.abs(window.devicePixelRatio - before) > 0.001) { viewZoom = s; return; }
        // (nothing changed: the page scales itself from now on)
        byCss = true;
        if (was !== 1) invoke("zoom_this", { scale: 1 }).catch(() => {});
        document.documentElement.style.zoom = s === 1 ? "" : String(s);
      }, 250))
      .catch(() => { byCss = true; document.documentElement.style.zoom = s === 1 ? "" : String(s); });
  }

  function apply() {
    zoomTo(size());
    document.documentElement.classList.toggle("big-buttons", !!read("bigButtons", false));
    document.documentElement.classList.toggle("roomy", !!read("roomy", false));
  }

  /** A new size for every window (and remembered). */
  window.setTextSize = (scale) => {
    const s = Math.min(3, Math.max(0.5, Number(scale) || 1));
    try { localStorage.setItem("eudora.textSize", JSON.stringify(s)); } catch { /* (not kept) */ }
    zoomTo(s);
    // (the other windows: their own zoom from the shared storage's event)
    invoke("zoom_all", { scale: s }).catch(() => {});
    window.announce?.(`Text size ${Math.round(s * 100)} percent`);
    return s;
  };

  /** The text size now, and one step bigger (by 1) or smaller (by -1): View ▸ Text Size. */
  window.textSizeNow = size;
  window.stepTextSize = (by) => window.setTextSize(by > 0 ? STEPS.find((s) => s > size() + 0.001) ?? 3 : [...STEPS].reverse().find((s) => s < size() - 0.001) ?? STEPS[0]);
  /** Pandora's View ▸ Style: Tablet = roomier rows and larger buttons, Desktop = neither. */
  window.setTabletStyle = (on) => {
    try { localStorage.setItem("eudora.roomy", JSON.stringify(on)); localStorage.setItem("eudora.bigButtons", JSON.stringify(on)); } catch { /* (not kept) */ }
    apply();
  };

  document.addEventListener("keydown", (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    const now = size();
    let next = null;
    if (e.key === "=" || e.key === "+") next = STEPS.find((s) => s > now + 0.001) ?? 3;
    else if (e.key === "-" || e.key === "_") next = [...STEPS].reverse().find((s) => s < now - 0.001) ?? STEPS[0];
    else if (e.key === "0") next = 1;
    if (next == null) return;
    e.preventDefault();
    window.setTextSize(next);
  });

  // another window changed it (the storage event), or large buttons were switched
  window.addEventListener("storage", (e) => {
    if (e.key === "eudora.textSize") {
      // (zoom_all zoomed this web view already when it works here)
      if (byCss) zoomTo(size());
      else viewZoom = size();
    }
    if (e.key === "eudora.bigButtons" || e.key === "eudora.roomy") apply();
  });
  apply();
})();
