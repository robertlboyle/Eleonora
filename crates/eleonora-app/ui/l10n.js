// The window's language and this computer's way of writing dates.
//
// Eleonora puts `window.ELEONORA_L10N` into every page before its scripts run (src/i18n.rs):
// { code, strings: { English text: translation }, style: { locale, short_date, time, hour12, am, pm } }.
// This file, loaded first by every page:
//   - tx(english, {name: value}) = the text in the chosen language ({name} filled in); English
//     when the language file has no entry for it.
//   - the page's own text is translated as it appears (a MutationObserver: text nodes and their
//     title, placeholder, and aria-label), except mail itself (the message list, the message, what
//     is being written: SKIP);
//   - dateFormat(options) = Intl.DateTimeFormat in the computer's regional format and clock
//     (a numeric date and a time alone follow the computer's own patterns exactly, as Windows'
//     Settings ▸ Time & language set them); whenText(d) / dateText(d) / timeText(d) for the
//     common cases; numberFormat(options) and listFormat() in the right language.
// Every date shown in the window goes through these: never Intl.DateTimeFormat("en-US") or a bare
// toLocaleString().
"use strict";

const L10N = { code: "en", strings: new Map(), style: null, locale: undefined, on: false, given: Boolean(window.ELEONORA_L10N) };

/// Puts a language table and date style in effect ({code, strings, style}, as Eleonora gives them):
/// at start from what Eleonora put in the page, else (or after Settings changed the language) from
/// the l10n_data command; the page's text is translated again at once.
function l10nApply(data) {
  if (!data) return;
  L10N.code = data.code || "en";
  L10N.strings = new Map(Object.entries(data.strings || {}));
  L10N.style = data.style || L10N.style;
  L10N.locale = (L10N.style && L10N.style.locale) || undefined;
  L10N.on = L10N.strings.size > 0;
  if (typeof l10nFormats !== "undefined") l10nFormats.clear();
  document.documentElement.lang = L10N.code;
  // (watching starts with the first language other than English; once started, every change of
  // language, English included, translates the page again)
  if ((L10N.on || l10nWalk) && typeof l10nWatch === "function") l10nWatch();
}
// (applied at the end of this file, once `l10nFormats` and `l10nWalk` exist: called here, it
// threw on them, the rest of this file and every script after it stopped, and the main window
// came up empty)

/// `english` in the chosen language, its {placeholders} filled in from `values`.
function tx(english, values) {
  let s = L10N.strings.get(english);
  if (s === undefined) s = english;
  if (values) s = s.replace(/\{(\w+)\}/g, (m, k) => (k in values ? String(values[k]) : m));
  return s;
}

// ---- dates and times ----

const L10N_WEEKDAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const L10N_MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// `d` written with a pattern in Windows' letters (as locale.rs: d dd ddd dddd, M MM MMM MMMM,
/// yy yyyy, h hh H HH, mm, ss, tt; 'text' as it is).
function patternText(d, pattern) {
  const pad = (n) => String(n).padStart(2, "0");
  const st = L10N.style || {};
  let out = "";
  for (let i = 0; i < pattern.length; ) {
    const c = pattern[i];
    if (c === "'") {
      const end = pattern.indexOf("'", i + 1);
      out += pattern.slice(i + 1, end < 0 ? pattern.length : end);
      i = end < 0 ? pattern.length : end + 1;
      continue;
    }
    let n = 1;
    while (pattern[i + n] === c) n++;
    const h = d.getHours();
    const h12 = h % 12 || 12;
    const name = (list, idx, short) => {
      if (!short) return dateFormat({ [list === L10N_WEEKDAYS ? "weekday" : "month"]: "long" }).format(d);
      return dateFormat({ [list === L10N_WEEKDAYS ? "weekday" : "month"]: "short" }).format(d);
    };
    switch (c) {
      case "d": out += n === 1 ? d.getDate() : n === 2 ? pad(d.getDate()) : name(L10N_WEEKDAYS, d.getDay(), n === 3); break;
      case "M": out += n === 1 ? d.getMonth() + 1 : n === 2 ? pad(d.getMonth() + 1) : name(L10N_MONTHS, d.getMonth(), n === 3); break;
      case "y": out += n <= 2 ? pad(d.getFullYear() % 100) : d.getFullYear(); break;
      case "g": break;
      case "h": out += n === 1 ? h12 : pad(h12); break;
      case "H": out += n === 1 ? h : pad(h); break;
      case "m": out += n === 1 ? d.getMinutes() : pad(d.getMinutes()); break;
      case "s": out += n === 1 ? d.getSeconds() : pad(d.getSeconds()); break;
      case "t": {
        const mark = h >= 12 ? st.pm || tx("PM") : st.am || tx("AM");
        out += n === 1 ? mark.slice(0, 1) : mark;
        break;
      }
      default: out += c.repeat(n);
    }
    i += n;
  }
  return out.trim();
}

const l10nFormats = new Map();

/// An Intl.DateTimeFormat in this computer's regional format and clock (cached by its options).
/// A numeric date alone and an hour-and-minute time alone use the computer's own patterns.
function dateFormat(options = {}) {
  const key = JSON.stringify(options);
  let f = l10nFormats.get(key);
  if (f) return f;
  const st = L10N.style;
  const keys = Object.keys(options).filter((k) => k !== "timeZone");
  const numericDate = st && keys.length > 0 && keys.every((k) => ["year", "month", "day"].includes(k) && ["numeric", "2-digit"].includes(options[k])) && keys.length === 3;
  const clock = st && keys.length > 0 && keys.every((k) => ["hour", "minute"].includes(k)) && options.minute;
  if (numericDate && !options.timeZone) {
    f = { format: (d) => patternText(new Date(d), st.short_date), formatToParts: null };
  } else if (clock && !options.timeZone) {
    f = { format: (d) => patternText(new Date(d), st.time), formatToParts: null };
  } else {
    const o = { ...options };
    if (st && (o.hour || o.timeStyle)) {
      delete o.hour12;
      o.hourCycle = st.hour12 ? "h12" : "h23";
    }
    try {
      f = new Intl.DateTimeFormat(L10N.locale, o);
    } catch {
      f = new Intl.DateTimeFormat(undefined, options);
    }
  }
  l10nFormats.set(key, f);
  return f;
}

