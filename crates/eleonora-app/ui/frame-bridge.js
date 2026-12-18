// Loaded first by a page that can be shown in a frame inside Eleonora's main window (a message
// maximized there, a message being written there). On the Mac (and iOS), WebKit runs Tauri's
// start-up scripts only in a window's top page, so a frame has no `window.__TAURI__` and no
// `window.ELEONORA_L10N`, and the page stayed blank; Windows' WebView2 gives frames both. A
// frame of Eleonora's own page uses its parent's.
(() => {
  if (window.parent === window) return;
  try {
    if (!window.__TAURI__ && window.parent.__TAURI__) window.__TAURI__ = window.parent.__TAURI__;
    if (!window.ELEONORA_L10N && window.parent.ELEONORA_L10N) window.ELEONORA_L10N = window.parent.ELEONORA_L10N;
  } catch { /* (a parent of another origin: nothing to borrow) */ }
})();
