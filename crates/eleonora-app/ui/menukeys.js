// The menu bar's shortcuts, taken by the page itself. On Windows the web view keeps the keys
// pressed in it, so the menu bar's own shortcuts never came while the message list, a message, or
// a message being written had the keyboard (Ctrl+1 had been taken by the page alone for the same
// reason, 2026-11-27). Every shortcut the menu bar shows now (`menu_keys`: the look's own, made
// again with the menu bar, event "menu-keys") runs its command here. The menu bar's, when it comes
// too, is the same command within half a second, which the window's command runner counts once
// (runMenu in app.js). Not on the Mac, whose menu bar gets its keys before the page.
//
//   watchMenuKeys(run)   run(id) for each menu shortcut pressed in this page
//   menuKeyForwardable(e)   whether a frame showing a message should hand key e on to its page
//                        (a key the message uses itself, Ctrl+C copying, stays there)

(() => {
  const TAURI = window.__TAURI__;
  if (!TAURI) return;
  /** Menu key names that aren't the key's own `e.key`. */
  const NAMES = { Space: " ", Plus: "+", Esc: "Escape" };
  /** Keys text uses itself with Ctrl (select, copy, paste, undo, bold, italic, underline, link,
   *  moving by words): never taken from a field or a message being written, whatever a look's
   *  menu gives them (the Outlook look's Ctrl+U is Mark as Unread). */
  const EDITING = new Set(["A", "B", "C", "I", "K", "U", "V", "X", "Y", "Z", "Backspace", "Delete", "Home", "End", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"]);
  /** Commands that change the selected messages: never from a text field, where the keys are
   *  typed for the field (Ctrl+D in the search box mustn't delete what's selected in the list). */
  const ON_MESSAGES = new Set(["delete", "to-trash", "mark-spam", "mark-not-spam", "transfer", "copy-to", "flag-todo", "status-read", "status-unread"]);

  /** "CmdOrCtrl+Shift+R" → { ctrl, shift, alt, key: "R" }. */
  function parse(id, keys) {
    const parts = keys.split("+");
    let key = parts.pop();
    if (key === "" && keys.endsWith("++")) { parts.pop(); key = "+"; }
    const mods = new Set(parts.map((p) => p.toLowerCase()));
    const ctrl = ["cmdorctrl", "commandorcontrol", "ctrl", "control"].some((m) => mods.has(m));
    return { id, ctrl, shift: mods.has("shift"), alt: mods.has("alt") || mods.has("option"), key: NAMES[key] ?? key };
  }

  function matches(k, e) {
    if (k.ctrl !== e.ctrlKey || k.shift !== e.shiftKey || k.alt !== e.altKey || e.metaKey) return false;
    if (/^[A-Za-z]$/.test(k.key)) {
      // (the letter typed, as the menu's own shortcut takes it; a keyboard writing another alphabet
      // gives no Latin letter: then the key's place)
      const typed = e.key.length === 1 && /[A-Za-z]/.test(e.key) ? e.key : e.code.replace(/^Key/, "");
      return typed.toUpperCase() === k.key.toUpperCase();
    }
    if (/^[0-9]$/.test(k.key)) return e.code === `Digit${k.key}` || e.code === `Numpad${k.key}`;
    return e.key === k.key;
  }

  function editable(target) {
    const t = target instanceof Element ? target : null;
    return !!t && (t.isContentEditable || t.tagName === "TEXTAREA" || t.tagName === "SELECT" ||
      (t.tagName === "INPUT" && !["checkbox", "radio", "button", "submit", "range", "color", "file"].includes(t.type)));
  }

  window.menuKeyForwardable = (e) => (e.ctrlKey || e.altKey || /^F\d+$/.test(e.key)) && !e.metaKey &&
    !(e.ctrlKey && !e.altKey && EDITING.has(e.key.length === 1 ? e.key.toUpperCase() : e.key));

  window.watchMenuKeys = (run) => {
    let keys = [];
    const load = () => TAURI.core.invoke("menu_keys").then((all) => { keys = all.map(([id, k]) => parse(id, k)); }).catch(() => { keys = []; });
    TAURI.core.invoke("platform").then((os) => {
      if (os === "macos") return;
      load();
      TAURI.event.listen("menu-keys", load).catch(() => {});
      document.addEventListener("keydown", (e) => {
        if (e.defaultPrevented || e.repeat || e.isComposing || !keys.length) return;
        const k = keys.find((k) => matches(k, e));
        if (!k) return;
        if (editable(e.target)) {
          // (a field keeps its own keys, plain ones too; F-keys and the rest still work there)
          if (!k.ctrl && !k.alt && !/^F\d+$/.test(k.key)) return;
          if (k.ctrl && !k.alt && EDITING.has(k.key.length === 1 ? k.key.toUpperCase() : k.key)) return;
          if (ON_MESSAGES.has(k.id)) return;
        }
        e.preventDefault();
        run(k.id);
      });
    }).catch(() => {});
  };
})();