/// A date and time as this computer writes them ("11/30/2026 3:05 PM", "30.11.2026 15:05").
/// `d`: a Date or milliseconds; `options` as Intl's when wanted.
function whenText(d, options) {
  const date = d instanceof Date ? d : new Date(d);
  if (options) return dateFormat(options).format(date);
  const st = L10N.style;
  if (st) return `${patternText(date, st.short_date)} ${patternText(date, st.time)}`;
  return date.toLocaleString();
}

/// The short date alone ("11/30/2026", "30.11.2026"), or with `options`.
function dateText(d, options) {
  const date = d instanceof Date ? d : new Date(d);
  if (options) return dateFormat(options).format(date);
  return L10N.style ? patternText(date, L10N.style.short_date) : date.toLocaleDateString();
}

/// The time alone ("3:05 PM", "15:05").
function timeText(d) {
  const date = d instanceof Date ? d : new Date(d);
  return L10N.style ? patternText(date, L10N.style.time) : date.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}

/// Numbers grouped as this computer does ("1,234" / "1.234" / "1 234").
function numberFormat(options) {
  try {
    return new Intl.NumberFormat(L10N.locale, options);
  } catch {
    return new Intl.NumberFormat(undefined, options);
  }
}

/// "a, b, and c" in the window's language.
function listFormat(options) {
  try {
    return new Intl.ListFormat(L10N.code, options);
  } catch {
    return new Intl.ListFormat("en", options);
  }
}

// ---- the page's own text ----

let l10nWalk = null;
/// Translates the page's text from now on, as it appears (started once, when a language is in use).
function l10nWatch() {
  if (l10nWalk) {
    if (document.body) l10nWalk(document.body);
    return;
  }
  // mail and what's being written: never translated
  const SKIP = "#list-space, #m-body, #m-subject, #m-from, #m-to, #m-cc, #m-id, #m-folders, #m-copies, #m-attachments, [contenteditable], [data-no-tr], script, style, textarea, pre, code, iframe";
  const ATTRS = ["title", "placeholder", "aria-label"];
  // each piece of text and attribute remembers the English it was made from, so another language
  // (or English again) is always translated from the English, never from the last language
  const orig = new WeakMap();
  const origAttrs = new WeakMap();
  const translated = (english, shown) => {
    const key = english.trim();
    // (a lone letter is a toolbar's B / I / U or a piece of a word: never translated)
    if (key.length < 2 || key.length > 400) return null;
    const t = L10N.strings.get(key);
    const to = t === undefined ? key : t;
    const lead = english.match(/^\s*/)[0];
    const tail = english.match(/\s*$/)[0];
    const now = lead + to + tail;
    return now === shown ? null : now;
  };
  const textNode = (n) => {
    const v = n.data;
    const rec = orig.get(n);
    // (text the page itself changed since: that's the English now)
    const english = rec && rec.shown === v ? rec.en : v;
    const now = translated(english, v);
    if (now === null) return;
    orig.set(n, { en: english, shown: now });
    n.data = now;
  };
  const attrs = (e) => {
    let recs = origAttrs.get(e);
    for (const a of ATTRS) {
      const v = e.getAttribute(a);
      if (!v) continue;
      const rec = recs && recs[a];
      const english = rec && rec.shown === v ? rec.en : v;
      const now = translated(english, v);
      if (now === null) continue;
      if (!recs) origAttrs.set(e, (recs = {}));
      recs[a] = { en: english, shown: now };
      e.setAttribute(a, now);
    }
  };
  const skipped = (e) => e.closest && e.closest(SKIP);
  const walk = (root) => {
    if (root.nodeType === 3) {
      if (root.parentElement && !skipped(root.parentElement)) textNode(root);
      return;
    }
    if (root.nodeType !== 1 || skipped(root)) return;
    attrs(root);
    const w = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, {
      acceptNode: (n) => (n.nodeType === 1 && n.matches(SKIP) ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
    });
    for (let n = w.nextNode(); n; n = w.nextNode()) {
      if (n.nodeType === 3) textNode(n);
      else attrs(n);
    }
  };
  new MutationObserver((records) => {
    for (const r of records) {
      if (r.type === "childList") r.addedNodes.forEach(walk);
      else if (r.type === "characterData") walk(r.target);
      else if (r.type === "attributes" && !skipped(r.target)) attrs(r.target);
    }
  }).observe(document.documentElement, { childList: true, subtree: true, characterData: true, attributes: true, attributeFilter: ATTRS });
  l10nWalk = walk;
  document.addEventListener("DOMContentLoaded", () => walk(document.body));
  if (document.body) walk(document.body);
}
l10nApply(window.ELEONORA_L10N);
// (no table given as the page started: Eleonora is asked for it, so a window is never left in
// English when a language is chosen)
if (!L10N.given && window.__TAURI__) {
  window.__TAURI__.core.invoke("l10n_data").then(l10nApply).catch(() => {});
}
// a language, clock, or date format chosen in Settings: every page takes it at once, this one
// included (the dates already shown change when they're shown again)
window.__TAURI__?.event?.listen("l10n-changed", () => {
  window.__TAURI__.core.invoke("l10n_data").then(l10nApply).catch(() => {});
}).catch(() => {});
