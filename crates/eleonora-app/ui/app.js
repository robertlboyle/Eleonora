// Eleonora's front end: the sidebar (All Mail, then Accounts with their folders, or Labels),
// the message list (virtual: only the rows on screen exist), and the message. Everything comes
// from the Rust commands in src/lib.rs. Every look and both ways of organizing work on the
// same library, whatever the accounts are (Microsoft 365, Gmail, IMAP, POP3, old archives).
"use strict";

const invoke = window.__TAURI__.core.invoke;
const PAGE = 200;           // rows asked for at a time
const SEARCH_LIMIT = 2000;  // search results listed (the total is always shown)
const LABELS_SHOWN = 3;     // labels shown on a message before "+N"
const $ = (id) => document.getElementById(id);

// ------------------------------------------------------------------ small helpers

/**
 * The window's choices. Those that travel to the user's other computers (the look, how mail is
 * organized, columns, hiding sent mail: `syncedChoice`) are also kept in the library as
 * settings "ui:<name>", which settings sync carries; window sizes, open folders and the last
 * folder shown stay on this computer.
 */
const store = {
  get(key, fallback) {
    try { const v = localStorage.getItem("eudora." + key); return v === null ? fallback : JSON.parse(v); } catch { return fallback; }
  },
  set(key, value) {
    try { localStorage.setItem("eudora." + key, JSON.stringify(value)); } catch { /* private window: not remembered */ }
    if (syncedChoice(key)) window.__TAURI__?.core.invoke("set_setting", { key: "ui:" + key, value: JSON.stringify(value) }).catch(() => {});
  },
};

function syncedChoice(key) {
  return ["skin", "organize", "hideSent"].includes(key) || key.startsWith("columns:") || key.startsWith("toolbar:");
}

/**
 * Takes in choices made on the user's other computers (settings sync brings them into the
 * library), and puts this computer's into the library the first time. Returns whether any
 * changed here.
 */
async function pullChoices() {
  let changed = false;
  try {
    const kept = new Map((await invoke("settings_with_prefix", { prefix: "ui:" })).map(([k, value]) => [k.slice(3), value]));
    for (const [key, value] of kept) {
      if (localStorage.getItem("eudora." + key) !== value) {
        localStorage.setItem("eudora." + key, value);
        changed = true;
      }
    }
    for (let i = 0; i < localStorage.length; i++) {
      const key = localStorage.key(i).replace(/^eudora\./, "");
      if (syncedChoice(key) && !kept.has(key)) invoke("set_setting", { key: "ui:" + key, value: localStorage.getItem("eudora." + key) }).catch(() => {});
    }
  } catch { /* the library isn't open: this computer's choices stand */ }
  return changed;
}

/** After choices arrive from another computer: the look, the organization, the columns. */
function applyChoices() {
  state.skin = store.get("skin", state.skin);
  state.organize = store.get("organize", state.organize);
  state.hideSent = store.get("hideSent", true) !== false;
  applySkin();
  renderSidebar();
}

function iconUrl(name) {
  return `icons/${window.ICON_SET || "free"}/${name}.svg`;
}

/** An icon element (Font Awesome, colored by the text color). */
function icon(name) {
  const span = document.createElement("span");
  span.className = "icon";
  span.setAttribute("aria-hidden", "true"); // (a picture: the button's words name it)
  span.style.setProperty("--icon", `url("${iconUrl(name)}")`);
  return span;
}

function fillIcons(root = document) {
  for (const el of root.querySelectorAll("[data-icon]")) {
    el.classList.add("icon");
    el.setAttribute("aria-hidden", "true");
    el.style.setProperty("--icon", `url("${iconUrl(el.dataset.icon)}")`);
  }
}

/** Names for a screen reader where the page has only pictures: a dialog takes its heading as its
 *  name; a button showing only an icon or a symbol takes the first part of its tooltip ("Settings"
 *  of "Settings: look, folders…"). Run at start and on whatever is added later. */
function nameThings(root = document) {
  const each = (sel, fn) => {
    if (root.matches?.(sel)) fn(root);
    for (const e of root.querySelectorAll?.(sel) || []) fn(e);
  };
  each("dialog:not([aria-label]):not([aria-labelledby])", (d) => {
    const h = d.querySelector("h1, h2, h3, legend, .p-title");
    if (!h) return;
    if (!h.id) h.id = `dlg-title-${++nameThings.n}`;
    d.setAttribute("aria-labelledby", h.id);
  });
  // table headings (Activity, the speed statistics, a job's details): what each heads
  each("th:not([scope])", (th) => th.setAttribute("scope", th.parentElement?.parentElement?.tagName === "TBODY" && th.cellIndex === 0 && th.parentElement.cells.length > 1 && th.parentElement.cells[1].tagName === "TD" ? "row" : "col"));
  each("button:not([aria-label]), [role=button]:not([aria-label])", (b) => {
    if (/[\p{L}\p{N}]{2}/u.test(b.textContent || "")) return; // (it has words of its own)
    const tip = (b.title || "").split(/:\s| \(|\.\s/)[0].trim();
    if (tip) b.setAttribute("aria-label", tip);
  });
}
nameThings.n = 0;
new MutationObserver((changes) => {
  for (const c of changes) for (const n of c.addedNodes) if (n.nodeType === 1) nameThings(n);
}).observe(document.documentElement, { childList: true, subtree: true });

function el(tag, className, text) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text !== undefined) e.textContent = text;
  return e;
}

const number = numberFormat();
const dayFormat = dateFormat({ month: "numeric", day: "numeric", year: "numeric" });
const monthDayFormat = dateFormat({ month: "short", day: "numeric" });
const timeFormat = dateFormat({ hour: "numeric", minute: "2-digit" });
const weekdayFormat = dateFormat({ weekday: "short" });
const fullFormat = dateFormat({ weekday: "short", month: "short", day: "numeric", year: "numeric", hour: "numeric", minute: "2-digit", timeZoneName: "short" });

function shortDate(seconds) {
  if (!seconds) return "";
  const d = new Date(seconds * 1000);
  const today = new Date();
  const s = skin();
  // today's mail says so, beside its time; the Eleonora look puts the time first, as it does for
  // other days
  if (d.toDateString() === today.toDateString()) {
    return (s.css || state.skin) === "eudora" && !s.stacked && !s.line ? `${timeFormat.format(d)} Today` : `Today ${timeFormat.format(d)}`;
  }
  if (s.stacked) {
    // Lookout (as Outlook): the weekday within the last week, else the date
    const days = (today - d) / 86_400_000;
    if (days >= 0 && days < 6) return `${weekdayFormat.format(d)} ${timeFormat.format(d)}`;
    return dayFormat.format(d);
  }
  if (s.line) return d.getFullYear() === today.getFullYear() ? monthDayFormat.format(d) : dayFormat.format(d);
  return (skin().css || state.skin) === "eudora" ? `${timeFormat.format(d)} ${dayFormat.format(d)}` : dayFormat.format(d);
}

function kilobytes(bytes) {
  return number.format(Math.max(1, Math.round(bytes / 1024)));
}

// The periods the slider for "Mail kept on this computer" stops at (Settings ▸ Data Files and the
// Welcome window): days, and how they're said; null = everything
const KEEP_STEPS = [
  [30, "1 month"], [61, "2 months"], [91, "3 months"], [183, "6 months"], [365, "1 year"], [730, "2 years"],
  [1096, "3 years"], [1826, "5 years"], [3652, "10 years"], [7305, "20 years"], [null, "Everything"],
];

function sizeText(bytes) {
  if (bytes < 1024) return `${bytes} bytes`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/** One person for an address field: "Name <address>", the name in quotes when it has a comma or
 *  another character that would split it (Outlook's "Whitford, Dana"). */
function addressEntry(name, address) {
  const n = String(name || "").trim();
  if (!n || !address || n.toLowerCase() === String(address).toLowerCase()) return address || n;
  return /[,;<>"@()[\]:]/.test(n) ? `"${n.replace(/"/g, "'")}" <${address}>` : `${n} <${address}>`;
}

function personText(p) {
  if (p.name && p.address) return `${p.name} <${p.address}>`;
  return p.name || p.address;
}

function escapeHtml(text) {
  return text.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
}

function status(left, right) {
  if (left !== undefined) {
    $("status-left").textContent = left;
    announce(left);
  }
  if (right !== undefined) $("status-right").textContent = right;
}

function showError(what, err) {
  status(`${what}: ${err}`);
  announce(`${what}: ${err}`, true);
  console.error(what, err);
}

/** Says something to a screen reader:
 *  the status bar's news politely, an error at once. The same words twice in a row are said once;
 *  a burst (progress) is said at most every 1.5 s, the latest words winning. */
const spoken = { last: "", at: 0, timer: 0 };
function announce(text, urgent = false) {
  text = String(text ?? "").trim();
  if (!text) return;
  const say = () => {
    const box = $(urgent ? "sr-alert" : "sr-polite");
    if (!box) return;
    // (cleared first, so the same region read again counts as new)
    box.textContent = "";
    requestAnimationFrame(() => { box.textContent = text; });
    spoken.last = text;
    spoken.at = Date.now();
  };
  if (urgent) { say(); return; }
  if (text === spoken.last) return;
  clearTimeout(spoken.timer);
  const wait = Math.max(0, 1500 - (Date.now() - spoken.at));
  if (wait === 0) say(); else spoken.timer = setTimeout(say, wait);
}
window.announce = announce;

// ------------------------------------------------------------------ state

/** This page showing one message only (`index.html?message=ID`): a message maximized into a
 *  window inside Eleonora (`&frame=…`) or popped out into a window of its own. */
const READER = Number(new URLSearchParams(location.search).get("message")) || null;
const READER_FRAME = new URLSearchParams(location.search).get("frame");

/** The Mailboxes tree's Out: the mail sent, with what waits to be sent above it. */
const OUT_KEY = "#mbx/Out";
const state = {
  skin: store.get("skin", "eudora"),
  /** "folders": All Mail, then Accounts and their folder trees; "labels": All Mail and one
   * flat list of labels (a label = a folder name, across every account). */
  organize: store.get("organize", "folders"),
  folders: [],
  accounts: { accounts: [], total: 0 },
  /** The list shown: { kind: "all" | "folder" | "label" | "search", key, folders: [ids],
   * title, total, rows: Map(index → row), pending: Set(page), stale } */
  list: null,
  /** What each sidebar item opens (key → view), rebuilt with the sidebar. */
  views: new Map(),
  selected: -1,
  messageId: null,
  view: "message",
  open: new Set(store.get("openFolders", ["#accounts"])),
};

// ------------------------------------------------------------------ looks

/** The looks. Every one shows the same views and runs the same commands; they differ in
 * arrangement and feel.
 * `columns`: [key, title, width (CSS grid track)] for a column list;
 * `stacked`: lines per message for the Lookout styles (sender + date, subject, preview);
 * `line`: one line per message (sender, subject - preview, date), as Gmail and Yahoo;
 * `reading`: where the message shows: "bottom", "right", or "replace" (in place of the list,
 * with a way back). */
const SKINS = {
  // the Eleonora look (eleonora.css): fewer columns, uncluttered; Size, Priority, and the
  // rest are a right-click on the headings away
  eudora: {
    sidebar: "Mailboxes",
    reading: "bottom",
    columns: [
      ["status", "", "26px"],
      ["attach", "", "24px"],
      ["who", "Who", "minmax(140px, 24%)"],
      ["subject", "Subject", "1fr"],
      ["date", "Date", "150px"],
    ],
  },
  thunderbird: {
    sidebar: "Folders",
    reading: "bottom",
    columns: [
      ["attach", "", "24px"],
      ["subject", "Subject", "1fr"],
      ["who", "Correspondents", "minmax(140px, 26%)"],
      ["date", "Date", "110px"],
    ],
  },
  "lookout-classic": { sidebar: "Folders", reading: "right", stacked: 2 },
  "lookout-new": { sidebar: "Folders", reading: "right", stacked: 3 },
  gmail: { sidebar: "Mail", reading: "replace", line: true },
  yahoo: { sidebar: "Folders", reading: "replace", line: true },
  // the Mac's Mail: mailboxes, the message list with two
  // lines of each message, the message beside it
  "mac-mail": { sidebar: "Mailboxes", reading: "right", stacked: 3 },
};

// Classic Eudora: the
// Eleonora look in Classic mode (classic Eudora 7.1's menus, shortcuts and icons); every other look
// is Modern. Its stylesheet is the Eleonora one ("css"); body.classic switches the classic parts in.
SKINS["eudora-classic"] = {
  ...SKINS.eudora,
  css: "eudora",
  classic: true,
  // classic Eudora's mailbox window: Status, Priority, Attachment, Who, Date, K, Subject
  columns: [
    ["status", "•", "22px"],
    ["priority", "!", "28px"],
    ["attach", "", "22px"],
    ["label", "Label", "minmax(80px, 12%)"],
    ["who", "Who", "minmax(120px, 22%)"],
    ["date", "Date", "150px"],
    ["size", "K", "52px"],
    ["subject", "Subject", "1fr"],
  ],
};
// Classic Eudora's columns kept before the Label column came: it goes in once, after the paperclip
(() => {
  const own = store.get("columns:eudora-classic", null);
  if (Array.isArray(own) && own.length && !own.some(([k]) => k === "label") && !store.get("classicLabelColumn", false)) {
    const at = own.findIndex(([k]) => k === "attach");
    own.splice(at >= 0 ? at + 1 : Math.max(0, own.findIndex(([k]) => k === "subject")), 0, ["label", "minmax(80px, 12%)"]);
    store.set("columns:eudora-classic", own);
  }
  store.set("classicLabelColumn", true);
})();

// Pandora-style (Pandora is another program carrying on from classic Eudora): Classic Eudora's menus, shortcuts and icons (Pandora's own grew from them), in
// Pandora's Windows colors (pandora.css, "extra"), window tabs on, and one set of mailboxes for
// every account, as Pandora has
SKINS.pandora = { ...SKINS["eudora-classic"], extra: "pandora" };

/** Classic Eudora, or a look built on it (Pandora-style). */
function classicLook(k = state.skin) {
  return k === "eudora-classic" || k === "pandora";
}

function skin() {
  return SKINS[state.skin] || SKINS.eudora;
}

// ------------------------------------------------------------------ columns

/** Every column a list can show. `text(row)` for plain columns; header columns ("h:Name")
 * show a header's value, read for the rows on screen. */
const COLUMN_CATALOG = {
  // a check box on each message, and one in the heading for all of them: shown by itself in
  // search results, and in any list once added from the column menu
  check: { title: "Check boxes (choose messages; the one in the heading chooses all or none)", head: "", width: "30px" },
  attach: { title: "Attachment (paperclip)", head: "", width: "22px" },
  status: { title: "Status (• unread, R replied, F forwarded, D redirected)", head: "•", width: "22px", text: (r) => (r.flags & UNREAD ? "•" : r.flags & REDIRECTED ? "D" : r.flags & FORWARDED ? "F" : r.flags & REPLIED ? "R" : "") },
  priority: { title: "Priority set by hand", head: "!", width: "28px", text: (r) => ["", "!!", "!", "", "↓", "↓↓"][priorityOf(r.flags)] || "" },
  who: { title: "Who", width: "minmax(120px, 22%)", text: (r) => whoOf(r) },
  from: { title: "From", width: "minmax(120px, 22%)", text: (r) => r.from },
  to: { title: "To", width: "minmax(120px, 18%)", text: (r) => r.to },
  cc: { title: "Cc", width: "minmax(100px, 14%)", text: (r) => r.cc },
  date: { title: "Date", width: "150px", text: (r) => shortDate(r.date) },
  added: { title: "Added to Eleonora", width: "150px", text: (r) => shortDate(r.added) },
  size: { title: "Size (K)", head: "K", width: "52px", text: (r) => kilobytes(r.size) },
  attachments: { title: "Number of attachments", head: "Att.", width: "44px", text: (r) => (r.attachments ? String(r.attachments) : "") },
  // classic Eudora's Label column: the message's labels in their colors
  label: { title: "Label", width: "minmax(80px, 12%)", text: (r) => (r.categories || []).join(", ") },
  subject: { title: "Subject", width: "1fr" },
  preview: { title: "Preview (first words)", width: "minmax(120px, 30%)", text: (r) => r.snippet },
  folders: { title: "Folders", width: "minmax(100px, 16%)", text: (r) => [...new Set((r.labels || []).map((l) => l[1]))].join(", ") },
  // where each message is: its account and folder path (shown by itself in search results)
  mailbox: { title: "Mailbox (account and folder)", head: "Mailbox", width: "minmax(140px, 20%)", text: (r) => mailboxOf(r) },
  account: { title: "Account", width: "minmax(100px, 14%)", text: (r) => [...new Set((r.labels || []).map((l) => state.folders.find((f) => f.id === l[0])?.account).filter(Boolean))].join(", ") },
  list: { title: "Mailing list", width: "minmax(100px, 14%)", text: (r) => r.list_id || "" },
  msgid: { title: "Message-ID", width: "minmax(120px, 18%)", text: (r) => r.message_id },
};

/** The columns kept for this look: [key, width], the user's own if they changed them. */
function ownColumns() {
  const own = store.get(`columns:${state.skin}`, null);
  if (Array.isArray(own) && own.length) return own;
  return (skin().columns || []).map(([key, , width]) => [key, width]);
}

/** Whether the list shown gets the check boxes by itself (search results without them). */
function autoCheck() {
  return state.list?.kind === "search" && !ownColumns().some(([k]) => k === "check");
}

/** Whether the list shown gets the Mailbox column by itself (search results without the
 *  Folders column). */
function autoFolders() {
  return state.list?.kind === "search" && !ownColumns().some(([k]) => k === "mailbox" || k === "folders");
}

/** A message's mailboxes: "account › folder" for each place it's in (the account left out
 *  when the library has only one), the Online Archive's folders shown as the mailbox's own. */
function mailboxOf(r) {
  const accounts = new Set(state.folders.map((f) => f.account_id));
  const places = (r.labels || []).map(([id, name]) => {
    const f = state.folders.find((x) => x.id === id);
    if (!f) return name;
    const path = shownPath(f.path) || f.path;
    return accounts.size > 1 && f.account ? `${f.account} › ${path}` : path;
  });
  return [...new Set(places)].join(", ");
}

/** The columns shown: the look's, with the check boxes first and the mailbox (before the date)
 *  in search results. */
function listColumns() {
  let columns = ownColumns();
  if (autoFolders()) {
    const at = columns.findIndex(([k]) => k === "date");
    const mailbox = ["mailbox", COLUMN_CATALOG.mailbox.width];
    columns = at < 0 ? [...columns, mailbox] : [...columns.slice(0, at), mailbox, ...columns.slice(at)];
  }
  return autoCheck() ? [["check", COLUMN_CATALOG.check.width], ...columns] : columns;
}

function saveColumns(columns) {
  // (check boxes the search results showed by themselves aren't kept for every list)
  if (autoCheck()) columns = columns.filter(([k]) => k !== "check");
  if (autoFolders()) columns = columns.filter(([k]) => k !== "mailbox");
  store.set(`columns:${state.skin}`, columns);
  headerCache.clear();
  applySkin();
  sendListMenus();
}

function columnTitle(key) {
  if (key.startsWith("h:")) return key.slice(2);
  const own = (skin().columns || []).find(([k]) => k === key);
  return own ? own[1] : (COLUMN_CATALOG[key]?.head ?? COLUMN_CATALOG[key]?.title ?? key);
}

// header columns' values, read for the rows on screen: id → Map(name → value)
const headerCache = new Map();
let headerWanted = new Set();
let headerTimer = null;

function headerNames() {
  return listColumns().filter(([k]) => k.startsWith("h:")).map(([k]) => k.slice(2));
}

function wantHeaders(id) {
  headerWanted.add(id);
  clearTimeout(headerTimer);
  headerTimer = setTimeout(async () => {
    const ids = [...headerWanted];
    headerWanted = new Set();
    const names = headerNames();
    if (!ids.length || !names.length) return;
    try {
      const values = await invoke("header_values", { ids, names });
      ids.forEach((id, i) => headerCache.set(id, new Map(names.map((n, j) => [n, values[i][j]]))));
      clearRows();
      renderList();
    } catch (err) {
      console.warn("header values", err);
    }
  }, 60);
}

const colMenu = $("col-menu");

/** The column menu (right-click on the column headings, or Mailbox ▸ Columns…). */
function showColumnMenu(x, y, clicked) {
  if (!skin().columns) {
    status("Columns are for the Eleonora and Thunderbird-style looks (this look shows each message its own way).");
    return;
  }
  const columns = listColumns();
  const shown = new Set(columns.map(([k]) => k));
  const button = (text, action, checked) => {
    const b = el("button", checked === undefined ? "" : checked ? "checked" : "unchecked", text);
    b.addEventListener("click", () => { colMenu.hidden = true; action(); });
    return b;
  };
  const items = [el("div", "menu-title", "Columns")];
  for (const [key, c] of Object.entries(COLUMN_CATALOG)) {
    items.push(button(c.title, () => {
      if (shown.has(key)) saveColumns(columns.filter(([k]) => k !== key));
      else saveColumns([...columns, [key, c.width]]);
    }, shown.has(key)));
  }
  const headers = columns.filter(([k]) => k.startsWith("h:"));
  if (headers.length) items.push(el("div", "menu-title", "Header columns"));
  for (const [key] of headers) items.push(button(key.slice(2), () => saveColumns(columns.filter(([k]) => k !== key)), true));
  items.push(el("hr"));
  items.push(button("Add a header column…", () => { $("col-header-name").value = ""; $("col-header-box").showModal(); }));
  if (clicked) {
    const i = columns.findIndex(([k]) => k === clicked);
    if (i > 0) items.push(button(`Move “${columnTitle(clicked) || "Attachment"}” left`, () => { const c = [...columns]; [c[i - 1], c[i]] = [c[i], c[i - 1]]; saveColumns(c); }));
    if (i >= 0 && i < columns.length - 1) items.push(button(`Move “${columnTitle(clicked) || "Attachment"}” right`, () => { const c = [...columns]; [c[i + 1], c[i]] = [c[i], c[i + 1]]; saveColumns(c); }));
    // sizes without dragging (WCAG 2.5.7)
    if (i >= 0) {
      const name = columnTitle(clicked) || "Attachment";
      items.push(button(`Make “${name}” wider`, () => announce(`${name}: ${sizeColumn(clicked, 40)} pixels wide`)));
      items.push(button(`Make “${name}” narrower`, () => announce(`${name}: ${sizeColumn(clicked, -40)} pixels wide`)));
      items.push(button(`“${name}” at its usual width`, () => sizeColumn(clicked, null)));
    }
  }
  items.push(button(`Reset to the ${$("skin").selectedOptions[0]?.textContent || "look"}'s columns`, () => { store.set(`columns:${state.skin}`, null); headerCache.clear(); applySkin(); }));
  colMenu.replaceChildren(...items);
  colMenu.hidden = false;
  colMenu.style.left = `${Math.min(x, innerWidth - colMenu.offsetWidth - 8)}px`;
  colMenu.style.top = `${Math.min(y, innerHeight - colMenu.offsetHeight - 8)}px`;
}

$("list-head").addEventListener("contextmenu", (e) => {
  e.preventDefault();
  showColumnMenu(e.clientX, e.clientY, e.target.closest(".cell")?.dataset.key);
});
document.addEventListener("click", (e) => { if (!colMenu.contains(e.target)) colMenu.hidden = true; });
document.addEventListener("keydown", (e) => { if (e.key === "Escape") colMenu.hidden = true; });

function addHeaderColumn() {
  const name = $("col-header-name").value.trim().replace(/:$/, "");
  if (!/^[A-Za-z0-9_-]+$/.test(name)) { $("col-header-name").focus(); return; }
  $("col-header-box").close();
  const columns = listColumns();
  if (!columns.some(([k]) => k.toLowerCase() === `h:${name}`.toLowerCase())) saveColumns([...columns, [`h:${name}`, "minmax(100px, 16%)"]]);
}
$("col-header-add").addEventListener("click", addHeaderColumn);
$("col-header-name").addEventListener("keydown", (e) => { if (e.key === "Enter") addHeaderColumn(); });
$("col-header-cancel").addEventListener("click", () => $("col-header-box").close());

/** The heading the keyboard is on (kept across redraws). */
const headingAt = { key: null };

/** A column's width in pixels as drawn now. */
function columnWidthNow(key) {
  return Math.round($("list-head").querySelector(`.cell[data-key="${CSS.escape(key)}"]`)?.getBoundingClientRect().width || 80);
}

/** Moves a column one place left (-1) or right (1). */
function moveColumn(key, by) {
  const columns = listColumns();
  const i = columns.findIndex(([k]) => k === key);
  const j = i + by;
  if (i < 0 || j < 0 || j >= columns.length) return false;
  [columns[i], columns[j]] = [columns[j], columns[i]];
  saveColumns(columns);
  return true;
}

/** Makes a column wider or narrower by `by` pixels (null: back to the look's own width). */
function sizeColumn(key, by) {
  const usual = (skin().columns || []).find(([k]) => k === key)?.[2] || COLUMN_CATALOG[key]?.width || "minmax(100px, 16%)";
  const width = by === null ? null : Math.max(24, Math.min(1200, columnWidthNow(key) + by));
  saveColumns(listColumns().map(([k, w]) => [k, k === key ? (width === null ? usual : `${width}px`) : w]));
  return width;
}

// the headings by keyboard
$("list-head").addEventListener("keydown", (e) => {
  const cell = e.target.closest?.(".cell[data-key]");
  if (!cell) return;
  const key = cell.dataset.key;
  const cells = [...$("list-head").querySelectorAll(".cell[data-key]")];
  const i = cells.indexOf(cell);
  const go = (c) => { if (!c) return; for (const x of cells) x.tabIndex = -1; c.tabIndex = 0; c.focus(); headingAt.key = c.dataset.key; };
  const after = (what) => {
    // (drawn again: the keyboard back on the same heading, and what happened said)
    headingAt.key = key;
    const again = $("list-head").querySelector(`.cell[data-key="${CSS.escape(key)}"]`);
    if (again) { again.tabIndex = 0; again.focus(); }
    announce(what);
  };
  const name = cell.getAttribute("aria-label")?.split(" column")[0] || key;
  const arrow = e.key === "ArrowLeft" ? -1 : e.key === "ArrowRight" ? 1 : 0;
  if (arrow && (e.ctrlKey || e.metaKey)) {
    if (moveColumn(key, arrow)) after(`${name} moved ${arrow < 0 ? "left" : "right"}, now column ${i + arrow + 1} of ${cells.length}`);
  } else if (arrow && e.shiftKey) {
    const w = sizeColumn(key, arrow * (e.altKey ? 50 : 15));
    after(`${name}: ${w} pixels wide`);
  } else if (arrow) go(cells[i + arrow]);
  else if (e.key === "Home") go(cells[0]);
  else if (e.key === "End") go(cells[cells.length - 1]);
  else if (e.key === "Enter" || e.key === " ") { sortBy(key); }
  else if ((e.key === "F10" && e.shiftKey) || e.key === "ContextMenu") {
    const r = cell.getBoundingClientRect();
    showColumnMenu(r.left + 12, r.bottom, key);
  } else if (e.key === "ArrowDown") { $("list").focus(); }
  else return;
  e.preventDefault();
});

/** Column headings: drag one onto another to move it there; drag a heading's right edge to
 *  make the column wider or narrower. */
function setupHeadingDrag(head) {
  let resizing = null;
  head.addEventListener("pointerdown", (e) => {
    const cell = e.target.closest(".cell");
    if (!cell || e.button !== 0) return;
    const r = cell.getBoundingClientRect();
    if (e.clientX < r.right - 6) return;
    e.preventDefault();
    resizing = { key: cell.dataset.key, start: e.clientX, width: r.width };
    head.setPointerCapture(e.pointerId);
  });
  head.addEventListener("pointermove", (e) => {
    const cell = e.target.closest(".cell");
    if (cell && !resizing) {
      const r = cell.getBoundingClientRect();
      cell.style.cursor = e.clientX >= r.right - 6 ? "col-resize" : "";
    }
    if (!resizing) return;
    const width = Math.max(24, Math.round(resizing.width + e.clientX - resizing.start));
    const columns = listColumns().map(([k, w]) => [k, k === resizing.key ? `${width}px` : w]);
    document.documentElement.style.setProperty("--columns", columns.map((c) => c[1]).join(" "));
    resizing.columns = columns;
  });
  let resized = 0;
  head.addEventListener("pointerup", () => {
    if (resizing?.columns) {
      saveColumns(resizing.columns);
      resized = Date.now();
    }
    resizing = null;
  });
  // a click on a heading sorts by it (not the click that ends sizing it)
  head.addEventListener("click", (e) => {
    const cell = e.target.closest(".cell");
    if (!cell?.dataset.key || cell.dataset.key === "check" || Date.now() - resized < 400) return;
    const r = cell.getBoundingClientRect();
    if (e.clientX >= r.right - 6) return;
    sortBy(cell.dataset.key);
  });
  head.addEventListener("dragstart", (e) => {
    const cell = e.target.closest(".cell");
    if (!cell) return;
    e.dataTransfer.setData("text/x-column", cell.dataset.key);
    e.dataTransfer.effectAllowed = "move";
  });
  head.addEventListener("dragover", (e) => {
    if (e.dataTransfer.types.includes("text/x-column")) { e.preventDefault(); e.dataTransfer.dropEffect = "move"; }
  });
  head.addEventListener("drop", (e) => {
    const from = e.dataTransfer.getData("text/x-column");
    const to = e.target.closest(".cell")?.dataset.key;
    if (!from || !to || from === to) return;
    e.preventDefault();
    const columns = listColumns();
    const moving = columns.find(([k]) => k === from);
    const rest = columns.filter(([k]) => k !== from);
    rest.splice(rest.findIndex(([k]) => k === to), 0, moving);
    saveColumns(rest);
  });
}
setupHeadingDrag($("list-head"));

$("p-label-rows").addEventListener("change", () => {
  store.set("labelRows", $("p-label-rows").value);
  renderList(true);
});
function applySkin() {
  if (!SKINS[state.skin]) state.skin = "eudora";
  const s = skin();
  // only the look's own classes change: what's open (the calendar, Contacts, To Do), Work
  // Offline, a hidden Mailboxes pane, and the like stay
  const body = document.body.classList;
  for (const c of [...body]) {
    if (c.startsWith("skin-") || c.startsWith("reading-") || ["classic", "stacked", "line", "showing-message"].includes(c)) body.remove(c);
  }
  body.add(`skin-${s.css || state.skin}`, `reading-${s.reading}`);
  if (s.extra) body.add(`skin-${s.extra}`);
  if (s.classic) body.add("classic");
  if (s.stacked) body.add("stacked");
  if (s.line) body.add("line");
  $("skin").value = state.skin;
  applyPreview();
  document.querySelector("#folders-pane .pane-title").textContent = state.organize === "labels" ? "Labels" : s.sidebar;
  const head = $("list-head");
  if (s.columns) {
    const columns = listColumns();
    document.documentElement.style.setProperty("--columns", columns.map((c) => c[1]).join(" "));
    head.replaceChildren(...columns.map(([key]) => {
      const cell = el("div", `cell c-${key.startsWith("h:") ? "header" : key}`);
      cell.dataset.key = key;
      cell.draggable = key !== "check";
      if (key === "check") cell.append(checkAllBox());
      else if (key === "attach") cell.append(icon("paperclip"));
      else cell.textContent = columnTitle(key);
      const sortable = key === "who" || SORT_KEYS[key];
      cell.title = `${key.startsWith("h:") ? `The ${key.slice(2)} header` : COLUMN_CATALOG[key]?.title || key}.${sortable ? " Click to sort by it, again for the other way." : ""} Drag to move, drag the right edge to size, right-click for more columns.`;
      // the keyboard: Tab reaches the headings, ← → go along them, Enter sorts, Ctrl+← → moves
      // the column, Shift+← → makes it narrower / wider, Shift+F10 its menu
      cell.tabIndex = -1;
      cell.setAttribute("role", "button");
      cell.setAttribute("aria-label", `${key.startsWith("h:") ? `${key.slice(2)} header` : COLUMN_CATALOG[key]?.title?.replace(/ \(.*$/, "") || columnTitle(key) || key} column${sortable ? ", Enter sorts by it" : ""}; Control and the arrows move it, Shift and the arrows size it`);
      return cell;
    }));
  } else {
    document.documentElement.style.setProperty("--columns", "1fr");
    head.replaceChildren(el("div", "cell stacked-head", "By date · newest on top"));
  }
  showSortMark();
  // (one heading in the Tab order: the one the keyboard was on, else the first)
  const cells = [...head.querySelectorAll(".cell[data-key]")];
  const keep = cells.find((c) => c.dataset.key === headingAt.key) || cells[0];
  if (keep) keep.tabIndex = 0;
  if (head.getAttribute("role") !== "toolbar") {
    head.setAttribute("role", "toolbar");
    head.setAttribute("aria-label", "Columns");
  }
  rowHeight = parseFloat(getComputedStyle(document.body).getPropertyValue("--row")) || 20;
  applySizes();
  clearRows();
  renderList();
}

function setSkin(key) {
  requestAnimationFrame(fitToolbar);
  state.skin = key;
  store.set("skin", key);
  applySkin();
  applyMode();
  followLookOrder();
  offerMailboxesForClassic();
  // every message window takes the new look at once (inside this window and on their own)
  window.__TAURI__.event.emit("skin", key).catch(() => {});
  for (const c of composers.values()) c.frame.contentWindow?.applySkin?.(key);
  for (const f of document.querySelectorAll("#panes .cw-reader iframe")) { try { f.contentWindow?.readerFollowLook?.(key); } catch { /* (still loading: it reads the look itself) */ } }
  redrawOpenPage();
}

/** After a look change, the page that's open is drawn again once the new look's layout has
 *  settled: the calendar sizes its hours and places its events
 *  from the pane's measured size, To Do and Contacts their rows, so each is drawn afresh. */
function redrawOpenPage() {
  requestAnimationFrame(() => requestAnimationFrame(() => {
    renderSidebar();
    if (document.body.classList.contains("calendar-mode")) calRender();
    else if (document.body.classList.contains("todo-mode")) { if (todoState.list) todoRender(); }
    else if (state.contactsOn) loadAddressBook();
    else renderList(true);
  }));
}

$("skin").addEventListener("change", () => setSkin($("skin").value));

// The look and the language as one small icon each beside the light / dark and Settings
// buttons: a click pops out the list, the one in use ticked.
const pickMenu = el("div", "popup-menu label-menu pick-menu");
pickMenu.hidden = true;
pickMenu.setAttribute("role", "menu");
document.body.append(pickMenu);
let pickAnchor = null;
function closePickMenu(focusBack) {
  if (pickMenu.hidden) return;
  pickMenu.hidden = true;
  pickAnchor?.setAttribute("aria-expanded", "false");
  if (focusBack) pickAnchor?.focus();
  pickAnchor = null;
}
/** Opens the list under `anchor`: items {value, label}, `current` ticked, `pick(value)` on a choice. */
function openPickMenu(anchor, title, items, current, pick) {
  if (pickAnchor === anchor) { closePickMenu(false); return; }
  closePickMenu(false);
  const rows = items.map((it) => {
    const b = el("button", "label-menu-item");
    b.type = "button";
    b.setAttribute("role", "menuitemradio");
    b.setAttribute("aria-checked", String(it.value === current));
    b.append(el("span", "label-menu-mark", it.value === current ? "✓" : ""), el("span", "", it.label));
    b.addEventListener("click", () => { closePickMenu(true); pick(it.value); });
    return b;
  });
  pickMenu.replaceChildren(el("div", "label-menu-title", title), ...rows);
  pickMenu.hidden = false;
  pickAnchor = anchor;
  anchor.setAttribute("aria-expanded", "true");
  const box = anchor.getBoundingClientRect();
  // (right-aligned under the icon: these sit at the window's right edge)
  pickMenu.style.left = `${Math.max(4, Math.min(box.right - pickMenu.offsetWidth, innerWidth - pickMenu.offsetWidth - 8))}px`;
  pickMenu.style.top = `${Math.max(4, Math.min(box.bottom + 2, innerHeight - pickMenu.offsetHeight - 8))}px`;
  (pickMenu.querySelector('[aria-checked="true"]') || pickMenu.querySelector("button"))?.focus();
}
pickMenu.addEventListener("keydown", (e) => {
  const items = [...pickMenu.querySelectorAll("button")];
  const i = items.indexOf(document.activeElement);
  if (e.key === "ArrowDown") { e.preventDefault(); items[(i + 1) % items.length]?.focus(); }
  else if (e.key === "ArrowUp") { e.preventDefault(); items[(i - 1 + items.length) % items.length]?.focus(); }
  else if (e.key === "Home") { e.preventDefault(); items[0]?.focus(); }
  else if (e.key === "End") { e.preventDefault(); items.at(-1)?.focus(); }
  else if (e.key === "Escape" || e.key === "Tab") { e.preventDefault(); closePickMenu(true); }
});
document.addEventListener("mousedown", (e) => {
  if (!pickMenu.contains(e.target) && !e.target.closest?.("#skin-btn, #lang-btn")) closePickMenu(false);
});
addEventListener("resize", () => closePickMenu(false));
$("skin-btn")?.addEventListener("click", () => {
  const items = [...$("skin").options].map((o) => ({ value: o.value, label: o.textContent }));
  openPickMenu($("skin-btn"), tx("Look"), items, $("skin").value, (v) => {
    $("skin").value = v;
    $("skin").dispatchEvent(new Event("change"));
  });
});
$("lang-btn")?.addEventListener("click", async () => {
  let l;
  try { l = await invoke("languages_list"); } catch (err) { status(String(err)); return; }
  const named = (x) => (x.name === x.english_name ? x.name : `${x.name} (${x.english_name})`);
  const sys = l.languages.find((x) => x.code === l.active && !l.chosen) || l.languages[0];
  const items = [{ value: "", label: `${tx("As the computer's language")} (${sys?.name || "English"})` }, ...l.languages.map((x) => ({ value: x.code, label: named(x) }))];
  const current = l.chosen && l.languages.some((x) => x.code === l.chosen) ? l.chosen : "";
  openPickMenu($("lang-btn"), tx("Language"), items, current, async (code) => {
    try {
      const was = L10N.code;
      const now = await invoke("language_set", { code });
      l10nApply(await invoke("l10n_data"));
      if (now !== was) status(tx("Eleonora is in the new language, in every open window."));
      if (typeof fillLanguages === "function") fillLanguages();
    } catch (err) { status(String(err)); }
  });
});

// Light or dark: every look has its dark version for the system's dark mode; the button sets what
// every window takes the system's to be (`theme_set`), kept for next time. The moon shows while
// light (a click: dark), the sun while dark; a right-click follows Windows again.
const darkNow = matchMedia("(prefers-color-scheme: dark)");
// (drawn here: Font Awesome's sun looked like the gear beside it; its sun-bright isn't in Free)
const SUN_SVG = `<svg class="sun" viewBox="0 0 24 24" width="1.15em" height="1.15em" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" aria-hidden="true"><circle cx="12" cy="12" r="4.2" fill="currentColor" stroke="none"/><path d="M12 1.8v2.6M12 19.6v2.6M1.8 12h2.6M19.6 12h2.6M4.8 4.8l1.85 1.85M17.35 17.35l1.85 1.85M4.8 19.2l1.85-1.85M17.35 6.65l1.85-1.85"/></svg>`;
function showThemeButton() {
  const b = $("theme-toggle");
  if (darkNow.matches) b.innerHTML = SUN_SVG;
  else b.replaceChildren(icon("moon"));
  b.title = `${darkNow.matches ? "Light mode" : "Dark mode"} (right-click: follow Windows again)`;
}
/** The reading pane on or off. The button beside light / dark draws the layout it gives:
 *  three panes (the message under the list, or beside it in the Lookout looks) or two. Off, the
 *  list fills the right side, a message isn't marked read by being selected, and a double-click
 *  or Enter opens it in a window of its own. Looks that open a message in place of the list
 *  (Gmail-style, Yahoo-style) have no reading pane to hide. */
function previewOff() {
  // (a message window of its own shows only its message: never hidden there)
  return !READER && store.get("previewOff", false) === true && skin().reading !== "replace";
}
function layoutSvg(panes, beside) {
  const third = panes === 3 ? (beside ? `<path d="M11.5 3v10"/>` : `<path d="M6.5 8.2h7"/>`) : "";
  return `<svg viewBox="0 0 16 16" width="1.15em" height="1.15em" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true"><rect x="1.7" y="2.7" width="12.6" height="10.6" rx="1.4"/><path d="M5.8 3v10"/>${third}</svg>`;
}
/** The menus' check marks follow what's shown. */
let menuChecksSaid = "";
function syncMenuChecks() {
  if (READER) return;
  // (only when one changed: this runs whenever the panes change, and each call walked the whole
  // menu bar on the window's main thread)
  const checks = { mailboxes: !document.body.classList.contains("no-mailboxes"), preview: !previewOff() };
  const said = JSON.stringify(checks);
  if (said === menuChecksSaid) return;
  menuChecksSaid = said;
  invoke("menu_checks", { checks }).catch(() => { menuChecksSaid = ""; });
}
/** Window ▸ Reading Pane (Preview Pane in Classic Eudora): the same as the layout button. */
function togglePreview() {
  if (skin().reading === "replace") { status("This look opens messages in place of the list, so it has no reading pane to hide."); syncMenuChecks(); return; }
  $("preview-toggle").click();
}
function applyPreview() {
  const off = previewOff();
  document.body.classList.toggle("no-preview", off);
  syncMenuChecks();
  const b = $("preview-toggle");
  if (!b) return;
  // A message open inside in front: the button shows that view, and its first click brings back
  // the mailbox as Ctrl+1 does.
  const front = !READER && frontWindow();
  // (the picture is the mailbox's layout that Ctrl+1 brings back, never the message's view)
  const key = `${front}:${off}:${skin().reading}`;
  if (b.dataset.shows === key) return;
  b.dataset.shows = key;
  if (front) {
    b.innerHTML = layoutSvg(off ? 2 : 3, skin().reading === "right");
    b.setAttribute("aria-pressed", "false");
    b.title = "Back to the mailbox (Ctrl+1); click again to show or hide the reading pane";
    return;
  }
  // (otherwise the picture is the view a click switches to)
  b.innerHTML = layoutSvg(off ? 3 : 2, skin().reading === "right");
  b.setAttribute("aria-pressed", off ? "false" : "true");
  b.title = off ? "Show the reading pane (double-click a message to read it over the whole window)" : "Hide the reading pane: a double-click or Enter then shows a message over the whole window, and Ctrl+1 or Ctrl+Tab brings back the list";
}
$("preview-toggle").addEventListener("click", () => {
  if (!READER && frontWindow()) { showMailbox(); applyPreview(); return; }
  const off = !previewOff();
  store.set("previewOff", off);
  applyPreview();
  status(off ? "Reading pane hidden: double-click a message, or press Enter, to read it over the whole window (Ctrl+1 or Ctrl+Tab brings back the list)." : "Reading pane shown.");
});

function setTheme(choice) {
  store.set("theme", choice);
  invoke("theme_set", { theme: choice }).catch((err) => showError("Switching light and dark", err));
}
$("theme-toggle").addEventListener("click", () => setTheme(darkNow.matches ? "light" : "dark"));
$("theme-toggle").addEventListener("contextmenu", (e) => {
  e.preventDefault();
  setTheme(null);
  status("Light or dark: following Windows again.");
});
// (a message shown is drawn again in the new colors)
darkNow.addEventListener("change", () => { showThemeButton(); if (current) renderBody(); renderList(true); });
showThemeButton();
if (!READER && store.get("theme", null)) invoke("theme_set", { theme: store.get("theme", null) }).catch(() => {});

// ------------------------------------------------------------------ sidebar

function folderIcon(name, open) {
  const n = name.toLowerCase().replace(/\.(mbx|fol)$/, "");
  if (n === "in" || n === "inbox") return "inbox";
  if (n === "out" || n.startsWith("sent") || n.startsWith("old sent") || n.startsWith("oldout")) return "paper-plane";
  if (n === "trash" || n.startsWith("deleted")) return "trash-can";
  if (n === "junk" || n.includes("spam")) return "ban";
  if (n.includes("archive")) return "box-archive";
  return open ? "folder-open" : "folder";
}

/**
 * How a folder's path is shown: the Online Archive is part of the mailbox, so
 * "Online Archive/Inbox" shows as "Inbox" (one folder with the mailbox's own Inbox) and
 * "Online Archive/Inbox_2021" as "Inbox_2021". "" = the archive's top, which holds no mail.
 */
function shownPath(path) {
  if (path === "Online Archive") return "";
  return path.startsWith("Online Archive/") ? path.slice("Online Archive/".length) : path;
}

/** A folder's key (also for remembering the last one open): the account, then its path as shown. */
function folderKey(f) {
  return `#${f.account_id}/${shownPath(f.path)}`;
}

/**
 * How many messages a folder view holds: one folder's own count, else counted by the library
 * (a message both in a folder and in its archive twin counts once there, as the list shows it).
 */
async function folderTotal(ids, folders = state.folders) {
  if (ids.length === 1) return folders.find((f) => f.id === ids[0])?.messages ?? 0;
  return invoke("count", { folders: ids });
}

function folderName(f) {
  return f.path.split("/").pop();
}

function accountTip(a) {
  const lines = [`${a.address || a.name} · ${a.kind_name}`];
  if (a.label) lines.push(`Shown as “${a.label}” (Settings)`);
  if (a.source) lines.push(`From ${a.source}`);
  lines.push(`${number.format(a.messages)} messages`);
  return lines.join("\n");
}

/**
 * One account's folders as a tree, the Online Archive's merged in (a folder and its archive
 * twin are one node: `folders` holds both ids); folders that only exist as parents get none.
 */
function folderTree(account) {
  const root = { children: new Map() };
  for (const f of state.folders.filter((f) => f.account_id === account.id)) {
    const parts = shownPath(f.path).split("/").filter(Boolean);
    if (!parts.length) continue;
    let node = root;
    parts.forEach((part, i) => {
      if (!node.children.has(part)) {
        node.children.set(part, { name: part, path: parts.slice(0, i + 1).join("/"), key: `#${account.id}/${parts.slice(0, i + 1).join("/")}`, children: new Map(), folders: [], messages: 0, total: 0, unread: 0, unreadTotal: 0 });
      }
      node = node.children.get(part);
    });
    node.folders.push(f.id);
    node.messages += f.messages;
    node.unread += state.unread.get(f.id) || 0;
  }
  (function sum(node) {
    node.total = node.messages || 0;
    node.unreadTotal = node.unread || 0;
    for (const child of node.children.values()) {
      node.total += sum(child);
      node.unreadTotal += child.unreadTotal;
    }
    return node.total;
  })(root);
  return root;
}

// ---- Settings ▸ Organizing ▸ Views: picked from a gallery, renamed, their criteria edited, and
// Views of the user's own from any search, with an AI sentence (core/views_config.rs)

let viewsEdit = null; // { config, gallery }: what's being changed, kept with Save
async function renderPrefViews() {
  try { viewsEdit = await invoke("views_config"); } catch (err) { $("p-views").textContent = `Couldn't read them: ${err}`; return; }
  drawPrefViews();
}
function drawPrefViews() {
  const { config, gallery } = viewsEdit;
  const lines = (list) => (list || []).join("\n");
  const unlines = (text) => text.split(/[\n,;]+/).map((w) => w.trim()).filter(Boolean);
  const rows = [];
  // the built-in Views picked, then the user's own
  for (const g of gallery.builtin) {
    const e = config.builtin[g.key];
    if (!e?.shown) continue;
    const row = el("div", "p-view");
    const name = el("input");
    name.type = "text";
    name.value = e.name || g.name;
    name.setAttribute("aria-label", `Name of ${g.name}`);
    name.addEventListener("input", () => { e.name = name.value.trim() === g.name ? "" : name.value; });
    const edit = el("button", "f-small", "Criteria…");
    const remove = el("button", "f-small", "Remove");
    remove.title = "Take it out of the sidebar (it can be picked again from the gallery)";
    remove.addEventListener("click", () => { e.shown = false; drawPrefViews(); });
    const head = el("div", "p-view-head");
    head.append(name, el("span", "p-kind", g.about), edit, remove);
    const more = el("div", "p-view-more");
    more.hidden = !(e.words?.length || e.senders?.length || e.not_words?.length);
    edit.addEventListener("click", () => { more.hidden = !more.hidden; });
    const area = (label, list, set, hint) => {
      const t = el("textarea");
      t.rows = 2;
      t.placeholder = hint;
      t.value = lines(list);
      t.addEventListener("input", () => set(unlines(t.value)));
      const l = el("label", "p-view-field");
      l.append(el("span", "", label), t);
      return l;
    };
    more.append(
      el("p", "p-note", `${g.name} works as it came, plus what you add here.`),
      area("Also when the subject or text says", e.words, (v) => { e.words = v; }, "one word or phrase a line"),
      area("Also from", e.senders, (v) => { e.senders = v; }, "an address, or a domain (@example.com) a line"),
      area("Never when the subject or text says", e.not_words, (v) => { e.not_words = v; }, "one word or phrase a line"),
    );
    const reset = el("button", "f-small", "Reset");
    reset.title = "As it came: your name and words taken off";
    reset.addEventListener("click", () => { config.builtin[g.key] = { shown: true, name: "", words: [], senders: [], not_words: [] }; drawPrefViews(); });
    more.append(reset);
    row.append(head, more);
    rows.push(row);
  }
  config.own.forEach((o, i) => {
    const row = el("div", "p-view");
    const name = el("input");
    name.type = "text";
    name.value = o.name;
    name.setAttribute("aria-label", "The View's name");
    name.addEventListener("input", () => { o.name = name.value; });
    const remove = el("button", "f-small", "Remove");
    remove.addEventListener("click", () => { config.own.splice(i, 1); drawPrefViews(); });
    const head = el("div", "p-view-head");
    head.append(name, el("span", "p-kind", o.ai ? "your search, judged by AI" : "your search"), remove);
    const more = el("div", "p-view-more");
    const search = el("input");
    search.type = "text";
    search.spellcheck = false;
    search.value = o.search;
    search.placeholder = "any search: from:, subject words, \"phrases\", filetype:image, label:, OR, NOT…";
    search.addEventListener("input", () => { o.search = search.value; });
    const tried = el("span", "p-kind");
    const tryIt = el("button", "f-small", "Try");
    tryIt.addEventListener("click", async () => {
      if (!o.search.trim()) { tried.textContent = "Type a search first."; return; }
      tried.textContent = "Searching…";
      try { tried.textContent = `${number.format(await invoke("views_try", { search: o.search }))} messages match.`; }
      catch (err) { tried.textContent = `That search doesn't work: ${err}`; }
    });
    const ai = el("input");
    ai.type = "text";
    ai.value = o.ai;
    ai.placeholder = "optional: what an AI model should look for (\"photos of our grandkids\")";
    ai.addEventListener("input", () => { o.ai = ai.value; });
    const field = (label, ...kids) => {
      const l = el("label", "p-view-field");
      l.append(el("span", "", label), ...kids);
      return l;
    };
    more.append(
      field("Search", search, tryIt, tried),
      field("AI judges", ai),
      el("p", "p-note", "With an AI sentence, the search only narrows what the model is shown: the model you set up in AI models and agents decides for new mail (a week back the first time), leaving out spam and mass mail. Without one, every message the search finds is in the View."),
    );
    row.append(head, more);
    rows.push(row);
  });
  $("p-views").replaceChildren(...(rows.length ? rows : [el("p", "p-note", "No Views yet: Add a View picks one from the gallery.")]));
}
$("p-views-add").addEventListener("click", () => {
  const { config, gallery } = viewsEdit || {};
  if (!gallery) return;
  const box = $("p-views-gallery");
  box.hidden = !box.hidden;
  if (box.hidden) return;
  const pick = (label, about, add) => {
    const b = el("button", "p-gallery-item");
    b.append(el("b", "", label), el("span", "p-kind", about));
    b.addEventListener("click", () => { add(); box.hidden = true; drawPrefViews(); });
    return b;
  };
  const builtins = gallery.builtin.filter((g) => !config.builtin[g.key]?.shown).map((g) => pick(g.name, g.about, () => {
    config.builtin[g.key] = { ...(config.builtin[g.key] || { name: "", words: [], senders: [], not_words: [] }), shown: true };
  }));
  const searches = gallery.searches.map((s) => pick(s.name, s.about, () => {
    config.own.push({ id: "", name: s.search || s.ai ? s.name : "", search: s.search || "", ai: s.ai || "", shown: true, version: 0 });
  }));
  box.replaceChildren(
    el("h4", "", "Ready-made"), ...(builtins.length ? builtins : [el("p", "p-note", "Every ready-made View is picked.")]),
    el("h4", "", "From a search (yours to change)"), ...searches,
  );
});
$("p-views-save").addEventListener("click", async () => {
  try {
    viewsEdit.config = await invoke("views_config_set", { config: viewsEdit.config });
    drawPrefViews();
    state.viewCounts = new Map();
    state.viewGroups = new Map();
    renderSidebar();
    $("p-views-said").textContent = "Saved: the sidebar's Views changed; changed words and searches are applied in the background.";
  } catch (err) { $("p-views-said").textContent = `Not saved: ${err}`; }
});

// AI Views: a round every few minutes while Eleonora is open (the model decides for new mail;
// nothing happens without an AI View and a model the user allowed)
if (!READER) {
  setInterval(() => { invoke("ai_views_round").then((n) => { if (n) { state.viewCounts = new Map(); renderSidebar(); } }).catch(() => {}); }, 180_000);
}

// ---- Mailboxes mode: one set of mailboxes for every account (core/mailboxes.rs)

state.mailboxes = null;
async function loadMailboxesMode() {
  try { state.mailboxes = await invoke("mailboxes_mode"); } catch { state.mailboxes = null; }
}
function mailboxesOn() {
  return !!state.mailboxes?.mode?.on && state.organize !== "labels";
}
/** The mailboxes a message is in, as the sidebar names them: with one set of mailboxes for every
 *  account, or in the Classic Eudora look, "In" for an Inbox. */
function foldersShown(folders) {
  const names = (folders || []).map((f) => (mailboxesOn() || classicLook() ? joinedPath(f) || f : f));
  return [...new Set(names)].join(" · ");
}
/** A folder's path as the joined tree names it: classic's ".fol" / ".mbx" off each level, and
 *  each server's own names for In, Out, Junk, Trash, and Drafts as classic Eudora's. */
function joinedPath(path) {
  const parts = shownPath(path).split("/").map((p) => p.trim().replace(/\.(fol|mbx)$/i, "")).filter(Boolean);
  if (!parts.length) return "";
  const first = parts[0].toLowerCase();
  const special = { inbox: "In", in: "In", sent: "Out", "sent items": "Out", "sent mail": "Out", "sent messages": "Out", out: "Out", junk: "Junk", "junk email": "Junk", "junk e-mail": "Junk", spam: "Junk", trash: "Trash", "deleted items": "Trash", "deleted messages": "Trash", bin: "Trash", drafts: "Drafts" };
  if (parts.length === 1 && special[first]) return special[first];
  return parts.join("/");
}
/** Every account's folders (not shared mailboxes'), joined by name, with this computer's own. */
function mailboxesTree() {
  const root = { children: new Map() };
  const shared = new Set(state.accounts.accounts.filter((a) => a.kind === "graph-shared" || a.kind === "dav").map((a) => a.id));
  for (const f of state.folders.filter((f) => !shared.has(f.account_id))) {
    const parts = joinedPath(f.path).split("/").filter(Boolean);
    if (!parts.length) continue;
    let node = root;
    parts.forEach((part, i) => {
      const path = parts.slice(0, i + 1).join("/");
      if (!node.children.has(part.toLowerCase())) {
        node.children.set(part.toLowerCase(), { name: part, path, key: `#mbx/${path}`, children: new Map(), folders: [], accounts: new Set(), messages: 0, total: 0, unread: 0, unreadTotal: 0 });
      }
      node = node.children.get(part.toLowerCase());
    });
    node.folders.push(f.id);
    node.accounts.add(f.account_id);
    node.messages += f.messages;
    node.unread += state.unread.get(f.id) || 0;
  }
  // (Out is there while anything waits to be sent, even before anything was sent)
  if ((state.outbox || []).length && !root.children.has("out")) {
    root.children.set("out", { name: "Out", path: "Out", key: OUT_KEY, children: new Map(), folders: [], accounts: new Set(), messages: 0, total: 0, unread: 0, unreadTotal: 0 });
  }
  (function sum(node) {
    node.total = node.messages || 0;
    node.unreadTotal = node.unread || 0;
    for (const child of node.children.values()) {
      node.total += sum(child);
      node.unreadTotal += child.unreadTotal;
    }
    return node.total;
  })(root);
  return root;
}
/** In, Out, Junk, Trash, Drafts first (as classic Eudora listed them), then A to Z. */
function mailboxOrder(node) {
  const first = ["In", "Out", "Junk", "Trash", "Drafts"];
  return [...node.children.values()].sort((x, y) => {
    const a = first.indexOf(x.name), b = first.indexOf(y.name);
    if (a !== -1 || b !== -1) return (a === -1 ? 99 : a) - (b === -1 ? 99 : b);
    return x.name.localeCompare(y.name, undefined, { numeric: true, sensitivity: "base" });
  });
}

/** Mailboxes mode in Settings ▸ Organizing ▸ Mailboxes: on or off, and each account's choice for
 *  its server's copy of mail filed here. */
function renderPrefMailboxes() {
  const m = state.mailboxes;
  if (!m) return;
  $("p-mbx-on").checked = !!m.mode.on;
  $("p-mbx-accounts").replaceChildren(...(m.accounts.length ? m.accounts.map((a) => {
    const row = el("label", "p-row");
    const s = el("select");
    options(s, a.can_remove ? [["keep", "kept on the server"], ["remove", "removed from the server once it's here"]] : [["keep", "kept on the server"]], a.remove ? "remove" : "keep");
    s.disabled = !a.can_remove;
    s.title = a.can_remove ? "" : a.kind === "gmail" ? "Gmail keeps its own copy (delete it in Gmail)" : a.kind === "pop3" ? "POP3 accounts have their own choice: Settings ▸ Accounts ▸ Change… ▸ Delete from the server" : "Eleonora doesn't change this account's server";
    s.addEventListener("change", async () => {
      try { await invoke("mailboxes_server_copy_set", { address: a.address, remove: s.value === "remove" }); await loadMailboxesMode(); }
      catch (err) { showError("Changing it", err); }
    });
    row.append(document.createTextNode(`${a.address}: mail filed into Mailboxes is `), s);
    return row;
  }) : [el("p", "p-note", "No accounts on servers: everything is on this computer already.")]));
}
async function setMailboxesMode(on) {
  try {
    await invoke("mailboxes_mode_set", { on });
    await loadMailboxesMode();
    await refresh(true);
    renderSidebar();
    renderPrefMailboxes();
    status(on ? "Mailboxes: every account's mailboxes are shown together, one of each name." : "Each account's mailboxes are shown under it again.");
  } catch (err) { showError("Changing Mailboxes mode", err); }
}
$("p-mbx-on").addEventListener("change", async (e) => {
  if (e.target.checked && !(await askMailboxesFirst())) { e.target.checked = false; return; }
  setMailboxesMode(e.target.checked);
});
/** Before Mailboxes mode is turned on in a library with accounts on servers: what it means. */
async function askMailboxesFirst() {
  const servers = (state.mailboxes?.accounts || []).length;
  if (!servers) return true;
  return askYesNo(
    "One set of mailboxes for every account?",
    `Eleonora can keep one set of mailboxes on this computer for all your accounts, as classic Eudora did: every account's In together, one Felines however many accounts have one, and your filters filing into them. Mail you file into a mailbox stays on this computer; whether its account's server keeps its copy is each account's choice (Settings ▸ Organizing ▸ Mailboxes; at first, kept). Turning it off shows each account's mailboxes under it again.\n\nYou have ${servers === 1 ? "an account" : `${servers} accounts`} on mail servers: if you use them on other computers or a phone too, mail filed here won't move there.`,
    "Use One Set of Mailboxes",
    "Keep Them by Account",
  );
}
/** The Classic Eudora look starts in Mailboxes mode: by itself when nothing is on a server, else
 *  after asking, once. */
async function offerMailboxesForClassic() {
  if (!classicLook() || !state.mailboxes || state.mailboxes.mode.asked) return;
  if (!(state.mailboxes.accounts || []).length) { setMailboxesMode(true); return; }
  setMailboxesMode(await askMailboxesFirst());
}

/** What a list query needs: its folders, or its Synthetic View and mailboxes. */
function listArgs(list) {
  return {
    folders: list.folders || [],
    hideSent: list.kind === "all" && state.hideSent,
    filtered: list.kind === "filtered",
    recent: list.kind === "recent" ? recentSince() : null,
    view: list.kind === "view" ? list.view : null,
    accounts: list.kind === "view" ? list.accounts ?? null : null,
  };
}

/** Synthetic Views' counts: "combined" (the mailboxes chosen) or an account id → [{key, name, messages}]. */
state.viewCounts = new Map();
/** A view's senders, by its sidebar key. */
state.viewGroups = new Map();

async function loadViewCounts(scope) {
  try {
    const list = await invoke("views_list", { accounts: scope === "combined" ? null : [scope] });
    state.viewCounts.set(scope, list);
    renderSidebar();
  } catch (err) {
    status(`Couldn't count the views (${err}).`);
  }
}

/** The views under a sidebar line: `scope` "combined" or an account id. */
function addViews(scope, depth, titlePrefix) {
  const list = state.viewCounts.get(scope);
  if (!list) {
    loadViewCounts(scope);
    sideItem({ key: `views:${scope}:counting`, depth, name: "…", iconName: "rectangle-list" });
    return;
  }
  const accounts = scope === "combined" ? null : [scope];
  for (const v of list) {
    const key = `view:${scope}:${v.key}`;
    const open = sideItem({
      key, depth, name: v.name, iconName: "rectangle-list", count: v.messages, children: v.messages > 0,
      tip: scope === "combined" ? `${v.name} in the mailboxes chosen for Views (Choose mailboxes…)` : `${v.name} in ${titlePrefix}`,
      view: { kind: "view", view: v.key, accounts, folders: [], title: scope === "combined" ? v.name : `${titlePrefix}: ${v.name}` },
    });
    if (!open) continue;
    // its senders (Receipts ▸ Amazon, eBay…), the biggest first
    const groups = state.viewGroups.get(key);
    if (!groups) {
      invoke("view_groups", { view: v.key, accounts }).then((g) => { state.viewGroups.set(key, g); renderSidebar(); }).catch(() => {});
      sideItem({ key: `${key}:counting`, depth: depth + 1, name: "…", iconName: "rectangle-list" });
      continue;
    }
    for (const [name, count] of groups.slice(0, 60)) {
      sideItem({
        key: `${key}/${name}`, depth: depth + 1, name, iconName: "folder", count,
        tip: `${v.name} from ${name}`,
        view: { kind: "view", view: `${v.key}/${name}`, accounts, folders: [], title: `${scope === "combined" ? "" : titlePrefix + ": "}${v.name} ▸ ${name}` },
      });
    }
    if (groups.length > 60) sideItem({ key: `${key}:more`, depth: depth + 1, name: `${groups.length - 60} more senders (search to find them)`, iconName: "folder" });
  }
  if (scope === "combined") {
    // (Views are picked from a gallery)
    sideItem({ key: "views:edit", depth, name: list.length ? "Choose Views…" : "Choose Views… (none yet)", iconName: "gear", cls: "f-action", tip: "Pick Views from the gallery, make your own, rename them, and change what puts mail in them" });
    const key = "views:choose";
    sideItem({ key, depth, name: "Choose mailboxes…", iconName: "gear", cls: "f-action", tip: "Which mailboxes the combined Views show (shared mailboxes are off at first)" });
  }
}

/** Labels: the folder names across every account ("Inbox" = every account's inbox). */
function labelList() {
  const labels = new Map();
  for (const f of state.folders) {
    const name = folderName(f);
    const key = name.toLowerCase();
    if (!labels.has(key)) labels.set(key, { name, folders: [], messages: 0 });
    const label = labels.get(key);
    label.folders.push(f.id);
    label.messages += f.messages;
  }
  const first = ["inbox", "in", "sent items", "sent", "out", "drafts", "archive"];
  return [...labels.values()].sort((a, b) => {
    const ra = first.indexOf(a.name.toLowerCase()), rb = first.indexOf(b.name.toLowerCase());
    if (ra !== rb) return (ra < 0 ? 99 : ra) - (rb < 0 ? 99 : rb);
    return a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });
  });
}

/** One sidebar line. `view`: what a click opens (none: the line only opens and closes). */
function sideItem({ key, depth, name, iconName, count, unread, tip, children, view, cls, scope, pin }) {
  const open = state.open.has(key);
  const item = el("div", `folder${cls ? " " + cls : ""}`);
  item.style.setProperty("--depth", depth);
  item.dataset.key = key;
  if (view) {
    state.views.set(key, view);
    item.dataset.view = "1";
  }
  // what's showing on the right is what's selected on the left: the Calendar, To Do, Contacts or
  // the mailbox
  const page = document.body.classList.contains("calendar-mode") ? "cal:all" : document.body.classList.contains("todo-mode") ? "todo:all" : state.contactsOn ? "contacts:all" : null;
  if (page ? key === page : state.list?.key === key) item.classList.add("on");
  const twist = el("span", "twist");
  if (children) twist.append(icon(open ? "chevron-down" : "chevron-right"));
  // its count, and its unread in bold: "4,593 (6)"
  const count_ = el("span", "f-count");
  const total = el("span", "f-total", count ? number.format(count) : "");
  if (count) {
    total.dataset.full = number.format(count);
    total.dataset.short = compactNumber.format(count);
  }
  count_.append(total);
  if (unread) {
    const u = el("b", "f-unread", `(${number.format(unread)})`);
    u.dataset.full = `(${number.format(unread)})`;
    u.dataset.short = `(${compactNumber.format(unread)})`;
    count_.append(u);
    item.classList.add("has-unread");
  }
  item.append(twist, icon(iconName));
  if (scope) item.append(searchToggle(scope, name));
  if (pin) item.append(pinToggle(pin, name));
  item.append(el("span", "f-name", name), count_);
  item.title = tip || name;
  $("folders").append(item);
  return open;
}

/** The sidebar's counts give way to the names: each row whose name doesn't fit shows its
 *  count short, then none. Done after every redraw and whenever the pane's width changes. */
const compactNumber = numberFormat({ notation: "compact", maximumFractionDigits: 1 });
function fitCounts() {
  const rows = [...$("folders").querySelectorAll(".folder")]
    .map((f) => [f.querySelector(".f-name"), f.querySelector(".f-total"), f.querySelector(".f-unread")])
    .filter(([name, total, unread]) => name && (total?.dataset.full || unread));
  // (written, then read, all rows at once: a few layouts in all, however many rows); the
  // total gives way first, the unread last
  for (const [, total, unread] of rows) {
    for (const part of [total, unread]) {
      if (part?.dataset.full) {
        part.textContent = part.dataset.full;
        part.hidden = false;
      }
    }
  }
  const cut = rows.filter(([name]) => name.scrollWidth > name.clientWidth);
  for (const [, total, unread] of cut) {
    if (total?.dataset.full) total.textContent = total.dataset.short;
    if (unread) unread.textContent = unread.dataset.short;
  }
  const still = cut.filter(([name]) => name.scrollWidth > name.clientWidth);
  for (const [, total] of still) if (total) total.hidden = true;
  for (const [, , unread] of still.filter(([name]) => name.scrollWidth > name.clientWidth)) if (unread) unread.hidden = true;
}
let fitting = 0;
function fitCountsSoon() {
  if (!fitting) fitting = requestAnimationFrame(() => { fitting = 0; fitCounts(); });
}
new ResizeObserver(fitCountsSoon).observe($("folders"));
new MutationObserver(fitCountsSoon).observe($("folders"), { childList: true });

// ------------------------------------------------------------------ mailboxes shown at the top

/** Mailboxes shown at the top. Kept as each
 *  folder's account address and path (setting `pinned-folders`), so they carry to the other
 *  computers and survive a library rebuilt. */
state.pinned = [];
const PIN_SVG = `<svg viewBox="0 0 16 16" width="12" height="12" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M8 13.5V2.8"/><path d="M3.4 7.2L8 2.6l4.6 4.6"/></svg>`;
const pinKey = (address, path) => `${(address || "").toLowerCase()}|${path}`;
function pinned(address, path) {
  return state.pinned.some((p) => pinKey(p.address, p.path) === pinKey(address, path));
}

/** A folder row's up arrow: a click shows it at the top, or takes it away from there. */
function pinToggle(pin, name) {
  const on = pinned(pin.address, pin.path);
  const b = el("button", `f-pin${on ? " on" : ""}`);
  b.type = "button";
  b.innerHTML = PIN_SVG;
  b.title = on ? `${name} is shown at the top, below All Mail. Click to take it away from there.` : `Show ${name} at the top, below All Mail`;
  b.setAttribute("aria-label", `${name}: ${on ? "shown at the top" : "not shown at the top"}`);
  b.setAttribute("aria-pressed", String(on));
  for (const ev of ["mousedown", "dblclick"]) b.addEventListener(ev, (e) => e.stopPropagation());
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    setPinned(pin.address, pin.path, !on, name);
  });
  return b;
}

async function setPinned(address, path, on, name) {
  const key = pinKey(address, path);
  state.pinned = state.pinned.filter((p) => pinKey(p.address, p.path) !== key);
  if (on) state.pinned.push({ address, path });
  try { await invoke("set_setting", { key: "pinned-folders", value: JSON.stringify(state.pinned) }); }
  catch (err) { showError("Showing it at the top", err); }
  renderSidebar();
  status(on ? `${name} is shown at the top, below All Mail.` : `${name} isn't shown at the top any more.`);
}

async function loadPinned() {
  try { state.pinned = JSON.parse((await invoke("setting", { key: "pinned-folders" })) || "[]"); } catch { state.pinned = []; }
  if (!Array.isArray(state.pinned)) state.pinned = [];
  renderSidebar();
}

/** The pinned mailboxes, each found in its account's tree: rows just below All Mail. */
function renderPinned() {
  const rows = [];
  for (const p of state.pinned) {
    const a = (state.accounts?.accounts || []).find((x) => (x.address || "").toLowerCase() === (p.address || "").toLowerCase());
    if (!a) continue;
    let node = folderTree(a);
    for (const part of p.path.split("/")) node = node?.children.get(part);
    if (!node?.folders.length) continue;
    rows.push({ a, node });
  }
  // the folder's name, with its account's when two shown have the same name
  const names = rows.map(({ node }) => node.name.toLowerCase());
  for (const { a, node } of rows) {
    const twice = names.filter((n) => n === node.name.toLowerCase()).length > 1;
    sideItem({
      key: `pin:${node.key}`, depth: 0, name: twice ? `${node.name} (${a.shown})` : node.name, iconName: folderIcon(node.name, false),
      count: node.messages, unread: node.unread, cls: "pinned",
      pin: { address: a.address, path: node.path },
      tip: `${a.shown} › ${node.path}\n${number.format(node.messages)} messages (shown at the top: the up arrow takes it away)`,
      view: { kind: "folder", folders: node.folders, title: `${a.shown}: ${node.path}` },
    });
  }
}

// ------------------------------------------------------------------ which mailboxes search looks in

/** Search on or off per mailbox: a magnifying glass
 *  on Accounts, Shared Mailboxes, each account and each folder; struck through = left out of
 *  search. Everything stays indexed; searches just leave those messages out (search_scope.rs),
 *  unless Include all mailboxes is on beside the search box. */
state.searchScope = { switches: {}, excluded: [] };
state.searchExcluded = new Set();
state.searchEverywhere = false;

const GLASS_SVG = (off, bang) => `<svg viewBox="0 0 16 16" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><circle cx="6.6" cy="6.6" r="4.6"/><path d="M10.1 10.1l4.3 4.3"/>${off ? '<path d="M1.6 14.4L14.4 1.6" stroke="#d32f2f" stroke-width="1.9"/>' : ""}${bang ? '<path d="M6.6 4.1v3" stroke-width="1.6"/><circle cx="6.6" cy="9.2" r=".55" fill="currentColor" stroke="none"/>' : ""}</svg>`;

function sectionSearched(section) {
  return state.searchScope.switches[section] ?? true;
}
function accountSearched(a) {
  return state.searchScope.switches[`account:${a.id}`] ?? sectionSearched(a.kind === "graph-shared" ? "shared" : "accounts");
}

/** A row's magnifying glass: a click turns search on or off there (and for everything under it
 *  that has no switch of its own). */
function searchToggle(scope, name) {
  const b = el("button", `f-search${scope.searched ? "" : " off"}`);
  b.type = "button";
  b.innerHTML = GLASS_SVG(!scope.searched, false);
  b.title = scope.searched
    ? `${name} is searched. Click to leave it out of search (and what's under it, unless you switch those back on).`
    : `${name} is left out of search: its mail is still kept and indexed, but searches don't show it. Click to search it again.`;
  b.setAttribute("aria-label", `${name}: ${scope.searched ? "searched" : "left out of search"}`);
  b.setAttribute("aria-pressed", String(!scope.searched));
  for (const ev of ["mousedown", "dblclick"]) b.addEventListener(ev, (e) => e.stopPropagation());
  b.addEventListener("click", (e) => {
    e.stopPropagation();
    setSearched(scope.keys, !scope.searched, name);
  });
  return b;
}

async function setSearched(keys, searched, name) {
  try {
    for (const key of keys) state.searchScope = await invoke("search_scope_set", { key, searched });
  } catch (err) { showError("Changing what search looks in", err); return; }
  state.searchExcluded = new Set(state.searchScope.excluded);
  renderSidebar();
  showEverywhereButton();
  if (state.searchExcluded.size) invoke("search_warm").catch(() => {});
  status(searched ? `${name} is searched again.` : `${name} is left out of search (its mail is still kept). The magnifying glass beside the search box includes it in one search.`);
  if (state.list?.kind === "search") runSearch();
}

async function loadSearchScope() {
  try { state.searchScope = await invoke("search_scope_get"); } catch { return; }
  state.searchExcluded = new Set(state.searchScope.excluded);
  showEverywhereButton();
  renderSidebar();
  // (the search's connection works out what to leave out now, not at the first search)
  if (state.searchExcluded.size) invoke("search_warm").catch(() => {});
}

/** Beside the search box (only while some mailbox is left out): a magnifying glass with "!",
 *  gray while searches leave those mailboxes out, bold and colored while they include them. */
function showEverywhereButton() {
  const b = $("search-all");
  const left = state.searchExcluded.size;
  b.hidden = !left;
  if (!left) state.searchEverywhere = false;
  b.classList.toggle("on", state.searchEverywhere);
  b.innerHTML = GLASS_SVG(false, true);
  b.setAttribute("aria-pressed", String(state.searchEverywhere));
  b.title = state.searchEverywhere
    ? "Include all mailboxes: on. Searches look in every mailbox, also the ones you left out. Click to leave those out again."
    : `Include all mailboxes: off. ${number.format(left)} ${left === 1 ? "folder is" : "folders are"} left out of search (the struck-through magnifying glasses on the left). Click to search them too.`;
}
$("search-all").addEventListener("click", () => {
  state.searchEverywhere = !state.searchEverywhere;
  showEverywhereButton();
  if ($("query").value.trim()) runSearch();
});

function renderSidebar() {
  const box = $("folders");
  box.replaceChildren();
  state.views = new Map();
  // (Mailbox ▸ In / Junk / Trash, open now or opened last: still a view after the sidebar is drawn)
  for (const key of new Set([state.list?.key, store.get("lastView", "")])) {
    if (key?.startsWith("#role:")) roleView(key.slice(6));
  }
  const total = state.accounts.total;
  // contacts: at the top, above the mail, each account's address books under it;
  // a click opens the Address Book on them
  const books = state.cardCounts || [];
  if (books.length) {
    const total = books.reduce((n, b) => n + b[3], 0);
    const contactsOpen = sideItem({
      key: "contacts:all", depth: 0, name: "Contacts", iconName: "address-book", count: total, children: true, cls: "accounts",
      tip: `${number.format(total)} contacts in ${books.length} address books (click: the Address Book, Ctrl+L)`,
    });
    if (state.contactsOn) $("folders").lastElementChild.classList.add("on");
    if (contactsOpen) {
      for (const [account, address, book, count] of books) {
        sideItem({ key: `contacts:${account}:${book}`, depth: 1, name: books.filter((b) => b[0] === account).length > 1 ? `${address} › ${book}` : address, iconName: "address-book", count, tip: `${address} › ${book}: ${number.format(count)} contacts` });
      }
    }
  }
  // the calendars (calendar.js), under Contacts
  window.calendarSidebar?.();
  // To Do (todo.js), under the calendar
  window.todoSidebar?.();
  // the Inbox: every one of your own accounts' Inboxes together (not shared mailboxes, not
  // the Online Archive's old Inbox), each message once
  const ownIds = new Set((state.accounts?.accounts || []).filter((a) => a.kind !== "graph-shared").map((a) => a.id));
  const inboxes = state.folders.filter((f) => f.path.toLowerCase() === "inbox" && ownIds.has(f.account_id));
  if (inboxes.length) {
    // (classic Eudora's name in Mailboxes mode)
    const inName = mailboxesOn() ? "In" : "Inbox";
    sideItem({
      key: "inbox", depth: 0, name: inName, iconName: "inbox", count: inboxes.reduce((n, f) => n + f.messages, 0), cls: "all",
      tip: `Everything in the Inbox of ${inboxes.length === 1 ? "your account" : `your ${inboxes.length} accounts, together`}`,
      view: { kind: "label", folders: inboxes.map((f) => f.id), title: inName },
    });
  }
  // the Out mailbox, whenever something waits in it: its count; red when one couldn't be sent. A
  // click opens it. (in Mailboxes mode they're in the Mailboxes tree's Out, with the mail sent,
  // as classic Eudora kept both in one mailbox)
  const waiting = state.outbox || [];
  if (waiting.length && !mailboxesOn()) {
    const failed = waiting.filter((q) => q.state === "failed").length;
    sideItem({
      key: "out:open", depth: 0, name: failed ? `Out: ${failed} not sent` : "Out", iconName: "paper-plane", count: waiting.length, cls: failed ? "all out-failed" : "all",
      tip: failed ? `${failed} of ${waiting.length} waiting messages couldn't be sent (click to see why and change them)` : `${waiting.length} messages waiting to be sent (click: the Out mailbox, Ctrl+0)`,
    });
  }
  // what was sorted away lately: above the filtered Inbox
  sideItem({
    key: "recent", depth: 0, name: "Other Recent Mail", iconName: "clock", count: state.recentTotal ?? 0, cls: "all",
    tip: `What the spam filter and your rules sorted out of the Inbox in the last ${recentHours()} hours (marketing, notifications, mailing lists), without spam. Settings ▸ Appearance ▸ Message list sets the hours.`,
    view: { kind: "recent", folders: [], title: "Other Recent Mail" },
  });
  // the default view: what the filter leaves for the Inbox, in every account
  sideItem({
    key: "filtered", depth: 0, name: "All Mail - Filtered", iconName: "inbox", count: state.filteredTotal ?? 0, cls: "all",
    tip: "Your mail in every account, without spam, marketing, notifications, mailing lists, trash, drafts or what you sent",
    view: { kind: "filtered", folders: [], title: "All Mail - Filtered" },
  });
  sideItem({ key: "all", depth: 0, name: "All Mail", iconName: "layer-group", count: total, cls: "all", tip: `Every message in every account, once: ${number.format(total)}`, view: { kind: "all", folders: [], title: "All Mail" } });
  // the mailboxes shown at the top, just below All Mail
  renderPinned();

  if (state.organize === "labels") {
    for (const label of labelList()) {
      const key = `label:${label.name.toLowerCase()}`;
      sideItem({
        key, depth: 0, name: label.name, iconName: "tag", count: label.messages,
        tip: `${label.name}: the folders of this name in every account (${label.folders.length})`,
        view: { kind: "label", folders: label.folders, title: label.name },
      });
    }
    return;
  }

  // Synthetic Views across the mailboxes chosen for them
  if (sideItem({ key: "#views", depth: 0, name: "Views", iconName: "rectangle-list", children: true, tip: "Receipts, Invoices, Renewals, Bank Transactions, New Accounts, 2FA codes: messages wherever they're filed" })) {
    addViews("combined", 1);
  }

  // Mailboxes mode (core/mailboxes.rs): one tree for every account, as classic Eudora's
  // Mailboxes window, in place of Accounts
  if (mailboxesOn()) {
    const tree = mailboxesTree();
    const open = sideItem({
      key: "#mbx", depth: 0, name: "Mailboxes", iconName: "inbox", count: tree.total, children: tree.children.size > 0, cls: "accounts",
      tip: "Every account's mailboxes together, one of each name, as classic Eudora kept them (Settings ▸ Organizing ▸ Mailboxes)",
    });
    if (open) {
      const add = (node, depth) => {
        for (const child of mailboxOrder(node)) {
          const childOpen = state.open.has(child.key);
          // Out holds the mail sent and, above it, what waits to be sent (classic Eudora's Q)
          const out = child.key === OUT_KEY;
          const waiting = out ? state.outbox || [] : [];
          const failed = waiting.filter((q) => q.state === "failed").length;
          sideItem({
            key: child.key, depth, name: failed ? `Out: ${failed} not sent` : child.name, iconName: out ? "paper-plane" : folderIcon(child.name, childOpen && child.children.size),
            count: (childOpen || !child.children.size ? child.messages : child.total) + waiting.length, unread: childOpen || !child.children.size ? child.unread : child.unreadTotal,
            children: child.children.size > 0,
            cls: failed ? "out-failed" : undefined,
            tip: out
              ? `Out: ${number.format(child.messages)} messages sent${waiting.length ? `; ${waiting.length} waiting to be sent${failed ? `, ${failed} of them not sent (open it to see why)` : ""}` : ""}`
              : `${child.path}: ${number.format(child.messages)} messages, from ${child.accounts.size === 1 ? "one account" : `${child.accounts.size} accounts`}`,
            // (an Out with nothing sent yet lists no messages: folder -1 is no folder)
            view: child.folders.length ? { kind: "folder", folders: child.folders, title: child.path } : out ? { kind: "label", folders: [-1], title: "Out" } : null,
          });
          if (childOpen) add(child, depth + 1);
        }
      };
      add(tree, 1);
    }
    const sharedOnes = state.accounts.accounts.filter((a) => a.kind === "graph-shared");
    if (sharedOnes.length && sideItem({ key: "#shared", depth: 0, name: "Shared Mailboxes", iconName: "users", count: sharedOnes.reduce((n, a) => n + a.messages, 0), children: true, cls: "accounts", scope: { keys: ["shared"], searched: sectionSearched("shared") } })) {
      for (const a of sharedOnes) renderAccount(a, 1, false);
    }
    return;
  }

  const accountsOpen = sideItem({
    key: "#accounts", depth: 0, name: "Accounts", iconName: "users", count: total, children: true, cls: "accounts",
    tip: `${state.accounts.accounts.length} accounts, ${number.format(total)} messages (each counted once)`,
    scope: { keys: ["accounts"], searched: sectionSearched("accounts") },
  });
  const own = state.accounts.accounts.filter((a) => a.kind !== "graph-shared");
  const sharedOnes = state.accounts.accounts.filter((a) => a.kind === "graph-shared");
  if (accountsOpen) for (const a of own) renderAccount(a, 1, true);
  // shared mailboxes: a section of their own below Accounts, each active
  // (downloaded in the background) or inactive (looked at only when opened and Check Mail is
  // clicked there); right-click one to choose
  if (sharedOnes.length) {
    const sharedOpen = sideItem({
      key: "#shared", depth: 0, name: "Shared Mailboxes", iconName: "users", count: sharedOnes.reduce((n, a) => n + a.messages, 0), children: true, cls: "accounts",
      scope: { keys: ["shared"], searched: sectionSearched("shared") },
      tip: `${sharedOnes.length} shared mailboxes. Right-click one to make it active (downloaded in the background) or inactive (checked only when you open it and click Check Mail).`,
    });
    if (sharedOpen) for (const a of sharedOnes) renderAccount(a, 1, false);
  }
}

/** The sidebar's contact counts (read on the slow connection; drawn when they come). */
async function loadCardCounts() {
  try {
    state.cardCounts = await invoke("card_counts");
    renderSidebar();
  } catch { /* (no address book yet) */ }
}

async function loadSharedNoAccess() {
  try { state.sharedNoAccess = JSON.parse((await invoke("setting", { key: "shared-no-access" })) || "[]"); } catch { state.sharedNoAccess = []; }
}

/** Whether Eleonora found the user can no longer open this shared mailbox (kept, not checked). */
function sharedNoAccess(accountId) {
  const a = state.accounts?.accounts.find((x) => x.id === accountId);
  return a?.kind === "graph-shared" && (state.sharedNoAccess || []).some((s) => s.toLowerCase() === (a.address || "").toLowerCase());
}

/** Whether a shared mailbox is inactive (not downloaded in the background). */
function sharedInactive(accountId) {
  const a = state.accounts?.accounts.find((x) => x.id === accountId);
  return a?.kind === "graph-shared" && !(state.sharedActive || []).some((s) => s.toLowerCase() === (a.address || "").toLowerCase());
}

/** The accounts and shared mailboxes checked only when asked (Never / Manual: lowercase
 *  addresses), read with the check intervals. */
async function loadCheckManual() {
  try {
    const c = await invoke("check_every_get");
    state.checkManual = Object.entries(c.accounts || {}).filter(([, m]) => m === 0).map(([a]) => a.toLowerCase());
  } catch { state.checkManual = state.checkManual || []; }
}

/** Whether an account (or shared mailbox) is checked only when asked: Check Now. */
function checkManual(accountId) {
  const a = state.accounts?.accounts.find((x) => x.id === accountId);
  return Boolean(a?.address) && (state.checkManual || []).includes(a.address.toLowerCase());
}

/** The accounts a mailbox can be checked in (a server to check). */
const CHECKED_KINDS = ["graph", "graph-shared", "imap", "pop3", "gmail"];

/** Check Now (a mailbox's right-click menu): the download checks just these folders (or the
 *  whole account, for an account's own row) at once, whatever their interval; its progress shows
 *  in the status bar in numbers. */
async function checkNow(folders, account, label) {
  if (pauseMode === "all") {
    status(tx("Downloading is paused: Resume to check for mail."));
    return;
  }
  try {
    const running = await invoke("check_now", { folders, accounts: account ? [account] : [] });
    const what = account
      ? tx("Checking {name} for new mail now… New messages show up as they arrive.", { name: label })
      : tx("Checking {name} for new mail now ({n} mailboxes)… New messages show up as they arrive.", { name: label, n: number.format(folders.length) });
    status(running ? what : tx("Check Now is waiting for the download to start; it checks {name} as soon as it runs.", { name: label }));
    setTimeout(() => refresh(true), 5000);
    setTimeout(() => refresh(true), 20000);
  } catch (err) { showError(tx("Check Now"), err); }
}

/** Never / Manual turned on or off for an account or shared mailbox (off: the interval it had). */
async function setCheckManual(a, manual) {
  try {
    await invoke("check_manual_set", { address: a.address, manual });
    await loadCheckManual();
    renderSidebar();
    status(manual
      ? tx("{name} is checked only when you ask: right-click it (or one of its mailboxes) and choose Check Now.", { name: a.shown || a.address })
      : tx("{name} is checked automatically again, at the interval it had.", { name: a.shown || a.address }));
    if ($("prefs").open) openPrefs();
  } catch (err) { showError(tx("Check interval"), err); }
}

/** Settings ▸ Accounts: the accounts and shared mailboxes checked only when asked, listed under
 *  the accounts (none: nothing shown). */
function showCheckManualList() {
  let box = $("p-check-manual");
  if (!box) {
    box = el("p", "p-note");
    box.id = "p-check-manual";
    $("p-accounts").after(box);
  }
  const names = (state.checkManual || []).map((addr) => state.accounts?.accounts.find((a) => (a.address || "").toLowerCase() === addr)?.shown || addr);
  box.hidden = !names.length;
  box.textContent = names.length
    ? tx("Checked only when you ask (Never / Manual): {names}. Right-click one in the sidebar, or one of its mailboxes, and choose Check Now; changes you make in them still go to the server.", { names: listFormat().format(names) })
    : "";
}

/** One account in the sidebar: its folder tree (and, for the user's own, its Views). */
function renderAccount(a, depth, withViews) {
  {
    const tree = folderTree(a);
    const inactive = sharedInactive(a.id);
    const noAccess = sharedNoAccess(a.id);
    // (checked only when asked: a small "(manual)" after its name)
    const manual = checkManual(a.id);
    // (an account whose last check failed: red, with why, while it fails; offline excepted)
    const failing = accountFailing(a.address);
    const open = sideItem({
      key: `#${a.id}`, depth, name: noAccess ? `${a.shown} (no access)` : inactive ? `${a.shown} (inactive)` : manual ? tx("{name} (manual)", { name: a.shown }) : a.shown, iconName: "envelope", count: a.messages, children: tree.children.size > 0,
      cls: `${inactive || noAccess ? "account inactive" : "account"}${manual ? " check-manual" : ""}${failing ? " out-failed" : ""}`,
      scope: { keys: [`account:${a.id}`], searched: accountSearched(a) },
      tip: accountTip(a) + (failing ? `\nCan't be checked since ${whenText(failing.since * 1000)}: ${failing.error}` : "") + (noAccess ? "\nNo access: you can no longer open this mailbox. Its mail already here stays; Eleonora doesn't check it any more. Right-click to remove it." : a.kind === "graph-shared" ? (inactive ? "\nInactive: not downloaded; open a folder and click Check Mail to bring it up to date. Right-click to make it active." : "\nActive: downloaded in the background. Right-click to make it inactive.") : "") + (manual ? `\n${tx("Checked only when you ask (Never / Manual): right-click and choose Check Now.")}` : ""),
    });
    if (!open) return;
    const add = (node, depth) => {
      const children = [...node.children.values()].sort((x, y) => x.name.localeCompare(y.name, undefined, { numeric: true, sensitivity: "base" }));
      for (const child of children) {
        const childOpen = state.open.has(child.key);
        const shownCount = childOpen || !child.children.size ? child.messages : child.total;
        const shownUnread = childOpen || !child.children.size ? child.unread : child.unreadTotal;
        sideItem({
          key: child.key, depth, name: child.name, iconName: folderIcon(child.name, childOpen && child.children.size),
          count: shownCount, unread: shownUnread, children: child.children.size > 0,
          scope: child.folders.length ? { keys: child.folders.map((f) => `folder:${f}`), searched: !child.folders.every((f) => state.searchExcluded.has(f)) } : null,
          pin: child.folders.length && a.address ? { address: a.address, path: child.path } : null,
          tip: `${a.shown} › ${child.key.slice(child.key.indexOf("/") + 1)}\n${number.format(child.messages)} messages here, ${number.format(child.total)} with the folders inside`,
          view: child.folders.length ? { kind: "folder", folders: child.folders, title: `${a.shown}: ${child.path}` } : null,
        });
        if (childOpen) add(child, depth + 1);
      }
    };
    add(tree, depth + 1);
    // this mailbox's own views
    if (withViews && sideItem({ key: `#${a.id}/#views`, depth: depth + 1, name: "Views", iconName: "rectangle-list", children: true, tip: `Receipts, Invoices… in ${a.shown}` })) {
      addViews(a.id, depth + 2, a.shown);
    }
  }
}

// right-click on a shared mailbox: active or inactive
/** The folders a sidebar row stands for, with everything under it in the tree: an account's
 *  every folder, a folder's own and its subfolders' (the Online Archive's side too). */
function foldersUnder(key) {
  const m = /^#(\d+)(?:\/(.+))?$/.exec(key || "");
  if (!m || m[2]?.startsWith("#")) return [];
  const account = Number(m[1]);
  const path = m[2];
  return state.folders
    .filter((f) => f.account_id === account)
    .filter((f) => {
      if (!path) return true;
      const shown = shownPath(f.path);
      return shown === path || shown.startsWith(`${path}/`);
    })
    .map((f) => f.id);
}

/** Mark All as Read: the numbers and rows on screen at once; the messages marked in the
 *  background, a batch at a time (the window never waits), then the servers told. */
async function markAllRead(key, label) {
  const folders = foldersUnder(key);
  const unread = folders.reduce((n, f) => n + (state.unread.get(f) || 0), 0);
  if (!folders.length) return;
  if (unread > 500 && !(await askYesNo("Mark All as Read", `Mark ${number.format(unread)} unread messages in ${label} and the folders under it as read? Microsoft 365 and your mail servers are told in the background.`, "Mark them read"))) return;
  for (const f of folders) state.unread.delete(f);
  renderSidebar();
  const inThem = new Set(folders);
  const shown = [...(state.list?.rows.values() || [])].filter((r) => r.flags & UNREAD && (r.labels || []).some(([f]) => inThem.has(f)));
  patchRows(shown.map((r) => r.id), (r) => { r.flags &= ~UNREAD; });
  status(`Marking ${unread ? number.format(unread) : "the"} unread messages in ${label} as read, in the background…`);
  try {
    const n = await invoke("mark_folders_read", { folders });
    status(`${number.format(n)} ${n === 1 ? "message" : "messages"} in ${label} marked read; the servers are told in the background (Tools ▸ Activity).`);
  } catch (err) { showError("Marking all as read", err); }
  recountUnread(true);
}

const folderMenu = el("div", "popup-menu");
folderMenu.hidden = true;
document.body.append(folderMenu);
document.addEventListener("click", (e) => { if (!folderMenu.contains(e.target)) folderMenu.hidden = true; });

$("folders").addEventListener("contextmenu", async (e) => {
  const item = e.target.closest(".folder");
  const key = item?.dataset.key || "";
  // a calendar: its color (calendar.js)
  if (window.calendarContext?.(key, e)) return;
  if (window.todoContext?.(key, e)) return;
  const id = Number(key.match(/^#(\d+)$/)?.[1]);
  const a = state.accounts?.accounts.find((x) => x.id === id);
  const label = item?.querySelector(".f-name")?.textContent || "this folder";
  const items = [];
  if (foldersUnder(key).length) items.push(["Mark All as Read", () => markAllRead(key, label)]);
  if (a?.kind === "graph-shared") items.push([sharedInactive(a.id) ? "Make it active…" : "Make it inactive…", () => sharedChoice(a)]);
  // the Shared Mailboxes heading (and each shared mailbox) opens their page of Settings
  if (key === "#shared" || a?.kind === "graph-shared") items.push([tx("Shared Mailbox Settings…"), () => openPrefs("shared")]);
  // Check Now on any mailbox (just its own folders; an account's row, the whole account), and
  // Never / Manual on an account or shared mailbox
  {
    const m = /^#(\d+)(?:\/(.+))?$/.exec(key);
    const owner = m && !m[2]?.startsWith("#") && state.accounts?.accounts.find((x) => x.id === Number(m[1]));
    if (owner && owner.address && CHECKED_KINDS.includes(owner.kind)) {
      const own = m[2] ? (state.views.get(key)?.folders || []) : [];
      if (!m[2] || own.length) items.push([tx("Check Now"), () => checkNow(own, m[2] ? null : owner.address, m[2] ? `${owner.shown}: ${m[2]}` : owner.shown)]);
      if (!m[2] && owner.kind === "pop3") items.push([tx("Mail on Server…"), () => mailOnServer(owner.address)]);
      if (!m[2]) {
        const on = checkManual(owner.id);
        items.push([`${on ? "✓ " : ""}${tx("Check Manually Only")}`, () => setCheckManual(owner, !on)]);
      }
    }
  }
  // mailboxes made, renamed and deleted, here and on the server
  const fm = /^#(\d+)(?:\/(.+))?$/.exec(key);
  if (fm && !fm[2]?.startsWith("#")) {
    const account = Number(fm[1]);
    const path = fm[2] || "";
    items.push([path ? "New Mailbox Inside…" : "New Mailbox…", () => newMailboxIn(account, path)]);
    const whole = !path && state.accounts?.accounts.find((x) => x.id === account);
    if (whole && whole.kind !== "graph-shared" && whole.kind !== "dav") {
      if (whole.kind === "imap" || whole.kind === "pop3") items.push(["Account Settings…", () => openAccount(whole.address)]);
      items.push(["Remove Account…", () => removeAccount(whole)]);
    }
    const own = path && state.folders.find((f) => f.account_id === account && f.path === path);
    if (own && !specialFolder(path)) {
      items.push(["Rename…", () => renameMailbox(own, key)]);
      items.push(["Move Mailbox To…", () => moveMailbox(own, key)]);
      items.push(["Delete…", () => deleteMailbox(own, key)]);
    }
  }
  if (!items.length) return;
  e.preventDefault();
  folderMenu.replaceChildren(...items.map(([text, act]) => {
    const b = el("button", "", text);
    b.addEventListener("click", () => { folderMenu.hidden = true; act(); });
    return b;
  }));
  folderMenu.hidden = false;
  folderMenu.style.left = `${Math.min(e.clientX, innerWidth - folderMenu.offsetWidth - 8)}px`;
  folderMenu.style.top = `${Math.min(e.clientY, innerHeight - folderMenu.offsetHeight - 8)}px`;
});

/** The server's own top-level folders (never renamed or deleted; the core checks too). */
const SPECIAL_FOLDERS = ["inbox", "sent items", "sent", "sent messages", "drafts", "deleted items", "deleted messages", "trash", "junk email", "junk", "spam", "outbox", "out",
  "archive", "conversation history", "sync issues", "rss feeds", "rss subscriptions", "calendar", "contacts", "tasks", "notes", "journal", "online archive"];
function specialFolder(path) {
  return path.startsWith("Online Archive") || (!path.includes("/") && SPECIAL_FOLDERS.includes(path.toLowerCase()));
}

/** A mailbox made inside another (or at the account's top), here and on the server. */
async function newMailboxIn(account, path) {
  const name = (await askText(path ? `New Mailbox in ${path}` : "New Mailbox", "Name (use / for levels inside it)", ""))?.trim();
  if (!name) return;
  try {
    await invoke("folder_create", { account, path: path ? `${path}/${name}` : name });
    state.open.add(`#${account}`);
    if (path) state.open.add(`#${account}/${path}`);
    await refresh(true);
    status(`Made ${path ? `${path}/` : ""}${name}${serverNote(account)}.`);
  } catch (err) { showError("Making the mailbox", err); }
}

function serverNote(account) {
  const a = state.accounts?.accounts.find((x) => x.id === account);
  return a && ["graph", "graph-shared", "imap"].includes(a.kind) ? "; the server is changed in the background" : "";
}

/** Renames a mailbox (the folders inside go with it), here and on the server. */
async function renameMailbox(f, key) {
  const old = f.path.split("/").pop();
  const name = (await askText(`Rename ${old}`, "New name", old, "Rename"))?.trim();
  if (!name || name === old) return;
  try {
    const { path: to, rules } = await invoke("folder_rename", { folder: f.id, name });
    const newKey = `#${f.account_id}/${to}`;
    if (state.open.has(key)) state.open.add(newKey);
    await refresh(true);
    if (state.list?.key === key) openView(newKey);
    const filters = rules.length ? ` The filter${rules.length === 1 ? "" : "s"} ${listFormat().format(rules.map((r) => `“${r}”`))} now file${rules.length === 1 ? "s" : ""} into ${to}.` : "";
    status(`Renamed ${f.path} to ${to}${serverNote(f.account_id)}.${filters}`);
  } catch (err) { showError("Renaming the mailbox", err); }
}

/** Moves a mailbox, with the folders inside, into another folder of its account or to the
 *  account's top level, here and on the server. */
async function moveMailbox(f, key) {
  const name = f.path.split("/").pop();
  const target = await pickFolder(`Move ${name} To`, "Move Here", { account: f.account_id, skip: f.path, top: true, manual: true });
  if (!target) return;
  const parent = target.top ? null : target.id;
  try {
    const { path: to, rules } = await invoke("folder_move", { folder: f.id, parent });
    if (to === f.path) { status(`${name} is already there.`); return; }
    const newKey = `#${f.account_id}/${to}`;
    state.open.add(`#${f.account_id}`);
    if (target.path && !target.top) state.open.add(`#${f.account_id}/${target.path}`);
    if (state.open.has(key)) state.open.add(newKey);
    await refresh(true);
    if (state.list?.key === key) openView(newKey);
    const filters = rules.length ? ` The filter${rules.length === 1 ? "" : "s"} ${listFormat().format(rules.map((r) => `“${r}”`))} now file${rules.length === 1 ? "s" : ""} into ${to}.` : "";
    status(`Moved ${f.path} to ${to}${serverNote(f.account_id)}.${filters}`);
  } catch (err) { showError("Moving the mailbox", err); }
}

/** Deletes a mailbox as Outlook does: into Deleted Items with its mail and folders. */
async function deleteMailbox(f, key) {
  const inside = foldersUnder(key);
  const count = inside.reduce((n, id) => n + (state.folders.find((x) => x.id === id)?.messages || 0), 0);
  const text = `${f.path}${inside.length > 1 ? ` and the ${inside.length - 1} mailbox${inside.length > 2 ? "es" : ""} inside it` : ""} (${number.format(count)} message${count === 1 ? "" : "s"}) go${inside.length > 1 ? "" : "es"} into Deleted Items, here${serverNote(f.account_id) ? " and on the server" : ""}. Empty Trash removes ${count === 1 ? "it" : "them"} for good.`;
  // (typed, so a slip of the mouse in the menu never deletes a mailbox)
  if (!(await askTyped(`Delete ${f.path.split("/").pop()}?`, text, "Yes", "Delete it"))) return;
  try {
    const to = await invoke("folder_delete", { folder: f.id });
    await refresh(true);
    if (state.list?.key === key) openView(to ? `#${f.account_id}/${to}` : "filtered");
    status(to ? `${f.path} is now in ${to}${serverNote(f.account_id)}.` : `${f.path} removed (it was empty, in the Trash).`);
  } catch (err) { showError("Deleting the mailbox", err); }
}

/** Takes an account out of Eleonora, after asking; the download removes its copies in the
 *  background. Nothing changes on the server. (Shared mailboxes: their own list.) */
async function removeAccount(a) {
  if (a.kind === "graph-shared") return sharedTick({ address: a.address }, { checked: false });
  const name = a.address || a.name;
  const n = a.messages || 0;
  const server = { imap: "the IMAP server", pop3: "the POP3 server", graph: "Microsoft's server", gmail: "Google's server" }[a.kind];
  const forgets = a.kind === "imap" || a.kind === "pop3"
    ? " Its server settings and saved passwords are forgotten on this computer."
    : a.kind === "graph" || a.kind === "gmail" ? " This computer is signed out of it." : "";
  const text = `It leaves the sidebar now, and ${n ? `the copies of its ${number.format(n)} message${n === 1 ? "" : "s"}` : "its mail"} on this computer ${n === 1 ? "is" : "are"} removed in the background (mail that's also in another of your accounts stays there).${forgets} `
    + (server ? `Nothing changes on ${server}: add the account again any time to download its mail again.` : "This account's mail exists only on this computer (imported files): it's gone for good unless you import it again or restore a backup.");
  if (!(await askYesNo(`Remove ${name} from Eleonora?`, text, "Remove it"))) return;
  try {
    await invoke("account_remove", { account: a.id });
    status(`${name} is being removed from Eleonora; Activity shows how far it is.${server ? ` Its mail stays on ${server}.` : ""}`);
  } catch (err) { showError("Removing the account", err); return; }
  if (state.list?.key?.startsWith(`#${a.id}`)) openView("filtered");
  await loadAccounts();
  renderSidebar();
  // (its copies go within seconds: the numbers follow)
  setTimeout(recountAfterChange, 5000);
  if ($("prefs").open) openPrefs();
}

/** A shared mailbox made active or inactive. */
async function sharedChoice(a) {
  const inactive = sharedInactive(a.id);
  const choice = await ask({
    title: a.shown,
    text: inactive
      ? "This shared mailbox is inactive: it isn't downloaded in the background. Open one of its folders and click Check Mail to bring that folder up to date."
      : "This shared mailbox is active: it's downloaded in the background with your own mail.",
    buttons: [
      { label: "Cancel", value: null },
      { label: "Remove from Eleonora…", value: "remove" },
      inactive ? { label: "Make it active", value: "active", primary: true } : { label: "Make it inactive", value: "inactive", primary: true },
    ],
  });
  if (!choice) return;
  if (choice === "remove") {
    const box = { checked: false };
    await sharedTick({ address: a.address }, box);
    return;
  }
  const list = (state.sharedActive || []).filter((s) => s.toLowerCase() !== (a.address || "").toLowerCase());
  if (choice === "active") list.push(a.address);
  try {
    await invoke("set_setting", { key: "shared-active", value: JSON.stringify(list) });
    state.sharedActive = list;
    renderSidebar();
    // made active: its folders and mail come in now, ahead of background work
    if (choice === "active") await invoke("check_now", { folders: [], accounts: [a.address] }).catch(() => {});
    status(choice === "active" ? tx("{name} is active: its folders and mail are coming in now.", { name: a.shown }) : `${a.shown} is inactive: it's no longer downloaded in the background.`);
  } catch (err) { showError("Changing the shared mailbox", err); }
}

function toggle(key) {
  state.open.has(key) ? state.open.delete(key) : state.open.add(key);
  store.set("openFolders", [...state.open]);
  renderSidebar();
}

$("folders").addEventListener("click", (e) => {
  const item = e.target.closest(".folder");
  if (!item) return;
  const key = item.dataset.key;
  if (key === "views:choose") { chooseViewMailboxes(); return; }
  if (key === "views:edit") { openPrefs("views"); return; }
  if (window.calendarClick?.(key, e)) return;
  if (window.todoClick?.(key, e)) return;
  // Contacts: the twist opens the list of address books, a click opens the Address Book
  if (key === "out:open") {
    openOutbox();
    return;
  }
  if (key.startsWith("contacts:") && !e.target.closest(".twist")) {
    const account = key === "contacts:all" ? null : Number(key.split(":")[1]);
    openAddressBook(account);
    return;
  }
  if (e.target.closest(".twist") || !item.dataset.view) {
    // a heading (an account, Accounts, Views, Shared Mailboxes) clicked from the Calendar, To Do
    // or Contacts: the mail comes back too; its arrow only opens or closes it
    if (!e.target.closest(".twist")) showMail();
    toggle(key);
    return;
  }
  openView(key);
});

/** Back to the mail from the Calendar, To Do or Contacts: the list that was open. */
function showMail() {
  if (!(document.body.classList.contains("calendar-mode") || document.body.classList.contains("todo-mode") || state.contactsOn)) return;
  window.closeCalendar?.();
  window.closeTodo?.();
  window.closeContacts?.();
  renderList(true);
}

$("folders").addEventListener("dblclick", (e) => {
  const item = e.target.closest(".folder");
  if (item && !e.target.closest(".twist") && item.dataset.view) toggle(item.dataset.key);
});
// A click on a mailbox brings the mailbox forward: the messages open inside step aside.
$("folders").addEventListener("click", (e) => {
  if (e.target.closest(".folder") && !e.target.closest(".twist")) showMailbox(false);
});

// ------------------------------------------------------------------ message list (virtual)

let rowHeight = 20;
const rowPool = new Map(); // index → element

function clearRows() {
  for (const e of rowPool.values()) e.remove();
  rowPool.clear();
}

function listCount(list) {
  return list.kind === "search" && !list.all ? list.rows.size : list.total;
}

/** Where each list was left, by its key, for this session: how far down it was scrolled and the message chosen in it. */
const listPlaces = new Map();

function setList(list) {
  // (a mailbox opened: shown again if one was closed)
  document.body.classList.remove("mailbox-closed");
  // the list being left: its place kept for when it's opened again
  const leaving = state.list;
  if (leaving?.key && leaving.kind !== "search") {
    listPlaces.set(leaving.key, { top: $("list").scrollTop, index: state.selected, id: leaving.rows?.get(state.selected)?.id ?? null });
  }
  // (another mailbox or a search opened: the quick filter lets go of the one it filtered)
  if (quickFilter?.base && list.key !== "quick-filter") {
    quickFilter.base = null;
    for (const id of ["qf-words", "qf-from", "qf-to"]) $(id).value = "";
  }
  $("list").setAttribute("aria-label", `Messages${list?.title ? `: ${list.title}` : ""}`);
  // (another list: its groups are made again when grouping is on)
  if (typeof grouping !== "undefined" && grouping.by && list.key !== grouping.key) setTimeout(() => groupList(grouping.by), 0);
  const hadChecks = Boolean($("list-head").querySelector('[data-key="check"]'));
  state.list = list;
  window.updateWinTabs?.();
  // (search results bring the check-box column with them, other lists take it away)
  if (skin().columns && hadChecks !== listColumns().some(([k]) => k === "check")) applySkin();
  if (list.kind !== "search") $("search-help").hidden = true;
  state.selected = -1;
  clearSelection();
  closeMessage();
  clearRows();
  $("list").scrollTop = 0;
  $("list-name").textContent = list.title;
  $("list-subs").hidden = !/(^|[/›] ?)(Notifications|Bulk|Marketing|Lists)\b/.test(list.title ?? "");
  renderOutWaiting();
  showListCount();
  renderList();
  const place = list.key && list.kind !== "search" ? listPlaces.get(list.key) : null;
  if (place && listCount(list) > 0) {
    // opened again this session: where it was left, the same message chosen once its row is read
    $("list").scrollTop = place.top;
    if (place.id != null) list.restore = place;
    renderList(true);
  } else if (bottomFirst() && listCount(list) > 0) {
    // (oldest first in a classic look: open at the bottom, its newest message shown once read)
    list.pickLast = true;
    scrollListToBottom();
    renderList(true);
  }
  renderSidebar();
}

function showListCount() {
  const list = state.list;
  $("list-count").textContent = list.kind === "search"
    ? `${number.format(list.total)} found${!list.all && list.total > list.rows.size ? `, newest ${number.format(list.rows.size)} listed` : ""}`
    : `${number.format(list.total)} messages`;
  // (more found than listed: Show All lists every one, a page at a time)
  const more = $("list-show-all");
  if (more) more.hidden = !(list.kind === "search" && !list.all && list.total > list.rows.size);
}

/** Mailbox ▸ Hide Mail I Sent in All Mail: on by default. */
state.hideSent = store.get("hideSent", true) !== false;

/** How many messages All Mail shows (without what you sent, when that's hidden). */
async function allMailTotal() {
  if (!state.hideSent) return state.accounts.total;
  try { return await invoke("count", { folders: [], hideSent: true }); } catch { return state.accounts.total; }
}

function toggleHideSent() {
  state.hideSent = !state.hideSent;
  store.set("hideSent", state.hideSent);
  status(state.hideSent
    ? "All Mail now leaves out mail you sent (from your own addresses, wherever it's filed). Mailbox ▸ Hide Mail I Sent in All Mail turns it off."
    : "All Mail now shows everything, mail you sent included.");
  if (state.list?.kind === "all") openView(state.list.key);
}

/** Opens a sidebar item's list (All Mail, a folder, a label). */
/** The open list's rows read again (its count changed, or it was shown from the cache): the
 *  rows on screen stay until the new ones come, then are drawn again (2026-10-18: they stayed as
 *  they were while the rows under them moved, so a click opened the message now in that place);
 *  the selection and the message shown are found again by id. */
function replaceRows(list, total) {
  // new mail comes in at the top (lists are newest first): every row moves down by that many. The
  // rows, the selection and the scroll move with it at once, so the message being read stays
  // where it is on screen and new mail slots in silently above it; the fresh rows then confirm
  // it, found by id (sorted by another column, new mail isn't at the top: found again by id only)
  const reading = !list.cached && !listSort().custom && (state.selected >= 0 || $("list").scrollTop > 0);
  // (oldest first in a classic look: new mail comes in at the bottom; at the bottom, the list
  // stays there and moves up)
  const box = $("list");
  if (bottomFirst() && box.scrollTop + box.clientHeight >= box.scrollHeight - rowHeight * 1.5) list.stickBottom = true;
  list.reselect = {
    ids: state.allSel ? null : [...state.sel].map((i) => list.rows.get(i)?.id).filter((id) => id != null),
    shown: list.rows.get(state.selected)?.id ?? state.messageId ?? null,
    // how far the rows moved is found from the first page: where the old top row is now (else
    // how many more there are); until then nothing on screen moves
    keep: reading,
    oldTop: list.rows.get(0)?.id ?? null,
    grew: list.total != null ? Math.max(0, total - list.total) : 0,
    shift: reading ? null : 0,
    // where the one shown should be now (its page is read next)
    expected: -1,
  };
  list.total = total;
  list.stale = list.rows;
  list.rows = new Map();
  for (const e of rowPool.values()) e.classList.add("stale");
  showListCount();
  if (reading) loadPage(0);
  else renderList(true);
  if (list.stickBottom) {
    scrollListToBottom();
    renderList(true);
  }
}

/** The first page of a refreshed list is in: the rows on screen, the selection and the scroll
 *  move down by the new mail above them, so what's on screen stays put. */
function settleShift(list) {
  const r = list.reselect;
  let shift = r.grew;
  for (const [i, row] of list.rows) {
    if (row.id === r.oldTop) { shift = i; break; }
  }
  r.shift = shift;
  if (shift > 0) {
    list.stale = new Map([...list.stale].map(([i, row]) => [i + shift, row]));
    for (const e of rowPool.values()) e.remove();
    rowPool.clear();
    if (!state.allSel) state.sel = new Set([...state.sel].map((i) => i + shift));
    if (state.selected >= 0) state.selected += shift;
    if (state.anchor >= 0) state.anchor += shift;
    $("list-space").style.height = `${listCount(list) * rowHeight}px`;
    $("list").scrollTop += shift * rowHeight;
  }
  r.expected = state.selected;
  if (r.expected >= 0) loadPage(Math.floor(r.expected / PAGE));
}

/** A folder opened: its newest mail fetched first, unless it's an inactive shared mailbox's
 *  (those only on Check Mail). */
function lookAtFolders(folders) {
  // (nor one checked only when asked: Check Now brings it up to date)
  const wanted = folders.filter((id) => {
    const account = state.folders.find((f) => f.id === id)?.account_id;
    return !sharedInactive(account) && !checkManual(account);
  });
  if (wanted.length) invoke("look_now", { folders: wanted }).catch(() => {});
}

/** All Mail - Filtered's count: the last one at once, counted again in the background (it reads
 *  every message: seconds), the list caught up and the number changed when it's in. */
/** Unread messages per folder: the last count at once (kept for the next start), counted again on the second
 *  connection every 10 minutes and soon after the user marks mail read or unread; marks made here
 *  change the numbers on screen at once. */
state.unread = new Map(store.get("unreadCounts", []) || []);
let unreadAt = 0;
let unreadCounting = false;
async function recountUnread(soon = false) {
  if (unreadCounting || (!soon && Date.now() - unreadAt < 600_000)) return;
  unreadCounting = true;
  unreadAt = Date.now();
  try {
    const counts = await invoke("unread_counts");
    state.unread = new Map(counts);
    try { store.set("unreadCounts", counts); } catch { /* (too big: this session only) */ }
    renderSidebar();
  } catch (err) { console.warn("unread counts", err); }
  finally { unreadCounting = false; }
}
/** Messages marked read (`by` < 0) or unread here: the folders' numbers at once. */
function adjustUnread(rows, by) {
  for (const row of rows) {
    for (const [folder] of row.labels || []) state.unread.set(folder, Math.max(0, (state.unread.get(folder) || 0) + by));
  }
  renderSidebar();
  clearTimeout(adjustUnread.timer);
  adjustUnread.timer = setTimeout(() => recountUnread(true), 30_000);
}
if (!READER) {
  setTimeout(() => recountUnread(true), 8000);
  setInterval(() => recountUnread(), 60_000);
}

state.filteredTotal = store.get("filteredTotal", null);
let filteredCounting = false;
function filteredTotal() {
  if (!filteredCounting) {
    filteredCounting = true;
    invoke("count", { folders: [], filtered: true })
      .then((n) => {
        const changed = n !== state.filteredTotal;
        state.filteredTotal = n;
        store.set("filteredTotal", n);
        const list = state.list;
        if (list?.kind === "filtered" && !list.cached && list.total !== n) replaceRows(list, n);
        if (changed) renderSidebar();
      })
      .catch((err) => console.warn("counting filtered", err))
      .finally(() => { filteredCounting = false; });
  }
  return state.filteredTotal ?? 1000;
}

/** Mail deleted, moved, or purged here (Empty Trash, an account removed): All Mail, All Mail -
 *  Filtered, Other Recent Mail, the accounts', and the Views' numbers counted again now, not at the
 *  next lazy recount. Counted in the background: each number changes when its count is in. */
let recountSoon = 0;
function recountAfterChange() {
  clearTimeout(recountSoon);
  // (several deletes in a row: counted once, a moment after the last)
  recountSoon = setTimeout(async () => {
    filteredTotal();
    recentTotal();
    try { await loadAccounts(); } catch { /* the old totals stay */ }
    lastRecount = 0;
    await recountLazily(false);
    renderSidebar();
  }, 400);
}

/** Recent Mail's hours: setting `recent-mail` = {hours, monday}; Saturday and Sunday take the usual hours. */
state.recentPrefs = { hours: 48, monday: 72 };
function recentHours(at = new Date()) {
  const p = state.recentPrefs;
  return at.getDay() === 1 ? p.monday : p.hours;
}
/** Where Recent Mail begins (seconds), to the 10 minutes, so its pages stay one list while it's open. */
function recentSince() {
  const now = Math.floor(Date.now() / 1000);
  return Math.floor((now - recentHours() * 3600) / 600) * 600;
}
async function loadRecentPrefs() {
  try {
    const v = JSON.parse((await invoke("setting", { key: "recent-mail" })) || "null");
    if (v) state.recentPrefs = { hours: Number(v.hours) || 48, monday: Number(v.monday) || 72 };
  } catch { /* the defaults */ }
}
state.recentTotal = store.get("recentTotal", null);
let recentCounting = false;
function recentTotal() {
  if (!recentCounting) {
    recentCounting = true;
    invoke("count", { folders: [], recent: recentSince() })
      .then((n) => {
        const changed = n !== state.recentTotal;
        state.recentTotal = n;
        store.set("recentTotal", n);
        const list = state.list;
        if (list?.kind === "recent" && !list.cached && list.total !== n) replaceRows(list, n);
        if (changed) renderSidebar();
      })
      .catch((err) => console.warn("counting recent mail", err))
      .finally(() => { recentCounting = false; });
  }
  return state.recentTotal ?? 100;
}

/** How many messages a list holds (All Mail - Filtered: the last count, recounted lazily). */
async function listTotal(list) {
  if (list.kind === "recent") return recentTotal();
  if (list.kind === "all") return allMailTotal();
  if (list.kind === "filtered") return filteredTotal();
  if (list.kind === "folder") return folderTotal(list.folders);
  return invoke("count", listArgs(list));
}

/** A list's size as already known, without asking the library: the folders' totals, the View's
 *  number in the sidebar, the last counts (an estimate until the exact count comes). */
function quickTotal(list) {
  if (list.kind === "all") return state.accounts?.total ?? 1000;
  if (list.kind === "filtered") return state.filteredTotal ?? 1000;
  if (list.kind === "recent") return state.recentTotal ?? 100;
  if (list.kind === "view") {
    const scope = list.accounts?.length === 1 ? list.accounts[0] : "combined";
    const found = (state.viewCounts.get(scope) || []).find((v) => v.key === list.view);
    return found?.messages ?? 200;
  }
  const ids = new Set(list.folders || []);
  const sum = state.folders.filter((f) => ids.has(f.id)).reduce((n, f) => n + (f.messages || 0), 0);
  return sum || 200;
}

/** A list shown from the cache, brought up to date: its count, then its rows. */
async function catchUpList(list) {
  const total = await listTotal(list);
  if (state.list !== list) return;
  list.cached = false;
  replaceRows(list, total);
  if (list.kind === "folder") lookAtFolders(list.folders);
}

// ------------------------------------------------------------------ the start-up cache

/** How long each start-up step took (ms since the page began), to see a slow one. */
const startTimes = [];
window.startTimes = startTimes;
function mark(step) {
  startTimes.push([step, Math.round(performance.now())]);
}

const CACHE_KEY = "startCache";
const CACHED_ROWS = 60;

/** Keeps what's on screen for the next start: the folders, the accounts, the open list's first rows. */
function saveCache() {
  const list = state.list;
  if (READER || !list || list.kind === "search" || !state.folders.length || !state.accounts) return;
  const rows = [];
  for (let i = 0; i < CACHED_ROWS && list.rows.has(i); i++) rows.push(list.rows.get(i));
  try {
    store.set(CACHE_KEY, { folders: state.folders, accounts: state.accounts, cards: state.cardCounts || [], shared: state.sharedActive || [], views: [...state.viewCounts], list: { key: list.key, total: list.total, rows } });
  } catch { /* (storage full or refused: the next start is simply slower) */ }
}

/** Opens the sidebar's branches above a mailbox (its account, the folders above it, Accounts or
 *  Shared Mailboxes), so it's drawn and can be opened; then draws the sidebar, unless `draw` is false. */
function revealView(key, draw = true) {
  if (!key?.startsWith("#")) return;
  const parts = key.split("/");
  for (let i = 1; i < parts.length; i++) state.open.add(parts.slice(0, i).join("/"));
  const account = (state.accounts?.accounts || []).find((a) => `#${a.id}` === parts[0]);
  state.open.add(account?.kind === "graph-shared" ? "#shared" : "#accounts");
  if (draw) renderSidebar();
}

/** What the window opens when the last mailbox isn't there (yet): the Inbox, else All Mail - Filtered. */
function startFallback() {
  return state.views.has("inbox") ? "inbox" : "filtered";
}

/** Once the accounts are counted: the last mailbox, if the start had to show another in its
 *  place and nothing else was chosen meanwhile. */
function reopenLast(last, shown) {
  if (last === shown || state.list?.key !== shown) return;
  revealView(last);
  if (state.views.has(last)) openView(last).catch((err) => console.warn("reopening the last mailbox", err));
}

/** The last start's folders, accounts and list, shown at once (true when there was one). */
function showCached() {
  let cache;
  try { cache = store.get(CACHE_KEY, null); } catch { cache = null; }
  if (!cache?.folders?.length || !cache.accounts || !cache.list) return false;
  try {
    state.folders = cache.folders;
    state.accounts = cache.accounts;
    state.cardCounts = cache.cards || [];
    state.sharedActive = cache.shared || [];
    for (const [scope, list] of cache.views || []) state.viewCounts.set(scope, list); // (recounted quietly after the start)
    const last = cache.list.key;
    revealView(last, false);
    renderSidebar();
    const view = state.views.get(last);
    if (!view) return false;
    setList({ ...view, key: last, total: cache.list.total, rows: new Map(cache.list.rows.map((r, i) => [i, r])), pending: new Set(), cached: true });
    // the message that was open, open again
    const was = store.get("lastMessage", null);
    const at = was?.key === last ? cache.list.rows.findIndex((r) => r.id === was.id) : -1;
    if (at >= 0) select(at);
    status("Showing your mail as it was; catching up…");
    return true;
  } catch (err) {
    console.warn("start-up cache", err);
    return false;
  }
}

/** Each view's first rows as last read (key → {total, rows}): a view opened again shows them at
 *  once and catches up behind. The 40 most recent in memory, the 12 most recent kept for the next start. */
const viewCache = new Map(Object.entries(store.get("viewCache", {}) || {}));
const VIEW_CACHE_MEMORY = 60;
const VIEW_CACHE_KEPT = 40;
let viewCacheTimer = 0;

function rememberView(list) {
  if (!list?.key || list.kind === "search") return;
  const rows = [];
  for (let i = 0; i < CACHED_ROWS && list.rows.has(i); i++) rows.push(list.rows.get(i));
  viewCache.delete(list.key);
  viewCache.set(list.key, { total: list.total, rows });
  while (viewCache.size > VIEW_CACHE_MEMORY) viewCache.delete(viewCache.keys().next().value);
  clearTimeout(viewCacheTimer);
  viewCacheTimer = setTimeout(() => {
    const kept = [...viewCache.entries()].slice(-VIEW_CACHE_KEPT);
    try { store.set("viewCache", Object.fromEntries(kept)); } catch { /* (storage full: only this session's) */ }
  }, 2000);
}

/** Keeps lists ready before they're clicked: every 2
 *  minutes, while the user isn't busy, the first rows of the lists opened lately and of the folders
 *  and Views in sight are read on the background connection into the cache a click shows at once.
 *  (The counts are ready already: kept by the database, and the sidebar's.) */
let warming = false;
async function warmLists() {
  if (READER || warming || listSort().custom || Date.now() - lastInput < 3000) return;
  warming = true;
  try {
    const keys = [];
    const add = (k) => { if (k && !keys.includes(k) && k !== state.list?.key && state.views.has(k)) keys.push(k); };
    [...viewCache.keys()].reverse().forEach(add); // (opened lately first)
    for (const e of document.querySelectorAll("#folders [data-key]")) add(e.dataset.key);
    for (const key of keys.slice(0, 40)) {
      if (Date.now() - lastInput < 3000) break; // (the user is back: later)
      const view = state.views.get(key);
      try {
        const rows = await invoke("page", { ...listArgs(view), page: 0, size: CACHED_ROWS, background: true });
        viewCache.delete(key);
        viewCache.set(key, { total: Math.max(quickTotal(view), rows.length), rows });
      } catch { /* (tried again next round) */ }
    }
    while (viewCache.size > VIEW_CACHE_MEMORY) viewCache.delete(viewCache.keys().next().value);
    try { store.set("viewCache", Object.fromEntries([...viewCache.entries()].slice(-VIEW_CACHE_KEPT))); } catch { /* (storage full) */ }
  } finally {
    warming = false;
  }
}
if (!READER) {
  setTimeout(warmLists, 20_000);
  setInterval(warmLists, 120_000);
}

/** The mailboxes opened before this one, newest last (Ctrl+F4 goes back to them: closeShown),
 *  and the last one opened (search results close back to it). */
const mailboxHistory = [];
let lastOpenedView = null;

async function openView(key, goingBack = false) {
  const view = state.views.get(key);
  if (!view) return;
  const was = state.list?.key;
  if (!goingBack && was && was !== key && was !== "search") {
    mailboxHistory.push(was);
    if (mailboxHistory.length > 50) mailboxHistory.shift();
  }
  lastOpenedView = key;
  window.closeCalendar?.(); // (a mailbox chosen: the mail comes back in place of the calendar)
  window.closeTodo?.();
  window.closeContacts?.();
  store.set("lastView", key);
  const seen = viewCache.get(key);
  // (kept newest first: sorted by another column, the list is read in its order)
  if (seen?.rows?.length && !listSort().custom) {
    // shown at once as it was last time, then brought up to date in place
    setList({ ...view, key, total: seen.total, rows: new Map(seen.rows.map((r, i) => [i, r])), pending: new Set(), cached: true });
    await catchUpList(state.list);
    return;
  }
  // shown at once with the number already known (the sidebar's), its rows read on the listing
  // connection; the exact count follows
  setList({ ...view, key, total: quickTotal(view), rows: new Map(), pending: new Set() });
  const list = state.list;
  listTotal(view).then((total) => {
    // (the rows read are right: only the length changes)
    if (state.list === list && total !== list.total) {
      list.total = total;
      showListCount();
      renderList();
    }
  }).catch((err) => showError("Opening the list", err));
  // a mailbox opened: its newest mail fetched first; the list catches up when it comes
  if (view.kind === "folder") lookAtFolders(view.folders);
}

/** After the list changed under it: the selected messages and the one shown, found by id in the
 *  rows read so far (their places now). Done once every one is found or the first page is in. */
function reselect(list) {
  const { ids, shown, expected, shift } = list.reselect;
  if (shift == null) return; // (the first page isn't in yet: nothing moves before it)
  const indexOf = new Map([...list.rows].map(([i, row]) => [row.id, i]));
  if (ids) {
    // (until a selected message's row is read, it keeps its expected place)
    const found = ids.map((id) => indexOf.get(id)).filter((i) => i != null);
    if (found.length === ids.length || list.rows.has(0)) state.sel = new Set(found);
  }
  if (shown != null && indexOf.has(shown)) {
    const now = indexOf.get(shown);
    // somewhere else than expected (mail moved out above it): the list moves so it stays put
    if (state.selected >= 0 && now !== state.selected) $("list").scrollTop += (now - state.selected) * rowHeight;
    state.selected = now;
    state.anchor = state.selected;
  }
  const allFound = (ids || []).every((id) => indexOf.has(id)) && (shown == null || indexOf.has(shown));
  // given up only once its expected place (else the first page) has been read
  const looked = expected >= 0 ? list.rows.has(expected) && list.rows.has(0) : list.rows.has(0);
  if (allFound || looked) {
    // (the one shown left this list: it stays in the reader, no row is its place now)
    if (shown != null && !indexOf.has(shown)) state.selected = -1;
    list.reselect = null;
  }
  showSelection();
}

// ------------------------------------------------------------------ sorting by a column

/** What each column sorts by (none: it can't be sorted). */
const SORT_KEYS = { label: "label", attach: "attachments", status: "status", priority: "priority", from: "from", to: "to", cc: "cc", date: "date", added: "added", size: "size", attachments: "attachments", subject: "subject", preview: "preview", list: "list", msgid: "msgid" };
/** Sorted first the natural way: numbers and dates biggest / newest first, words A to Z. */
const SORT_DOWN_FIRST = new Set(["date", "added", "size", "attachments", "status", "priority"]);
state.sort = store.get("listSort", null) || { column: "date", key: "date", asc: classicLook() };

/** Until an order is chosen, the classic looks list oldest first, as classic Eudora does (the
 *  newest at the bottom, where the list opens), the others newest first. */
function followLookOrder() {
  if (store.get("listSort", null)) return;
  const asc = classicLook();
  if (state.sort.key === "date" && state.sort.column === "date" && state.sort.asc === asc) return;
  state.sort = { column: "date", key: "date", asc };
  showSortMark();
  resort();
  sendListMenus();
}

/** Classic Eudora's way with the oldest first: the list opens at its bottom with the newest
 *  message shown, and new mail comes in at the bottom, the list moving up while you're there
 *  (the classic looks only; the others open at the top as before). */
function bottomFirst() {
  return classicLook() && state.sort?.key === "date" && state.sort.asc;
}

/** The list scrolled to its last row. */
function scrollListToBottom() {
  const box = $("list");
  box.scrollTop = box.scrollHeight;
}

/** The open list's order; `custom` when it isn't the usual newest first. */
function listSort() {
  const s = state.sort;
  return { ...s, custom: !(s.key === "date" && !s.asc) };
}

/** What a column sorts by in this list ("Who" is the recipient in Sent / Out / Drafts). */
function sortKeyOf(column) {
  if (column === "who") {
    const title = (state.list?.title || "").toLowerCase();
    return /(^|[/›:] ?)(sent|sent items|sent mail|sent messages|old sent items|outbox|out|drafts)\b/.test(title) ? "to" : "from";
  }
  return SORT_KEYS[column] || null;
}

/** A click on a column heading: sorted by it; the same heading again, the other way. */
function sortBy(column) {
  const key = sortKeyOf(column);
  if (!key) {
    status(`The list can't be sorted by ${columnTitle(column)}.`);
    return;
  }
  const same = state.sort.column === column;
  state.sort = { column, key, asc: same ? !state.sort.asc : !SORT_DOWN_FIRST.has(key) };
  store.set("listSort", state.sort);
  showSortMark();
  resort();
  sendListMenus();
  // (back to the list, so Ctrl+Home / Ctrl+End and the arrows work at once)
  $("list").focus({ preventScroll: true });
}

/** The heading sorted by shows ▲ (ascending) or ▼ (descending). */
function showSortMark() {
  for (const cell of document.querySelectorAll("#list-head .cell")) {
    cell.classList.toggle("sorted", cell.dataset.key === state.sort.column);
    cell.dataset.sort = cell.dataset.key === state.sort.column ? (state.sort.asc ? "▲" : "▼") : "";
  }
  const stacked = document.querySelector("#list-head .stacked-head");
  if (stacked) stacked.textContent = listSort().custom ? `Sorted by ${columnTitle(state.sort.column)} (${state.sort.asc ? "ascending" : "descending"})` : "By date · newest on top";
}

/** The open list read again in its new order, from the top. */
function resort() {
  const list = state.list;
  if (!list) return;
  list.gather = null;
  // (Show All's results in date order: listed again that way)
  if (list.all) { showAllResults(); return; }
  if (list.kind === "search") {
    // the results are all here: sorted in place
    const rows = [...list.rows.values()].sort(compareRows);
    list.rows = new Map(rows.map((row, i) => [i, row]));
    clearSelection();
    state.selected = -1;
    clearRows();
    $("list").scrollTop = 0;
    renderList(true);
    return;
  }
  list.reselect = { ids: [], shown: state.messageId ?? null, shift: 0, expected: -1 };
  clearSelection();
  state.selected = -1;
  list.rows = new Map();
  list.stale = null;
  list.pending = new Set();
  list.cached = false;
  clearRows();
  $("list").scrollTop = 0;
  if (listSort().custom && list.total > 50_000) status(`Sorting ${number.format(list.total)} messages by ${columnTitle(state.sort.column)}…`);
  renderList(true);
  // (oldest first in a classic look: to the bottom, where the newest is)
  if (bottomFirst() && listCount(list) > 0) {
    if (state.messageId == null) list.pickLast = true;
    scrollListToBottom();
    renderList(true);
  }
}

/** A page of the open list, in its order (newest first, or the column chosen). */
function readPage(list, page) {
  // gathered by an Alt-click: its own order, until the list's mail changes (as classic's)
  // (Show All's search: its kept results)
  if (list.all) return invoke("gathered_page", { key: list.all, page, size: PAGE });
  if (list.gather && list.gather.total !== list.total) list.gather = null;
  if (list.gather) {
    return invoke("gathered_page", { key: list.gather.key, page, size: PAGE }).catch(() => {
      list.gather = null;
      return readPage(list, page);
    });
  }
  const sort = listSort();
  // a big list sorted for the first time takes a while (All Mail by Who: every message read):
  // said, so the empty rows don't look broken (an order kept from before comes back at once)
  if (sort.custom && page === 0 && !list.rows.size && !list.stale?.size && list.total > 50_000) {
    status(`Sorting ${number.format(list.total)} messages by ${columnTitle(state.sort.column)}… (the first sort of a list this big takes a while)`);
  }
  return sort.custom
    ? invoke("sorted_page", { ...listArgs(list), sort: sort.key, ascending: sort.asc, total: list.total, page, size: PAGE })
    : invoke("page", { ...listArgs(list), page, size: PAGE });
}

/** Two rows in the chosen order (search results, sorted here). */
function compareRows(a, b) {
  const { key, asc } = state.sort;
  const text = (s) => String(s || "").trim().replace(/^["'<\s]+/, "").toLowerCase();
  const subject = (s) => text(s).replace(/^((re|fw|fwd|aw|wg|sv)\s?:\s*)+/i, "");
  const value = {
    date: (r) => r.date, added: (r) => r.added, size: (r) => r.size, attachments: (r) => r.attachments,
    status: (r) => r.flags & 15, priority: (r) => (r.flags >> 8) & 7,
    subject: (r) => subject(r.subject), from: (r) => text(r.from), to: (r) => text(r.to), cc: (r) => text(r.cc),
    preview: (r) => text(r.snippet), list: (r) => text(r.list_id), msgid: (r) => text(r.message_id),
  }[key] || ((r) => r.date);
  const x = value(a);
  const y = value(b);
  // empty values last, whichever way
  if ((x === "") !== (y === "")) return x === "" ? 1 : -1;
  const order = x < y ? -1 : x > y ? 1 : 0;
  return (asc ? order : -order) || b.date - a.date;
}

async function loadPage(page) {
  const list = state.list;
  if ((list.kind === "search" && !list.all) || list.pending.has(page)) return;
  list.pending.add(page);
  const started = performance.now();
  try {
    const rows = await readPage(list, page);
    if (state.list !== list) return;
    rows.forEach((row, i) => list.rows.set(page * PAGE + i, row));
    status(undefined, `Rows ${number.format(page * PAGE + 1)}-${number.format(page * PAGE + rows.length)} read in ${(performance.now() - started).toFixed(0)} ms`);
    if (page === 0 && list.reselect?.shift == null && list.reselect) settleShift(list);
    if (list.reselect) reselect(list);
    renderList(true);
    const last = listCount(list) - 1;
    if (list.stickBottom) {
      scrollListToBottom();
      if (list.rows.has(last)) list.stickBottom = false;
    }
    if (list.pickLast && list.rows.has(last)) {
      list.pickLast = false;
      if (state.selected < 0) select(last);
    }
    // the message chosen when this list was last open: chosen again where it is now (mail may
    // have come in above it), else left be once its old place has been read
    if (list.restore) {
      const want = list.restore;
      const at = [...list.rows].find(([, row]) => row.id === want.id)?.[0];
      if (at != null) {
        list.restore = null;
        if (state.selected < 0) select(at, at !== want.index);
      } else if (list.rows.has(Math.max(0, want.index))) {
        list.restore = null;
      }
    }
    if (page === 0 && !list.cached) {
      saveCache();
      rememberView(list);
    }
  } catch (err) {
    showError("Reading the list", err);
    // (the list never stays frozen waiting for a first page that failed)
    if (page === 0 && list.reselect?.shift == null && list.reselect) list.reselect.shift = 0;
  } finally {
    list.pending.delete(page);
  }
}

/** The folders a message is in, as labels (in a folder's own list, the other folders only). */
function labelChips(row) {
  const list = state.list;
  const own = list?.kind === "folder" ? new Set(list.folders) : new Set();
  const names = [];
  // (named as the sidebar names them: "In", not "Inbox", in the classic looks and with one set
  // of mailboxes)
  const classicNames = mailboxesOn() || classicLook();
  for (const [id, raw] of row.labels || []) {
    const name = classicNames ? joinedPath(raw) || raw : raw;
    if (!own.has(id) && !names.includes(name)) names.push(name);
  }
  const cats = state.labelColumn ? [] : row.categories || [];
  if (!names.length && !cats.length) return null;
  const box = el("span", "labels");
  // its labels (Change Label / Outlook categories) first, in their colors
  for (const name of cats) {
    const chip = el("span", "label cat", name);
    chip.style.setProperty("--cat", labelColor(name));
    box.append(chip);
  }
  if (!names.length) return box;
  // in a mailbox's own list these are the other mailboxes the same message is also in (copies
  // with one Message-ID are one message; classic Eudora kept a copy in each): said so, not taken
  // for a label
  const also = own.size > 0;
  if (also) box.append(el("span", "label-also", tx("also in")));
  for (const name of names.slice(0, LABELS_SHOWN)) box.append(el("span", "label", name));
  if (names.length > LABELS_SHOWN) box.append(el("span", "label more", `+${names.length - LABELS_SHOWN}`));
  box.title = also ? tx("Also in: {names} (one message in each; deleting it here leaves it there)", { names: names.join(", ") }) : `In: ${names.join(", ")}`;
  return box;
}

/** Who a row is about: the sender, except for mail you sent (Sent, Outbox, Out, Drafts, or from
 *  one of your own addresses anywhere): then whom it went to. */
function whoOf(row) {
  const title = (state.list?.title || "").toLowerCase();
  const sentList = /(^|[/›:] ?)(sent|sent items|sent mail|sent messages|old sent items|outbox|out|drafts)\b/.test(title);
  const from = (row.from || "").toLowerCase();
  const mine = (state.accounts?.accounts || []).some((a) => a.kind !== "graph-shared" && a.address && from.includes(a.address.toLowerCase()));
  return (sentList || mine) && row.to ? `To: ${row.to}` : row.from;
}

function cellText(key, row) {
  if (key === "subject") return (row.flags & FLAGGED ? "⚑ " : "") + (row.subject || "(no subject)");
  if (key.startsWith("h:")) {
    const cached = headerCache.get(row.id);
    if (!cached) { wantHeaders(row.id); return "…"; }
    return cached.get(key.slice(2)) || "";
  }
  return COLUMN_CATALOG[key]?.text?.(row) ?? "";
}

function dateSpan(cls, row) {
  const date = el("span", cls);
  if (row) {
    date.textContent = shortDate(row.date);
    date.title = row.date ? fullFormat.format(new Date(row.date * 1000)) : "No date";
  }
  return date;
}

/** A Lookout-style row: sender and date, the subject, then (new style) the first words. */
function fillStacked(e, row, lines) {
  const top = el("div", "s-top");
  top.append(el("span", "s-from", row ? whoOf(row) || "(no sender)" : "…"));
  if (row?.attachments) top.append(icon("paperclip"));
  top.append(dateSpan("s-date", row));
  const subject = el("div", "s-subject");
  if (row) {
    const chips = labelChips(row);
    if (chips) subject.append(chips);
    subject.append(document.createTextNode(row.subject || "(no subject)"));
  }
  e.append(top, subject);
  if (lines > 2) e.append(el("div", "s-preview", row ? row.snippet : ""));
}

/** A Gmail / Yahoo-style row: sender, labels + subject - preview, attachment, date. */
function fillLine(e, row) {
  e.append(el("span", "l-from", row ? whoOf(row) || "(no sender)" : "…"));
  const text = el("span", "l-text");
  if (row) {
    const chips = labelChips(row);
    if (chips) text.append(chips);
    text.append(el("span", "l-subject", row.subject || "(no subject)"));
    if (row.snippet) text.append(el("span", "l-preview", ` - ${row.snippet}`));
  }
  e.append(text);
  const end = el("span", "l-end");
  if (row?.attachments) end.append(icon("paperclip"));
  end.append(dateSpan("l-date", row));
  e.append(end);
}

/** A message row as a screen reader says it: "Unread, flagged, Ann
 *  Smith, Lunch Friday, Tue 10:42 AM, 1 attachment, replied". */
function rowLabel(row) {
  if (!row) return "Loading";
  const f = row.flags || 0;
  const p = priorityOf(f);
  return [
    f & UNREAD ? "Unread" : "",
    f & FLAGGED ? "flagged" : "",
    p && p <= 2 ? "high priority" : p >= 4 ? "low priority" : "",
    whoOf(row) || "no sender",
    row.subject || "no subject",
    row.date ? fullFormat.format(new Date(row.date * 1000)) : "",
    row.attachments ? `${row.attachments} ${row.attachments === 1 ? "attachment" : "attachments"}` : "",
    f & REPLIED ? "replied" : f & FORWARDED ? "forwarded" : f & REDIRECTED ? "redirected" : "",
  ].filter(Boolean).join(", ");
}

/** The list's place for a screen reader: the row with the keyboard is the active one. */
function ariaListActive() {
  const box = $("list");
  const e = rowPool.get(state.selected);
  if (e) box.setAttribute("aria-activedescendant", e.id);
  else box.removeAttribute("aria-activedescendant");
}

function makeRow(index, row, stale = false) {
  const e = el("div", stale ? "row stale" : "row");
  e.dataset.index = index;
  e.id = `msg-${index}`;
  e.setAttribute("role", "option");
  e.setAttribute("aria-posinset", String(index + 1));
  e.setAttribute("aria-setsize", String(state.list ? listCount(state.list) : -1));
  e.setAttribute("aria-label", rowLabel(row));
  e.setAttribute("aria-selected", String(isSelected(index)));
  e.style.transform = `translateY(${index * rowHeight}px)`;
  const s = skin();
  if (s.stacked) fillStacked(e, row, s.stacked);
  else if (s.line) fillLine(e, row);
  else {
    for (const [key] of listColumns()) {
      const cell = el("div", `cell c-${key.startsWith("h:") ? "header" : key}`);
      if (key === "check") {
        cell.append(rowCheckBox(index));
      } else if (!row) {
        if (key === "subject") cell.textContent = "…";
      } else if (key === "attach") {
        if (row.attachments) cell.append(icon("paperclip"));
      } else if ((key === "status" || key === "priority") && skin().classic) {
        // classic's own marks (scripts/classic_icons.sh)
        const mark = key === "status"
          ? (row.flags & UNREAD ? "status-unread" : row.flags & REDIRECTED ? "status-redirected" : row.flags & FORWARDED ? "status-forwarded" : row.flags & REPLIED ? "status-replied" : "")
          : ({ 1: "priority-1", 2: "priority-2", 4: "priority-4", 5: "priority-5" }[priorityOf(row.flags)] || "");
        if (mark) { const img = document.createElement("img"); img.dataset.icon = mark; img.src = `${classicIconFolder()}/${mark}.svg`; img.className = "classic-mark"; img.alt = cellText(key, row); cell.append(img); }
      } else if (key === "label") {
        for (const name of row.categories || []) {
          const chip = el("span", "label cat", name);
          chip.style.setProperty("--cat", labelColor(name));
          cell.append(chip);
        }
        if (cell.textContent) cell.title = cell.textContent;
      } else if (key === "subject") {
        const chips = labelChips(row);
        if (chips) cell.append(chips);
        cell.append(document.createTextNode(cellText(key, row)));
      } else {
        cell.textContent = cellText(key, row);
        if (key === "date" || key === "added") cell.title = row[key] ? fullFormat.format(new Date(row[key] * 1000)) : "No date";
        else if (key !== "size" && cell.textContent.length > 20) cell.title = cell.textContent;
      }
      e.append(cell);
    }
    if (row) e.title = row.snippet;
  }
  if (row) {
    e.dataset.id = row.id;
    e.classList.toggle("unread", (row.flags & UNREAD) !== 0);
    e.classList.toggle("flagged", (row.flags & FLAGGED) !== 0);
    paintLabelRow(e, row);
  } else e.classList.add("loading");
  if (isSelected(index)) e.classList.add("on");
  if (index === state.selected && selectionCount() > 1) e.classList.add("focus");
  return e;
}

function renderList(force = false) {
  const list = state.list;
  const box = $("list");
  if (!list) return;
  // (labels in a Label column of their own aren't repeated before the subject)
  state.labelColumn = !skin().stacked && !skin().line && listColumns().some(([k]) => k === "label");
  // (a refreshed list waits for its first page: how far the rows moved; what's shown stays)
  if (list.reselect && list.reselect.shift == null) return;
  const count = listCount(list);
  $("list-space").style.height = `${count * rowHeight}px`;
  const first = Math.max(0, Math.floor(box.scrollTop / rowHeight) - 10);
  const last = Math.min(count - 1, Math.ceil((box.scrollTop + box.clientHeight) / rowHeight) + 10);
  for (const [index, e] of rowPool) {
    const replaceable = e.classList.contains("loading") || e.classList.contains("stale");
    if (index < first || index > last || (force && replaceable && list.rows.has(index))) {
      e.remove();
      rowPool.delete(index);
    }
  }
  const wanted = new Set();
  for (let i = first; i <= last; i++) {
    if (rowPool.has(i)) {
      if (rowPool.get(i).classList.contains("stale") && !list.rows.has(i)) wanted.add(Math.floor(i / PAGE));
      continue;
    }
    const row = list.rows.get(i);
    // while a refreshed page loads, the row shown before stays (no flicker)
    const old = row ? null : list.stale?.get(i);
    if (!row) wanted.add(Math.floor(i / PAGE));
    const e = makeRow(i, row || old, Boolean(old));
    rowPool.set(i, e);
    box.append(e);
  }
  for (const page of wanted) loadPage(page);
  ariaListActive();
  // read ahead in the direction of scrolling: once what's on screen is here, the next pages
  // that way, one at a time, nearest first (each from the one before it: the quick keyset
  // read), then one the other way
  if (!wanted.size && list.kind !== "search" && !list.pending.size) {
    const pages = Math.ceil(count / PAGE);
    const down = list.dir !== -1;
    const near = Math.floor((down ? last : first) / PAGE);
    const order = down ? [near + 1, near + 2, near + 3, Math.floor(first / PAGE) - 1] : [near - 1, near - 2, near - 3, Math.floor(last / PAGE) + 1];
    const next = order.find((p) => p >= 0 && p < pages && !list.rows.has(p * PAGE));
    if (next != null) loadPage(next);
  }
}

$("list").addEventListener("scroll", () => {
  const list = state.list;
  const top = $("list").scrollTop;
  if (list && list.lastTop != null && top !== list.lastTop) list.dir = top > list.lastTop ? 1 : -1;
  if (list) list.lastTop = top;
  renderList();
});
window.addEventListener("resize", () => renderList());
// the list's own size changing (the reading pane hidden or shown, a splitter dragged, the
// Mailboxes pane closed): the rows now in view drawn, where it was scrolled to (
// "the messages don't refresh to fill in … don't change the position")
{
  let size = "";
  new ResizeObserver(() => {
    const box = $("list");
    const now = `${box.clientWidth}x${box.clientHeight}`;
    if (now === size) return;
    size = now;
    requestAnimationFrame(() => renderList());
  }).observe($("list"));
}

// ------------------------------------------------------------------ selection
// One message (a click), several (Ctrl+click adds or removes one, Shift+click or Shift+arrows
// a run of them) or all (Ctrl+A). `state.selected` is the one shown in the reader.

state.sel = new Set();
state.allSel = false;
state.anchor = -1;

function clearSelection() {
  state.sel = new Set();
  state.allSel = false;
  state.anchor = -1;
}

function isSelected(index) {
  return state.allSel || state.sel.has(index);
}

/** A message's check box (the check-box column): ticking adds the message to the chosen ones,
 *  unticking takes it out, without changing the message shown; Shift+click ticks the run from
 *  the last one ticked. Unticking the last leaves none chosen. */
function rowCheckBox(index) {
  const box = el("input", "row-check");
  box.type = "checkbox";
  box.checked = isSelected(index);
  box.tabIndex = -1; // (the list has the keyboard: Space and Ctrl+Space choose there)
  box.setAttribute("aria-label", "Choose this message");
  // (the list's own mousedown would choose only this one)
  box.addEventListener("mousedown", (e) => e.stopPropagation());
  box.addEventListener("click", (e) => {
    e.stopPropagation();
    checkRow(index, e.shiftKey);
  });
  return box;
}

function checkRow(index, run = false) {
  const list = state.list;
  if (!list) return;
  if (state.allSel) {
    state.allSel = false;
    state.sel = new Set(Array.from({ length: listCount(list) }, (_, i) => i));
  }
  if (run && state.anchor >= 0) {
    for (let i = Math.min(state.anchor, index); i <= Math.max(state.anchor, index); i++) state.sel.add(i);
  } else if (state.sel.has(index)) {
    state.sel.delete(index);
  } else {
    state.sel.add(index);
  }
  state.anchor = index;
  showSelection();
  const n = selectionCount();
  if (n <= 1) status(n ? "1 message chosen." : "No messages chosen.");
}

/** The check box in the column's heading: ticked when every message is chosen, half-ticked
 *  when some are; a click chooses every message in the list, or none when all were chosen. */
function checkAllBox() {
  const box = el("input", "check-all");
  box.type = "checkbox";
  box.id = "check-all";
  box.setAttribute("aria-label", "Choose every message in the list, or none");
  box.title = "Choose every message in the list (Ctrl+A), or none";
  box.addEventListener("mousedown", (e) => e.stopPropagation());
  box.addEventListener("click", (e) => {
    e.stopPropagation();
    const list = state.list;
    if (!list) return;
    const all = state.allSel || (listCount(list) > 0 && state.sel.size === listCount(list));
    if (all) {
      clearSelection();
      showSelection();
      status("No messages chosen.");
    } else {
      selectAllMessages();
    }
  });
  queueMicrotask(updateCheckAll);
  return box;
}

function updateCheckAll() {
  const box = $("check-all");
  if (!box || !state.list) return;
  const count = listCount(state.list);
  const n = selectionCount();
  box.checked = count > 0 && (state.allSel || n >= count);
  box.indeterminate = n > 0 && !box.checked;
}

function selectionCount() {
  if (READER) return current ? 1 : 0;
  return state.allSel && state.list ? listCount(state.list) : state.sel.size;
}

function showSelection() {
  for (const e of rowPool.values()) {
    const i = Number(e.dataset.index);
    const box = e.querySelector(".row-check");
    if (box) box.checked = isSelected(i);
    e.classList.toggle("on", isSelected(i));
    e.setAttribute("aria-selected", String(isSelected(i)));
    e.classList.toggle("focus", i === state.selected && selectionCount() > 1);
  }
  ariaListActive();
  updateCheckAll();
  const n = selectionCount();
  if (n > 1) status(`${number.format(n)} messages selected: Delete, Transfer, Copy To, Forward (as attachments) and Filter Messages work on all of them.`);
}

/** `how`: "only" (a plain click), "toggle" (Ctrl+click), "range" (Shift: from the anchor),
 *  "range-add" (Ctrl+Shift: a run added to what's selected). */
function select(index, scroll = true, how = "only") {
  const list = state.list;
  if (!list) return;
  if (index < 0 || index >= listCount(list)) return;
  if (how === "toggle") {
    if (state.allSel) {
      // everything but this one
      state.allSel = false;
      state.sel = new Set(Array.from({ length: listCount(list) }, (_, i) => i));
    }
    if (state.sel.has(index) && state.sel.size > 1) state.sel.delete(index);
    else state.sel.add(index);
    state.anchor = index;
  } else if (how === "range" || how === "range-add") {
    const from = state.anchor < 0 ? index : state.anchor;
    if (how === "range" || state.allSel) { state.sel = new Set(); state.allSel = false; }
    for (let i = Math.min(from, index); i <= Math.max(from, index); i++) state.sel.add(i);
    state.anchor = from;
  } else {
    clearSelection();
    state.sel.add(index);
    state.anchor = index;
  }
  state.selected = index;
  showSelection();
  if (scroll) {
    const box = $("list");
    const top = index * rowHeight;
    if (top < box.scrollTop) box.scrollTop = top;
    else if (top + rowHeight > box.scrollTop + box.clientHeight) box.scrollTop = top + rowHeight - box.clientHeight;
  }
  const row = list.rows.get(index);
  if (row) showMessage(row.id);
}

$("list").addEventListener("mousedown", (e) => {
  const row = e.target.closest(".row");
  if (!row) return;
  const index = Number(row.dataset.index);
  const ctrl = e.ctrlKey || e.metaKey;
  // classic's Alt-click: the messages like it, in the column clicked, gathered (gatherAt)
  if (e.altKey && e.button === 0 && !ctrl && !READER) {
    e.preventDefault();
    gatherAt(index, columnAt(e), e.shiftKey);
    return;
  }
  // a right-click on a selected message keeps the selection (its menu acts on all of them)
  if (e.button === 2 && isSelected(index)) return;
  const how = e.shiftKey ? (ctrl ? "range-add" : "range") : (ctrl ? "toggle" : "only");
  if (e.shiftKey) e.preventDefault(); // (no text selection)
  // pressed on a message already selected (with others, or with Ctrl / Shift held), the selection
  // changes only if the button is let go without dragging, so the whole selection can be dragged
  const later = e.button === 0 && isSelected(index) && (how !== "only" || selectionCount() > 1);
  if (!later) select(index, false, how);
  if (e.button === 0 && !READER) watchMessageDrag(e, later ? () => select(index, false, how) : null);
});

// a double-click on a message pops it out into a window of its own
$("list").addEventListener("dblclick", (e) => {
  const row = e.target.closest(".row");
  if (!row || READER || e.ctrlKey || e.metaKey || e.shiftKey) return;
  const item = state.list?.rows.get(Number(row.dataset.index));
  if (!item) return;
  if (selectionCount() > 1) { openSelectedInside(); return; }
  // (Classic Eudora: opened maximized inside the main window, with a tab of its own, as 7.1's
  // "Zoom windows when opening" and its window tabs;. With the reading pane
  // hidden: over the whole window, Ctrl+1 or Ctrl+Tab back to the list)
  if (windowTabs() || previewOff()) openInnerReader(item.id, item.subject);
  else popOutReader(item.id, item.subject);
});

/** Dragging messages onto a mailbox in the sidebar moves them there, a pinned one at the top
 *  included. Inside the window the drag is Eleonora's own: the
 *  mailbox under the pointer lights up, one with mailboxes inside opens after a moment, the pane
 *  scrolls at its edges, and Esc calls it off. Only once the pointer leaves the window does it
 *  become the system's drag of .msg / .eml files (below). */
function sidebarDropTarget(x, y) {
  const row = document.elementFromPoint(x, y)?.closest?.("#folders .folder");
  if (!row) return null;
  const view = state.views.get(row.dataset.key);
  return view?.kind === "folder" && view.folders?.length ? { row, view } : null;
}

function dragMessagesInside(down, eml, click) {
  const count = state.allSel ? listCount(state.list) : selectionCount();
  const ghost = el("div", "drag-ghost");
  // Shift held: a copy, with a + on what's dragged
  let copying = down.shiftKey;
  const label = () => {
    ghost.classList.toggle("copy", copying);
    document.body.classList.toggle("copying", copying);
    ghost.textContent = copying
      ? (count > 1 ? tx("Copy {n} messages", { n: number.format(count) }) : tx("Copy the message"))
      : (count > 1 ? tx("Move {n} messages", { n: number.format(count) }) : tx("Move the message"));
  };
  label();
  document.body.append(ghost);
  document.body.classList.add("dragging", "dragging-messages");
  let target = null, openTimer = null, scrollTimer = null, last = down;
  const place = (ev) => { ghost.style.left = `${ev.clientX + 14}px`; ghost.style.top = `${ev.clientY + 10}px`; };
  place(down);
  const light = (t) => {
    if (target?.row === t?.row) return;
    target?.row.classList.remove("drop-target");
    clearTimeout(openTimer);
    target = t;
    if (!t) return;
    t.row.classList.add("drop-target");
    // a closed mailbox with mailboxes inside opens after a moment, to reach those
    const key = t.row.dataset.key;
    if (t.row.querySelector(".twist svg, .twist i") && !state.open.has(key)) openTimer = setTimeout(() => { toggle(key); target = null; light(sidebarDropTarget(last.clientX, last.clientY)); }, 800);
  };
  const edgeScroll = () => {
    clearInterval(scrollTimer);
    const pane = $("folders"), r = pane.getBoundingClientRect();
    const inside = last.clientX >= r.left && last.clientX <= r.right;
    const step = !inside ? 0 : last.clientY < r.top + 30 ? -12 : last.clientY > r.bottom - 30 ? 12 : 0;
    if (step) scrollTimer = setInterval(() => { pane.scrollTop += step; light(sidebarDropTarget(last.clientX, last.clientY)); }, 30);
  };
  const end = () => {
    window.removeEventListener("mousemove", move, true);
    window.removeEventListener("mouseup", up, true);
    window.removeEventListener("keydown", key, true);
    window.removeEventListener("keyup", keyUp, true);
    clearTimeout(openTimer); clearInterval(scrollTimer);
    target?.row.classList.remove("drop-target");
    ghost.remove();
    document.body.classList.remove("dragging", "dragging-messages", "copying");
  };
  const move = (ev) => {
    last = ev;
    // out of the window: the system's drag of files takes over
    if (ev.clientX < 0 || ev.clientY < 0 || ev.clientX >= window.innerWidth || ev.clientY >= window.innerHeight) {
      end();
      dragMessagesOut(eml || ev.ctrlKey || ev.shiftKey, () => (ev.buttons ?? 1) !== 0 && held);
      return;
    }
    if (ev.shiftKey !== copying) { copying = ev.shiftKey; label(); }
    place(ev);
    light(sidebarDropTarget(ev.clientX, ev.clientY));
    edgeScroll();
  };
  let held = true;
  const up = (ev) => {
    held = false;
    const t = sidebarDropTarget(ev.clientX, ev.clientY) || target;
    end();
    if (!t) return;
    const name = t.view.title || t.row.querySelector(".f-name")?.textContent || "";
    if (ev.shiftKey) copySelected(t.view.folders, name);
    else moveSelected(t.view.folders, tx("to {name}", { name }));
  };
  const key = (ev) => {
    if (ev.key === "Escape") { ev.preventDefault(); held = false; end(); status("Drag called off."); }
    else if (ev.key === "Shift" && !copying) { copying = true; label(); }
  };
  const keyUp = (ev) => { if (ev.key === "Shift" && copying) { copying = false; label(); } };
  window.addEventListener("mousemove", move, true);
  window.addEventListener("mouseup", up, true);
  window.addEventListener("keydown", key, true);
  window.addEventListener("keyup", keyUp, true);
  window.addEventListener("mouseup", () => { held = false; }, { once: true });
}

/** Dragging messages out of the list into a folder (Explorer, the Finder, the desktop) writes them
 *  there as Outlook .msg files, or, with Ctrl or Shift held, as .eml files: the original bytes
 *  exactly. The files are written by a task of its own while the window carries
 *  on, with the count on the status bar; the system's drag starts once they're ready, and if the
 *  button was let go first, Eleonora asks which folder to put them in. `click` runs when the button
 *  is let go without a drag. */
function watchMessageDrag(down, click) {
  const x0 = down.clientX, y0 = down.clientY;
  let held = true;
  const move = (ev) => {
    if (Math.abs(ev.clientX - x0) + Math.abs(ev.clientY - y0) < 6) return;
    stop();
    dragMessagesInside(ev, down.ctrlKey || down.shiftKey || ev.ctrlKey || ev.shiftKey);
  };
  const up = () => { stop(); click?.(); };
  const stop = () => {
    window.removeEventListener("mousemove", move);
    window.removeEventListener("mouseup", up);
  };
  window.addEventListener("mousemove", move);
  window.addEventListener("mouseup", up);
}

let messageDragBusy = false;

async function dragMessagesOut(eml, stillHeld) {
  if (messageDragBusy) { status("Still writing the messages from the last drag…"); return; }
  const ids = (await selectedItems()).map((i) => i.id);
  if (!ids.length) return;
  const kind = eml ? ".eml" : ".msg";
  const what = ids.length === 1 ? "the message" : `${number.format(ids.length)} messages`;
  messageDragBusy = true;
  status(`Writing ${what} as ${kind} files…`);
  const win = window.__TAURI__.webviewWindow.getCurrentWebviewWindow();
  const unlisten = await win.listen("messages-written", (e) => {
    const { done, total } = e.payload;
    if (total > 1) status(`Writing messages as ${kind} files: ${number.format(done)} of ${number.format(total)}…`);
  }).catch(() => null);
  try {
    const written = await invoke("messages_write", { ids, eml });
    if (written.failed.length) {
      tell("Some messages weren't written", `${number.format(written.failed.length)} of ${number.format(ids.length)} couldn't be written as ${kind} files:\n\n${written.failed.slice(0, 10).map(([id, why]) => `Message ${id}: ${why}`).join("\n")}`);
    }
    if (!written.paths.length) return;
    const n = written.paths.length === 1 ? `1 ${kind} file` : `${number.format(written.paths.length)} ${kind} files`;
    if (stillHeld()) {
      await invoke("files_drag", { paths: written.paths });
      status(`Drop the ${n} in a folder (${eml ? "the original messages exactly" : "Outlook's format; hold Ctrl or Shift while dragging for .eml"}).`);
    } else {
      // the button was let go before the files were ready: into a folder chosen instead
      const chosen = await invoke("pick_paths", { what: "folder", title: `Save the ${n} into…`, kind: null }).catch((err) => { showError("Choosing a folder", err); return null; });
      if (!chosen?.length) { status(`The ${n} weren't saved.`); return; }
      const placed = await invoke("files_place", { paths: written.paths, dir: chosen[0] });
      status(`Saved ${placed.length === 1 ? `1 ${kind} file` : `${number.format(placed.length)} ${kind} files`} in ${chosen[0]}.`);
    }
  } catch (err) {
    showError(`Writing ${what} as ${kind} files`, err);
  } finally {
    messageDragBusy = false;
    unlisten?.();
  }
}

/** Export as .eml or .msg Files… (was Save as Files…; File ▸ Export, the right-click menu): the chosen messages (one, several, Select All, search results) written into
 *  a folder the user picks as .msg or .eml files, in the background, duplicates skipped, and a
 *  report of what was done. */
let saveFilesBusy = false;
async function saveMessagesAsFiles() {
  if (saveFilesBusy) { status("Still saving the messages from before…"); return; }
  // search results not all chosen: the chosen ones, or every one found
  const list = state.list;
  if (list?.kind === "search" && !state.allSel && list.total > 1) {
    const chosen = selectionCount();
    // (every message found, not only the newest 2,000 listed: Show All lists them first)
    const found = list.total;
    if (chosen < found) {
      const which = await ask({
        title: "Export which messages?",
        text: `The search found ${number.format(found)} messages; ${chosen ? `${number.format(chosen)} ${chosen === 1 ? "is" : "are"} chosen` : "none is chosen"}.`,
        buttons: [
          { label: "Cancel", value: null },
          ...(chosen ? [{ label: chosen === 1 ? "Only the one chosen" : `Only the ${number.format(chosen)} chosen`, value: "chosen" }] : []),
          { label: `All ${number.format(found)} found`, value: "all", primary: true },
        ],
      });
      if (!which) return;
      if (which === "all") {
        if (!list.all && list.total > list.rows.size) await showAllResults();
        selectAllMessages();
      }
    }
  }
  const ids = [...new Set((await selectedItems()).map((i) => i.id))];
  if (!ids.length) { status("Choose the messages to save first (Ctrl+A chooses every one in the list)."); return; }
  const what = ids.length === 1 ? "1 message" : `${number.format(ids.length)} messages`;
  const kind = await ask({
    title: `Export ${what} as files`,
    text: "Each message becomes a file named by its date and time, then its subject. Messages already saved in the folder, and second copies of the same message, are skipped.",
    buttons: [
      { label: "Cancel", value: null },
      { label: ".eml (the original, byte for byte)", value: "eml" },
      { label: ".msg (Outlook)", value: "msg", primary: true },
    ],
  });
  if (!kind) return;
  const chosen = await invoke("pick_paths", { what: "folder", title: `Save ${what} as .${kind} files into…`, kind: null }).catch((err) => { showError("Choosing a folder", err); return null; });
  if (!chosen?.length) return;
  const dir = chosen[0];
  saveFilesBusy = true;
  status(`Saving ${what} as .${kind} files in ${dir}…`);
  const win = window.__TAURI__.webviewWindow.getCurrentWebviewWindow();
  const unlisten = await win.listen("messages-exported", (e) => {
    const { done, total, written, skipped, failed } = e.payload;
    status(`Saving messages as .${kind} files: ${number.format(done)} of ${number.format(total)} (${number.format(written)} written, ${number.format(skipped)} duplicates skipped${failed ? `, ${number.format(failed)} failed` : ""})…`);
  }).catch(() => null);
  try {
    const r = await invoke("messages_export", { ids, eml: kind === "eml", dir });
    const lines = [`${number.format(r.written)} written as .${kind} files in ${dir}.`];
    if (r.same_message) lines.push(`${number.format(r.same_message)} skipped: the same message chosen twice, or a second copy of one already saved.`);
    if (r.already_there) lines.push(`${number.format(r.already_there)} skipped: already in that folder, exactly the same.`);
    if (r.failed.length) lines.push(`${number.format(r.failed.length)} couldn't be written:\n${r.failed.slice(0, 10).map(([id, why]) => `Message ${id}: ${why}`).join("\n")}${r.failed.length > 10 ? "\n…" : ""}`);
    status(lines[0]);
    tell("Messages saved as files", lines.join("\n\n"));
  } catch (err) {
    showError(`Saving ${what} as files`, err);
  } finally {
    saveFilesBusy = false;
    unlisten?.();
  }
}

/** Ctrl+A: every message in the list shown (a mailbox, a folder, All Mail, search results). */
function selectAllMessages() {
  const list = state.list;
  if (!list || !listCount(list)) return;
  state.allSel = true;
  state.sel = new Set();
  if (state.selected < 0) state.selected = 0;
  state.anchor = state.selected;
  showSelection();
  $("list").focus();
}

/** The selected messages, each with the folder it's taken from (the open folder, else the
 *  first one it's in). Rows not loaded yet (a long Shift run, Select All) are looked up. */
async function selectedItems() {
  // a message window: its message, in the folder it's in
  if (READER) return current ? [{ id: current.id, from: current.folder_ids?.[0] ?? null, row: { id: current.id, subject: current.subject } }] : [];
  const list = state.list;
  if (!list) return [];
  const own = list.kind === "folder" ? list.folders[0] : null;
  if (state.allSel && list.all && list.rows.size < list.total) {
    const all = await invoke("kept_ids", { key: list.all });
    const kept = new Map([...list.rows.values()].map((row) => [row.id, row]));
    return all.map((id) => ({ id, from: kept.get(id)?.labels?.[0]?.[0] ?? null, row: kept.get(id) }));
  }
  if (state.allSel && list.kind !== "search" && list.rows.size < list.total) {
    const all = await invoke("list_ids", listArgs(list));
    return all.map(([id, folder]) => ({ id, from: own ?? folder }));
  }
  const indexes = state.allSel ? Array.from({ length: listCount(list) }, (_, i) => i) : [...state.sel].sort((a, b) => a - b);
  // pages of a long Shift run that were never shown
  const pages = [...new Set(indexes.filter((i) => !list.rows.has(i)).map((i) => Math.floor(i / PAGE)))];
  for (const page of pages) {
    const rows = await readPage(list, page);
    rows.forEach((row, i) => list.rows.set(page * PAGE + i, row));
  }
  return indexes.map((i) => list.rows.get(i)).filter(Boolean).map((row) => ({ id: row.id, from: own ?? row.labels?.[0]?.[0] ?? null, row }));
}

/** The keys across the top of the keyboard, by where they are (not what they type, so the same
 *  keys work on a Mac, a PC, and keyboards of other languages where the digits need Shift), and
 *  the keypad's: 1 to 9 and 0 are the first ten labels, - the eleventh, = (+) the twelfth. */
const LABEL_KEY_CODES = ["Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9", "Digit0", "Minus", "Equal"];
const LABEL_PAD_CODES = ["Numpad1", "Numpad2", "Numpad3", "Numpad4", "Numpad5", "Numpad6", "Numpad7", "Numpad8", "Numpad9", "Numpad0", "NumpadSubtract", "NumpadAdd"];
/** Which label (0-based) a key gives, or -1. */
function labelKeyIndex(e) {
  const i = LABEL_KEY_CODES.indexOf(e.code);
  return i >= 0 ? i : LABEL_PAD_CODES.indexOf(e.code);
}
/** The key shown beside the n-th label (0-based). */
const LABEL_KEY_NAMES = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0", "-", "="];

/** Label keys in the message list (before type-to-select), in every look: 1 to 0, -, and = give
 *  the selected messages the first twelve labels (pressed again: taken off); in Thunderbird-style
 *  0 takes every tag off, as there; Gmail-style's L opens Label as. */
/** Message ▸ Label ▸ None / a label by its place in the list (the menu's commands, in the main
 *  window and in a message window alike). True when it was one. */
function labelCommand(act) {
  if (act === "label-none") { clearLabels(); return true; }
  const label = /^label-(\d+)$/.exec(act || "");
  if (!label) return false;
  loadLabels().then(() => {
    const l = state.labelDefs?.[Number(label[1]) - 1];
    if (l) toggleLabelOn(l.name);
  });
  return true;
}
function lookLabelKey(e) {
  if (e.ctrlKey || e.altKey || e.metaKey) return false;
  if (state.skin === "thunderbird" && e.code === "Digit0") { clearLabels(); return true; }
  const i = labelKeyIndex(e);
  if (i >= 0) {
    const l = state.labelDefs?.[i];
    if (l) toggleLabelOn(l.name);
    else status(`No label ${LABEL_KEY_NAMES[i]} yet: Settings ▸ Organizing ▸ Labels adds one.`);
    return true;
  }
  if (state.skin === "gmail" && e.key.toLowerCase() === "l") { labelMenuFrom(null); return true; }
  return false;
}
// a message window (popped out or inside Eleonora): the label keys work on its message too,
// whenever the keyboard isn't in a field
if (READER) {
  document.addEventListener("keydown", (e) => {
    if (e.target.closest?.("input, textarea, select, [contenteditable], dialog")) return;
    if (lookLabelKey(e)) e.preventDefault();
  });
}
$("list").addEventListener("keydown", (e) => {
  if (lookLabelKey(e)) { e.preventDefault(); return; }
  // (Alt+arrows: the previous / next message, done once by the window's own key handler)
  if (e.altKey && e.key.startsWith("Arrow")) return;
  const page = Math.max(1, Math.floor($("list").clientHeight / rowHeight) - 1);
  const count = state.list ? listCount(state.list) : 0;
  const moves = { ArrowDown: 1, ArrowUp: -1, PageDown: page, PageUp: -page };
  const how = e.shiftKey ? "range" : "only";
  // already there (a key held at the top or bottom of the list): nothing to do, so the message
  // shown isn't drawn again
  const to = (i) => {
    if (i === state.selected && (how === "range" || selectionCount() <= 1)) return;
    select(i, true, how);
  };
  if (e.key in moves) to(Math.min(count - 1, Math.max(0, state.selected + moves[e.key])));
  else if (e.key === "Home") to(0);
  else if (e.key === "End") to(count - 1);
  else if (e.key.toLowerCase() === "a" && (e.ctrlKey || e.metaKey)) selectAllMessages();
  // classic Eudora's keys (tocview.cpp): Shift+Space read / unread, Backspace deletes; Enter
  // goes into the message to read it
  else if (e.key === " " && e.shiftKey) {
    const row = state.list?.rows.get(state.selected);
    if (row) changeStatus(row.flags & UNREAD ? "read" : "unread");
  } else if (e.key === "Backspace" && !e.ctrlKey && !e.altKey) deleteSelected();
  else if (e.key === "Enter" && !e.ctrlKey && !e.altKey && (document.body.classList.contains("no-preview") || windowTabs())) {
    // (Classic Eudora: Enter opens the message, maximized inside with a tab of its own, as 7.1)
    const row = state.list?.rows.get(state.selected);
    if (selectionCount() > 1) openSelectedInside();
    else if (row && (windowTabs() || previewOff())) openInnerReader(row.id, row.subject);
    else if (row) popOutReader(row.id, row.subject);
  } else if (e.key === "Enter" && !e.ctrlKey && !e.altKey) focusMessage();
  // type to select (classic's, tocview.cpp FindTTS): letters typed within a second make a phrase,
  // matched anywhere in the sender (the subject when sorted by subject), from the message after
  // this one, round to the top
  else if (e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey && (e.key !== " " || Date.now() - typed.at < 1000)) typeToSelect(e.key);
  else return;
  e.preventDefault();
});

const typed = { text: "", at: 0 };
function typeToSelect(key) {
  const now = Date.now();
  typed.text = now - typed.at > 1000 ? key : (typed.text + key).slice(0, 32);
  typed.at = now;
  const list = state.list;
  if (!list) return;
  const want = typed.text.toLowerCase();
  const bySubject = state.sort?.key === "subject";
  const text = (row) => (bySubject ? row.subject || "" : whoOf(row) || "").toLowerCase();
  const count = listCount(list);
  // (a phrase of one letter moves on; a longer one may stay on the message it already matches)
  const start = typed.text.length === 1 ? state.selected + 1 : state.selected;
  for (let n = 0; n < count; n++) {
    const i = (Math.max(0, start) + n) % count;
    const row = list.rows.get(i);
    if (row && text(row).includes(want)) {
      select(i);
      return;
    }
  }
  status(`No message ${bySubject ? "about" : "from"} “${typed.text}” among those loaded.`);
}

/** The keyboard into the message shown (Enter from the list; F6 too). */
function focusMessage() {
  const frame = $("m-body")?.querySelector("iframe");
  if (frame) {
    frame.focus();
    try { frame.contentDocument?.body?.focus(); } catch { /* (its own document) */ }
    return;
  }
  const body = $("m-body");
  if (body) { body.tabIndex = -1; body.focus(); }
}

// ------------------------------------------------------------------ search

let searchTimer = null;

/** The one search box searches what's open: the mail, the
 *  calendar's events, or the contacts. Each keeps its own words while another is shown. */
const SEARCH_TARGETS = {
  mail: null, // (the box's own label, placeholder and tip, read at start)
  calendar: { label: "Search events", placeholder: "Search events: title, place, people, notes", title: "Searches the calendar's events (Esc clears it)" },
  contacts: { label: "Find a contact", placeholder: "Find a contact: name, address, number, or company", title: "Finds contacts by any of their details (Esc clears it)" },
  todo: { label: "Find a task", placeholder: "Find a task: its title, notes, or list", title: "Finds To Do tasks by their words (Esc clears it)" },
};
const searchWords = { mail: "", calendar: "", contacts: "", todo: "" };
let searchTarget = "mail";
function setSearchTarget(target) {
  const box = $("query");
  if (!SEARCH_TARGETS.mail) SEARCH_TARGETS.mail = { label: box.getAttribute("aria-label"), placeholder: box.placeholder, title: box.title };
  if (target === searchTarget) return;
  clearTimeout(searchTimer);
  searchWords[searchTarget] = box.value;
  searchTarget = target;
  const t = SEARCH_TARGETS[target];
  box.value = searchWords[target];
  box.placeholder = t.placeholder;
  box.title = t.title;
  box.setAttribute("aria-label", t.label);
  document.body.dataset.search = target;
}
window.setSearchTarget = setSearchTarget;
/** The words typed for the calendar or the contacts, whether or not they're shown now. */
function searchText(target) {
  return (searchTarget === target ? $("query").value : searchWords[target]).trim();
}
/** A search of the mail from elsewhere (Advanced Search, a subscription's Show): the box back to
 *  the mail first. */
function searchMail(words) {
  setSearchTarget("mail");
  $("query").value = words;
  runSearch();
}
window.searchMail = searchMail;
/** Clears the words for the calendar or the contacts (the calendar's Today, a view chosen). */
function clearSearchFor(target) {
  searchWords[target] = "";
  if (searchTarget === target) $("query").value = "";
}
window.clearSearchFor = clearSearchFor;

/** Show All: every message the search found, listed a page at a time as the list scrolls (a
 *  search lists its newest 2,000), so Select All, Export, Transfer, and Delete reach them all. */
async function showAllResults() {
  const list = state.list;
  const query = $("query").value.trim();
  if (!list || list.kind !== "search" || !query) return;
  const order = $("order").value === "oldest" || (state.sort?.key === "date" && state.sort.asc) ? "oldest" : "newest";
  const n = number.format(list.total);
  const stop = working($("list-count"), tx("Listing all {n} messages found…", { n }));
  try {
    const kept = await invoke("search_all", { query, total: list.total, order, everywhere: state.searchEverywhere });
    if ($("query").value.trim() !== query) return;
    setList({ kind: "search", key: "search", folders: [], title: `Search: ${query}`, total: kept.total, all: kept.key, rows: new Map(), pending: new Set() });
    status(tx("All {n} messages found are listed: Select All (Ctrl+A) chooses every one, for Export, Transfer, or Delete.", { n: number.format(kept.total) }));
  } catch (err) {
    showError("Listing every message found", err);
  } finally {
    stop?.();
  }
}

$("list-show-all")?.addEventListener("click", () => showAllResults());

async function runSearch() {
  const query = $("query").value.trim();
  if (searchTarget === "calendar" && calState.on) { calState.query = query; calRender(); return; }
  if (searchTarget === "contacts" && state.contactsOn) { loadAddressBook(); return; }
  if (searchTarget === "todo" && todoState.on) { todoRender(); return; }
  window.closeCalendar?.(); // (a mail search: the results in place of the calendar)
  window.closeTodo?.();
  window.closeContacts?.();
  if (!query) {
    openView(state.views.has(store.get("lastView", "filtered")) ? store.get("lastView", "filtered") : "filtered");
    return;
  }
  const started = performance.now();
  try {
    const found = await invoke("search", { query, limit: SEARCH_LIMIT, order: $("order").value, everywhere: state.searchEverywhere });
    if ($("query").value.trim() !== query) return;
    // sorted by a column heading: the results too
    const rows = new Map((listSort().custom ? [...found.rows].sort(compareRows) : found.rows).map((row, i) => [i, row]));
    setList({ kind: "search", key: "search", folders: [], title: `Search: ${query}`, total: found.total, rows, pending: new Set() });
    showSearchHelp(found);
    status(undefined, `Searched ${state.searchExcluded.size && !state.searchEverywhere ? "the mailboxes searched" : "every account"} in ${found.millis.toFixed(0)} ms (${(performance.now() - started).toFixed(0)} ms in all)`);
    const c = found.header_coverage;
    if (c && c.covered < c.total) {
      status(`Searching by header covers ${number.format(c.covered)} of ${number.format(c.total)} messages so far: the download prepares it in the background (new mail first, then older mail, newest down).`);
    }
  } catch (err) {
    showError("The search couldn't run", err);
  }
}

/** The quick filter (Pandora's Quick Search): the open mailbox narrowed as you type, and by a
 *  range of dates. It's a search of only that mailbox's messages (`mailboxid:`), the results in
 *  the list; ✕ or Esc shows the whole mailbox again. */
var quickFilter = { base: null, timer: 0 }; // (var: setList, earlier in the file, may run first)
function quickFilterOpen(on) {
  const show = on ?? $("quick-filter").hidden;
  $("quick-filter").hidden = !show;
  $("list-filter").setAttribute("aria-expanded", String(show));
  if (show) $("qf-words").focus();
  else quickFilterClear();
}
function quickFilterClear() {
  for (const id of ["qf-words", "qf-from", "qf-to"]) $(id).value = "";
  const base = quickFilter.base;
  quickFilter.base = null;
  if (base && state.list?.key === "quick-filter") openView(base);
}
function ymd(d) {
  const pad = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}
async function quickFilterRun() {
  const words = $("qf-words").value.trim();
  const from = $("qf-from").value;
  const to = $("qf-to").value;
  if (!words && !from && !to) { quickFilterClear(); return; }
  if (!quickFilter.base) {
    const list = state.list;
    if (!list || list.kind === "search" || !(list.folders || []).length) { status(tx("Open a mailbox first, then filter it.")); return; }
    quickFilter.base = list.key;
    quickFilter.folders = list.folders.filter((f) => f > 0);
    quickFilter.title = list.title;
  }
  let query = `mailboxid:${quickFilter.folders.join(",")}`;
  if (from && to) query += ` received:${from}..${to}`;
  else if (from) query += ` received:>=${from}`;
  else if (to) query += ` received:<=${to}`;
  if (words) query += ` (${words})`;
  try {
    const found = await invoke("search", { query, limit: SEARCH_LIMIT, order: $("order").value, everywhere: true });
    if (!quickFilter.base) return;
    const rows = new Map((listSort().custom ? [...found.rows].sort(compareRows) : found.rows).map((row, i) => [i, row]));
    setList({ kind: "search", key: "quick-filter", folders: [], title: `${quickFilter.title} (${tx("filtered")})`, total: found.total, rows, pending: new Set() });
    showSearchHelp(found);
  } catch (err) {
    showError("Filtering the mailbox", err);
  }
}
$("list-filter").addEventListener("click", () => quickFilterOpen());
for (const id of ["qf-words", "qf-from", "qf-to"]) {
  $(id).addEventListener("input", () => { clearTimeout(quickFilter.timer); quickFilter.timer = setTimeout(quickFilterRun, 250); });
}
$("quick-filter").addEventListener("keydown", (e) => { if (e.key === "Escape") { e.preventDefault(); quickFilterOpen(false); $("list").focus(); } });
$("qf-clear").addEventListener("click", () => quickFilterOpen(false));
for (const b of $("quick-filter").querySelectorAll("[data-days]")) {
  b.addEventListener("click", () => {
    $("qf-from").value = ymd(new Date(Date.now() - Number(b.dataset.days) * 86_400_000));
    $("qf-to").value = "";
    quickFilterRun();
  });
}

/** Group By (Pandora's): the open list's messages under headings by date, sender, or subject,
 *  each folded until opened (a click or Enter), with its count. A message opens with a click;
 *  "No groups" shows the list again. */
const grouping = { by: "", key: null };
const GROUP_DATE = { today: "Today", yesterday: "Yesterday", "this-week": "This week", "last-week": "Last week", "this-month": "Earlier this month", undated: "No date" };
function groupLabel(g) {
  if (grouping.by !== "date") return g.label;
  if (GROUP_DATE[g.key]) return tx(GROUP_DATE[g.key]);
  const [kind, value] = g.key.split(":");
  if (kind === "year") return value;
  if (kind === "month") { const [y, m] = value.split("-").map(Number); return dateFormat({ month: "long", year: "numeric" }).format(new Date(y, m - 1, 1)); }
  return g.label;
}
async function groupList(by) {
  grouping.by = by;
  sendListMenus();
  const box = $("list-groups");
  if (!by || !state.list) { box.hidden = true; $("list").hidden = false; return; }
  const list = state.list;
  grouping.key = list.key;
  box.hidden = false;
  $("list").hidden = true;
  box.replaceChildren(el("p", "p-note", tx("Grouping {n} messages…", { n: number.format(list.total) })));
  let ids;
  try {
    ids = list.kind === "search" ? [...list.rows.values()].map((r) => r.id) : (await invoke("list_ids", listArgs(list))).map(([id]) => id);
  } catch (err) { showError("Grouping the list", err); return; }
  let groups;
  try { groups = await invoke("group_list", { ids, by }); } catch (err) { showError("Grouping the list", err); return; }
  if (grouping.key !== list.key || grouping.by !== by) return;
  const when = dateFormat({ month: "short", day: "numeric", year: "numeric" });
  box.replaceChildren(...groups.map((g) => {
    const head = el("div", "lg-head");
    head.setAttribute("role", "treeitem");
    head.setAttribute("aria-expanded", "false");
    head.tabIndex = 0;
    head.append(el("span", "lg-arrow", "▶"), el("span", "lg-name", groupLabel(g)), el("span", "lg-count", number.format(g.ids.length)));
    const body = el("div", "lg-body");
    body.hidden = true;
    const toggle = async () => {
      const open = body.hidden;
      body.hidden = !open;
      head.setAttribute("aria-expanded", String(open));
      head.querySelector(".lg-arrow").textContent = open ? "▼" : "▶";
      if (open && !body.childElementCount) {
        let rows = [];
        try { rows = await invoke("rows_of", { ids: g.ids.slice(0, 500) }); } catch (err) { showError("Opening the group", err); return; }
        const byId = new Map(rows.map((r) => [r.id, r]));
        for (const id of g.ids.slice(0, 500)) {
          const r = byId.get(id);
          if (!r) continue;
          const line = el("div", "lg-row" + (r.flags & 1 ? " unread" : ""));
          line.tabIndex = 0;
          line.setAttribute("role", "treeitem");
          line.append(el("span", "lg-date", r.date ? when.format(new Date(r.date * 1000)) : ""), el("span", "lg-from", r.from), el("span", "lg-subject", r.subject || tx("(no subject)")));
          const open_ = () => { for (const x of box.querySelectorAll(".lg-row.on")) x.classList.remove("on"); line.classList.add("on"); showMessage(id); };
          line.addEventListener("click", open_);
          line.addEventListener("keydown", (e) => { if (e.key === "Enter") open_(); });
          body.append(line);
        }
        if (g.ids.length > 500) body.append(el("p", "p-note", tx("The newest 500 of {n}: search or filter to see the others.", { n: number.format(g.ids.length) })));
      }
    };
    head.addEventListener("click", toggle);
    head.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " " || e.key === "ArrowRight" || e.key === "ArrowLeft") { e.preventDefault(); if ((e.key === "ArrowRight") === !body.hidden && e.key !== "Enter" && e.key !== " ") return; toggle(); } });
    const wrap = el("div", "lg-group");
    wrap.append(head, body);
    return wrap;
  }));
  if (!groups.length) box.replaceChildren(el("p", "p-note", tx("No messages.")));
}
$("list-group").addEventListener("change", () => groupList($("list-group").value));

/** Above the results: what was repaired in the search, corrected searches to try (click one to
 *  run it), or "No results." */
function showSearchHelp(found) {
  const box = $("search-help");
  const parts = (found.notes || []).map((n) => el("p", "", n));
  if (found.suggestions?.length) {
    const tries = el("div", "try");
    tries.append(el("span", "", found.total ? "Or try:" : "Try:"));
    for (const s of found.suggestions) {
      const b = el("button");
      b.append(el("b", "", s.query || "(nothing)"));
      b.title = s.why;
      b.addEventListener("click", () => { $("query").value = s.query; runSearch(); });
      tries.append(b);
    }
    parts.push(tries, ...found.suggestions.map((s) => el("p", "why", s.why)));
  }
  if (!found.total) parts.unshift(el("p", "", "No results."));
  // what the mailboxes left out of search would have added
  if (found.hidden) {
    const p = el("p", "", `${number.format(found.hidden)} more ${found.hidden === 1 ? "result is" : "results are"} in mailboxes left out of search. `);
    const b = el("button", "", "Include them");
    b.addEventListener("click", () => { state.searchEverywhere = true; showEverywhereButton(); runSearch(); });
    p.append(b);
    parts.push(p);
  }
  box.replaceChildren(...parts);
  box.hidden = !parts.length;
}

$("query").addEventListener("input", () => {
  clearTimeout(searchTimer);
  searchTimer = setTimeout(runSearch, 250);
});
$("query").addEventListener("keydown", (e) => {
  if (e.key === "Enter") { clearTimeout(searchTimer); searchToFront(); }
  if (e.key === "Escape") { $("query").value = ""; runSearch(); }
  if (e.key === "ArrowDown") {
    if (searchTarget === "contacts") $("ab-list").focus();
    else if (searchTarget === "calendar") $("cal-body").querySelector("[data-id]")?.focus();
    else if (searchTarget === "todo") $("todo-list").querySelector(".todo-row input")?.focus();
    else { $("list").focus(); select(Math.max(0, state.selected)); }
    e.preventDefault();
  }
});
/** Enter in the search box or a click on its magnifying glass: the search runs and its results
 *  come to the front, over a message opened in front of the list. */
function searchToFront() {
  clearTimeout(searchTimer);
  if (!READER && searchTarget !== "contacts" && searchTarget !== "calendar" && searchTarget !== "todo") showMailbox(false);
  runSearch();
}
$("search-go").addEventListener("click", () => { searchToFront(); $("query").focus(); });
// the order beside the search box: a search's results in that order; with nothing searched, the open
// list put in date order
$("order").addEventListener("change", () => {
  if ($("query").value.trim() || state.list?.kind === "search") { runSearch(); return; }
  const oldest = $("order").value === "oldest";
  state.sort = { column: "date", key: "date", asc: oldest };
  store.set("listSort", state.sort);
  showSortMark();
  resort();
  status($("order").value === "relevance" ? "Best match orders search results; the list stays newest first." : oldest ? "Oldest first." : "Newest first.");
});

document.addEventListener("keydown", (e) => {
  // (Ctrl+F searches the mail, except where the look's program uses it otherwise: Outlook and
  // Pandora forward, Thunderbird finds in the message; their menus carry those)
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "f" && !["outlook", "thunderbird", "pandora"].includes(state.uiMode?.menus)) {
    // (Classic: Find Messages, the advanced search window, as classic Eudora's Ctrl+F)
    if (document.body.classList.contains("classic")) window.openAdvancedSearch?.();
    else { $("query").focus(); $("query").select(); }
    e.preventDefault();
  } else if (e.key === "Escape" && !e.defaultPrevented && !document.querySelector("dialog[open]") && closeTopReader()) {
    e.preventDefault();
  } else if (e.key === "Escape" && document.body.classList.contains("showing-message") && !$("prefs").open) {
    closeMessage();
    $("list").focus();
  }
});

// ------------------------------------------------------------------ the message

let current = null; // the message shown (from the "message" command)

async function showMessage(id) {
  state.messageId = id;
  // (the next start opens on it again)
  if (!READER && state.list) store.set("lastMessage", { key: state.list.key, id });
  try {
    // (View ▸ Character Encoding: only for the message it was chosen for)
    if (charsetShown.id !== id) charsetShown = { id, charset: "auto" };
    const m = await invoke("message", { id, charset: charsetShown.charset === "auto" ? null : charsetShown.charset });
    if (state.messageId !== id) return;
    sendListMenus();
    current = m;
    markReadSoon(id);
    if (skin().reading === "replace") document.body.classList.add("showing-message");
    renderMessage();
  } catch (err) {
    showError("Reading the message", err);
  }
}

/** Looks that show the message in place of the list go back to the list. */
function closeMessage() {
  document.body.classList.remove("showing-message");
}

/** No message shown (the one shown moved away): the reading pane says to choose one. */
function emptyReader() {
  state.messageId = null;
  current = null;
  closeMessage();
  $("message").hidden = true;
  $("message-empty").textContent = "Choose a message to read it.";
  $("message-empty").hidden = false;
}

$("m-back").addEventListener("click", () => {
  closeMessage();
  $("list").focus();
});

/** Ctrl+F4 with no message window in front: the message in the reading pane closes (its row stays selected);
 *  pressed again, the mailbox closes, back to the one open before it (search results: back to
 *  their mailbox), as closing classic Eudora's front mailbox window showed the one behind. */
function closeShown() {
  if (state.messageId != null || document.body.classList.contains("showing-message")) {
    emptyReader();
    $("list").focus();
    return;
  }
  const now = state.list?.key;
  let back = now === "search" && state.views.has(lastOpenedView) ? lastOpenedView : null;
  while (!back && mailboxHistory.length) {
    const k = mailboxHistory.pop();
    if (k !== now && state.views.has(k)) back = k;
  }
  if (!back) { status("No other mailbox was open before this one."); return; }
  openView(back, true).then(() => $("list").focus()).catch((err) => showError("Opening the mailbox", err));
}

function people(list) {
  return list.map(personText).join(", ");
}

/** People as text with each address its own span (a right-click on one: addressMenu). */
function addressSpans(list) {
  return list.flatMap((p, i) => {
    const span = el("span", "m-person", personText(p));
    span.dataset.address = p.address || "";
    span.dataset.name = p.name || "";
    return i ? [", ", span] : [span];
  });
}

/** Copies `text` to the clipboard and says so ("Copied the email address"). */
async function copyText(text, what) {
  try {
    await navigator.clipboard.writeText(text);
  } catch {
    // (the older way, where the clipboard API isn't offered)
    const box = el("textarea");
    box.value = text;
    box.style.cssText = "position: fixed; left: -9999px";
    document.body.append(box);
    box.select();
    document.execCommand("copy");
    box.remove();
  }
  status(`Copied ${what}: ${text}`);
  announce(`Copied ${what}`);
}

/** A small icon button beside a value (Copy, Write, Call, Edit), named by `label` for screen
 *  readers and its tooltip. */
function miniButton(iconName, label, onClick, text = "") {
  const b = el("button", text ? "mini-btn with-text" : "mini-btn");
  b.type = "button";
  b.title = label;
  b.setAttribute("aria-label", label);
  b.append(icon(iconName));
  if (text) b.append(el("span", "", text));
  b.addEventListener("click", (e) => { e.stopPropagation(); onClick(); });
  return b;
}

/** The contact holding `address` (any of its email addresses), from the address book as last
 *  read; read once when there's none yet. */
async function contactFor(address) {
  const want = (address || "").trim().toLowerCase();
  if (!want) return null;
  let rows = abCache.get("all") ?? store.get("abCache", null);
  if (!rows) {
    rows = await invoke("cards_list", { query: "", account: null }).catch(() => []);
    abCache.set("all", rows);
  }
  return rows.find((r) => (r.card?.emails || []).some((e) => (e.value || "").trim().toLowerCase() === want)) || null;
}

/** Contacts opened at a contact's editor: `row` to edit, else a new contact filled in from
 *  `person` ({name, address}). */
async function openContactEditor(row, person) {
  await openAddressBook(null);
  if (row) {
    const fresh = ab.rows.find((r) => r.id === row.id) || row;
    showCard(fresh);
    await editCard(fresh);
  } else {
    await editCard(null, person);
  }
}

/** Beside the sender of the message shown. */
function renderFromTools(m) {
  const tools = $("m-from-tools");
  const person = m.from?.[0];
  tools.replaceChildren();
  if (!person?.address) return;
  const vip = highPriorityOf(person.address);
  if (vip) {
    const star = el("span", "m-vip", "★");
    star.title = tx("High priority sender ({who}): always kept in the Inbox. Right-click the address to change it.", { who: vip });
    star.setAttribute("role", "img");
    star.setAttribute("aria-label", star.title);
    tools.append(star);
  }
  tools.append(miniButton("copy", `Copy ${person.address}`, () => copyText(person.address, "the email address")));
  // a new message to them, not a reply
  const to = addressEntry(person.name, person.address);
  tools.append(miniButton("envelope", `Write a new message to ${person.address}`, () => invoke("open_compose", { mode: "new", to }).catch((err) => showError("Opening a message window", err))));
  // (a message in a window of its own: Contacts are in the main window)
  if (READER) return;
  const id = m.id;
  contactFor(person.address).then((row) => {
    if (current?.id !== id) return;
    tools.append(row
      ? miniButton("pen-to-square", `Edit the contact ${row.shown || person.address}`, () => openContactEditor(row, null), "Edit contact")
      : miniButton("address-book", `Add ${person.name || person.address} to your contacts`, () => openContactEditor(null, person), "Add contact"));
  }).catch(() => {});
}

function renderMessage() {
  const m = current;
  // a fraud (phishing): said plainly; its links and pictures are off and can't be turned on
  // a draft in a Drafts folder (written here, in Outlook, or on the phone): written on from here
  $("m-draft").hidden = !m.draft;
  $("m-fraud").hidden = !m.warning;
  $("m-fraud").querySelector("span").textContent = m.warning || "";
  $("message-empty").hidden = true;
  $("message").hidden = false;
  $("m-subject").textContent = m.subject || "(no subject)";
  $("m-subject").title = m.original_subject != null ? `Originally: ${m.original_subject || "(no subject)"}` : "";
  // the name and its address apart, so a look can set them differently (Gmail-style: the name
  // bold, the address small and gray); the text reads the same
  $("m-from").replaceChildren(...(m.from?.length ? m.from.flatMap((p, i) => [
    ...(i ? [", "] : []),
    ...(p.name && p.address ? [el("span", "m-who", p.name), " ", el("span", "m-addr", `<${p.address}>`)] : [el("span", "m-who", p.name || p.address)]),
  ]) : ["(no sender)"]));
  // (a right-click on the From line is about its first address: addressMenu)
  $("m-from").dataset.address = m.from?.[0]?.address || "";
  $("m-from").dataset.name = m.from?.[0]?.name || "";
  $("m-edited").hidden = !m.edited;
  smimeBar(m);
  renderFromTools(m);
  showSenderPhoto(m);
  $("m-to").replaceChildren(...addressSpans(m.to));
  $("m-to-line").hidden = !m.to.length;
  $("m-cc").replaceChildren(...addressSpans(m.cc));
  $("m-cc-line").hidden = !m.cc.length;
  $("m-date").textContent = m.date ? fullFormat.format(new Date(m.date * 1000)) : "No date";
  $("m-folders").textContent = foldersShown(m.folders);
  $("m-id").textContent = m.message_id_made ? `(none; made from the content: ${m.message_id})` : `<${m.message_id}>`;
  // every original copy kept: where it came from; a click shows its own bytes (Source)
  state.sourceCopy = null;
  const copies = $("m-copies");
  copies.replaceChildren(...m.copies.map((c, i) => {
    const link = el("a", "copy-link", `${i + 1}. ${c.from}${c.format === "exchange-export" ? " (Exchange's export)" : ""}, ${sizeText(c.size)}`);
    link.href = "#";
    link.title = "Show this copy's own bytes";
    link.addEventListener("click", (e) => {
      e.preventDefault();
      state.sourceCopy = c;
      setView("source");
      renderBody();
    });
    return link;
  }));
  $("m-copies-line").hidden = !m.copies.length;
  // a payment's receipt / a receipt's payment: a click opens it
  $("m-linked-line").hidden = !m.linked?.length;
  $("m-linked").replaceChildren(...(m.linked || []).map((l) => {
    const link = el("a", "m-copy", `${l.kind === "receipt" ? "Receipt" : "Payment"}: ${l.from.replace(/\s*<[^>]*>/, "")}, ${l.subject} ($${(l.cents / 100).toFixed(2)}, ${whenText(l.date * 1000, { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" })})`);
    link.href = "#";
    link.title = "Open it";
    link.addEventListener("click", (e) => { e.preventDefault(); showMessage(l.id); });
    return link;
  }));
  const problems = $("m-problems");
  problems.hidden = !m.problems.length;
  problems.lastElementChild.textContent = m.problems.join("; ");
  renderAttachments(m);
  // an invitation: its meeting and the answers (calendar.js)
  window.showInviteBar?.(m);
  showAiMark(m.id);
  const shownPictures = m.html ? m.attachments.filter((a) => a.inline).length : 0;
  const real = m.attachments.length - shownPictures;
  showPictureBar(m);
  if (m.html && m.web_pictures?.length && !m.picturesShown && safeSender(m)) loadPictures(m);
  renderBody();
  status(`${sizeText(m.size)} stored${m.html ? ", HTML" : ", text"}${real ? `, ${real} attachment${real > 1 ? "s" : ""}` : ""}${shownPictures ? `, ${shownPictures} picture${shownPictures > 1 ? "s" : ""} in it` : ""}`);
}

/** The system's icon for a file's kind (as Explorer / Finder shows it), one
 *  request per extension; the paperclip until it comes, or when the system has none. */
const fileIcons = new Map();
function fileIcon(name) {
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
  const holder = el("span", "file-icon");
  holder.append(icon("paperclip"));
  if (!fileIcons.has(ext)) fileIcons.set(ext, invoke("file_icon", { name: ext ? `file.${ext}` : "file" }).catch(() => null));
  fileIcons.get(ext).then((url) => {
    if (!url) return;
    const img = document.createElement("img");
    img.src = url;
    img.alt = "";
    holder.replaceChildren(img);
  });
  return holder;
}

/** The attachment chips: on the Message tab, not the pictures the message shows itself; on Text, Headers and Source every one. */
function renderAttachments(m) {
  const list = state.view === "message" && m.html ? m.attachments.filter((a) => !a.inline) : m.attachments;
  $("m-attachments").replaceChildren(...list.map((a) => {
    const chip = el("span", a.missing ? "chip missing" : "chip");
    if (a.missing) {
      // a classic Eudora file that wasn't found (Tools ▸ Find Old Attachments… looks again)
      chip.title = `Not found: classic Eudora kept this file apart from the message, at ${a.missing}. Tools ▸ Find Old Attachments… looks in a folder or an old backup drive.`;
      chip.append(icon("paperclip"), el("span", "", `${a.name} (not found)`));
    } else {
      // a click opens it with the system's program; the arrow saves it
      chip.title = `${a.mime}, ${sizeText(a.size)}: click to open`;
      chip.classList.add("openable");
      chip.append(fileIcon(a.name), el("span", "", `${a.name} (${sizeText(a.size)})`));
      const save = el("button", "chip-save");
      save.title = `Save ${a.name}…`;
      save.append(icon("download"));
      save.addEventListener("click", (e) => { e.stopPropagation(); saveAttachments(m, a); });
      chip.append(save);
      chip.addEventListener("click", () => {
        // (the click that ends a drag doesn't open it)
        if (chip.dataset.dragged) { delete chip.dataset.dragged; return; }
        openAttachment(m, a);
      });
      // dragged out as a real file: to the desktop, Slack, Teams, any program,
      // or into a message being written (attached there): the system's own drag, started once
      // the mouse moves a few pixels with the button down (a click still opens it)
      chip.draggable = false;
      chip.addEventListener("mousedown", (e) => {
        if (e.button !== 0 || e.target.closest(".chip-save")) return;
        e.preventDefault(); // (never a text selection: a press and drag here drags the file)
        const x0 = e.clientX;
        const y0 = e.clientY;
        const move = (ev) => {
          if (Math.abs(ev.clientX - x0) + Math.abs(ev.clientY - y0) < 6) return;
          stop();
          chip.dataset.dragged = "1";
          invoke("attachment_drag", { id: m.id, part: a.part }).catch((err) => tell("Not dragged", String(err)));
        };
        const stop = () => {
          window.removeEventListener("mousemove", move);
          window.removeEventListener("mouseup", stop);
        };
        window.addEventListener("mousemove", move);
        window.addEventListener("mouseup", stop);
      });
    }
    // right-click: open, save, copy the file, copy its name
    chip.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      e.stopPropagation();
      const items = [];
      if (!a.missing) {
        items.push(["Open", () => openAttachment(m, a)]);
        items.push(["Save As…", () => saveAttachments(m, a)]);
        items.push(["Copy", () => copyAttachment(m, a)]);
      }
      items.push(["Copy Name", () => copyText(a.name, "the file name")]);
      folderMenu.replaceChildren(...items.map(([text, act]) => {
        const b = el("button", "", text);
        b.addEventListener("click", () => { folderMenu.hidden = true; act(); });
        return b;
      }));
      folderMenu.hidden = false;
      folderMenu.style.left = `${Math.min(e.clientX, innerWidth - folderMenu.offsetWidth - 8)}px`;
      folderMenu.style.top = `${Math.min(e.clientY, innerHeight - folderMenu.offsetHeight - 8)}px`;
      folderMenu.querySelector("button")?.focus();
    });
    return chip;
  }));
  if (list.filter((a) => !a.missing).length > 1) {
    const all = el("button", "chip-all", "Save All…");
    all.title = "Save every attachment into a folder";
    all.addEventListener("click", () => saveAttachments(m, null));
    $("m-attachments").append(all);
  }
}

/** An attachment on the clipboard as a file: Paste in a folder, a message, Slack, or Teams pastes
 *  the file itself. */
async function copyAttachment(m, a) {
  status(`Copying ${a.name}…`);
  try {
    await invoke("attachment_copy", { id: m.id, part: a.part });
    status(`Copied ${a.name}: paste it in a folder or another program.`);
  } catch (err) {
    await tell("Not copied", String(err));
    status("");
  }
}

/** Opens an attachment with the system's program for its kind (started apart from Eleonora: the
 *  window never waits for it; a program that then fails to start is said below). */
async function openAttachment(m, a) {
  status(`Opening ${a.name}…`);
  try {
    await invoke("attachment_open", { id: m.id, part: a.part });
    status(`Opening ${a.name} with its program.`);
  } catch (err) {
    // (a program, or a fraud's attachment: said plainly, Save offered where it makes sense)
    await tell("Not opened", String(err));
    status("");
  }
}

window.__TAURI__.webviewWindow.getCurrentWebviewWindow().listen("attachment-open-failed", (e) => { showError("Opening the attachment", e.payload); }).catch(() => {});

/** Saves one attachment (`a`), or every one (`a` null), into a folder chosen with the system's dialog. */
async function saveAttachments(m, a) {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "folder", title: a ? `Save ${a.name} into…` : "Save the attachments into…", kind: null }); } catch (err) { showError("Choosing a folder", err); return; }
  if (!chosen?.length) return;
  try {
    if (a) {
      const path = await invoke("attachment_save", { id: m.id, part: a.part, dir: chosen[0] });
      status(`Saved ${path}`);
    } else {
      const [saved, missing] = await invoke("attachments_save_all", { id: m.id, dir: chosen[0] });
      status(`Saved ${saved.length} attachment${saved.length === 1 ? "" : "s"} in ${chosen[0]}${missing.length ? `; ${missing.length} not found (classic Eudora kept them apart)` : ""}.`);
    }
  } catch (err) {
    showError("Saving", err);
  }
}

/** Quoted lines (">") in the color of their depth; links left as text. */
function textToHtml(text) {
  return text.split(/\r?\n/).map((line) => {
    const depth = (line.match(/^(\s*>)+/)?.[0].match(/>/g) || []).length;
    // (a fraud's addresses stay plain text: nothing in it can be clicked)
    const html = (current?.warning ? escapeHtml(line) : linkify(escapeHtml(line))) || " ";
    return depth ? `<span class="quote q${Math.min(depth, 3)}">${html}</span>` : html;
  }).join("\n");
}

/** Web addresses in (already escaped) plain text become links; trailing punctuation stays text. */
function linkify(escaped) {
  return escaped.replace(/\bhttps?:\/\/[^\s<>"']+/gi, (url) => {
    const tail = url.match(/[.,;:!?)\]]+$/)?.[0] || "";
    const href = url.slice(0, url.length - tail.length);
    return `<a href="${href}">${href}</a>${tail}`;
  });
}

/** A link clicked in a message: web links
 *  open in the default browser (the status bar showed the real address on hover), mailto: opens
 *  a new message to that address, a link within the message (#…) does nothing, and anything else
 *  (javascript:, file:…) is refused. */
async function openLink(href) {
  const link = (href || "").trim();
  // a classic Eudora file named in its place in the message: opened (the Mac's WebKit hands the
  // link over as "about:srcdoc#eleonora-attachment:…")
  const file = /#eleonora-attachment:(.+)$/.exec(link);
  if (file && current) {
    const part = decodeURIComponent(file[1]);
    const a = (current.attachments || []).find((x) => x.part === part);
    if (a) openAttachment(current, a);
    return;
  }
  if (!link || link.startsWith("#")) return;
  if (current?.warning) { status("Links in a message that looks like a fraud are turned off."); return; }
  if (/^mailto:/i.test(link)) {
    // (read by the core: addresses, Cc, Bcc, subject, and text)
    try {
      await invoke("open_mailto", { url: link });
    } catch (err) {
      showError("Opening a message window", err);
    }
    return;
  }
  try {
    const where = await invoke("open_link", { url: link });
    status(where === "Zoom" ? `Opened in Zoom: ${link}` : `Opened in your browser: ${link}`);
  } catch (err) {
    status(String(err));
  }
}

// (the message frame: sandboxed, darkenMessage, scrollByWheel are in msgframe.js)

async function renderBody() {
  const body = $("m-body");
  const m = current;
  if (!m) return;
  // drawn again (its pictures came in, say): where it was scrolled is kept
  const shown = `${m.id}:${state.view}`;
  const was = body.querySelector("iframe")?.contentDocument?.scrollingElement || body.querySelector("pre");
  const keep = body.dataset.shown === shown && was ? [was.scrollLeft, was.scrollTop] : null;
  body.dataset.shown = shown;
  body.replaceChildren();
  if (state.view === "message" && m.html) {
    const frame = document.createElement("iframe");
    frame.setAttribute("sandbox", "allow-same-origin");
    frame.title = `Message: ${m.subject || "(no subject)"}`;
    frame.setAttribute("referrerpolicy", "no-referrer");
    frame.srcdoc = sandboxed(m.html);
    // a message with pictures is shown once they're drawn, all at once, not its text first with
    // the pictures filling in after (2 seconds at most, then as it is)
    const pictures = /<img\b/i.test(m.html);
    if (pictures) frame.style.visibility = "hidden";
    const reveal = () => { frame.style.visibility = ""; };
    if (pictures) setTimeout(reveal, 2000);
    frame.addEventListener("load", () => {
      const doc = frame.contentDocument;
      if (!doc) { reveal(); return; }
      if (pictures) Promise.allSettled([...doc.images].slice(0, 200).map((img) => img.decode())).then(reveal);
      doc.addEventListener("click", (e) => {
        const a = e.target.closest?.("a[href]");
        if (a) { e.preventDefault(); openLink(a.getAttribute("href")); }
      });
      doc.addEventListener("mouseover", (e) => {
        const a = e.target.closest?.("a[href]");
        status(a ? a.getAttribute("href") : undefined);
      });
      darkenMessage(doc);
      scrollByWheel(doc);
      // right-click a picture: Copy Picture puts the picture itself on the clipboard, for Paint
      // and the like
      doc.addEventListener("contextmenu", (e) => {
        const img = e.target.closest?.("img");
        if (!img?.src) return;
        e.preventDefault();
        const box = frame.getBoundingClientRect();
        const b = el("button", "", tx("Copy Picture"));
        b.addEventListener("click", () => { folderMenu.hidden = true; copyPicture(img); });
        const save = el("button", "", tx("Save Picture As…"));
        save.addEventListener("click", () => { folderMenu.hidden = true; savePicture(img); });
        folderMenu.replaceChildren(b, save);
        folderMenu.hidden = false;
        folderMenu.style.left = `${Math.min(box.left + e.clientX, innerWidth - folderMenu.offsetWidth - 8)}px`;
        folderMenu.style.top = `${Math.min(box.top + e.clientY, innerHeight - folderMenu.offsetHeight - 8)}px`;
        b.focus();
      });
      // the message's own frame runs no scripts, so a key pressed after a click in the text
      // never reached Eleonora: Esc is passed on
      doc.addEventListener("keydown", (e) => {
        if (e.key === "Escape") document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
        // (text size: Ctrl+plus / minus / 0 did nothing after a click in the message)
        // (classic's Alt+arrows: the previous / next message)
        else if (e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey && ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(e.key)) {
          e.preventDefault();
          document.dispatchEvent(new KeyboardEvent("keydown", { key: e.key, altKey: true, bubbles: true }));
        } else if ((e.ctrlKey || e.metaKey) && !e.altKey && ["=", "+", "-", "_", "0"].includes(e.key)) {
          e.preventDefault();
          document.dispatchEvent(new KeyboardEvent("keydown", { key: e.key, ctrlKey: e.ctrlKey, metaKey: e.metaKey, bubbles: true }));
        } else if ((e.key === "F6" || e.key === "F4" || e.key === "Tab" || e.code === "Digit1" || e.code === "Numpad1") && e.ctrlKey && !e.altKey) {
          e.preventDefault();
          document.dispatchEvent(new KeyboardEvent("keydown", { key: e.key, code: e.code, ctrlKey: true, shiftKey: e.shiftKey, bubbles: true }));
        } else if (window.menuKeyForwardable?.(e)) {
          // (the menu bar's other shortcuts, Ctrl+D and the rest: the page takes them, menukeys.js;
          // one it doesn't take stays the message's)
          const copy = new KeyboardEvent("keydown", { key: e.key, code: e.code, ctrlKey: e.ctrlKey, shiftKey: e.shiftKey, altKey: e.altKey, bubbles: true, cancelable: true });
          if (!document.dispatchEvent(copy)) e.preventDefault();
        }
      });
      if (keep) doc.scrollingElement?.scrollTo(keep[0], keep[1]);
    });
    body.append(frame);
    return;
  }
  const pre = el("pre", "text");
  if (state.view === "headers") pre.textContent = m.headers;
  else if (state.view === "source") {
    pre.textContent = "Reading…";
    try {
      const c = state.sourceCopy;
      const source = c
        ? `[Original copy from ${c.from}]\n\n` + await invoke("copy_source", { copy: c.id, format: c.format })
        : await invoke("source", { id: m.id });
      if (current === m) pre.textContent = source;
    } catch (err) { pre.textContent = String(err); }
  } else {
    pre.innerHTML = textToHtml(m.text || "(no text)");
    pre.addEventListener("click", (e) => {
      const a = e.target.closest?.("a[href]");
      if (a) { e.preventDefault(); openLink(a.getAttribute("href").replace(/&amp;/g, "&")); }
    });
    pre.addEventListener("mouseover", (e) => {
      const a = e.target.closest?.("a[href]");
      status(a ? a.getAttribute("href") : undefined);
    });
  }
  body.append(pre);
  if (keep) pre.scrollTo(keep[0], keep[1]);
}

function setView(view) {
  state.view = view;
  for (const b of document.querySelectorAll("#m-views button")) b.classList.toggle("on", b.dataset.view === view);
  // (with fewer headers the tabs are hidden on the Message tab only: F7 or View Source shows them,
  // so there's a way back)
  $("m-views").classList.toggle("away", view !== "message");
}

$("m-views").addEventListener("click", (e) => {
  const b = e.target.closest("button");
  if (!b) return;
  state.sourceCopy = null; // the Source tab shows the message's own bytes
  setView(b.dataset.view);
  renderBody();
  // (the pictures the message shows itself are listed as attachments on the other tabs)
  if (current) renderAttachments(current);
});

// ------------------------------------------------------------------ pictures from the web

/** Picture settings. Pictures load only when asked, or for a sender on the safe
 * list (`senders`: addresses, lowercase); `keep` = fetch every time or keep on this computer.
 * Kept in the library. Settings from before (per account, "show for every account") are
 * dropped: everything asks again. */
const pictures = { keep: "fetch", senders: [], addressBook: false, everyMessage: false };

async function loadPictureSettings() {
  try {
    const saved = JSON.parse((await invoke("setting", { key: "pictures" })) || "null");
    if (saved?.senders) {
      pictures.senders = saved.senders;
      pictures.keep = saved.keep || "fetch";
      pictures.addressBook = !!saved.addressBook;
      pictures.everyMessage = !!saved.everyMessage;
    } else if (saved?.global) {
      // the old per-account settings: keep only how pictures are kept; ask again for all
      pictures.keep = saved.global.keep || "fetch";
      await savePictureSettings();
    }
  } catch { /* defaults */ }
}

async function savePictureSettings() {
  await invoke("set_setting", { key: "pictures", value: JSON.stringify(pictures) });
}

/** The sender's address (the first From). */
function senderOf(m) {
  return (m.from?.[0]?.address || "").toLowerCase();
}

/** Whether a message's pictures load without asking: from a sender on the safe list (an
 *  address or @domain), or in the Address Book when that's ticked (the core says, as
 *  `pictures_auto`; never for a fraud). */
function safeSender(m) {
  if (m.warning) return false;
  // every message's, as classic Eudora showed them
  if (pictures.everyMessage) return true;
  const who = senderOf(m);
  if (!who) return false;
  return !!m.pictures_auto || pictures.senders.includes(who) || pictures.senders.includes(`@${who.split("@")[1]}`);
}

function showPictureBar(m) {
  const bar = $("m-pictures");
  const n = m.web_pictures?.length || 0;
  bar.hidden = !m.html || !n || m.picturesShown;
  if (bar.hidden) return;
  bar.querySelector(".m-pic-text").textContent =
    `${n} picture${n > 1 ? "s" : ""} from the web ${n > 1 ? "aren't" : "isn't"} shown: loading them can tell the sender you opened this message.`;
  const who = senderOf(m);
  $("m-pic-always").hidden = !who;
  $("m-pic-always").textContent = `Always show from ${who}`;
}

async function loadPictures(m) {
  const rule = { keep: pictures.keep };
  const bar = $("m-pictures");
  bar.querySelector(".m-pic-text").textContent = `Loading ${m.web_pictures.length} pictures…`;
  try {
    const got = await invoke("web_pictures", { urls: m.web_pictures, keep: rule.keep === "store" });
    let html = m.html;
    let shown = 0;
    for (const p of got) {
      if (!p.data) continue;
      html = html.split(p.url).join(p.data);
      shown++;
    }
    if (current !== m) return;
    m.html = html;
    m.picturesShown = true;
    bar.hidden = true;
    status(`${shown} of ${got.length} pictures loaded${rule.keep === "store" ? " (kept on this computer)" : ""}`);
    if (state.view === "message") renderBody();
  } catch (err) {
    showError("Loading pictures", err);
  }
}

$("m-pic-show").addEventListener("click", () => current && loadPictures(current));
$("m-pic-always").addEventListener("click", async () => {
  if (!current) return;
  const who = senderOf(current);
  if (!who) return;
  if (!pictures.senders.includes(who)) pictures.senders.push(who);
  await savePictureSettings();
  status(`Pictures from ${who} will show by themselves (Settings ▸ Reading ▸ Pictures from the web ▸ Senders whose pictures always show to undo).`);
  loadPictures(current);
});

// ------------------------------------------------------------------ preferences

// Settings ▸ Accounts ▸ Checking for mail: the download Eleonora runs while it's open (background.rs)
const BG_STATES = {
  running: "Downloading in the background now.",
  elsewhere: "Another copy of the download (download.cmd) is keeping your mail up to date; Eleonora takes over when it ends.",
  off: "Not downloading.",
  restarting: "The download stopped; it starts again by itself.",
  missing: "The download program (eleonora-cli) isn't beside Eleonora's own program, so Eleonora can't download by itself.",
  starting: "Starting…",
};

async function showBackground() {
  try {
    const [st, opts] = await invoke("background_state");
    $("p-bg-on").checked = opts.on;
    $("p-bg-archive").checked = opts.archive;
    $("p-bg-shared").checked = opts.shared;
    for (const id of ["p-bg-archive", "p-bg-shared"]) $(id).disabled = !opts.on;
    const why = st.note && st.state !== "running" ? ` ${st.note}` : "";
    $("p-bg-state").textContent = `${BG_STATES[st.state] || st.state}${why}${st.log ? ` Its record: ${st.log}` : ""}`;
  } catch (err) {
    $("p-bg-state").textContent = `Couldn't tell: ${err}`;
  }
}

for (const id of ["p-bg-on", "p-bg-archive", "p-bg-shared"]) {
  $(id).addEventListener("change", async () => {
    const options = { on: $("p-bg-on").checked, archive: $("p-bg-archive").checked, shared: $("p-bg-shared").checked };
    try {
      await invoke("background_set", { options });
      $("p-bg-state").textContent = "Applying…";
      setTimeout(showBackground, 1500);
    } catch (err) {
      $("p-bg-state").textContent = `Not changed: ${err}`;
    }
  });
}

// ------------------------------------------------------------------ updates (as PlanetPDF's)

let updateChecking = false;

window.__TAURI__.webviewWindow.getCurrentWebviewWindow().listen("update-progress", (e) => {
  const [done, total] = e.payload;
  const mb = (n) => (n / 1048576).toFixed(1);
  status(undefined, done < total ? `Downloading the Eleonora update: ${mb(done)} of ${mb(total)} MB` : "");
});

/** Looks for an update: `force` = Help ▸ Check for Updates (says what it found); otherwise a
 *  quiet check, only when due, that speaks only when there's something to install. */
async function checkUpdates(force, starting = false) {
  if (updateChecking) {
    if (force) status("Already looking for an update…");
    return;
  }
  updateChecking = true;
  if (force) status("Looking for an update…");
  try {
    const found = await invoke("update_check", { force, starting });
    if (found.state === "ready") offerUpdate(found);
    else if (found.state === "manual") {
      const open = await ask({
        title: `Eleonora ${found.version} is available`,
        text: `You have ${found.current}. ${found.why}${found.notes ? `\n\nWhat's new: ${found.notes}` : ""}`,
        buttons: [{ label: "Close", value: false }, { label: "Open the Download Page", value: true, primary: true }],
      });
      if (open) invoke("open_link", { url: found.page });
    } else if (force && found.state === "latest") tell("No update", `Eleonora ${found.current} is the latest version.`);
    if (force) status("");
  } catch (err) {
    if (force) tell("Couldn't look for an update", String(err));
  } finally {
    updateChecking = false;
    if ($("prefs").open) showUpdates();
  }
}

async function offerUpdate(found) {
  if (found.on_close) {
    status(`Eleonora ${found.version} goes in when you close Eleonora.`);
    return;
  }
  const when = await ask({
    title: `Eleonora ${found.version} is ready`,
    text: `You have ${found.current}. The update is downloaded and checked; installing it takes a few seconds, and Eleonora starts again by itself.${found.notes ? `\n\nWhat's new: ${found.notes}` : ""}`,
    buttons: [
      { label: "Skip This Version", value: "skip" },
      { label: "When I Close Eleonora", value: "close" },
      { label: "Restart Now", value: "now", primary: true },
    ],
  });
  if (!when) return;
  try {
    if (when === "now") { status("Saving the messages you're writing before the update…"); await window.keepDraftsForRestart?.(); }
    await invoke("update_install", { when });
    if (when === "close") status(`Eleonora ${found.version} goes in when you close Eleonora.`);
    if (when === "skip") status(`Eleonora ${found.version} won't be offered again (Help ▸ Check for Updates still finds it).`);
  } catch (err) {
    tell("The update wasn't installed", String(err));
  }
}

// Settings ▸ Advanced ▸ Updates
async function showUpdates() {
  try {
    const s = await invoke("update_get");
    $("p-upd-start").checked = s.choices.on_start;
    $("p-upd-days").value = String(s.choices.every_days);
    if (![...$("p-upd-days").options].some((o) => o.value === String(s.choices.every_days))) $("p-upd-days").value = "14";
    const last = s.choices.last_check ? whenText(s.choices.last_check * 1000) : "never";
    const found = s.waiting ? ` Eleonora ${s.waiting.version} is downloaded and waiting.` : s.choices.last_found ? ` It found ${s.choices.last_found}.` : "";
    const how = s.installed.kind === "manual" ? ` ${s.installed.why}` : "";
    $("p-upd-state").textContent = `This is Eleonora ${s.current}. Last looked: ${last}.${found}${how}`;
  } catch (err) {
    $("p-upd-state").textContent = `Couldn't tell: ${err}`;
  }
}

for (const id of ["p-upd-start", "p-upd-days"]) {
  $(id).addEventListener("change", async () => {
    try {
      await invoke("update_set", { onStart: $("p-upd-start").checked, everyDays: Number($("p-upd-days").value) });
    } catch (err) {
      $("p-upd-state").textContent = `Not changed: ${err}`;
    }
  });
}
$("p-upd-now").addEventListener("click", () => checkUpdates(true));

/** Eleonora's folder couldn't move from an older name ("Eudora", "Eudora 27") this time: says what's in the
 *  way (another program with an attachment open, usually) and offers to restart once it's closed. */
async function folderMoveBlocked() {
  const blocked = await invoke("folder_move_blocked").catch(() => null);
  if (!blocked) return;
  const programs = blocked.programs || [];
  const who = programs.length
    ? `These programs have files from it open (attachments you opened, usually):\n\n${programs.map((p) => "• " + p).join("\n")}\n\nClose those files (or the programs), then restart Eleonora.`
    : `Something has a file in it open (${blocked.why}). Close any attachments you opened from Eleonora, then restart Eleonora.`;
  const go = await askYesNo(
    "Eleonora couldn't finish moving its folder",
    `Eleonora now keeps your mail in ${blocked.to} (it was ${blocked.from}). Your mail is fine and Eleonora works as usual from the old folder until it moves.\n\n${who}`,
    "Restart Eleonora",
    "Later",
  );
  if (go) await invoke("restart_eleonora").catch((e) => status(String(e)));
}

if (!READER) {
  setTimeout(folderMoveBlocked, 1500);
  setTimeout(() => checkUpdates(false, true), 20000);
  setInterval(() => checkUpdates(false), 3600000);
}

/** Settings: one window for every setting, a page at a time, the pages listed down the left as
 *  Outlook's Options are. `page`: the page to show (else the one
 *  shown last). The old separate commands (Personalities, Signatures, Plugins…) open its pages. */
// (the categories, pages, each look's arrangement, and the search: settings.js)
// (an editor opened from inside Settings goes straight over it: Settings isn't opened again,
// which would put back what's typed there)
const SETTINGS_EDITORS = { signatures: () => openSignatures(), plugins: () => openPlugins(), filters: () => openFilters(), "spam-rules": () => openSpamRules() };
for (const b of document.querySelectorAll("#prefs [data-open]")) b.addEventListener("click", () => (SETTINGS_EDITORS[b.dataset.open] ?? ACTIONS[b.dataset.open])?.());
/** The manual (Help ▸ Eleonora Help, F1), at the topic for what's in front: a Settings page, the
 *  calendar, contacts, To Do, else the start. */
function openManual() {
  let topic = "welcome";
  if ($("prefs").open) topic = "ref-options";
  else if (document.body.classList.contains("calendar-mode")) topic = "calendar";
  else if (document.body.classList.contains("todo-mode")) topic = "todo";
  else if (state.contactsOn) topic = "contacts";
  invoke("open_help", { topic }).catch((err) => showError("Opening the manual", err));
}

/** A command that lives in Settings: its page, then (for an editor of its own) the editor over it. */
function settingsAt(page, then) {
  return () => { openPrefs(page); then?.(); };
}

/** Settings ▸ Privacy and security ▸ Certificates (S/MIME): yours and the ones kept for others.
 *  Changes here take effect at once (importing a key isn't something Cancel could take back). */
async function loadSmime() {
  let list;
  try { list = await invoke("smime_certificates"); } catch (err) { showError(tx("Reading the certificates"), err); return; }
  const until = (t) => dateText(new Date(t * 1000));
  const row = (text, note, onRemove) => {
    const r = el("div", "p-row");
    r.append(el("span", "", text));
    if (note) r.append(el("span", "p-note", ` ${note}`));
    const b = el("button", "", tx("Remove…"));
    b.type = "button";
    b.addEventListener("click", onRemove);
    r.append(b);
    return r;
  };
  $("p-smime-own").replaceChildren(...(list.own.length ? list.own.map((c) => row(
    `${c.address}: ${c.name} (${c.self_signed ? tx("self-signed") : c.issuer}), ${tx("good until {date}", { date: until(c.not_after) })}`,
    c.key_here ? "" : tx("Its private key isn't on this computer: import it here to sign and open mail."),
    async () => {
      if (!(await askYesNo(tx("Remove Your Certificate"), tx("Remove your certificate for {address}? Its private key leaves this computer: mail encrypted to it can't be opened here until you import it again.", { address: c.address }), tx("Remove")))) return;
      try { await invoke("smime_remove", { address: c.address, own: true }); loadSmime(); } catch (err) { showError(tx("Removing the certificate"), err); }
    })) : [el("span", "p-note", tx("None yet."))]));
  $("p-smime-others").replaceChildren(...(list.others.length ? list.others.map(([address, c]) => row(
    `${address}: ${c.name} (${c.self_signed ? tx("self-signed") : c.issuer}), ${tx("good until {date}", { date: until(c.not_after) })}`, "",
    async () => {
      if (!(await askYesNo(tx("Remove the Certificate"), tx("Remove the certificate kept for {address}? You can't encrypt to them until they send another signed message.", { address }), tx("Remove")))) return;
      try { await invoke("smime_remove", { address, own: false }); loadSmime(); } catch (err) { showError(tx("Removing the certificate"), err); }
    })) : [el("span", "p-note", tx("None yet: they're kept when people send you signed mail."))]));
  try {
    const d = JSON.parse((await invoke("setting", { key: "smime" })) || "{}") || {};
    $("p-smime-sign").checked = !!d.sign;
    $("p-smime-encrypt").checked = !!d.encrypt;
  } catch { /* none chosen */ }
}
async function saveSmimeDefaults() {
  const value = JSON.stringify({ sign: $("p-smime-sign").checked, encrypt: $("p-smime-encrypt").checked });
  try { await invoke("set_setting", { key: "smime", value }); } catch (err) { showError(tx("Saving the choice"), err); }
}
$("p-smime-sign").addEventListener("change", saveSmimeDefaults);
$("p-smime-encrypt").addEventListener("change", saveSmimeDefaults);
$("p-smime-import").addEventListener("click", async () => {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "file", title: tx("Import your certificate"), kind: "certificate" }); } catch (err) { showError(tx("Choosing a file"), err); return; }
  if (!chosen?.length) return;
  const password = await askText(tx("The File's Password"), tx("The password the certificate file was exported with (leave it empty if it has none). It's used only to open the file and isn't kept."), "", tx("Open"), "password");
  if (password === null) return;
  try {
    const info = await invoke("smime_import", { path: chosen[0], password });
    status(tx("Imported your certificate for {address}.", { address: info.addresses.join(", ") }));
    loadSmime();
  } catch (err) { showError(tx("Importing the certificate"), err); }
});
$("p-smime-add").addEventListener("click", async () => {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "file", title: tx("Add a certificate"), kind: "cert" }); } catch (err) { showError(tx("Choosing a file"), err); return; }
  if (!chosen?.length) return;
  try {
    const info = await invoke("smime_add", { path: chosen[0] });
    status(tx("Kept the certificate for {address}.", { address: info.addresses.join(", ") }));
    loadSmime();
  } catch (err) { showError(tx("Adding the certificate"), err); }
});

function openPrefs(page) {
  prepareSettings(page);
  showUpdates();
  showBackground();
  showSync();
  showSpeechChoice();
  showServerChanges();
  showShared();
  renderPrefLabels();
  renderPrefApi();
  renderPrefAi();
  loadMailboxesMode().then(renderPrefMailboxes);
  renderPrefViews();
  $("p-skin").value = state.skin;
  showWindowTabsChoice();
  $("p-recent-hours").value = String(state.recentPrefs.hours);
  invoke("setting", { key: "keep-exchange-exports" }).then((v) => { $("p-keep-originals").checked = v !== "off"; }).catch(() => {});
  invoke("setting", { key: "compress-messages" }).then((v) => { $("p-compress").checked = v !== "off"; }).catch(() => {});
  showKeep();
  showClassicMirror();
  loadAttachmentFiles();
  loadSmime();
  loadSendChecks();
  loadWritingHelp();
  invoke("setting", { key: "edit-subjects" }).then((v) => {
    $("p-edit-subjects").checked = String(v || "").replace(/"/g, "") === "on";
    document.body.classList.toggle("edit-subjects", $("p-edit-subjects").checked);
  }).catch(() => {});
  fillSpellLanguages($("p-spell-language"));
  invoke("setting", { key: "spell-underline" }).then((v) => { $("p-spell-underline").checked = String(v || "").replace(/"/g, "") !== "off"; }).catch(() => {});
  invoke("setting", { key: "repair-classic-utf8" }).then((v) => { $("p-repair-utf8").checked = String(v || "").replace(/"/g, "") !== "off"; }).catch(() => {});
  // fix spelling as you type: unset = on, except in the Classic Eudora look
  invoke("setting", { key: "autocorrect" }).then((v) => {
    const set = String(v || "").replace(/"/g, "");
    $("p-autocorrect").checked = set ? set === "on" : !document.body.classList.contains("classic");
    invoke("setting", { key: "edge-keys" }).then((v) => { $("p-edge-keys").checked = v === "on"; }).catch(() => {});
  }).catch(() => {});
  loadComposeFont();
  invoke("setting", { key: "reply-quoting" }).then((v) => {
    const classic = String(v || "").replace(/"/g, "") === "classic";
    for (const r of document.querySelectorAll('input[name="p-quoting"]')) r.checked = (r.value === "classic") === classic;
  }).catch(() => {});
  invoke("setting", { key: "gmail-idle-minutes" }).then((v) => { $("p-gmail-idle").value = v == null || v === "" ? "120" : String(v); }).catch(() => {});
  $("p-recent-monday").value = String(state.recentPrefs.monday);
  $("p-ctrl-r-all").checked = !!state.uiMode.ctrl_r_all;
  $("p-ctrl-j-junk").checked = !!state.uiMode.ctrl_j_junk;
  $("p-ctrl1-always").checked = !!state.uiMode.ctrl1_opens_always;
  for (const r of document.querySelectorAll('input[name="p-organize"]')) r.checked = r.value === state.organize;
  const rows = state.accounts.accounts.map((a) => {
    const row = el("div", "p-account");
    const who = el("div", "p-who");
    who.append(el("div", "p-address", a.address || a.name), el("div", "p-kind", `${a.kind_name} · ${number.format(a.messages)} messages${a.source ? ` · from ${a.source}` : ""}`));
    const name = el("input");
    name.type = "text";
    name.placeholder = a.address || a.name;
    name.value = a.label || "";
    name.dataset.id = a.id;
    name.title = "A name of your own for this account (empty: its address)";
    const pics = el("div", "p-pics");
    if ((a.kind === "imap" || a.kind === "pop3") && a.address) {
      const change = el("button", "p-change", "Change…");
      change.title = "Servers (incoming and SMTP), user names, passwords";
      change.addEventListener("click", () => openAccount(a.address));
      pics.append(change);
    }
    // other addresses that reach it
    if (a.address && a.kind !== "dav") {
      const aliases = el("button", "p-change p-aliases", "Aliases…");
      aliases.title = "Other addresses that reach this account: they count as yours, rules and search can sort by them, and you can send from them";
      aliases.dataset.address = a.address;
      aliases.addEventListener("click", async () => { if (await editAliases(a.address)) openPrefs(); });
      pics.append(aliases);
    }
    // any account can be removed;
    // contacts-and-calendars servers have their own list below, shared mailboxes theirs
    if (a.kind !== "dav") {
      const remove = el("button", "p-change p-remove", "Remove…");
      remove.title = "Take this account out of Eleonora on this computer (its mail stays on the server)";
      remove.addEventListener("click", () => removeAccount(a));
      pics.append(remove);
    }
    // how often it's checked for new mail, account by account; accounts made from files have
    // no server to check
    if (a.address && ["graph", "graph-shared", "imap", "pop3", "gmail"].includes(a.kind)) {
      const every = el("select", "p-check-every");
      every.title = "How often Eleonora looks for new mail in this account (Check Mail looks at once)";
      every.dataset.address = a.address;
      pics.append(el("span", "p-note", `${tx("Check for mail")} `), every);
    }
    // changes on the server, or kept on this computer only (`local_only`; filled in below)
    if (a.address && ["graph", "graph-shared", "imap", "pop3", "gmail", "dav"].includes(a.kind)) {
      const local = el("button", "p-local", "Changes on the server…");
      local.dataset.address = a.address;
      local.hidden = true;
      pics.append(local);
    }
    who.append(pics);
    row.append(who, name);
    return row;
  });
  // (the intervals arrive a moment later; a change is kept at once)
  invoke("check_every_get").then((c) => {
    for (const sel of $("p-accounts").querySelectorAll(".p-check-every")) {
      const now = c.accounts[sel.dataset.address.toLowerCase()] ?? c.default;
      sel.replaceChildren(...c.choices.map((m) => {
        const o = el("option", "", m === 0 ? tx("never (manual: Check Now)") : m === 1 ? tx("every minute") : m === 60 ? tx("every hour") : tx("every {n} minutes", { n: m }));
        o.value = String(m);
        return o;
      }));
      sel.value = String(now);
      sel.addEventListener("change", async () => {
        try {
          await invoke("check_every_set", { address: sel.dataset.address, minutes: Number(sel.value) });
          status(Number(sel.value) === 0
            ? tx("{name} is checked only when you ask: right-click it (or one of its mailboxes) and choose Check Now.", { name: sel.dataset.address })
            : tx("{name} is checked for new mail {when} from its next check.", { name: sel.dataset.address, when: sel.selectedOptions[0].textContent }));
          await loadCheckManual();
          renderSidebar();
          showCheckManualList();
        } catch (err) {
          showError("Check interval", err);
        }
      });
    }
  }).catch(() => {});
  // each account's aliases on its button ("Aliases (2)…")
  invoke("aliases_get").then((all) => {
    for (const b of $("p-accounts").querySelectorAll(".p-aliases")) {
      const row = all.find((r) => r.account.toLowerCase() === b.dataset.address.toLowerCase());
      if (!row || !row.aliases.length) continue;
      b.textContent = tx("Aliases ({n})…", { n: row.aliases.length });
      b.setAttribute("aria-label", `${b.dataset.address}: ${row.aliases.map((x) => x.address).join(", ")}`);
    }
  }).catch(() => {});
  invoke("local_only_get").then((list) => {
    for (const b of $("p-accounts").querySelectorAll(".p-local")) {
      const row = list.find((r) => r.address.toLowerCase() === b.dataset.address.toLowerCase());
      if (!row) continue;
      b.hidden = false;
      const kept = row.services.filter((s) => row.local[s]);
      b.textContent = kept.length ? `Kept here only: ${kept.join(", ")}…` : "Changes on the server…";
      b.title = "Whether Eleonora makes your changes to this account's mail, calendar, and contacts on the server too, or keeps them on this computer only";
      b.setAttribute("aria-label", `${row.address}: ${kept.length ? `kept on this computer only: ${kept.join(", ")}` : "changes go to the server"}. Change…`);
      b.onclick = async () => { if (await editLocalOnly(row, false)) openPrefs(); };
    }
  }).catch(() => {});
  invoke("setting", { key: "completion" }).then((json) => {
    const saved = JSON.parse(json || "{}");
    const c = Object.assign({ sent: true, received: false, days: 730 }, saved);
    // (saved before the period existed: people who only wrote to you were suggested by default)
    if (saved.days === undefined) c.received = false;
    $("p-comp-sent").checked = c.sent;
    $("p-comp-received").checked = c.received;
    $("p-comp-days").value = String(c.days);
    $("p-comp-days").dataset.was = String(c.days);
  }).catch(() => {});
  for (const r of document.querySelectorAll('input[name="p-pic-keep"]')) r.checked = r.value === pictures.keep;
  renderSafeSenders();
  $("p-accounts").replaceChildren(...rows);
  loadCheckManual().then(showCheckManualList);
  renderDav();
  $("p-web-port").value = store.get("webPort", 443);
  checkFirewall();
  if (!$("prefs").open) $("prefs").showModal();
}

/** Settings ▸ Reading ▸ Pictures from the web: how many senders are on the list, and the Address Book choice. */
function renderSafeSenders() {
  const n = pictures.senders.length;
  $("p-pic-count").textContent = n ? `${number.format(n)} on the list` : "None yet: every message asks.";
  $("p-pic-book").checked = !!pictures.addressBook;
  $("p-pic-all").checked = !!pictures.everyMessage;
  if ($("pic-senders-box").open) renderPicSendersList();
}

/** The window's list, filtered by what's typed in Find; each with Remove (at once). */
function renderPicSendersList() {
  const find = $("ps-find").value.trim().toLowerCase();
  const all = [...pictures.senders].sort((a, b) => a.replace(/^@/, "").localeCompare(b.replace(/^@/, "")));
  const shown = find ? all.filter((s) => s.includes(find)) : all;
  $("ps-count").textContent = find ? `${number.format(shown.length)} of ${number.format(all.length)}` : `${number.format(all.length)} ${all.length === 1 ? "sender" : "senders"}`;
  if (!shown.length) {
    const li = el("li", "ps-empty", all.length ? "None match." : "None yet: every message asks. Add one below, import a list, or use “Always show from …” on a message.");
    $("ps-list").replaceChildren(li);
    return;
  }
  $("ps-list").replaceChildren(...shown.map((who) => {
    const li = el("li");
    const remove = el("button", "f-small", "Remove");
    remove.setAttribute("aria-label", `Remove ${who}: ask again before showing their pictures`);
    remove.addEventListener("click", async () => {
      pictures.senders = pictures.senders.filter((s) => s !== who);
      try { await savePictureSettings(); } catch (err) { showError("Saving the picture settings", err); }
      renderSafeSenders();
      announce(`${who} removed.`);
      ($("ps-list").querySelector("button") || $("ps-find")).focus();
    });
    li.append(el("span", "", who), remove);
    return li;
  }));
}

async function openPicSenders() {
  $("ps-find").value = "";
  $("ps-new").value = "";
  renderPicSendersList();
  $("pic-senders-box").showModal();
  $("ps-find").focus();
}

$("p-pic-senders-open").addEventListener("click", openPicSenders);
$("ps-close").addEventListener("click", () => $("pic-senders-box").close());
$("ps-find").addEventListener("input", renderPicSendersList);
async function addPicSender() {
  const typed = $("ps-new").value.trim().toLowerCase().replace(/^mailto:/, "");
  const ok = /^[^@\s]*@[^@\s]+\.[^@\s]+$/.test(typed) && !/^[^@]+@$/.test(typed);
  if (!ok) { await tell("Add a sender", "Type an address (name@example.com), or @example.com for everyone at that domain."); $("ps-new").focus(); return; }
  if (!pictures.senders.includes(typed)) pictures.senders.push(typed);
  try { await savePictureSettings(); } catch (err) { showError("Saving the picture settings", err); return; }
  $("ps-new").value = "";
  renderSafeSenders();
  status(`Pictures from ${typed} will show by themselves.`);
}
$("ps-add").addEventListener("click", addPicSender);
$("ps-new").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); addPicSender(); } });
$("ps-import").addEventListener("click", async () => {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "file", title: "Import senders whose pictures always show", kind: "list" }); } catch (err) { showError("Choosing a file", err); return; }
  if (!chosen?.length) return;
  try {
    const [added, total] = await invoke("picture_senders_import", { file: chosen[0] });
    await loadPictureSettings();
    renderSafeSenders();
    await tell("Import", added ? `Added ${number.format(added)} ${added === 1 ? "sender" : "senders"}; ${number.format(total)} on the list now.` : `Nothing new: every address in that file is already on the list (${number.format(total)}).`);
  } catch (err) { showError("Importing the senders", err); }
});
$("ps-export").addEventListener("click", async () => {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "folder", title: "Export the senders into this folder", kind: null }); } catch (err) { showError("Choosing a folder", err); return; }
  if (!chosen?.length) return;
  try {
    const file = await invoke("picture_senders_export", { dir: chosen[0] });
    const open = await ask({ title: "Export", text: `Saved ${number.format(pictures.senders.length)} senders to ${file}.`, buttons: [{ label: "Close", value: false }, { label: "Open Folder", value: true, primary: true }] });
    if (open) invoke("open_folder", { path: chosen[0] }).catch((err) => showError("Opening the folder", err));
  } catch (err) { showError("Exporting the senders", err); }
});
$("p-pic-all").addEventListener("change", async () => {
  pictures.everyMessage = $("p-pic-all").checked;
  try { await savePictureSettings(); } catch (err) { showError("Saving the pictures setting", err); }
  status(pictures.everyMessage ? "Pictures from the web now show in every message (never in one that looks like fraud)." : "Pictures from the web ask first again (unless the sender is on the list).");
  if (current && pictures.everyMessage && !current.picturesShown) showMessage(current.id);
});
$("p-pic-book").addEventListener("change", async () => {
  pictures.addressBook = $("p-pic-book").checked;
  try { await savePictureSettings(); } catch (err) { showError("Saving the picture settings", err); return; }
  status(pictures.addressBook ? "Pictures from people in your Address Book now show by themselves." : "Pictures from people in your Address Book ask first again (unless they're on the list).");
});

async function savePrefs() {
  const organize = document.querySelector('input[name="p-organize"]:checked')?.value || "folders";
  pictures.keep = document.querySelector('input[name="p-pic-keep"]:checked')?.value || "fetch";
  try { await savePictureSettings(); } catch (err) { showError("Saving the picture settings", err); }
  try {
    await invoke("set_setting", { key: "completion", value: JSON.stringify({ sent: $("p-comp-sent").checked, received: $("p-comp-received").checked, days: Number($("p-comp-days").value) }) });
    // a longer period: the people from the older mail are added now (in the background)
    if ($("p-comp-days").value !== $("p-comp-days").dataset.was) {
      $("p-comp-days").dataset.was = $("p-comp-days").value;
      invoke("rebuild_contacts").catch(() => {});
    }
  } catch (err) { showError("Saving the completion settings", err); }
  for (const input of $("p-accounts").querySelectorAll("input")) {
    const a = state.accounts.accounts.find((x) => String(x.id) === input.dataset.id);
    if (a && (a.label || "") !== input.value.trim()) {
      try { await invoke("set_account_label", { id: a.id, label: input.value.trim() }); } catch (err) { showError("Naming the account", err); }
    }
  }
  $("prefs").close();
  state.organize = organize;
  store.set("organize", organize);
  setSkin($("p-skin").value);
  await loadAccounts();
  renderSidebar();
  if (state.list && state.list.kind !== "search" && !state.views.has(state.list.key)) openView("filtered");
}

/** Settings ▸ Sync. */
async function showSync() {
  let s;
  try { s = await invoke("sync_state"); } catch (err) { $("p-sync-state").textContent = `Couldn't check (${err}).`; return; }
  $("p-sync-start").hidden = !!s.key;
  $("p-sync-on").hidden = !s.key;
  $("p-sync-phrase").hidden = true;
  $("p-sync-state").textContent = s.key
    ? `This computer syncs (key ${s.key}): your settings, and how mail is filed where servers can't keep it (the Online Archive, IMAP, old archives), with your other computers.`
    : "Sync isn't set up on this computer. Set it up on your first computer, then join on the others with the recovery phrase it shows.";
  if (!s.key) return;
  options($("p-sync-home"), s.mailboxes.map(([address, shown]) => [address, shown]), s.home);
  $("p-sync-carriers").replaceChildren(...s.mailboxes.filter(([address]) => address !== s.home).map(([address, shown]) => {
    const label = el("label", "sr-mailbox");
    const box = el("input");
    box.type = "checkbox";
    box.value = address;
    box.checked = s.carriers.includes(address);
    box.addEventListener("change", saveSyncCarriers);
    label.append(box, el("span", "", shown));
    label.title = address;
    return label;
  }));
}

async function saveSyncCarriers() {
  const carriers = [...$("p-sync-carriers").querySelectorAll("input:checked")].map((b) => b.value);
  try {
    await invoke("sync_set_carriers", { home: $("p-sync-home").value, carriers });
  } catch (err) {
    showError("Saving the sync choices", err);
  }
}

function showPhrase(phrase, intro) {
  const p = $("p-sync-phrase");
  p.replaceChildren(el("span", "p-note", intro), el("code", "", phrase));
  p.hidden = false;
}

$("p-sync-setup").addEventListener("click", async () => {
  try {
    const phrase = await invoke("sync_setup");
    await showSync();
    showPhrase(phrase, "Your recovery phrase: type it on your other computers (Settings ▸ Sync ▸ Join), and keep a copy somewhere safe. ");
  } catch (err) {
    showError("Setting up sync", err);
  }
});
$("p-sync-join").addEventListener("click", async () => {
  try {
    const id = await invoke("sync_join", { phrase: $("p-sync-phrase-in").value });
    $("p-sync-phrase-in").value = "";
    await showSync();
    status(`This computer now syncs (key ${id}). Your settings and filing come in at the next check for mail.`);
    invoke("sync_now", { repair: false }).catch(() => {});
  } catch (err) {
    showError("Joining sync", err);
  }
});
$("p-sync-show").addEventListener("click", async () => {
  try { showPhrase(await invoke("sync_phrase"), "Recovery phrase: "); } catch (err) { showError("Showing the phrase", err); }
});
$("p-sync-now").addEventListener("click", async () => {
  try { await invoke("sync_now", { repair: false }); status("Syncing with your other computers at the next check (now)."); } catch (err) { showError("Syncing", err); }
});
$("p-sync-repair").addEventListener("click", async () => {
  if (!(await askYesNo("Repair filing", "Ask your other computers for a full copy of how mail is filed? Use this if filing here looks wrong.", "Ask for a full copy"))) return;
  try { await invoke("sync_now", { repair: true }); status("Asked your other computers for a full copy (SOS): the next one to sync sends it."); } catch (err) { showError("Repair", err); }
});
$("p-sync-home").addEventListener("change", async () => { await saveSyncCarriers(); showSync(); });

/** Whether moves made in Eleonora reach the Microsoft 365 server, and how many still wait. */
/** The default Microsoft account (Sign in again renews that one, not the browser's). */
let msDefault = null;

async function showServerChanges() {
  const note = $("p-ms-note");
  try {
    const s = await invoke("server_changes");
    msDefault = s.account || null;
    const waiting = s.waiting ? ` ${number.format(s.waiting)} move${s.waiting === 1 ? "" : "s"} waiting for the server.` : "";
    const stuck = s.given_up ? ` ${number.format(s.given_up)} couldn't be made (${s.last_error || "an error"}); signing in again tries them once more.` : "";
    if (!s.account) note.textContent = "No Microsoft 365 account is signed in on this computer.";
    else if (s.may_change) note.textContent = `${s.account}: moves and new folders are made on the server too.${waiting}${stuck}`;
    else note.textContent = `${s.account}: Eleonora may only read mail there, so moves stay on this computer.${waiting} Sign in again and accept Microsoft's question to let Eleonora move mail and make folders on the server.`;
  } catch (err) {
    note.textContent = `Couldn't check (${err}).`;
  }
}

/** Signs in to Microsoft 365 again in the browser (the consent covers moving mail). */
async function microsoftSignIn() {
  const button = $("p-ms-signin");
  button.disabled = true;
  $("p-ms-note").textContent = "Finish signing in in your browser (it waits up to 5 minutes)…";
  try {
    const account = await invoke("microsoft_sign_in", { address: msDefault });
    status(`Signed in as ${account}. The download starts making the waiting moves on the server within a few minutes.`);
  } catch (err) {
    showError("Signing in to Microsoft 365", err);
  }
  button.disabled = false;
  await showServerChanges();
}

/** The first run (no accounts yet): the three ways in. Any kind of account works on its own. */
function showWelcome() {
  const dialog = $("welcome");
  $("welcome-note").textContent = "You can add more accounts later in Settings ▸ Accounts.";
  // how much mail this new computer keeps, chosen before anything downloads: saved when an
  // account is added
  const keep = $("welcome-keep");
  keep.oninput = () => { $("welcome-keep-label").textContent = KEEP_STEPS[Number(keep.value)][1]; };
  keep.oninput();
  const saveKeep = async () => {
    const days = KEEP_STEPS[Number(keep.value)][0];
    try { await invoke("download_period_set", { days, mb: null }); } catch (err) { showError("Saving how much mail to keep", err); }
  };
  $("welcome-ms").onclick = async () => {
    await saveKeep();
    $("welcome-ms").disabled = true;
    $("welcome-note").textContent = "Finish signing in in your browser (it waits up to 5 minutes)…";
    try {
      const account = await invoke("microsoft_sign_in");
      dialog.close();
      status(`Signed in as ${account}. Your mail starts coming in now.`);
      invoke("check_mail").catch(() => {});
      await askLocalOnlyForNew();
    } catch (err) {
      $("welcome-note").textContent = `Not signed in: ${err}`;
    }
    $("welcome-ms").disabled = false;
  };
  $("welcome-imap").onclick = async () => { await saveKeep(); dialog.close(); openAccount(); };
  $("welcome-import").onclick = () => { dialog.close(); openImport(); };
  // a new computer: the backup goes into the new, empty library just made here
  $("welcome-restore").onclick = () => { dialog.close(); openRestore({ fresh: true }); };
  $("welcome-later").onclick = () => dialog.close();
  dialog.showModal();
}

/** Settings ▸ Accounts ▸ Shared mailboxes. */
let sharedRows = [];
async function showShared() {
  try {
    const list = await invoke("shared_list");
    // always A to Z by name
    const key = (r) => (r.name || r.address || "").toLowerCase();
    sharedRows = [...list.mailboxes].sort((a, b) => key(a).localeCompare(key(b)) || a.address.localeCompare(b.address));
    renderShared();
    const note = $("p-shared-note");
    if (!$("p-shared-check").disabled) {
      const shown = sharedRows.filter((r) => r.added).length;
      note.textContent = list.checked
        ? `${number.format(shown)} of ${number.format(sharedRows.filter((r) => r.inbox != null).length)} in Eleonora · last checked ${whenText(list.checked * 1000)}`
        : "Not checked yet: Check Now asks Microsoft which mailboxes you can open (about a minute).";
    }
    // (new ones seen here count as offered: the daily look won't ask about them again)
    const fresh = sharedRows.filter((r) => r.new).map((r) => r.address);
    if (fresh.length) invoke("shared_offered", { addresses: fresh }).catch(() => {});
  } catch (err) { $("p-shared-note").textContent = `The shared mailboxes couldn't be read: ${err}`; }
}

function renderShared() {
  const find = $("p-shared-find").value.trim().toLowerCase();
  const rows = sharedRows.filter((r) => !find || r.address.toLowerCase().includes(find) || (r.name || "").toLowerCase().includes(find));
  $("p-shared-list").replaceChildren(...(rows.length ? rows.map((r) => {
    const row = el("div", "p-shared-row");
    row.setAttribute("role", "listitem");
    const box = el("input");
    box.type = "checkbox";
    box.checked = r.added;
    box.disabled = r.removing;
    box.setAttribute("aria-label", `${r.address} in Eleonora`);
    box.addEventListener("change", () => sharedTick(r, box));
    const who = el("div", "p-who");
    const inbox = r.inbox == null ? "" : ` · Inbox ${number.format(r.inbox)}`;
    who.append(el("div", "p-address", r.address), el("div", "p-kind", `${r.name || ""}${inbox}`));
    const marks = el("span");
    if (r.new) marks.append(el("span", "p-shared-mark new", "New"));
    if (r.no_access) marks.append(el("span", "p-shared-mark lost", "No access"));
    if (r.removing) marks.append(el("span", "p-shared-mark", "Being removed…"));
    if (r.no_access) row.title = "You can no longer open this mailbox. Its mail already here stays; Eleonora doesn't check it any more. Untick it to remove it.";
    const active = el("label", "p-active");
    const sw = el("input");
    sw.type = "checkbox";
    sw.checked = r.active;
    sw.disabled = !r.added || r.no_access;
    sw.addEventListener("change", () => sharedActive(r, sw.checked));
    active.append(sw, " Active");
    active.title = "Active: downloaded in the background with your own mail. Inactive: brought up to date when you open one of its folders and click Check Mail.";
    row.append(box, who, marks, active);
    return row;
  }) : [el("div", "p-note", sharedRows.length ? "No mailbox matches." : "None yet: Check Now finds the mailboxes you can open.")]));
}

async function sharedTick(r, box) {
  if (box.checked) {
    try {
      await invoke("shared_show", { address: r.address });
      status(`${r.address} is in Eleonora (inactive): open one of its folders and click Check Mail to bring it up to date, or tick Active.`);
    } catch (err) { box.checked = false; showError("Adding the shared mailbox", err); return; }
  } else {
    const a = state.accounts.accounts.find((x) => x.kind === "graph-shared" && (x.address || "").toLowerCase() === r.address.toLowerCase());
    const n = a?.messages || 0;
    const ok = await askYesNo(`Remove ${r.address} from Eleonora?`,
      `It leaves the sidebar now, and the copies of its ${number.format(n)} message${n === 1 ? "" : "s"} on this computer are removed in the background (mail that's also in another of your mailboxes stays there). Nothing changes on Microsoft's server: tick it again any time to bring it back.`,
      "Remove it");
    if (!ok) { box.checked = true; return; }
    try {
      await invoke("shared_remove", { address: r.address });
      status(`${r.address} is being removed from Eleonora; Activity shows how far it is. Its mail stays on Microsoft's server.`);
    } catch (err) { box.checked = true; showError("Removing the shared mailbox", err); return; }
  }
  await loadAccounts();
  try { state.sharedActive = JSON.parse((await invoke("setting", { key: "shared-active" })) || "[]"); } catch { /* (as it was) */ }
  await loadSharedNoAccess();
  renderSidebar();
  showShared();
}

async function sharedActive(r, on) {
  const list = (state.sharedActive || []).filter((s) => s.toLowerCase() !== r.address.toLowerCase());
  if (on) list.push(r.address);
  try {
    await invoke("set_setting", { key: "shared-active", value: JSON.stringify(list) });
    state.sharedActive = list;
    renderSidebar();
    if (on) await invoke("check_now", { folders: [], accounts: [r.address] }).catch(() => {});
    status(on ? tx("{name} is active: its folders and mail are coming in now.", { name: r.address }) : `${r.address} is inactive: it's no longer downloaded in the background.`);
  } catch (err) { showError("Changing the shared mailbox", err); }
}

/** Check Now: asks Microsoft again which mailboxes the user can open (about a minute). */
async function sharedCheckNow() {
  const button = $("p-shared-check");
  button.disabled = true;
  const stop = working($("p-shared-note"), "Asking Microsoft which mailboxes you can open… (about a minute)");
  try {
    const c = await invoke("shared_check");
    stop();
    button.disabled = false;
    await showShared();
    await loadSharedNoAccess();
    renderSidebar();
    const said = [`You can open ${number.format(c.found)} mailboxes.`];
    if (c.new.length) said.push(`New: ${c.new.map((m) => m.address).join(", ")} (marked New: tick to add).`);
    if (c.lost.length) said.push(`No longer open to you: ${c.lost.join(", ")} (kept, marked No access).`);
    if (c.back.length) said.push(`Open to you again: ${c.back.join(", ")}.`);
    status(said.join(" "));
  } catch (err) {
    stop();
    button.disabled = false;
    $("p-shared-note").textContent = "The check didn't finish.";
    showError("Checking the shared mailboxes", err);
  }
}

/** Once a day (and two minutes after Eleonora starts, when it's due): looks again quietly, offers
 *  mailboxes newly open to the user, says which aren't any more. */
async function sharedDailyCheck() {
  if (READER || !state.accounts?.accounts?.some((a) => a.kind === "graph")) return;
  try {
    const list = await invoke("shared_list");
    if (Date.now() / 1000 - list.checked < 24 * 3600) return;
    const c = await invoke("shared_check");
    if (c.lost.length || c.back.length) { await loadSharedNoAccess(); renderSidebar(); }
    if (c.lost.length) status(`You can no longer open ${c.lost.join(", ")}: kept in Eleonora with its mail, marked No access (Settings ▸ Accounts).`);
    if (!c.new.length) return;
    const names = c.new.map((m) => m.name ? `${m.name} (${m.address})` : m.address);
    await invoke("shared_offered", { addresses: c.new.map((m) => m.address) });
    const choice = await ask({
      title: c.new.length === 1 ? "A new shared mailbox" : `${c.new.length} new shared mailboxes`,
      text: `You've been given access to ${names.join(", ")}. Eleonora hasn't added ${c.new.length === 1 ? "it" : "them"}: review the list to choose which to show.`,
      buttons: [{ label: "Not now", value: null }, { label: "Review in Settings…", value: "review", primary: true }],
    });
    if (choice === "review") openPrefs("shared");
  } catch { /* (signed out, or offline: tried again later) */ }
}

// ------------------------------------------------------------------ IMAP accounts

/** Known servers, filled in from the address (the user can change them). */
const ICLOUD_HINT = "iCloud: use an app-specific password (appleid.apple.com ▸ Sign-In and Security; needs two-factor authentication). User name: the part before the @ (if that's refused, the whole address). iCloud has no POP3.";
const SERVER_PRESETS = {
  "gmail.com": { imap: "imap.gmail.com", pop3: "pop.gmail.com", smtp: "smtp.gmail.com", hint: "Gmail: use an app password (Google Account ▸ Security ▸ 2-Step Verification ▸ App passwords), not your Google password." },
  "googlemail.com": { imap: "imap.gmail.com", pop3: "pop.gmail.com", smtp: "smtp.gmail.com", hint: "Gmail: use an app password, not your Google password." },
  "yahoo.com": { imap: "imap.mail.yahoo.com", pop3: "pop.mail.yahoo.com", smtp: "smtp.mail.yahoo.com", warn: true, hint: "Yahoo needs an app password here, not your Yahoo password. Your Yahoo password only signs you in to Yahoo's own site; mail programs like Eleonora need a separate code Yahoo makes for them. To get it: sign in at login.yahoo.com/account/security with your Yahoo password, choose Generate app password (or Create app password, under External connections), and follow the steps. Type that code in Password below; it's used for both incoming (POP3 or IMAP) and outgoing (SMTP) mail. You only need to type it once." },
  // (@icloud.com, @me.com and @mac.com are one iCloud mailbox)
  "icloud.com": { imap: "imap.mail.me.com", pop3: "", smtp: "smtp.mail.me.com", hint: ICLOUD_HINT },
  "me.com": { imap: "imap.mail.me.com", pop3: "", smtp: "smtp.mail.me.com", hint: ICLOUD_HINT },
  "mac.com": { imap: "imap.mail.me.com", pop3: "", smtp: "smtp.mail.me.com", hint: ICLOUD_HINT },
  "aol.com": { imap: "imap.aol.com", pop3: "pop.aol.com", smtp: "smtp.aol.com", warn: true, hint: "AOL needs an app password here, not your AOL password: sign in at login.aol.com/account/security, choose Generate app password, and type that code in Password below (it's used for incoming and outgoing mail)." },
};
/** The servers for an address's domain: Yahoo's other domains (ymail.com, rocketmail.com,
 *  yahoo.co.uk, yahoo.ca…) are Yahoo's, aim.com is AOL's. */
function presetFor(domain) {
  if (SERVER_PRESETS[domain]) return SERVER_PRESETS[domain];
  if (/^yahoo\.[a-z.]+$/.test(domain) || domain === "ymail.com" || domain === "rocketmail.com") return SERVER_PRESETS["yahoo.com"];
  if (domain === "aim.com") return SERVER_PRESETS["aol.com"];
  return null;
}
// (Outlook.com, Hotmail and Microsoft 365 addresses don't come here: they sign in with Microsoft)
/** Where this system keeps passwords (set at start from the `platform` command). */
let passwordStore = "this computer's password store";
invoke("platform").then((os) => {
  passwordStore = { windows: "Windows Credential Manager", macos: "the macOS Keychain", linux: "the system's keyring (Secret Service)" }[os] || passwordStore;
}).catch(() => {});
const defaultHint = () => `Passwords are kept in ${passwordStore} on this computer, never in the mail library.`;
const DEFAULT_PORTS = { imap: { tls: 993, starttls: 143, none: 143 }, pop3: { tls: 995, starttls: 110, none: 110 }, smtp: { tls: 465, starttls: 587, none: 25 } };
let editingImap = null; // the address of the account being changed, or null for a new one
// What the user typed stays exactly as typed: a guess fills a box only while it's empty or
// still holds the guess before it; switching IMAP / POP3 or the security never overwrites a
// typed server or port.
let serverTouched = false; // the user typed a server name: don't replace it
let portTouched = false; // … an incoming port
let smtpPortTouched = false; // … an outgoing port

/** Who hosts the address typed ("microsoft", "google" or null): Microsoft addresses sign in
 *  with Microsoft instead of a password over IMAP (Microsoft no longer accepts those). */
let addressHost = null;
/** The kind picked by hand at the top (detection never overrides it back). */
let kindChosen = null;
async function checkHost() {
  const address = $("a-address").value.trim();
  if (kindChosen === "microsoft") { addressHost = "microsoft"; return; } // chosen above: it stays
  addressHost = null;
  if (address.includes("@") && !editingImap) {
    try { addressHost = await invoke("mail_host", { address }); } catch { addressHost = null; }
  }
  if (addressHost === "microsoft") {
    showKind("microsoft");
    $("a-ms-title").textContent = `${address} is a Microsoft account`;
  }
  // Gmail and Google Workspace: Google's own sign-in offered (when this copy has it)
  $("a-google").hidden = !(addressHost === "google" && googleAvailable && !editingImap);
  if (!$("a-google").hidden) $("a-google-title").textContent = `${address} is a Google account`;
}

/** This copy of Eleonora has Google's sign-in built in (`google_available`). */
let googleAvailable = false;
invoke("google_available").then((yes) => {
  googleAvailable = yes;
  $("p-google-row").hidden = !yes;
}).catch(() => {});

/** Google's sign-in in the browser (`address`: the account meant, else Google asks). */
async function signInGoogle(address) {
  status(`Finish signing in${address ? ` to ${address}` : ""} in your browser (it waits up to 5 minutes)…`);
  const account = await invoke("google_sign_in", { address: address || null });
  invoke("check_mail").catch(() => {});
  await showNewAccount(account);
  return account;
}

$("a-google-signin").addEventListener("click", async () => {
  const button = $("a-google-signin");
  button.disabled = true;
  $("a-google-title").textContent = "Finish signing in in your browser (it waits up to 5 minutes)…";
  try {
    await signInGoogle($("a-address").value.trim());
    $("account-box").close();
  } catch (err) {
    $("a-google-title").textContent = `Not signed in: ${err}`;
  }
  button.disabled = false;
});

$("p-add-google").addEventListener("click", async () => {
  const button = $("p-add-google");
  button.disabled = true;
  try { await signInGoogle(null); } catch (err) { showError("Adding the Google account", err); }
  button.disabled = false;
});

/** Microsoft 365 / Outlook.com (Sign in with Microsoft) or another account (IMAP / POP3): chosen
 *  at the top of Add account, or set by the address typed. */
function showKind(kind) {
  const microsoft = kind === "microsoft";
  for (const r of document.querySelectorAll('input[name="a-kind"]')) r.checked = r.value === kind;
  $("account-box").classList.toggle("ms-host", microsoft);
  $("a-ms").hidden = !microsoft;
  if (microsoft) $("a-ms-title").textContent = "Sign in with Microsoft";
  msButton();
}
for (const r of document.querySelectorAll('input[name="a-kind"]')) {
  r.addEventListener("change", () => { kindChosen = r.value; addressHost = r.value === "microsoft" ? "microsoft" : null; showKind(r.value); });
}

const protocol = () => document.querySelector('input[name="a-protocol"]:checked')?.value || "imap";

function accountConfig() {
  return {
    address: $("a-address").value.trim(),
    name: $("a-name").value.trim(),
    protocol: protocol(),
    server: $("a-server").value.trim(),
    port: Number($("a-port").value) || 0,
    security: $("a-security").value,
    tls_level: $("a-tls-level").value,
    username: $("a-username").value.trim(),
    smtp_server: $("a-smtp-server").value.trim(),
    smtp_port: Number($("a-smtp-port").value) || 0,
    smtp_security: $("a-smtp-security").value,
    smtp_tls_level: $("a-smtp-tls-level").value,
    smtp_username: $("a-smtp-username").value.trim(),
    smtp_auth: $("a-smtp-auth").checked,
    server_writes: $("a-writes").checked,
    folders: protocol() === "pop3" ? "" : $("a-folders").value,
    // (set by Troubleshoot Sending; not shown in this window, so kept as they were)
    smtp_auth_method: accountKept.smtp_auth_method || "",
    smtp_pop_first: !!accountKept.smtp_pop_first,
    pop_delete_after_days: $("a-pop-now").checked ? 0 : $("a-pop-never").checked || $("a-pop-days").value === "" ? null : Number($("a-pop-days").value),
    pop_skip_over_mb: $("a-pop-mb").value === "" ? null : Number($("a-pop-mb").value),
  };
}

function accountResult(text, bad) {
  // (a refused sign-in at Yahoo or AOL is nearly always their own password typed in place of an app password)
  const preset = presetFor($("a-address").value.trim().split("@")[1]?.toLowerCase() || "");
  if (bad && preset?.warn && /password|sign|auth|login|refus|denied|invalid/i.test(text)) {
    text += ` ${preset === SERVER_PRESETS["yahoo.com"] ? "Yahoo" : "AOL"} accepts only an app password from mail programs, not your account's own password: see the note above.`;
  }
  $("a-result").textContent = text;
  $("a-result").classList.toggle("bad", !!bad);
}

/** The usual server names for this address and protocol. */
function guessServers() {
  const address = $("a-address").value.trim();
  const domain = address.split("@")[1]?.toLowerCase() || "";
  if (!domain) return;
  // a company's domain on Google Workspace takes Gmail's servers
  const preset = presetFor(domain) || (addressHost === "google" ? SERVER_PRESETS["gmail.com"] : null);
  const incoming = preset ? preset[protocol()] : `${protocol() === "pop3" ? "pop" : "imap"}.${domain}`;
  if (!$("a-server").value.trim() || !serverTouched) {
    if (incoming) $("a-server").value = incoming;
  }
  if (!$("a-smtp-server").value.trim()) {
    const server = $("a-server").value.trim();
    // a server named mail.example.com usually sends too
    $("a-smtp-server").value = preset ? preset.smtp : (/^mail\./i.test(server) ? server : `smtp.${domain}`);
  }
  if (!$("a-username").value.trim()) $("a-username").value = address;
  $("a-hint").textContent = preset?.hint || defaultHint();
  $("a-hint").classList.toggle("keep-warn", !!preset?.warn);
  $("a-hint").setAttribute("role", preset?.warn ? "note" : "status");
}

// POP3: "Never delete" = no days, "delete as soon as it's downloaded" = 0 days; either one sets
// the days box and grays it out until it's unticked (the two exclude each other). Unticked with
// no number left in the box, it offers 30 days, selected to type over.
function popNowChanged(e) {
  const days = $("a-pop-days");
  if (e?.target === $("a-pop-now") && $("a-pop-now").checked) $("a-pop-never").checked = false;
  if (e?.target === $("a-pop-never") && $("a-pop-never").checked) $("a-pop-now").checked = false;
  const now = $("a-pop-now").checked, never = $("a-pop-never").checked;
  days.disabled = now || never;
  if (now) days.value = "0";
  else if (never) days.value = "";
  else if (e && (days.value === "" || days.value === "0")) {
    days.value = "30";
    days.focus();
    days.select();
  }
}
$("a-pop-now").addEventListener("change", popNowChanged);
$("a-pop-never").addEventListener("change", popNowChanged);

function showProtocol() {
  const pop = protocol() === "pop3";
  $("a-server-label").textContent = pop ? "POP3 server" : "IMAP server";
  $("a-server").placeholder = pop ? "pop.example.com" : "imap.example.com";
  // (POP3 has no folders or flags to change on the server)
  $("a-writes-row").hidden = $("a-writes-gap").hidden = pop;
  for (const e of document.querySelectorAll(".a-pop")) e.hidden = !pop;
  for (const e of document.querySelectorAll(".a-imap")) e.hidden = pop;
}

/** At each start: accounts this computer has no sign-in for yet (after a restore, as Microsoft
 *  and Google sign-ins never travel in a backup) are named, and signed in on a yes: Microsoft
 *  and Google in the browser one after another, then IMAP / POP3 passwords in the account's
 *  window. "Later" asks again at the next start. */
async function checkSignIns() {
  let missing;
  try { missing = await invoke("missing_sign_ins"); } catch { return; }
  if (!missing.length) return;
  const list = missing.map((m) => `• ${m.address} (${m.kind_name})`).join("\n");
  const yes = await askYesNo(
    "Sign in again",
    `This computer has no sign-in yet for:\n${list}\n\nUntil you sign in, Eleonora shows their mail already here but downloads nothing new and can't send from them.`,
    "Sign In Now", "Later",
  );
  if (!yes) return;
  const done = [];
  for (const m of missing.filter((m) => m.kind !== "password")) {
    status(`Signing in ${m.address}: finish in your browser (it waits up to 5 minutes)…`);
    try {
      await invoke(m.kind === "google" ? "google_sign_in" : "microsoft_sign_in", { address: m.address });
      done.push(m.address);
    } catch (err) {
      await tell("Not signed in", `${m.address}: ${err}`);
    }
  }
  if (done.length) {
    status(`Signed in: ${done.join(", ")}.`);
    invoke("check_mail").catch(() => {});
  }
  // passwords: the account's own window, one at a time (the next one at the next start)
  const password = missing.find((m) => m.kind === "password");
  if (password) openAccount(password.address);
}

/** What Troubleshoot Sending set for the account being changed (kept by its Save). */
const accountKept = { smtp_auth_method: "", smtp_pop_first: false };
/** The protocol of the account being changed (null: a new account): a switch asks first. */
let editingProtocol = null;

async function openAccount(address) {
  editingImap = address || null;
  addressHost = null;
  kindChosen = null;
  showKind("server");
  // (an account being changed is the kind it is)
  $("a-kind").hidden = !!address;
  serverTouched = !!address; // (an account's own settings are the user's: kept)
  portTouched = !!address;
  smtpPortTouched = !!address;
  const have = address ? (await invoke("imap_accounts")).find((c) => c.address.toLowerCase() === address.toLowerCase()) : null;
  const c = Object.assign({ address: "", name: "", protocol: "imap", server: "", port: 993, security: "tls", tls_level: "high", username: "",
    smtp_server: "", smtp_port: 587, smtp_security: "starttls", smtp_tls_level: "high", smtp_username: "", smtp_auth: true }, have || {});
  $("a-title").textContent = have ? `Change ${c.address}` : "Add account";
  $("a-address").value = c.address;
  $("a-address").disabled = !!have;
  $("a-name").value = c.name;
  for (const r of document.querySelectorAll('input[name="a-protocol"]')) {
    r.checked = r.value === (c.protocol || "imap");
    // (IMAP and POP3 switch in place: the rest of the settings are the same)
    r.disabled = false;
  }
  editingProtocol = have ? (c.protocol || "imap") : null;
  showProtocol();
  $("a-server").value = c.server;
  $("a-security").value = c.security || "tls";
  $("a-port").value = c.port || DEFAULT_PORTS[c.protocol || "imap"][c.security || "tls"];
  $("a-username").value = c.username;
  $("a-password").value = "";
  $("a-password").placeholder = have ? "unchanged" : "";
  $("a-smtp-server").value = c.smtp_server;
  $("a-smtp-security").value = c.smtp_security || "starttls";
  $("a-smtp-port").value = c.smtp_port || DEFAULT_PORTS.smtp[c.smtp_security || "starttls"];
  $("a-smtp-auth").checked = c.smtp_auth !== false;
  $("a-writes").checked = c.server_writes !== false;
  $("a-folders").value = c.folders || "";
  accountKept.smtp_auth_method = c.smtp_auth_method || "";
  accountKept.smtp_pop_first = !!c.smtp_pop_first;
  // (Troubleshoot Sending works from the saved settings and passwords: a saved account only)
  $("a-smtp-trouble").hidden = $("a-incoming-trouble").hidden = !have;
  $("a-pop-days").value = c.pop_delete_after_days ?? "";
  $("a-pop-now").checked = c.pop_delete_after_days === 0;
  $("a-pop-never").checked = c.pop_delete_after_days == null;
  popNowChanged();
  $("a-pop-mb").value = c.pop_skip_over_mb ?? "";
  $("a-tls-level").value = c.tls_level || "high";
  $("a-smtp-tls-level").value = c.smtp_tls_level || "high";
  showPorts();
  $("a-smtp-username").value = c.smtp_username;
  $("a-smtp-password").value = "";
  $("a-hint").textContent = defaultHint();
  if (have && !c.smtp_server) guessServers();
  accountResult(have && !c.smtp_server ? "Add the outgoing (SMTP) server to send from this account. Check it, then Test and Save." : "");
  $("account-box").showModal();
  (have ? $("a-smtp-server") : $("a-address")).focus();
}

$("a-address").addEventListener("change", async () => {
  await checkHost();
  if (addressHost !== "microsoft") guessServers();
});
$("a-ms-cancel").addEventListener("click", () => $("account-box").close());
/** An email address that can be signed in with (name@domain.tld). */
const validEmail = (v) => /^[^\s@]+@[^\s@]+\.[^\s@.]{2,}$/.test((v || "").trim());
// Sign in with Microsoft stays gray until the address above is a real one
const msButton = () => { $("a-ms-signin").disabled = !validEmail($("a-address").value); };
$("a-address").addEventListener("input", msButton);
$("a-ms-signin").addEventListener("click", async () => {
  const button = $("a-ms-signin");
  button.disabled = true;
  $("a-ms-title").textContent = "Finish signing in in your browser (it waits up to 5 minutes)…";
  try {
    const address = $("a-address").value.trim();
    const account = await invoke("microsoft_sign_in", { address });
    $("account-box").close();
    invoke("check_mail").catch(() => {});
    // said plainly: Microsoft often signs in without showing a page (the browser knew the account)
    await showNewAccount(account);
  } catch (err) {
    $("a-ms-title").textContent = `Not signed in: ${err}`;
  }
  msButton();
});
$("a-server").addEventListener("input", () => { serverTouched = !!$("a-server").value.trim(); });
$("a-port").addEventListener("input", () => { portTouched = !!$("a-port").value; });
$("a-smtp-port").addEventListener("input", () => { smtpPortTouched = !!$("a-smtp-port").value; });
for (const r of document.querySelectorAll('input[name="a-protocol"]')) {
  r.addEventListener("change", () => {
    const now = protocol();
    const before = now === "pop3" ? "imap" : "pop3";
    // A port or server that is the other protocol's usual one follows the switch, even on a saved
    // account (an account switched to POP3 that kept IMAP's 993 talked POP3 to the IMAP server);
    // one the user typed for themselves stays.
    const port = Number($("a-port").value);
    if (!portTouched || Object.values(DEFAULT_PORTS[before]).includes(port)) {
      $("a-port").value = DEFAULT_PORTS[now][$("a-security").value];
    }
    const server = $("a-server").value.trim().toLowerCase();
    const domain = $("a-address").value.trim().split("@")[1]?.toLowerCase() || "";
    const preset = presetFor(domain);
    const otherNames = [preset?.[before], ...(before === "imap" ? ["imap", "imap4"] : ["pop", "pop3"]).map((h) => `${h}.${domain}`)];
    if (domain && otherNames.filter(Boolean).includes(server)) serverTouched = false;
    showProtocol();
    showPorts();
    guessServers();
  });
}

/** The standard ports beside each box; Encryption only applies with TLS / STARTTLS. */
function showPorts() {
  const incoming = DEFAULT_PORTS[protocol()][$("a-security").value];
  const outgoing = DEFAULT_PORTS.smtp[$("a-smtp-security").value];
  $("a-port-default").textContent = Number($("a-port").value) === incoming ? "standard" : `standard: ${incoming}`;
  $("a-smtp-port-default").textContent = Number($("a-smtp-port").value) === outgoing
    ? ($("a-smtp-security").value === "none" ? "standard" : "submission port") : `standard: ${outgoing}`;
  $("a-tls-level").disabled = $("a-security").value === "none";
  $("a-smtp-tls-level").disabled = $("a-smtp-security").value === "none";
}

/** Choosing the security moves the port to its standard one (SSL/TLS 465, STARTTLS 587 for
 *  sending: the submission ports), unless the port was set by hand to something unusual. */
function followPort(select, port, ports, typed) {
  select.addEventListener("change", () => {
    // (a port typed by hand stays as typed: only the "standard" note beside it changes)
    if (!$(port).value || !typed()) $(port).value = ports()[select.value];
    showPorts();
  });
}
followPort($("a-security"), "a-port", () => DEFAULT_PORTS[protocol()], () => portTouched);
followPort($("a-smtp-security"), "a-smtp-port", () => DEFAULT_PORTS.smtp, () => smtpPortTouched);
$("a-port").addEventListener("input", showPorts);
$("a-smtp-port").addEventListener("input", showPorts);
$("a-smtp-auth").addEventListener("change", () => {
  $("a-smtp-username").disabled = $("a-smtp-password").disabled = !$("a-smtp-auth").checked;
});

$("a-test").addEventListener("click", async () => {
  await checkHost();
  if (addressHost === "microsoft") return;
  const config = accountConfig();
  const password = $("a-password").value;
  if (!password) return accountResult("Type the password to test the account.", true);
  $("a-test").disabled = true;
  accountResult(`Signing in to ${config.server}${config.smtp_server ? ` and ${config.smtp_server}` : ""}…`);
  try {
    const r = await invoke("imap_test", { config, password, smtpPassword: $("a-smtp-password").value || null });
    const top = r.folders.slice().sort((a, b) => b.messages - a.messages).slice(0, 4).map((f) => `${f.path} ${number.format(f.messages)}`);
    let text = `Incoming: signed in (${r.security}). ${r.folders.length} folder${r.folders.length === 1 ? "" : "s"}, ${number.format(r.messages)} messages (${top.join(", ")}${r.folders.length > 4 ? ", …" : ""}).`;
    if (!r.smtp_tested) text += " Outgoing: no SMTP server, so this account won't send.";
    else if (r.smtp_error) text += ` Outgoing: ${r.smtp_error}`;
    else text += ` Outgoing: signed in to ${config.smtp_server} (${r.smtp_security}).`;
    accountResult(text, !!r.smtp_error);
  } catch (err) {
    accountResult(String(err), true);
  } finally {
    $("a-test").disabled = false;
  }
});

// ------------------------------------------------------------------ Troubleshoot Sending:
// `smtp_doctor` tries the usual ports (each in its other mode and with weaker encryption when
// its usual one fails, and the name its certificate is for), user names, sign-ins, and
// POP-before-SMTP with the saved passwords, one step at a time ("smtp-trouble"); nothing is
// sent. What works is saved at once and used from then on. Troubleshoot Receiving shares the
// window: `incoming_doctor` tries the incoming server's ports, encryption, user names, and saved
// passwords, saves what works, and checks mail with it. Nothing on the server is changed.
const smtpTrouble = { address: null, running: false, receive: false };
const SEND_INTRO = $("smtp-intro").innerHTML;
const RECEIVE_INTRO = "Eleonora tries the usual ways of reaching and signing in to this account's incoming server: each port (the saved one, then 993 and 143 for IMAP, or 995 and 110 for POP3), then, when a port's usual encryption fails, its other mode (SSL/TLS or STARTTLS), older encryption, and the name the server's certificate is made out to; the user names (the one saved, the full address, and the part before the @) with the passwords saved on this computer. Once signed in it counts the Inbox. <b>Nothing on the server is changed</b>. It stops after a few refused sign-ins so the server doesn't lock you out. <b>What works is saved at once</b> and mail is checked with it right away.";
function openSmtpTrouble(receive) {
  if (!editingImap) return;
  smtpTrouble.address = editingImap;
  smtpTrouble.receive = receive;
  $("smtp-title").textContent = `Troubleshoot ${receive ? "Receiving" : "Sending"}: ${editingImap}`;
  $("smtp-intro").innerHTML = receive ? RECEIVE_INTRO : SEND_INTRO;
  for (const id of ["smtp-to", "smtp-to-label", "smtp-to-tip"]) $(id).hidden = receive;
  $("smtp-steps").replaceChildren();
  const server = receive ? $("a-server").value.trim() : $("a-smtp-server").value.trim();
  $("smtp-summary").textContent = server
    ? "Uses the settings saved for this account: save any changes first."
    : `Type the ${receive ? "incoming" : "outgoing (SMTP)"} server your provider gave you and save, then try again.`;
  $("smtp-summary").classList.remove("bad");
  $("smtp-go").disabled = false;
  $("smtp-box").showModal();
  (receive ? $("smtp-go") : $("smtp-to")).focus();
}
$("a-smtp-trouble").addEventListener("click", () => openSmtpTrouble(false));
$("a-incoming-trouble").addEventListener("click", () => openSmtpTrouble(true));
$("smtp-close").addEventListener("click", () => { if (!smtpTrouble.running) $("smtp-box").close(); });
$("smtp-box").addEventListener("cancel", (e) => { if (smtpTrouble.running) e.preventDefault(); });
$("smtp-go").addEventListener("click", async () => {
  smtpTrouble.running = true;
  $("smtp-go").disabled = true;
  $("smtp-close").disabled = true;
  $("smtp-steps").replaceChildren();
  $("smtp-summary").classList.remove("bad");
  let n = 0;
  $("smtp-summary").textContent = "Trying step 1 (each port waits up to 10 seconds for an answer)…";
  const unlisten = await window.__TAURI__.event.listen("smtp-trouble", (e) => {
    const s = e.payload;
    n += 1;
    const li = el("li", s.ok ? "ok" : "bad");
    li.append(el("b", "", `${s.ok ? "✓" : "✗"} ${s.what}: `), document.createTextNode(s.said));
    $("smtp-steps").append(li);
    li.scrollIntoView({ block: "nearest" });
    $("smtp-summary").textContent = `Step ${n} done; trying the next…`;
  });
  try {
    const r = smtpTrouble.receive
      ? await invoke("incoming_troubleshoot", { address: smtpTrouble.address })
      : await invoke("smtp_troubleshoot", { address: smtpTrouble.address, to: $("smtp-to").value.trim() || null });
    $("smtp-summary").textContent = `${number.format(r.steps.length)} steps. ${r.summary}`;
    $("smtp-summary").classList.toggle("bad", !r.found);
    if (r.saved) (smtpTrouble.receive ? incomingSaved : smtpSaved)(r.found);
    $("smtp-close").focus();
  } catch (err) {
    $("smtp-summary").textContent = String(err);
    $("smtp-summary").classList.add("bad");
  } finally {
    unlisten();
    smtpTrouble.running = false;
    $("smtp-go").disabled = false;
    $("smtp-close").disabled = false;
  }
});
// The troubleshooter saved what works: the account's window shows it too, so a Save there keeps
// it rather than putting the old settings back.
function smtpSaved(f) {
  if (f.server) $("a-smtp-server").value = f.server;
  if (f.tls_level) $("a-smtp-tls-level").value = f.tls_level;
  $("a-smtp-security").value = f.security;
  $("a-smtp-port").value = f.port;
  $("a-smtp-auth").checked = !f.pop_first && !!f.user;
  $("a-smtp-username").value = f.user && f.user.toLowerCase() !== ($("a-username").value.trim() || $("a-address").value.trim()).toLowerCase() ? f.user : "";
  if (f.password === "incoming") $("a-smtp-password").value = "";
  accountKept.smtp_auth_method = f.method;
  accountKept.smtp_pop_first = f.pop_first;
  $("a-smtp-username").disabled = $("a-smtp-password").disabled = !$("a-smtp-auth").checked;
  showPorts();
  accountResult(`Sending settings saved for ${smtpTrouble.address}: port ${f.port}${f.pop_first ? ", signing in to the incoming server first (POP-before-SMTP)" : `, user name “${f.user}”`}.`);
  status(`Sending settings saved for ${smtpTrouble.address}; Eleonora sends this way from now on.`);
}
function incomingSaved(f) {
  $("a-server").value = f.server;
  $("a-tls-level").value = f.tls_level;
  $("a-security").value = f.security;
  $("a-port").value = f.port;
  $("a-username").value = f.user.toLowerCase() === $("a-address").value.trim().toLowerCase() ? "" : f.user;
  showPorts();
  accountResult(`Incoming settings saved for ${smtpTrouble.address}: ${f.server}, port ${f.port}, user name “${f.user}”. Checking mail now.`);
  status(`Incoming settings saved for ${smtpTrouble.address}; checking mail with them now.`);
}

$("a-save").addEventListener("click", async () => {
  await checkHost();
  if (addressHost === "microsoft") return;
  const config = accountConfig();
  const password = $("a-password").value;
  if (!config.address.includes("@")) return accountResult("Type the account's email address.", true);
  if (!config.server) return accountResult("Type the incoming mail server's name.", true);
  if (!editingImap && !password) return accountResult("Type the password (it stays on this computer).", true);
  const switched = editingImap && editingProtocol && config.protocol !== editingProtocol;
  if (switched) {
    const toPop = config.protocol === "pop3";
    const ok = await askYesNo(`Switch ${config.address} to ${toPop ? "POP3" : "IMAP"}?`,
      toPop
        ? "The mail already here stays where it is. From now on Eleonora downloads only the server's Inbox, into this account's Inbox, and changes you make (moves, read marks, deletes) stay on this computer. Changes still waiting for the IMAP server are dropped. Messages already here aren't kept twice."
        : "The mail already here stays where it is. From now on Eleonora downloads every folder on the server and makes your changes (moves, read marks, deletes) there too. Messages already here aren't kept twice.",
      `Switch to ${toPop ? "POP3" : "IMAP"}`);
    if (!ok) return;
  }
  try {
    await invoke("imap_save", { config, password: password || null, smtpPassword: $("a-smtp-password").value || null });
    $("account-box").close();
    await invoke("check_mail").catch(() => {});
    status(`${config.address} ${switched ? `switched to ${config.protocol === "pop3" ? "POP3" : "IMAP"}: its mail is on the way (Check Mail started).` : editingImap ? "changed." : "added: its mail is on the way (Check Mail started)."}`);
    await askLocalOnlyForNew();
    await loadAccounts();
    renderSidebar();
    if ($("prefs").open) openPrefs();
  } catch (err) {
    accountResult(String(err), true);
  }
});

$("a-cancel").addEventListener("click", () => $("account-box").close());
$("p-add-account").addEventListener("click", () => openAccount());
$("p-add-dav").addEventListener("click", () => addDav());

/** Settings ▸ Accounts: the contacts and calendars servers (CardDAV / CalDAV), each with Remove. */
async function renderDav() {
  const list = await invoke("dav_accounts").catch(() => []);
  const rows = list.map((c) => {
    const row = document.createElement("div");
    row.className = "p-find";
    const what = [c.contacts ? "contacts" : "", c.calendars ? "calendars" : ""].filter(Boolean).join(" and ") || "nothing found yet";
    const label = document.createElement("span");
    label.textContent = `${c.address}: ${what} (CardDAV / CalDAV${c.server ? ", " + c.server : ""})`;
    const remove = document.createElement("button");
    remove.textContent = "Remove…";
    remove.addEventListener("click", async () => {
      if (!(await askYesNo(`Remove ${c.address}'s contacts and calendars?`, "They leave Eleonora on this computer; the server keeps them, and adding the account again brings them back.", "Remove them"))) return;
      await invoke("dav_remove", { address: c.address }).catch((e) => tell("Couldn't remove them", String(e)));
      renderDav();
    });
    row.append(label, remove);
    return row;
  });
  $("p-dav").replaceChildren(...rows);
}

/** Adds an account's contacts and calendars (CardDAV / CalDAV): finds the server, then saves. */
async function addDav(address = "") {
  const form = document.createElement("div");
  form.className = "ask-form";
  const field = (label, type, value, hint) => {
    const l = document.createElement("label");
    l.textContent = label;
    const input = document.createElement("input");
    input.type = type;
    input.value = value;
    if (hint) input.placeholder = hint;
    l.append(input);
    form.append(l);
    return input;
  };
  const addressIn = field("Email address", "email", address, "you@example.com");
  const passwordIn = field("Password", "password", "", "an app password for iCloud and Fastmail; empty: your mail password");
  const serverIn = field("Server (if it can't be found)", "text", "", "e.g. https://dav.example.com");
  const userIn = field("User name (if not the address)", "text", "", "");
  const go = await ask({
    title: "Add contacts and calendars",
    text: "Eleonora finds the server from your address (iCloud, Fastmail, Yahoo, and servers that publish theirs) and brings in your address books and calendars. Changes you make in Eleonora go back to the server.",
    content: form,
    buttons: [{ label: "Cancel", value: false }, { label: "Find and add", value: true, primary: true }],
  });
  if (!go) return;
  const args = { address: addressIn.value.trim(), server: serverIn.value.trim(), user: userIn.value.trim(), password: passwordIn.value || null };
  status(`Looking for ${args.address}'s contacts and calendars…`);
  try {
    const found = await invoke("dav_save", args);
    const books = found.books.map((b) => b.name).join(", ") || "none";
    const calendars = found.calendar_list.map((c) => c.name).join(", ") || "none";
    await invoke("check_mail").catch(() => {});
    status(`${args.address}: contacts and calendars added.`);
    await tell("Contacts and calendars added", `Address books: ${books}.\n\nCalendars: ${calendars}.\n\nThey come in with the next check, in a moment.`);
    await askLocalOnlyForNew();
    renderDav();
  } catch (e) {
    status("");
    const again = await askYesNo("Couldn't add them", String(e), "Try again");
    if (again) addDav(args.address);
  }
}
// another Microsoft account beside the ones signed in (Microsoft lets you pick which in the browser)
$("p-add-microsoft").addEventListener("click", async () => {
  const button = $("p-add-microsoft");
  // which account: Microsoft's page goes to it (not to the one the browser is signed in to)
  const address = await askText("Add a Microsoft account", "The account's email address (Microsoft 365, Outlook.com or Hotmail):", "", "Sign in with Microsoft");
  if (!address || !address.includes("@")) return;
  button.disabled = true;
  status(`Finish signing in to ${address} in your browser (it waits up to 5 minutes)…`);
  try {
    const account = await invoke("microsoft_sign_in", { address: address.trim() });
    await showNewAccount(account);
    invoke("check_mail").catch(() => {});
  } catch (err) {
    showError("Adding the Microsoft account", err);
  }
  button.disabled = false;
});

// ------------------------------------------------------------------ web access: the firewall

function showFirewall(s) {
  const port = Number($("p-web-port").value) || 443;
  const open = s.allowed;
  // the Mac and Linux: Eleonora can't change their firewall (the Mac asks by itself): it explains
  $("p-firewall").hidden = !s.supported;
  if (!s.supported) {
    $("p-firewall-about").textContent = "Eleonora on the web (eleonora-web) answers phones and computers on this network.";
    $("p-firewall-remove").hidden = true;
    $("p-firewall-status").textContent = s.detail;
    return;
  }
  $("p-firewall-status").textContent = open
    ? `Allowed: port ${s.ports} (${s.detail}).${String(port) !== s.ports ? ` Click Allow again to move it to port ${port}.` : ""}`
    : "Not allowed yet: phones on this network can't reach Eleonora on the web.";
  $("p-firewall").textContent = open ? "Allow again" : "Allow phones on this network";
  $("p-firewall-remove").hidden = !open;
}

async function checkFirewall() {
  try {
    showFirewall(await invoke("firewall_status"));
  } catch (err) {
    $("p-firewall-status").textContent = `Couldn't read the firewall: ${err}`;
  }
}

async function setFirewall(allow) {
  const port = Number($("p-web-port").value) || 0;
  store.set("webPort", port);
  $("p-firewall").disabled = $("p-firewall-remove").disabled = true;
  $("p-firewall-status").textContent = "Waiting for Windows' permission prompt…";
  try {
    showFirewall(await invoke("firewall_set", { port, allow }));
  } catch (err) {
    $("p-firewall-status").textContent = String(err);
  } finally {
    $("p-firewall").disabled = $("p-firewall-remove").disabled = false;
  }
}

$("p-firewall").addEventListener("click", () => setFirewall(true));
$("p-firewall-remove").addEventListener("click", () => setFirewall(false));
$("p-web-port").addEventListener("change", checkFirewall);

$("p-shared-check").addEventListener("click", sharedCheckNow);
$("p-shared-find").addEventListener("input", renderShared);
$("p-ms-signin").addEventListener("click", microsoftSignIn);
$("prefs-open").addEventListener("click", openPrefs);
$("p-save").addEventListener("click", async () => { await labelsPending(); if (!(await keepSignaturesIfChanged())) return; savePrefs(); });
$("p-cancel").addEventListener("click", async () => { if (await signaturesMayClose()) $("prefs").close(); });
$("prefs").addEventListener("cancel", (e) => {
  if (!sigs.changed) return;
  e.preventDefault();
  signaturesMayClose().then((ok) => { if (ok) $("prefs").close(); });
});

// ------------------------------------------------------------------ new mail

const REFRESH_EVERY = 10_000; // ms
let refreshing = false;

/**
 * The accounts. `quick`: at once, each account's count taken from its folders' (a message in
 * two folders counts twice) and the total left unknown; the exact counts read every location
 * (seconds on a large library), so startup asks for them after the mail is on screen.
 */
/** An account just added: in the sidebar at once, under Accounts (opened), and said in the status bar. */
/** Changes on the server for one account (`row`: one of local_only_get's): mail, calendar (with
 * To Do), and contacts, each to the server or kept on this computer only. Only
 * the services the account has are offered (POP3 has no mail switch: nothing to write back).
 * `asking`: the question when an account is added (Cancel keeps everything going to the server,
 * and it isn't asked again). Resolves true when something changed. */
function editLocalOnly(row, asking) {
  const box = $("local-box");
  $("local-title").textContent = `Changes on the server: ${row.address}`;
  for (const s of ["mail", "calendar", "contacts"]) {
    $(`local-${s}-row`).hidden = !row.services.includes(s);
    $(`local-${s}`).checked = !!row.local[s];
  }
  $("local-cancel").textContent = asking ? "Keep everything in step with the server" : "Cancel";
  $("local-save").textContent = asking ? "Save these choices" : "Save";
  return new Promise((resolve) => {
    const done = async (save) => {
      box.close();
      const choice = { mail: $("local-mail").checked, calendar: $("local-calendar").checked, contacts: $("local-contacts").checked };
      for (const s of ["mail", "calendar", "contacts"]) if (!row.services.includes(s)) choice[s] = !!row.local[s];
      const changed = ["mail", "calendar", "contacts"].some((s) => choice[s] !== !!row.local[s]);
      if (!save && !asking) return resolve(false);
      const keep = save ? choice : row.local;
      try {
        const dropped = await invoke("local_only_set", { address: row.address, mail: !!keep.mail, calendar: !!keep.calendar, contacts: !!keep.contacts });
        if (save && changed) {
          const kept = row.services.filter((s) => keep[s]);
          status(`${row.address}: ${kept.length ? `${kept.join(", ")} kept on this computer only` : "every change goes to the server again"}${dropped ? ` (${number.format(dropped)} changes that were waiting for the server were dropped; they stay in Eleonora)` : ""}.`);
        }
        resolve(save && changed);
      } catch (err) {
        showError("Changes on the server", err);
        resolve(false);
      }
    };
    $("local-save").onclick = () => done(true);
    $("local-cancel").onclick = () => done(false);
    box.oncancel = (e) => { e.preventDefault(); done(false); };
    box.showModal();
    $(row.services.includes("mail") ? "local-mail" : row.services.includes("calendar") ? "local-calendar" : "local-contacts").focus();
  });
}

/** An account's aliases (`aliases`): an address and, if wanted, the name its mail is sent with,
 * one row each; Save keeps the list (checked in Eleonora: each one address, none another
 * account's). Resolves true when it was saved. */
async function editAliases(address) {
  const box = $("aliases-box");
  const list = $("aliases-list");
  let have = [];
  try {
    have = ((await invoke("aliases_get")).find((r) => r.account.toLowerCase() === address.toLowerCase()) || {}).aliases || [];
  } catch (err) {
    showError("Aliases", err);
    return false;
  }
  $("aliases-title").textContent = tx("Aliases: {address}", { address });
  const addRow = (alias) => {
    const row = el("div", "aliases-row");
    const where = el("input", "aliases-address");
    where.type = "email";
    where.placeholder = "alias@example.com";
    where.value = alias.address || "";
    where.setAttribute("aria-label", "Alias address");
    const name = el("input", "aliases-name");
    name.type = "text";
    name.placeholder = "Name (optional)";
    name.value = alias.name || "";
    name.setAttribute("aria-label", "Name its mail is sent with (empty: the account's)");
    const remove = el("button", "", "Remove");
    remove.type = "button";
    remove.addEventListener("click", () => { row.remove(); });
    row.append(where, name, remove);
    list.append(row);
    return where;
  };
  list.replaceChildren();
  for (const a of have) addRow(a);
  $("aliases-add").onclick = () => addRow({}).focus();
  return new Promise((resolve) => {
    const finish = (saved) => { box.close(); resolve(saved); };
    $("aliases-save").onclick = async () => {
      const aliases = [...list.querySelectorAll(".aliases-row")]
        .map((r) => ({ address: r.querySelector(".aliases-address").value.trim(), name: r.querySelector(".aliases-name").value.trim() }))
        .filter((a) => a.address);
      try {
        const kept = await invoke("aliases_set", { address, aliases });
        status(tx("{address}: {n} aliases.", { address, n: kept.length }));
        finish(true);
      } catch (err) {
        // (the dialog stays open, so the address can be put right)
        showError("Aliases", err);
      }
    };
    $("aliases-cancel").onclick = () => finish(false);
    box.oncancel = (e) => { e.preventDefault(); finish(false); };
    box.showModal();
    (list.querySelector(".aliases-address") || addRow({})).focus();
  });
}

/** Asks about each account added since the last time (once per account). The first time, the
 * accounts already here count as asked. */
async function askLocalOnlyForNew() {
  try {
    for (const row of await invoke("local_only_unasked")) await editLocalOnly(row, true);
  } catch (err) {
    console.warn("local-only", err);
  }
}

async function showNewAccount(address) {
  try {
    state.folders = await invoke("folders");
    await loadAccounts(true);
  } catch (err) {
    showError("Reading the accounts", err);
  }
  state.open.add("#accounts");
  renderSidebar();
  status(`Added ${address}: its mail is coming in.`);
  await askLocalOnlyForNew();
}

async function loadAccounts(quick = false) {
  const accounts = await invoke("accounts", { counts: !quick });
  // (Mailboxes mode with them: the sidebar draws one or the other; the Classic Eudora look offers
  // it once, when the accounts are first known)
  const first = !state.mailboxes;
  await loadMailboxesMode();
  if (first && !READER) setTimeout(offerMailboxesForClassic, 2000);
  if (quick) {
    for (const a of accounts.accounts) a.messages = state.folders.filter((f) => f.account_id === a.id).reduce((n, f) => n + f.messages, 0);
    accounts.total = accounts.accounts.reduce((n, a) => n + a.messages, 0);
    accounts.estimated = true;
  }
  state.accounts = accounts;
}

/** Shows how the mailbox download is doing (toolbar badge). A running download writes its
 * status every 2 s: one that hasn't for a minute isn't running any more. */
/** The pass's count of new messages, and when it last rose (the badge says Downloading then). */
let dlNew = null;
async function showDownload() {
  let s = null;
  try { s = await invoke("download_status"); } catch { return; }
  const box = $("download");
  if (!s || (s.state === "done" && s.age > 24 * 3600)) { box.hidden = true; showStatusWork(); return; }
  const active = s.state === "running" || s.state === "waiting" || s.state === "watching" || s.state === "paused" || s.state === "disk-full";
  const percent = s.total ? ` (${Math.floor((s.done / s.total) * 100)}%)` : "";
  const progress = `${number.format(s.done)} of ${number.format(s.total)}${percent}`;
  let kind, text;
  if (s.state === "watching" && s.age > 60 && s.alive) {
    // between checks, busy keeping the library up (Views, header search): still up to date
    kind = "done";
    text = s.line;
  } else if (s.state === "disk-full" && s.age <= 60) {
    // (the disk nearly full: nothing is fetched that couldn't be written; goes on by itself)
    kind = "problem";
    text = s.line.split(" · ")[0];
  } else if (active && s.age > 60 && s.alive) {
    // running, but a long step keeps it from saying so (it holds the library's lock); a check
    // with nothing coming in stays quiet (the counts only for a big download: a check's are
    // every folder's whole count passed over)
    const big = s.total && s.new >= 1000;
    kind = big ? "running" : "done";
    const mins = Math.round(s.age / 60);
    text = big ? `Still working at ${progress}: a long step (${mins} min so far)` : `${s.line || "Checking for new mail"} (${mins} min so far)`;
  } else if (active && s.age > 60) {
    kind = "problem";
    text = `The download stopped at ${progress}; Eleonora starts it again by itself in a moment, and it carries on from there.`;
  } else if (s.state === "waiting") {
    const mins = Math.max(1, Math.round((s.offline_secs || 0) / 60));
    kind = "waiting";
    text = `No connection for ${mins} min: waiting, continues by itself`;
  } else if (s.state === "paused") {
    kind = "paused";
    text = s.line.startsWith("Paused ·") ? `Paused at ${progress}` : `Old mail paused at ${progress}: new mail still comes in`;
  } else if (s.state === "watching") {
    kind = "done";
    text = s.line; // "Up to date. Next check at 10:42 PM"
  } else if (s.state === "running") {
    // "Downloading" only while mail is coming in; a pass that only checks
    // what's there says so: "… is up to date · checking folder 86 of 224"
    const now = Date.now();
    if (!dlNew || s.new < dlNew.count) dlNew = { count: s.new, at: 0 };
    else if (s.new > dlNew.count) dlNew = { count: s.new, at: now };
    const arriving = now - dlNew.at < 90_000;
    kind = arriving ? "running" : "done";
    const where = s.line.match(/folder ([\d,]+) of ([\d,]+)/);
    // (a step before the download proper says what it is: "Converting again archive item …")
    text = !s.total ? s.line
      : arriving ? `Downloading ${s.account}: ${number.format(s.new)} new so far`
      : `${s.account} is up to date · checking ${where ? `folder ${where[1]} of ${where[2]}` : "for changes"}`;
  } else if (s.state === "done") {
    kind = "done";
    text = s.line;
  } else {
    kind = "problem";
    text = s.line;
  }
  const changed = box.dataset.kind !== kind;
  box.className = kind;
  box.dataset.kind = kind;
  box.hidden = false;
  // quiet while there's nothing to say: between checks, and a check that finds no new mail, show
  // only the green dot; the details are its tooltip and Activity's. Words only while mail
  // arrives, or when something needs a look.
  box.querySelector(".dl-text").textContent = kind === "done" ? "" : text;
  box.setAttribute("aria-label", text);
  box.title = `${text}\n${s.line}\n${number.format(s.new)} new, ${number.format(s.already)} already here as other copies` +
    (s.outages ? `\nConnection lost and recovered ${s.outages} time${s.outages > 1 ? "s" : ""} so far` : "") +
    (s.offline_reason ? `\nWhy: ${s.offline_reason}` : "");
  // an alert line when it changes (lost, back, finished, stopped)
  if (changed && box.dataset.seen) {
    const wasWaiting = box.dataset.was === "waiting";
    const say = {
      waiting: "Connection lost: the download is waiting and will continue by itself.",
      running: wasWaiting ? "Connection back: the download continues." : null, // (mail arriving: the badge says so)
      done: s.state === "running" ? (wasWaiting ? "Connection back: the download continues." : null) : s.line,
      problem: text,
    };
    if (say[kind]) status(say[kind]);
  }
  box.dataset.was = kind;
  box.dataset.seen = "1";
  showStatusWork();
}

/** Catches up with mail a download or import has added: counts, new folders and accounts,
 * the open list's rows and the search index. The list only moves when it really changed. */
/** A rule's Play Sound: its own sound file, else the new-mail sound. */
async function playRuleSound(file) {
  if (!file) { playNewMailSound(true); return; }
  try {
    const bytes = await invoke("sound_file", { path: file });
    const url = URL.createObjectURL(new Blob([new Uint8Array(bytes)]));
    const audio = new Audio(url);
    audio.addEventListener("ended", () => URL.revokeObjectURL(url));
    await audio.play();
  } catch (err) { showError("Playing a rule's sound", err); }
}

/** The rules' notices (their "notify" action): shown in the status bar, and listed on a click. */
async function showNotices() {
  let found;
  try { found = await invoke("notices"); } catch { return; }
  if (!found.length) return;
  // rules' Speak and Play Sound (classic Eudora's): said and played here, in order
  for (const n of found) {
    if (n.speak) speak(n.speak, false);
    if (n.sound !== undefined) playRuleSound(n.sound);
  }
  found = found.filter((n) => n.speak === undefined && n.sound === undefined);
  if (!found.length) return;
  state.notices = [...found, ...(state.notices || [])].slice(0, 50);
  const last = found[found.length - 1];
  status(found.length === 1 ? `Rule “${last.rule}”: ${last.from} · ${last.subject}` : `${found.length} messages matched rules that notify you (latest: ${last.subject}).`);
}

/** After new mail: the Views' counts, their senders' and the accounts' exact totals counted
 *  again in the background, at most every 5 minutes (the open list's own total at each check), the old numbers shown meanwhile (never
 *  "Counting…"); each number changes when its count is in. */
let lastRecount = 0;
let recounting = false;
async function recountLazily(withAccounts = true) {
  if (recounting || Date.now() - lastRecount < 300_000) return;
  recounting = true;
  lastRecount = Date.now();
  try {
    // only the numbers on screen;
    // the others are counted when their section is opened
    const shown = (prefix) => !!document.querySelector(`#folders [data-key^="${CSS.escape(prefix)}"]`);
    for (const scope of [...state.viewCounts.keys()]) {
      if (!shown(`view:${scope}:`)) continue; // (its old numbers kept: shown at once when opened)
      try { state.viewCounts.set(scope, await invoke("views_list", { accounts: scope === "combined" ? null : [scope] })); } catch { /* the old ones stay */ }
    }
    for (const key of [...state.viewGroups.keys()]) {
      if (!shown(`${key}:`)) continue;
      const [, scope, view] = key.split(":");
      try { state.viewGroups.set(key, await invoke("view_groups", { view, accounts: scope === "combined" ? null : [Number(scope)] })); } catch { /* the old ones stay */ }
    }
    if (withAccounts && (state.open.has("#accounts") || state.list?.kind === "all")) try { await loadAccounts(); } catch { /* the old totals stay */ }
    renderSidebar();
  } finally {
    recounting = false;
  }
}

// An account that can't be checked is never left quietly. The download records each account's
// check (core/account_health.rs); each failed check is said here in a window of its own, all the
// accounts failing in one, unless the user chose Ignore Until It Works for it (taken off by the
// download once the account works again). Offline (Work Offline, or every account out of reach) is
// only a line in the status bar.
const healthSaid = new Map(); // address → the failed check (its time) already said
let healthAsking = false;
let healthOfflineSaid = false;
let indexTroubleSaid = 0; // the search index's failure (its start) already said
state.health ={ accounts: {}, ignored: [], offline: false };

/** Whether the computer looks offline: Work Offline, or every account's last check couldn't reach
 *  its server. */
function healthOffline(h) {
  const all = Object.values(h.accounts || {});
  return h.offline || (all.length > 0 && all.every((x) => !x.ok && x.kind === "network"));
}

/** An account's last check, when it failed (not while offline); else null. */
function accountFailing(address) {
  const h = state.health;
  const x = address && h.accounts?.[address.toLowerCase()];
  return x && !x.ok && !healthOffline(h) ? x : null;
}

async function checkAccountHealth() {
  if (READER || healthAsking) return;
  let h;
  try { h = await invoke("account_health"); } catch { return; }
  const shape = (v) => JSON.stringify(Object.entries(v.accounts || {}).map(([a, x]) => [a, x.ok, x.since]));
  const changed = shape(h) !== shape(state.health) || h.offline !== state.health.offline;
  state.health = h;
  if (changed) renderSidebar();
  if (healthOffline(h)) {
    if (!healthOfflineSaid) {
      status(h.offline ? "Mail can't be checked while you're working offline (File ▸ Work Offline)." : "Mail can't be checked while this computer is offline. Eleonora checks again by itself once it's back.");
      healthOfflineSaid = true;
    }
    return;
  }
  if (healthOfflineSaid) {
    healthOfflineSaid = false;
    status("Back online: checking mail again.");
  }
  // the search index can't save (core/library.rs save_index): the mail still downloads, so this
  // is said once in the status bar, not as an account that can't be checked
  const ix = h.index;
  if (ix && !ix.ok && indexTroubleSaid !== ix.since) {
    indexTroubleSaid = ix.since;
    const since = whenText(ix.since * 1000, { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
    status(tx("Search can't save new messages to its index since {since} ({error}). Your mail still downloads; new messages become searchable once it can, and Eleonora keeps trying by itself.", { since, error: ix.error }));
  } else if (ix?.ok && indexTroubleSaid) {
    indexTroubleSaid = 0;
    status(tx("The search index is saving again: new messages are searchable."));
  }
  const ignored = new Set((h.ignored || []).map((a) => a.toLowerCase()));
  for (const [address, x] of Object.entries(h.accounts || {})) {
    if (x.ok) healthSaid.delete(address);
  }
  const fresh = Object.entries(h.accounts || {}).filter(([address, x]) => !x.ok && !ignored.has(address) && healthSaid.get(address) !== x.at);
  if (!fresh.length) return;
  healthAsking = true;
  try {
    for (const [address, x] of fresh) healthSaid.set(address, x.at);
    const why = (x) => x.kind === "sign-in"
      ? `it couldn't sign in. The server says: ${x.error}`
      : x.kind === "network" ? `its server couldn't be reached (${x.error}). Your connection works, so the server may be down or its name or port wrong.` : x.error;
    const since = (x) => whenText(x.since * 1000, { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
    const one = fresh.length === 1;
    const text = fresh.map(([address, x]) => `${address} can't be checked for new mail, since ${since(x)}: ${why(x)}`).join("\n\n")
      + `\n\n${one ? "Its" : "Their"} mail already here stays, but nothing new arrives${fresh.some(([, x]) => x.kind === "sign-in") ? " and nothing can be sent from it" : ""} until this is fixed. Eleonora tries again at every check and tells you each time, unless you choose Ignore Until It Works.`;
    const answer = await ask({
      title: one ? `Can't check ${fresh[0][0]}` : `${fresh.length} accounts can't be checked`,
      text,
      buttons: [
        { label: "Ignore Until It Works", value: "ignore" },
        { label: "OK", value: "ok" },
        { label: one ? "Fix It" : "Fix the First", value: "fix", primary: true },
      ],
    });
    if (answer === "ignore") {
      for (const [address] of fresh) {
        try { await invoke("account_health_ignore", { address, on: true }); } catch { /* (said again next check) */ }
      }
      status(`Ignoring ${one ? fresh[0][0] : `${fresh.length} accounts`} until ${one ? "it works" : "each works"} again; Eleonora tells you if it stops working after that.`);
    } else if (answer === "fix") {
      fixAccount(fresh[0][0], fresh[0][1]);
    }
  } finally {
    healthAsking = false;
  }
}

/** Fix It: sign in again (Microsoft, Google), else the account's settings with Troubleshoot
 *  Receiving beside them. */
async function fixAccount(address, x) {
  const a = (state.accounts?.accounts || []).find((acc) => (acc.address || "").toLowerCase() === address);
  const kind = a?.kind || "";
  if (kind === "graph" || kind === "gmail") {
    status(`Signing in ${address}: finish in your browser (it waits up to 5 minutes)…`);
    try {
      await invoke(kind === "gmail" ? "google_sign_in" : "microsoft_sign_in", { address });
      status(`Signed in: ${address}. Checking its mail now.`);
      invoke("check_mail").catch(() => {});
    } catch (err) { tell("Not signed in", `${address}: ${err}`); }
    return;
  }
  if (kind === "imap" || kind === "pop3") {
    await openAccount(address);
    status(x?.kind === "sign-in" ? "Type the password again, or choose Troubleshoot Receiving to try the usual settings." : "Check the server and port, or choose Troubleshoot Receiving to try the usual settings.");
    return;
  }
  openPrefs("accounts");
}

let startFoldersRead = false; // the start has read the folders (refresh may then find the first ones)
async function refresh(force = false) {
  if (!force) { showDownload(); showNotices(); checkAccountHealth(); }
  // (an empty library too, once the start has read it: mail imported into a new library had
  // shown no mailboxes until Eleonora was started again)
  if ((refreshing && !force) || (!state.folders.length && !startFoldersRead)) return;
  refreshing = true;
  try {
    const folders = await invoke("folders", { refresh: true });
    const before = new Map(state.folders.map((f) => [f.id, f.messages]));
    const added = folders.reduce((n, f) => n + Math.max(0, f.messages - (before.get(f.id) || 0)), 0);
    if (!force && folders.length === state.folders.length && !added && folders.every((f) => before.get(f.id) === f.messages)) {
      // a View fills as the background sorts mail into it, after the mail itself came in
      // its own count, each time
      const list = state.list;
      if (list?.kind === "view" && !list.cached) {
        const total = await listTotal(list);
        if (state.list === list && total !== list.total) replaceRows(list, total);
      }
      return;
    }
    state.folders = folders;
    // the folders' new counts at once; the Views' and accounts' totals lazily
    renderSidebar();
    sendMenuMailboxes();
    recountLazily();
    const list = state.list;
    if (!force && list && list.kind !== "search") {
      const total = list.kind === "folder" ? await folderTotal(list.folders, folders) : await listTotal(list);
      if (total !== list.total) replaceRows(list, total);
    }
    if (added) status(undefined, `${number.format(added)} new in the last ${REFRESH_EVERY / 1000} s (updated ${timeFormat.format(new Date())})`);
    // new mail in an Inbox of the user's own (not a shared mailbox's, not an imported archive's):
    // the new-mail sound, and the news said to a screen reader
    const own = new Set((state.accounts?.accounts || []).filter((a) => ["graph", "gmail", "imap", "pop3"].includes(a.kind)).map((a) => a.id));
    const inbox = folders.reduce((n, f) => n + (f.path.toLowerCase() === "inbox" && own.has(f.account_id) ? Math.max(0, f.messages - (before.get(f.id) ?? f.messages)) : 0), 0);
    if (inbox) {
      playNewMailSound();
      announce(`${number.format(inbox)} new ${inbox === 1 ? "message" : "messages"}.`);
    }
    // the tray icon shows new mail until the window is looked at again
    if (added && !document.hasFocus()) invoke("tray_set", { newMail: true }).catch(() => {});
    // new mail: the lists kept ready are read again soon, so a click shows it
    if (added) setTimeout(warmLists, 5000);
  } catch (err) {
    console.warn("refresh", err); // tried again in a moment
  } finally {
    refreshing = false;
  }
}

// ------------------------------------------------------------------ splitters

// pane sizes: the list's share is kept apart for a reading pane below it and one beside it
const sizes = Object.assign({ folders: 260, list: 0.42, listBeside: 0.4 }, store.get("sizes", {}));

function applySizes() {
  const beside = skin().reading === "right";
  document.documentElement.style.setProperty("--folders-width", `${sizes.folders}px`);
  document.documentElement.style.setProperty("--list-share", beside ? sizes.listBeside : sizes.list);
}

function setupSplitters() {
  applySizes();
  for (const bar of document.querySelectorAll(".splitter")) {
    bar.addEventListener("mousedown", (down) => {
      down.preventDefault();
      const right = $("right").getBoundingClientRect();
      document.body.classList.add("dragging"); // (the message's frame mustn't take the mouse meanwhile)
      const move = (e) => {
        if (bar.dataset.split === "folders") sizes.folders = Math.min(600, Math.max(140, e.clientX));
        else if (skin().reading === "right") sizes.listBeside = Math.min(0.7, Math.max(0.18, (e.clientX - right.left) / right.width));
        else sizes.list = Math.min(0.85, Math.max(0.12, (e.clientY - right.top) / right.height));
        applySizes();
        renderList();
      };
      const up = () => {
        document.removeEventListener("mousemove", move);
        document.removeEventListener("mouseup", up);
        store.set("sizes", sizes);
        document.body.classList.remove("dragging");
      };
      document.addEventListener("mousemove", move);
      document.addEventListener("mouseup", up);
    });
    // by keyboard too (WCAG 2.5.7: nothing only by dragging): Tab reaches it, the arrows move it
    // (Shift: farther), Home / End to its limits; said as a separator with its place in percent
    bar.tabIndex = 0;
    bar.setAttribute("role", "separator");
    const folders = bar.dataset.split === "folders";
    bar.setAttribute("aria-label", folders ? "Width of the Mailboxes pane" : "Size of the message list");
    const say = () => {
      const beside = skin().reading === "right";
      const value = folders ? Math.round(((sizes.folders - 140) / 460) * 100) : Math.round((beside ? sizes.listBeside : sizes.list) * 100);
      bar.setAttribute("aria-orientation", folders || skin().reading === "right" ? "vertical" : "horizontal");
      bar.setAttribute("aria-valuemin", "0");
      bar.setAttribute("aria-valuemax", "100");
      bar.setAttribute("aria-valuenow", String(value));
    };
    say();
    bar.addEventListener("keydown", (e) => {
      const beside = skin().reading === "right";
      const sideways = folders || beside;
      const step = e.shiftKey ? 5 : 1;
      const dir = { ArrowRight: sideways ? 1 : 0, ArrowLeft: sideways ? -1 : 0, ArrowDown: sideways ? 0 : 1, ArrowUp: sideways ? 0 : -1 }[e.key];
      if (folders) {
        if (dir) sizes.folders = Math.min(600, Math.max(140, sizes.folders + dir * step * 10));
        else if (e.key === "Home") sizes.folders = 140;
        else if (e.key === "End") sizes.folders = 600;
        else return;
      } else {
        const key = beside ? "listBeside" : "list";
        const [lo, hi] = beside ? [0.18, 0.7] : [0.12, 0.85];
        if (dir) sizes[key] = Math.min(hi, Math.max(lo, sizes[key] + dir * step * 0.02));
        else if (e.key === "Home") sizes[key] = lo;
        else if (e.key === "End") sizes[key] = hi;
        else return;
      }
      e.preventDefault();
      applySizes();
      renderList();
      store.set("sizes", sizes);
      say();
    });
  }
}

/** The bar between the contact list and the contact: dragged with the mouse, or the arrow keys once it has
 *  the keyboard (Shift: farther; Home / End: narrowest / widest); double-click goes back to the
 *  usual width. The list's width is kept with the other pane sizes (`sizes.abList`, pixels). */
function setupContactSplitter() {
  const bar = $("ab-split");
  if (!bar) return;
  const layout = bar.parentElement;
  const limits = () => {
    const width = layout.getBoundingClientRect().width;
    return [180, Math.max(180, width - 24 - 320)]; // (the contact keeps at least 320 px)
  };
  const apply = () => {
    // (a narrower window later: the contact still keeps at least 320 px)
    if (sizes.abList) layout.style.setProperty("--ab-list-width", `min(${Math.round(sizes.abList)}px, max(180px, 100% - 344px))`);
    else layout.style.removeProperty("--ab-list-width");
    const [lo, hi] = limits();
    const now = sizes.abList || $("ab-list").getBoundingClientRect().width || lo;
    bar.setAttribute("aria-valuenow", String(Math.round(((Math.min(hi, Math.max(lo, now)) - lo) / Math.max(1, hi - lo)) * 100)));
  };
  bar.tabIndex = 0;
  bar.setAttribute("role", "separator");
  bar.setAttribute("aria-orientation", "vertical");
  bar.setAttribute("aria-label", "Width of the contact list");
  bar.setAttribute("aria-valuemin", "0");
  bar.setAttribute("aria-valuemax", "100");
  bar.addEventListener("mousedown", (down) => {
    down.preventDefault();
    const left = $("ab-list").getBoundingClientRect().left;
    document.body.classList.add("dragging");
    const move = (e) => {
      const [lo, hi] = limits();
      sizes.abList = Math.min(hi, Math.max(lo, e.clientX - left - 6));
      apply();
    };
    const up = () => {
      document.removeEventListener("mousemove", move);
      document.removeEventListener("mouseup", up);
      document.body.classList.remove("dragging");
      store.set("sizes", sizes);
    };
    document.addEventListener("mousemove", move);
    document.addEventListener("mouseup", up);
  });
  bar.addEventListener("dblclick", () => {
    delete sizes.abList;
    store.set("sizes", sizes);
    apply();
    status("The contact list is back to its usual width.");
  });
  bar.addEventListener("keydown", (e) => {
    const [lo, hi] = limits();
    const now = sizes.abList || $("ab-list").getBoundingClientRect().width;
    const step = e.shiftKey ? 60 : 15;
    if (e.key === "ArrowLeft") sizes.abList = Math.max(lo, now - step);
    else if (e.key === "ArrowRight") sizes.abList = Math.min(hi, now + step);
    else if (e.key === "Home") sizes.abList = lo;
    else if (e.key === "End") sizes.abList = hi;
    else return;
    e.preventDefault();
    apply();
    store.set("sizes", sizes);
  });
  apply();
}

// ------------------------------------------------------------------ actions: write, transfer, delete

/** The selected message's row (and the folder it's in here: the open folder, else its first). */
function selectedRow() {
  // a message window: its one message (moves and deletes are done from the main window)
  if (READER) return state.messageId != null ? { row: { id: state.messageId }, from: null } : null;
  const list = state.list;
  const row = list?.rows.get(state.selected);
  if (!row) return null;
  const from = list.kind === "folder" ? list.folders[0] : row.labels?.[0]?.[0];
  return { row, from };
}

function needMessage() {
  const s = selectedRow();
  if (!s) status("Choose a message first.");
  return s;
}

/** Shift or Ctrl held while clicking Reply or Reply to All (a toolbar button, a menu item, or
 *  the message's own button): that reply quotes the other way than Settings ▸ Writing ▸ Replies and quoting says.
 *  Noted on the way down to the button, used once by `compose`. */
let swapQuoting = false;
/** Shift or Ctrl held while clicking Send Again: the message starts with no one on it, to send
 *  it to other people as a new message. */
let blankAgain = false;
document.addEventListener("click", (e) => {
  swapQuoting = !!(e.shiftKey || e.ctrlKey || e.metaKey) && !!e.target.closest?.('[data-act="reply"], [data-act="reply-all"]');
  blankAgain = !!(e.shiftKey || e.ctrlKey || e.metaKey) && !!e.target.closest?.('[data-act="send-again"]');
}, true);

$("m-draft-continue").addEventListener("click", () => compose("continue"));

async function compose(mode) {
  const quoting = swapQuoting && (mode === "reply" || mode === "replyAll") ? "swap" : null;
  swapQuoting = false;
  if (mode === "again" && blankAgain) mode = "againNew";
  blankAgain = false;
  if (mode === "forward" && selectionCount() > 1) {
    const items = await selectedItems();
    if (items.length > 100 && !(await askYesNo("Forward many messages", `Forward ${number.format(items.length)} messages, each attached to one new message?`, "Forward them"))) return;
    openComposer("forwardMany", null, items.map((i) => i.id));
    return;
  }
  const s = mode === "new" ? null : needMessage();
  if (mode !== "new" && !s) return;
  if (selectionCount() > 1) status("Replying to the message shown (several are selected).");
  // text selected in the message: the reply quotes only it, as classic Eudora did
  if ((mode === "reply" || mode === "replyAll") && s && current?.id === s.row.id) {
    const excerpt = messageExcerpt();
    if (excerpt) await invoke("reply_excerpt", { id: s.row.id, text: excerpt.text, html: excerpt.html }).catch(() => {});
  }
  openComposer(mode, s ? s.row.id : null, null, quoting);
}

/** A picture of the message on the clipboard as a picture (PNG, which Windows also offers to
 *  programs as a bitmap). */
async function copyPicture(img) {
  try {
    // drawn from the picture on screen (the window may not fetch a data: address: Copy did nothing)
    const canvas = document.createElement("canvas");
    [canvas.width, canvas.height] = [img.naturalWidth, img.naturalHeight];
    if (!canvas.width || !canvas.height) throw new Error(tx("The picture hasn't loaded."));
    canvas.getContext("2d").drawImage(img, 0, 0);
    // (handed to the clipboard as a promise, so the click still counts as the user's)
    const png = new Promise((done, fail) => canvas.toBlob((b) => (b ? done(b) : fail(new Error(tx("The picture couldn't be copied.")))), "image/png"));
    await navigator.clipboard.write([new ClipboardItem({ "image/png": png })]);
    status(tx("The picture is on the clipboard."));
  } catch (err) {
    showError(tx("Copying the picture"), err);
  }
}

/** Save Picture As…: the picture into a folder chosen with the system's dialog. */
async function savePicture(img) {
  let src = img.src || "";
  if (!src.startsWith("data:")) {
    // (a picture from the web, shown with Show Pictures: drawn again as a PNG)
    try {
      const canvas = document.createElement("canvas");
      [canvas.width, canvas.height] = [img.naturalWidth, img.naturalHeight];
      canvas.getContext("2d").drawImage(img, 0, 0);
      src = canvas.toDataURL("image/png");
    } catch (err) { showError(tx("Saving the picture"), err); return; }
  }
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "folder", title: tx("Save the picture into…"), kind: null }); } catch (err) { showError("Choosing a folder", err); return; }
  if (!chosen?.length) return;
  const name = (img.getAttribute("alt") || "").trim() || "picture";
  try {
    const path = await invoke("picture_save", { dir: chosen[0], name, data: src });
    status(tx("Saved the picture to {path}.").replace("{path}", path));
  } catch (err) { showError(tx("Saving the picture"), err); }
}

/** What's selected in the message shown (its words and, from an HTML message, its HTML with the
 *  email's own colors, not dark mode's), or null when nothing is. */
function messageExcerpt() {
  const body = $("m-body");
  if (!body || (state.view !== "message" && state.view !== "text")) return null;
  let doc = null;
  let sel = null;
  try {
    const d = body.querySelector("iframe")?.contentDocument;
    const fs = d?.getSelection();
    if (fs && !fs.isCollapsed && fs.toString().trim()) [doc, sel] = [d, fs];
  } catch { /* (its own document) */ }
  if (!sel) {
    const own = window.getSelection();
    if (!own || own.isCollapsed || !own.rangeCount || !body.contains(own.getRangeAt(0).commonAncestorContainer)) return null;
    [doc, sel] = [document, own];
  }
  const text = sel.toString();
  if (!text.trim()) return null;
  if (doc === document) return { text, html: null };
  const box = doc.createElement("div");
  for (let i = 0; i < sel.rangeCount; i++) box.append(sel.getRangeAt(i).cloneContents());
  for (const e of box.querySelectorAll("[data-el-style]")) {
    const was = e.getAttribute("data-el-style");
    if (was) e.setAttribute("style", was); else e.removeAttribute("style");
    e.removeAttribute("data-el-style");
  }
  for (const e of box.querySelectorAll("[data-el-bgcolor]")) {
    e.setAttribute("bgcolor", e.getAttribute("data-el-bgcolor"));
    e.removeAttribute("data-el-bgcolor");
  }
  return { text, html: box.innerHTML };
}

// ------------------------------------------------------------------ where a message is written

/** Each look writes messages the way its program does: Eleonora in a window inside the main
 * window, Gmail in a box docked at the bottom right, the new Outlook in the reading pane,
 * Yahoo in a tab over the mail; Thunderbird and classic Outlook in a window of its own. Every
 * one can be popped out into a window of its own. */
const COMPOSE_PLACE = {
  eudora: "inner",
  thunderbird: "window",
  "lookout-classic": "window",
  "lookout-new": "pane",
  gmail: "dock",
  yahoo: "tab",
  // (Apple Mail writes in a window of its own)
  "mac-mail": "window",
};

/** Where a message is written: the look's place; in Gmail-style a reply or forward is written
 *  in the message's place at full width, as Gmail does, and only a new message in the corner
 *  box. */
function composePlace(mode) {
  const place = COMPOSE_PLACE[state.skin] || "inner";
  return place === "dock" && mode !== "new" ? "pane" : place;
}

const composers = new Map(); // frame id → { box, frame, place }
let composeCount = 0;
let innerZ = 10;

window.mainStatus = (text) => status(text);

window.composeTitle = (id, title) => {
  const c = composers.get(id);
  if (c) c.box.querySelector(".cw-title").textContent = title;
};

window.closeCompose = (id) => {
  const c = composers.get(id);
  if (!c) return;
  c.box.remove();
  composers.delete(id);
  if (c.place === "pane") document.body.classList.remove("composing-pane");
  if (c.place === "tab") document.body.classList.remove("composing-tab");
};

function composeFrame(id, mode, messageId, ids, quoting) {
  const frame = document.createElement("iframe");
  frame.className = "cw-frame";
  frame.dataset.compose = id;
  frame.title = "Writing a message";
  frame.src = `compose.html?mode=${mode}&id=${messageId ?? ""}&ids=${(ids || []).join(",")}&frame=${id}${quoting ? `&quoting=${quoting}` : ""}`;
  return frame;
}

/** The title bar of a message inside the main window: its buttons depend on where it is. */
function composeHeader(id, place) {
  const head = el("div", "cw-head");
  head.append(el("span", "cw-title", "New Message"));
  const button = (text, title, act) => {
    const b = el("button", "cw-btn", text);
    b.title = title;
    b.addEventListener("click", (e) => { e.stopPropagation(); act(); });
    head.append(b);
  };
  const c = () => composers.get(id);
  if (place === "inner" || place === "dock") button("–", "Minimize", () => c().box.classList.toggle("min"));
  if (place === "inner") button("□", "Maximize", () => c().box.classList.toggle("max"));
  button("⇱", "Pop out: in a window of its own", () => c().frame.contentWindow.composeAction?.("pop-out"));
  button("×", "Close", () => c().frame.contentWindow.composeAction?.("close"));
  return head;
}

async function openComposer(mode, messageId, ids = null, quoting = null) {
  // from a message window: written where the main window writes (inside it), or in a window of
  // its own when this one stands alone
  if (READER) {
    if (READER_FRAME && window.parent.openComposer) { window.parent.openComposer(mode, messageId, ids, quoting); return; }
    try { await invoke("open_compose", { mode, id: messageId, ids, quoting }); } catch (err) { showError("Opening a message window", err); }
    return;
  }
  const place = composePlace(mode);
  const single = place === "pane" || place === "tab";
  const busy = single && [...composers.values()].some((c) => c.place === place);
  if (place === "window" || busy) {
    try { await invoke("open_compose", { mode, id: messageId, ids, quoting }); } catch (err) { showError("Opening a message window", err); }
    return;
  }
  const id = `c${++composeCount}`;
  const box = el("div", `cw cw-${place}`);
  const frame = composeFrame(id, mode, messageId, ids, quoting);
  box.append(composeHeader(id, place), frame);
  composers.set(id, { box, frame, place });
  if (place === "inner") {
    // cascade, like classic Eudora's windows
    const n = [...composers.values()].filter((c) => c.place === "inner").length - 1;
    box.style.left = `${40 + (n % 8) * 28}px`;
    box.style.top = `${30 + (n % 8) * 28}px`;
    box.style.zIndex = ++innerZ;
    // (Classic Eudora opened its windows maximized: 7.1's "Zoom windows when opening")
    // and over the same place as a message being read: the whole window, or beside the
    // Mailboxes pane when that's the messages' view
    if (windowTabs()) {
      box.classList.add("max");
      box.classList.toggle("beside", innerView() === "beside");
    }
    box.addEventListener("mousedown", () => { box.style.zIndex = ++innerZ; });
    dragByHead(box);
    innerHome().append(box);
  } else if (place === "dock") {
    $("dock").append(box);
  } else if (place === "pane") {
    document.body.classList.add("composing-pane");
    // (a look that shows the message in place of the list: the pane shows for the writing too)
    if (skin().reading === "replace") document.body.classList.add("showing-message");
    $("message-pane").append(box);
  } else {
    document.body.classList.add("composing-tab");
    $("right").append(box);
  }
  frame.addEventListener("load", () => frame.contentWindow?.focus());
}

function dragByHead(box) {
  const head = box.querySelector(".cw-head");
  head.addEventListener("mousedown", (down) => {
    if (down.target.closest("button") || box.classList.contains("max")) return;
    down.preventDefault();
    const start = { x: down.clientX, y: down.clientY, left: box.offsetLeft, top: box.offsetTop };
    // the message's frame mustn't swallow the mouse while dragging
    const cover = el("div", "cw-cover");
    document.body.append(cover);
    const move = (e) => {
      box.style.left = `${Math.max(0, start.left + e.clientX - start.x)}px`;
      box.style.top = `${Math.max(0, start.top + e.clientY - start.y)}px`;
    };
    const up = () => { cover.remove(); document.removeEventListener("mousemove", move); document.removeEventListener("mouseup", up); };
    document.addEventListener("mousemove", move);
    document.addEventListener("mouseup", up);
  });
}

// ------------------------------------------------------------------ a message on its own

/** Fewer headers (subject, From and Date) or all of them: one choice for every message, kept
 *  until changed. Message windows follow it too (the same storage). */
function applyCompactHeaders() {
  const compact = store.get("compactHeaders", false) === true;
  document.body.classList.toggle("compact-headers", compact);
  const b = $("m-hdr");
  b.title = compact ? "Show all the headers (kept for every message)" : "Show fewer headers (kept for every message)";
  b.replaceChildren(icon(compact ? "chevron-down" : "chevron-up"));
}
$("m-hdr").addEventListener("click", () => {
  const compact = !(store.get("compactHeaders", false) === true);
  store.set("compactHeaders", compact);
  applyCompactHeaders();
  // fewer headers hides the tabs: back to the message itself
  if (compact && current && state.view !== "message") {
    setView("message");
    renderBody();
    renderAttachments(current);
  }
});
window.addEventListener("storage", (e) => { if (e.key?.endsWith("compactHeaders")) applyCompactHeaders(); });

/** Maximize: the message in a window inside Eleonora's window, maximized (□ makes it a window
 *  that moves and sizes; ⇱ pops it out; – minimizes it), as classic Eudora opened messages. */
let readerCount = 0;
function openInnerReader(id, title) {
  const key = `r${++readerCount}`;
  const box = el("div", "cw cw-inner cw-reader max" + (innerView() === "beside" ? " beside" : ""));
  const head = el("div", "cw-head");
  head.append(el("span", "cw-title", title || "Message"));
  const frame = document.createElement("iframe");
  frame.className = "cw-frame";
  frame.dataset.reader = key;
  frame.title = `Message: ${title || "Message"}`;
  frame.src = `index.html?message=${id}&frame=${key}`;
  const button = (text, tip, act) => {
    const b = el("button", "cw-btn", text);
    b.title = tip;
    b.addEventListener("click", (e) => { e.stopPropagation(); act(); });
    head.append(b);
  };
  button("–", "Minimize", () => box.classList.toggle("min"));
  // Three views, one button that draws the one it goes to next: the whole window → the message
  // beside the Mailboxes pane → the Mailboxes pane, list and preview (the message a title bar
  // along the bottom) → the whole window again. Never a small window inside.
  const side = el("button", "cw-btn cw-view");
  const drawSide = () => {
    const next = box.classList.contains("beside") ? ["The whole window (the Mailboxes pane off)", viewSvg("whole")] : ["Beside the Mailboxes pane (the pane on)", viewSvg("beside")];
    side.title = side.ariaLabel = next[0];
    side.innerHTML = next[1];
  };
  side.addEventListener("click", (e) => {
    e.stopPropagation();
    if (box.classList.contains("min")) bringForward(box);
    else setInnerView(box.classList.contains("beside") ? "whole" : "beside");
  });
  new MutationObserver(drawSide).observe(box, { attributes: true, attributeFilter: ["class"] });
  drawSide();
  head.append(side);
  button("⇱", "Pop out: in a window of its own", () => { popOutReader(id, title); box.remove(); });
  button("×", "Close (Esc)", () => box.remove());
  box.append(head, frame);
  const n = document.querySelectorAll(".cw-inner").length;
  box.style.left = `${40 + (n % 8) * 28}px`;
  box.style.top = `${30 + (n % 8) * 28}px`;
  box.style.zIndex = ++innerZ;
  box.addEventListener("mousedown", () => { box.style.zIndex = ++innerZ; });
  dragByHead(box);
  $("panes").append(box);
  measureBeside();
  frame.addEventListener("load", () => frame.contentWindow?.focus());
}

// ------------------------------------------------------------------ window tabs
/** Every message selected, each opened inside with a tab of its own (classic Eudora opened all
 *  the messages chosen). More than 10 asks first. */
async function openSelectedInside() {
  const items = await selectedItems();
  const inside = windowTabs() || previewOff();
  if (items.length > 10 && !(await askYesNo("Open many messages", `Open ${number.format(items.length)} messages, each in a window ${inside ? "with a tab " : ""}of its own?`, "Open them"))) return;
  for (const it of items.slice(0, inside ? 200 : 30)) (inside ? openInnerReader : popOutReader)(it.id, it.row?.subject || it.subject);
}

/** Where a message opened inside the window goes: with window tabs, over the list and preview
 *  only, so the mailboxes stay beside it as classic Eudora's Mailboxes window did;
 *  else over the whole of it, as before. */
function innerHome() {
  return $("panes");
}

/** Window tabs, chosen per look (setting "ui:window-tabs" = {look: true/false}): on at first in
 *  Classic Eudora and in Eleonora, never in the looks of
 *  other programs. With them on,
 *  a double-click or Enter opens a message maximized inside, and new messages open maximized. */
const WINDOW_TAB_LOOKS = { "eudora-classic": true, eudora: true, pandora: true };
let windowTabChoices = {};
function windowTabs() {
  if (READER || !(state.skin in WINDOW_TAB_LOOKS)) return false;
  return windowTabChoices[state.skin] ?? WINDOW_TAB_LOOKS[state.skin];
}
invoke("setting", { key: "ui:window-tabs" }).then((v) => {
  try { windowTabChoices = JSON.parse(v || "{}") || {}; } catch { windowTabChoices = {}; }
  window.updateWinTabs?.();
}).catch(() => {});
/** A mailbox chosen from the Pandora look's Mailbox menu: its folders as one list. */
function openFolders(ids) {
  const name = state.folders.find((f) => f.id === ids[0])?.path || "";
  const key = `#menu:${ids.join(",")}`;
  state.views.set(key, { kind: "folder", folders: ids, title: (mailboxesOn() ? joinedPath(name) : shownPath(name)) || name });
  openView(key);
}

/** What View ▸ Columns / Sort by / Group by offer, sent to the menu bar when it changed. */
let listMenusSent = "";
/** View ▸ Character Encoding (Pandora's list, every look): the message shown read in another
 *  character set, until another message is shown ("auto" = as the message says). */
const CHARSETS = [["auto", "As the Message Says"], ["windows-1256", "Arabic (windows-1256)"], ["iso-8859-6", "Arabic (iso-8859-6)"],
  ["gbk", "Chinese Simplified (gbk)"], ["big5", "Chinese Traditional (big5)"], ["iso-8859-5", "Cyrillic (iso-8859-5)"], ["windows-1251", "Cyrillic (windows-1251)"],
  ["koi8-r", "Cyrillic - Russian (koi8-r)"], ["windows-1253", "Greek (windows-1253)"], ["iso-8859-7", "Greek (iso-8859-7)"],
  ["windows-1255", "Hebrew (windows-1255)"], ["iso-8859-8", "Hebrew (iso-8859-8)"], ["shift_jis", "Japanese (shift_jis)"], ["iso-2022-jp", "Japanese (iso-2022-jp)"],
  ["euc-kr", "Korean (euc-kr)"], ["windows-1257", "Latin - Baltic (windows-1257)"], ["iso-8859-13", "Latin - Baltic (iso-8859-13)"],
  ["iso-8859-2", "Latin - Central European (iso-8859-2)"], ["windows-1250", "Latin - Central European (windows-1250)"],
  ["iso-8859-4", "Latin - Northern European (iso-8859-4)"], ["iso-8859-3", "Latin - Southern European (iso-8859-3)"],
  ["windows-1254", "Latin - Turkish (windows-1254)"], ["iso-8859-9", "Latin - Turkish (iso-8859-9)"],
  ["iso-8859-1", "Latin - Western European (iso-8859-1)"], ["windows-1252", "Latin - Western European (windows-1252)"],
  ["iso-8859-15", "Latin 9 (iso-8859-15)"], ["windows-874", "Thai (windows-874)"], ["utf-7", "Unicode (utf-7)"], ["utf-8", "Unicode (utf-8)"],
  ["us-ascii", "US-ASCII (us-ascii)"]];
let charsetShown = { id: null, charset: "auto" };

/** View ▸ Text Size (Pandora's sizes, every look): the whole window's zoom. */
const TEXT_SIZES = [[2, "Humongous"], [1.5, "Very Large"], [1.25, "Large"], [1, "Medium"], [0.9, "Small"], [0.8, "Very Small"], [0.7, "Tiny"]];
const GROUP_CHOICES = [["", "None"], ["date", "Date & Time"], ["from", "Who"], ["subject", "Subject"]];
function shortColumnTitle(key) {
  return (COLUMN_CATALOG[key]?.title || columnTitle(key)).replace(/ \(.*\)$/, "");
}
function sendListMenus() {
  if (READER || !state.skin) return;
  const shown = new Set(ownColumns().map(([k]) => k));
  const keys = [...new Set([...Object.keys(COLUMN_CATALOG), ...shown])];
  const menus = {
    columns: keys.map((key) => ({ key, title: shortColumnTitle(key), on: shown.has(key) })),
    sort: [{ key: "none", title: "None (newest first)", on: !listSort().custom },
      ...keys.filter((k) => sortKeyOf(k)).map((key) => ({ key, title: shortColumnTitle(key), on: listSort().custom && state.sort.column === key }))],
    group: GROUP_CHOICES.map(([key, title]) => ({ key: key || "none", title, on: (grouping.by || "") === key })),
    textsize: TEXT_SIZES.map(([scale, title]) => ({ key: String(scale), title, on: Math.abs((window.textSizeNow?.() || 1) - scale) < 0.01 })),
    charset: CHARSETS.map(([key, title]) => ({ key, title, on: (charsetShown.id === current?.id ? charsetShown.charset : "auto") === key })),
    online: [["all", "Allow All"], ["trusted", "Allow from Trusted Senders"], ["none", "Block All"]].map(([key, title]) => ({ key, title, on: onlineMode === key })),
  };
  const json = JSON.stringify(menus);
  if (json === listMenusSent) return;
  listMenusSent = json;
  invoke("list_menus_set", { menus }).catch(() => {});
}

/** A choice from View ▸ Columns / Sort by / Group by. */
function listMenuPick(kind, key) {
  if (kind === "col") {
    const columns = ownColumns();
    const at = columns.findIndex(([k]) => k === key);
    if (at >= 0) {
      if (columns.length <= 1) { status(tx("The list keeps at least one column.")); return; }
      columns.splice(at, 1);
    } else columns.push([key, COLUMN_CATALOG[key]?.width || "120px"]);
    saveColumns(columns);
  } else if (kind === "sort") {
    if (key === "none") {
      state.sort = { column: "date", key: "date", asc: false };
      store.set("listSort", state.sort);
      showSortMark();
      resort();
    } else sortBy(key);
  } else if (kind === "online") {
    setOnlineContent(key);
    return;
  } else if (kind === "charset") {
    if (current?.id == null) { status(tx("Open a message first.")); return; }
    charsetShown = { id: current.id, charset: key };
    showMessage(current.id);
  } else if (kind === "text") {
    if (key === "increase") window.stepTextSize?.(1);
    else if (key === "decrease") window.stepTextSize?.(-1);
    else window.setTextSize?.(Number(key));
  } else {
    const by = key === "none" ? "" : key;
    $("list-group").value = by;
    groupList(by);
  }
  sendListMenus();
}

/** View ▸ Online Content (Pandora's, in every look): pictures from the web in messages load by
 *  themselves for every sender ("all"), the senders chosen ("trusted", at first), or no one
 *  ("none"); a fraud's never. Kept in the pictures setting (synced). */
let onlineMode = "trusted";
invoke("setting", { key: "pictures" }).then((v) => { try { onlineMode = JSON.parse(v || "{}").online || "trusted"; } catch { /* as at first */ } }).catch(() => {});
async function setOnlineContent(mode) {
  try {
    let v = {};
    try { v = JSON.parse((await invoke("setting", { key: "pictures" })) || "{}") || {}; } catch { v = {}; }
    v.online = mode;
    await invoke("set_setting", { key: "pictures", value: JSON.stringify(v) });
    onlineMode = mode;
    status({ all: tx("Pictures from the web now load in every message (never in a fraud)."), trusted: tx("Pictures from the web load only from the senders you chose."), none: tx("Pictures from the web no longer load by themselves; Show Pictures still shows one message's.") }[mode]);
    sendListMenus();
    const shown = current?.id;
    if (shown != null) showMessage(shown);
  } catch (err) { showError(tx("Saving the choice"), err); }
}

/** Window tabs on or off for the look in use (Pandora's View ▸ Workspace ▸ Classic / Tabbed). */
async function setWindowTabs(on) {
  windowTabChoices[state.skin] = on;
  try { await invoke("set_setting", { key: "ui:window-tabs", value: JSON.stringify(windowTabChoices) }); } catch (err) { showError(tx("Saving window tabs"), err); }
  window.updateWinTabs?.();
  status(on ? tx("Tabbed: messages open as tabs inside the window.") : tx("Classic: messages open in windows of their own."));
}

/** The mailbox tree for the menu bar (the Pandora look's Mailbox and Transfer menus list every
 *  mailbox, as Pandora's do): sent when it changed. Joined mailboxes when every account shares one
 *  set, else each account with its folders. Shared mailboxes left out (other people's mail). */
let menuMailboxesSent = "";
function sendMenuMailboxes() {
  if (state.skin !== "pandora" || READER || !state.accounts?.accounts) return;
  const sortNodes = (nodes) => {
    const first = ["In", "Out", "Sent", "Junk", "Trash", "Drafts"];
    return nodes.sort((a, b) => {
      const ia = first.indexOf(a.name), ib = first.indexOf(b.name);
      if (ia >= 0 || ib >= 0) return (ia < 0 ? 99 : ia) - (ib < 0 ? 99 : ib);
      return a.name.localeCompare(b.name);
    });
  };
  const fromMap = (map) => sortNodes([...map.values()].map((n) => ({ name: n.name, folders: n.folders, children: fromMap(n.children) })));
  let tree;
  if (mailboxesOn()) tree = fromMap(mailboxesTree().children);
  else {
    const shared = new Set(state.accounts.accounts.filter((a) => a.kind === "graph-shared" || a.kind === "dav").map((a) => a.id));
    tree = state.accounts.accounts.filter((a) => !shared.has(a.id)).map((a) => {
      const root = { children: new Map() };
      for (const f of state.folders.filter((f) => f.account_id === a.id)) {
        let node = root;
        for (const part of shownPath(f.path).split("/").filter(Boolean)) {
          const k = part.toLowerCase();
          if (!node.children.has(k)) node.children.set(k, { name: part, folders: [], children: new Map() });
          node = node.children.get(k);
        }
        if (node !== root) node.folders.push(f.id);
      }
      return { name: a.label || a.address, folders: [], children: fromMap(root.children) };
    }).filter((a) => a.children.length);
  }
  const json = JSON.stringify(tree);
  if (json === menuMailboxesSent) return;
  menuMailboxesSent = json;
  invoke("menu_mailboxes_set", { tree }).catch(() => {});
}

/** Settings ▸ Look: the box shows for the looks that have window tabs, for the look chosen there. */
function showWindowTabsChoice() {
  const look = $("p-skin").value;
  $("p-wintabs-row").hidden = $("p-wintabs-note").hidden = !(look in WINDOW_TAB_LOOKS);
  $("p-wintabs").checked = windowTabChoices[look] ?? WINDOW_TAB_LOOKS[look] ?? false;
}
$("p-skin").addEventListener("change", showWindowTabsChoice);
$("p-wintabs").addEventListener("change", async () => {
  windowTabChoices[$("p-skin").value] = $("p-wintabs").checked;
  try { await invoke("set_setting", { key: "ui:window-tabs", value: JSON.stringify(windowTabChoices) }); } catch (err) { showError("Saving window tabs", err); }
  window.updateWinTabs?.();
});

// Classic Eudora 7.1's "MDI task bar" (ShowMDITaskbar, on at first): a tab for the mailbox and
// one for each message open or being written inside the main window, to switch between them; a
// Shown in the Classic Eudora look while a message is open inside the window.
function drawWinTabs() {
  const bar = $("win-tabs");
  if (!bar) return;
  const wins = innerWindows();
  syncWindowMenu(wins);
  const show = windowTabs() && wins.length > 0;
  bar.hidden = !show;
  document.body.classList.toggle("has-win-tabs", show);
  if (!show) { bar.replaceChildren(); return; }
  const front = frontWindow(wins);
  const tab = (label, title, active, act, close) => {
    const t = el("div", "wt-tab" + (active ? " active" : ""));
    t.setAttribute("role", "tab");
    t.setAttribute("aria-selected", String(active));
    t.tabIndex = 0;
    t.title = title;
    t.append(el("span", "wt-label", label));
    t.addEventListener("click", act);
    t.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); act(); } });
    t.addEventListener("auxclick", (e) => { if (e.button === 1 && close) { e.preventDefault(); close(); } });
    if (close) {
      const x = el("button", "wt-close", "×");
      x.type = "button";
      x.title = "Close";
      x.setAttribute("aria-label", `Close ${label}`);
      x.addEventListener("click", (e) => { e.stopPropagation(); close(); });
      t.append(x);
    }
    return t;
  };
  const mailbox = state.list?.title || "Mailbox";
  // (a closed mailbox has no tab, as in classic Eudora)
  const closed = document.body.classList.contains("mailbox-closed");
  const tabs = closed ? [] : [tab(mailbox, "The mailbox: the message windows step aside (they stay open on their tabs)", !front, () => showMailbox(), closeMailbox)];
  for (const w of wins) {
    const title = w.querySelector(".cw-title")?.textContent || "Message";
    const writing = !w.classList.contains("cw-reader");
    tabs.push(tab(title, writing ? `Writing: ${title}` : title, w === front, () => bringForward(w), () => [...w.querySelectorAll(".cw-head .cw-btn")].find((b) => b.title.startsWith("Close"))?.click()));
  }
  // Close All at the end of the bar: every message
  // open for reading; messages being written stay open (they'd ask to be saved)
  if (wins.some((w) => w.classList.contains("cw-reader"))) {
    const all = el("button", "wt-close-all", "Close All");
    all.type = "button";
    all.title = "Close every message open for reading (messages you're writing stay open)";
    all.addEventListener("click", () => windowMenu("win:close-all"));
    tabs.push(all);
  }
  bar.replaceChildren(...tabs);
}
{
  let queued = false;
  const later = () => { if (!queued) { queued = true; requestAnimationFrame(() => { queued = false; drawWinTabs(); }); } };
  new MutationObserver((records) => {
    if (records.some((r) => r.target.id === "panes" || r.target.id === "right" || r.target.closest?.(".cw-inner") || r.target.parentElement?.closest?.(".cw-inner"))) later();
  }).observe($("panes"), { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "style"], characterData: true });
  new MutationObserver(later).observe(document.body, { attributes: true, attributeFilter: ["class"] });
  // (a name of its own: a function declared at the top of a script is window's property of the
  // same name, so `window.updateWinTabs = later` once replaced the drawing itself and the tabs
  // were never drawn)
  window.updateWinTabs = later;
  // Ctrl+F6 (Shift: back) goes to the next window tab, as classic Eudora's windows did; Ctrl+Tab
  // too. A message or a window being written passes the keys on (they're its own frames).
  // Without the tab bar (off in this look) the same keys step through the windows open inside
  // and the mailbox. Ctrl+F4 closes the message window in front; with none, the message in the
  // reading pane, then the mailbox (closeShown); never the main window
  document.addEventListener("keydown", (e) => {
    if (!(e.key === "F4" && e.ctrlKey && !e.altKey) || READER || document.querySelector("dialog[open]")) return;
    e.preventDefault();
    const front = frontWindow();
    if (!front) { closeShown(); return; }
    [...front.querySelectorAll(".cw-head .cw-btn")].find((b) => b.title.startsWith("Close"))?.click();
  });
  document.addEventListener("keydown", (e) => {
    if (!((e.key === "F6" || e.key === "Tab") && e.ctrlKey && !e.altKey) || READER) return;
    const wins = innerWindows();
    if (!wins.length) return;
    e.preventDefault();
    const order = [null, ...wins];
    const at = order.indexOf(frontWindow(wins));
    const next = order[(at + (e.shiftKey ? order.length - 1 : 1)) % order.length];
    if (next) bringForward(next);
    else showMailbox();
  });
}

/** The pictures on a message's view button: "whole" = the message alone, "beside" = the
 *  Mailboxes pane on the left and the message on the right, "mailbox" = the pane, the list, and
 *  the preview (the layout button's drawing). */
function viewSvg(view) {
  if (view === "mailbox") return layoutSvg(3, skin().reading === "right");
  const inner = view === "beside" ? `<path d="M6 3v10"/>` : `<path d="M4 5.6h8M4 8h8M4 10.4h5.5"/>`;
  return `<svg viewBox="0 0 16 16" width="1.15em" height="1.15em" fill="none" stroke="currentColor" stroke-width="1.4" aria-hidden="true"><rect x="1.7" y="2.7" width="12.6" height="10.6" rx="1.4"/>${inner}</svg>`;
}
/** One view for every message open inside: "whole" (the whole window) or "beside" (beside the Mailboxes pane), for all
 *  of them at that moment, never one per message.
 *  Behind the one in front, the others are then covered the same way (a message
 *  over the whole window had shown where the Mailboxes pane belonged). */
// (kept for the next start)
function innerView() {
  // classic Eudora kept its Mailboxes window beside its message windows: the Classic Eudora look
  // starts that way
  const first = document.body.classList.contains("classic") ? "beside" : "whole";
  try { const v = localStorage.getItem("innerView"); return v === "beside" || v === "whole" ? v : first; } catch { return first; }
}
function setInnerView(view) {
  try { localStorage.setItem("innerView", view); } catch {}
  for (const w of document.querySelectorAll("#panes .cw-reader, #panes .cw-inner.max")) w.classList.toggle("beside", view === "beside");
  measureBeside();
}
/** Where "beside the Mailboxes pane" starts (the list's left edge), for messages shown there. */
function measureBeside() {
  const panes = $("panes");
  if (!panes || READER) return;
  const at = Math.max(0, $("right").getBoundingClientRect().left - panes.getBoundingClientRect().left);
  panes.style.setProperty("--beside-left", `${Math.round(at)}px`);
}
if (!READER) new ResizeObserver(measureBeside).observe($("right"));
// (the layout button follows whether a message open inside is in front)
if (!READER) {
  let pending = false;
  new MutationObserver(() => {
    if (pending) return;
    pending = true;
    requestAnimationFrame(() => { pending = false; applyPreview(); });
  }).observe($("panes"), { childList: true, subtree: true, attributes: true, attributeFilter: ["class", "style"] });
}

/** The Window menu's list of open windows (as classic Eudora's Window menu listed them): each window open inside, its title, whether it's being written, whether it's in
 *  front. The menu bar adds the windows of their own. */
let windowKeys = 0;
let windowMenuSaid = "";
function syncWindowMenu(wins = innerWindows()) {
  if (READER) return;
  const front = frontWindow(wins);
  const list = wins.map((w) => {
    if (!w.dataset.wk) w.dataset.wk = String(++windowKeys);
    return [w.dataset.wk, w.querySelector(".cw-title")?.textContent || "Message", !w.classList.contains("cw-reader"), w === front];
  });
  const said = JSON.stringify(list);
  if (said === windowMenuSaid) return;
  windowMenuSaid = said;
  invoke("menu_windows", { wins: list }).catch(() => {});
}
/** A window chosen from the Window menu's list (or More Windows…, Close All Messages). */
async function windowMenu(id) {
  if (id === "win:mailbox") { showMailbox(); return; }
  if (id.startsWith("win:i:")) {
    const w = innerWindows().find((x) => x.dataset.wk === id.slice(6));
    if (w) bringForward(w);
    return;
  }
  if (id === "win:close-all") {
    for (const w of innerWindows().filter((x) => x.classList.contains("cw-reader"))) {
      [...w.querySelectorAll(".cw-head .cw-btn")].find((b) => b.title.startsWith("Close"))?.click();
    }
    status("Closed every message open for reading (messages being written stay open).");
    return;
  }
  if (id === "win:more") {
    let wins = [];
    try { wins = await invoke("open_windows"); } catch (err) { showError("Listing the open windows", err); return; }
    const pick = document.createElement("select");
    pick.size = Math.min(16, Math.max(4, wins.length));
    pick.className = "win-more";
    pick.setAttribute("aria-label", "Open windows");
    for (const w of wins) {
      const o = new Option(`${w.writing ? "Writing: " : ""}${w.title}`, w.id);
      if (w.front) o.selected = true;
      pick.add(o);
    }
    pick.addEventListener("dblclick", () => pick.closest("dialog")?.querySelector(".p-buttons .primary")?.click());
    setTimeout(() => pick.focus(), 0);
    const go = await ask({ title: "More Windows", text: "Every window open: choose one to bring it to the front.", content: pick, buttons: [{ label: "Show", value: true, primary: true }, { label: "Cancel", value: false }] });
    if (go && pick.value) invoke("window_pick", { id: pick.value }).catch((err) => showError("Showing the window", err));
  }
}
window.__TAURI__.webviewWindow.getCurrentWebviewWindow().listen("window-menu", (e) => windowMenu(String(e.payload)));

/** The windows open inside Eleonora's window (messages, messages being written). */
function innerWindows() {
  return READER ? [] : [...document.querySelectorAll("#panes .cw-inner")];
}
/** The one in front, or null when the mailbox is (every window out of sight or minimized). */
function frontWindow(wins = innerWindows()) {
  return wins.filter((w) => !w.classList.contains("min") && !w.classList.contains("wt-behind"))
    .sort((a, b) => (Number(b.style.zIndex) || 0) - (Number(a.style.zIndex) || 0))[0] || null;
}
/** A window inside to the front, with the keyboard. */
function bringForward(w) {
  w.classList.remove("min", "wt-behind");
  if (windowTabs()) w.classList.add("max");
  w.style.zIndex = ++innerZ;
  w.querySelector("iframe")?.contentWindow?.focus();
}
/** The mailbox to the front: the windows inside step aside, still open (with window tabs out of
 *  sight until their tab is clicked, else minimized to their title bars). */
/** Closes the open mailbox, as the × on a classic Eudora mailbox window did: its list and the
 *  message shown leave the window (messages open inside stay); opening any mailbox brings the
 *  list back. */
function closeMailbox() {
  clearSelection();
  state.selected = -1;
  closeMessage();
  document.body.classList.add("mailbox-closed");
  window.updateWinTabs?.();
  $("folders").focus();
}
$("list-close").addEventListener("click", closeMailbox);

function showMailbox(focus = true) {
  document.body.classList.remove("mailbox-closed");
  const wins = innerWindows().filter((w) => !w.classList.contains("min") && !w.classList.contains("wt-behind"));
  // (minimized, a maximized one sits along the bottom edge as a title bar, side by side)
  innerWindows().filter((w) => w.classList.contains("min")).forEach((w, i) => w.style.setProperty("--min-at", i));
  const already = innerWindows().filter((w) => w.classList.contains("min")).length;
  wins.forEach((w, i) => {
    if (!windowTabs()) w.style.setProperty("--min-at", already + i);
    w.classList.add(windowTabs() ? "wt-behind" : "min");
  });
  if (focus) $("list").focus();
  return wins.length > 0;
}

/** Pop out: the message in a window of its own. */
async function popOutReader(id, title) {
  try { await invoke("open_reader", { id, title: title || "Message" }); } catch (err) { showError("Opening the message in its own window", err); }
}

// Gmail-style's Compose and its buttons under a message
$("side-compose").addEventListener("click", () => ACTIONS["new"]?.());
for (const b of document.querySelectorAll("#m-quick button")) b.addEventListener("click", () => ACTIONS[b.dataset.act]?.());
$("m-max").addEventListener("click", () => { if (state.messageId != null) openInnerReader(state.messageId, current?.subject); });
$("m-pop").addEventListener("click", () => { if (state.messageId != null) popOutReader(state.messageId, current?.subject); });

/** A message window inside Eleonora that has the keyboard (menu commands go to it). */
function activeReader() {
  const f = document.activeElement;
  return f?.tagName === "IFRAME" && f.dataset.reader ? f : null;
}
/** The message window inside Eleonora that's on top and not minimized (its frame), if any. */
function topReader() {
  const open = [...document.querySelectorAll(".cw-reader:not(.min):not(.wt-behind)")].filter((b) => b.offsetParent !== null);
  open.sort((a, b) => (Number(b.style.zIndex) || 0) - (Number(a.style.zIndex) || 0));
  return open[0]?.querySelector("iframe[data-reader]") || null;
}

/** A message window takes every command about its message; only what's about a list stays in the main window. */
const LIST_ONLY = new Set(["select-all", "sort-selected", "filter-messages", "mark-all-read", "next-message", "previous-message"]);
window.readerAction = (act, swap = false, blank = false) => {
  // (Shift or Ctrl on the main window's Reply / Send Again button)
  swapQuoting = !!swap && (act === "reply" || act === "reply-all");
  blankAgain = !!blank && act === "send-again";
  if (act === "close") { closeThisReader(); return; }
  if (labelCommand(act)) return;
  if (LIST_ONLY.has(act)) status("That works in the main window, on the messages selected there.");
  else ACTIONS[act]?.();
};
/** Closes this message window (inside Eleonora, or in a window of its own). */
function closeThisReader() {
  if (READER_FRAME) window.parent.closeReader?.(READER_FRAME);
  else window.__TAURI__.webviewWindow.getCurrentWebviewWindow().close();
}
window.closeReader = (key) => document.querySelector(`iframe[data-reader="${key}"]`)?.closest(".cw")?.remove();
/** Esc in Eleonora's window with a maximized message open in it (the keyboard left in the main
 *  window: the message opened by its button): that message closes, the top one first. */
function closeTopReader() {
  const typing = document.activeElement?.matches?.("input, textarea, select, [contenteditable]");
  if (typing) return false;
  const open = [...document.querySelectorAll(".cw-reader:not(.min):not(.wt-behind)")];
  if (!open.length) return false;
  open.sort((a, b) => (Number(b.style.zIndex) || 0) - (Number(a.style.zIndex) || 0))[0].remove();
  $("list").focus();
  return true;
}

/** The message being written that has the keyboard (menu commands go to it). */
function activeComposer() {
  const f = document.activeElement;
  return f?.tagName === "IFRAME" && f.dataset.compose ? f : null;
}

/** Reloads the open list in place (after a move), keeping the place in it. */
async function reloadList() {
  // a message window's message was moved (Spam, Delete, Transfer): the main window's list catches
  // up, and the window shows it where it is now (closed when it left the mail, deleted to the Trash)
  if (READER) {
    try { window.parent?.reloadList?.(); } catch { /* (a window of its own: the main one catches up within seconds) */ }
    if (current) {
      try { current = { ...current, ...(await invoke("message", { id: current.id })) }; } catch { /* (gone) */ }
    }
    return;
  }
  const list = state.list;
  if (!list || list.kind === "search") { runSearch(); return; }
  const keep = state.selected;
  const top = $("list").scrollTop;
  // the selection is of messages, not of places in the list: remembered by id, found again
  // after the reload; those that moved away are let go
  const wasAll = state.allSel;
  const keptIds = new Set([...state.sel].map((i) => list.rows.get(i)?.id).filter((id) => id != null));
  const shownId = state.messageId ?? list.rows.get(keep)?.id ?? null;
  const lastIndex = Math.max(keep, ...state.sel, 0);
  await refresh(true);
  if (state.list !== list) return;
  list.total = await listTotal(list);
  list.stale = null;
  list.rows = new Map();
  clearRows();
  // the rows where the selection was (one page more: new mail may have pushed them down)
  if (!wasAll && (keptIds.size || shownId != null)) {
    const last = Math.min(Math.floor(lastIndex / PAGE) + 1, Math.floor(Math.max(0, list.total - 1) / PAGE));
    for (let page = 0; page <= last; page++) {
      const rows = await readPage(list, page);
      if (state.list !== list) return;
      rows.forEach((row, i) => list.rows.set(page * PAGE + i, row));
    }
  }
  const indexOf = new Map([...list.rows].map(([i, row]) => [row.id, i]));
  state.sel = wasAll ? new Set() : new Set([...keptIds].map((id) => indexOf.get(id)).filter((i) => i != null));
  state.allSel = wasAll && list.total > 0;
  showListCount();
  $("list").scrollTop = top;
  renderList(true);
  if (shownId != null && indexOf.has(shownId)) {
    state.selected = indexOf.get(shownId);
  } else {
    // the message shown moved away: nothing new is opened in its place
    if (shownId != null && !wasAll) emptyReader();
    state.selected = state.sel.size ? Math.min(...state.sel) : -1;
  }
  state.anchor = state.selected;
  showSelection();
}

// moves and deletes that Edit ▸ Undo / Redo can take back and do again (the last 10)
const undoStack = [];
const redoStack = [];
const UNDO_STEPS = 10;
function remember(step) {
  undoStack.push(step);
  if (undoStack.length > UNDO_STEPS) undoStack.shift();
  redoStack.length = 0;
}

/** The selected messages grouped by the folder they're taken from (moves work per folder). */
async function selectionByFolder() {
  if (!state.list || selectionCount() === 0) { status("Choose a message first."); return null; }
  const items = await selectedItems();
  const groups = new Map();
  let unknown = 0;
  for (const item of items) {
    if (item.from == null) { unknown++; continue; }
    if (!groups.has(item.from)) groups.set(item.from, []);
    groups.get(item.from).push(item.id);
  }
  if (unknown) status(`${unknown} of them aren't in a folder known here: open their folder to move them.`);
  return { groups, count: items.length - unknown };
}

/** Asks first when it's a lot of messages. */
async function confirmMany(count, what) {
  return count <= 100 || (await askYesNo(`${what} ${number.format(count)} messages`, `${what} ${number.format(count)} messages?`, `${what} them`));
}

function afterMove() {
  // (a message window keeps showing its message, now where it was moved to)
  if (READER) return reloadList().then(() => { if (current) $("m-folders").textContent = foldersShown(current.folders); });
  state.messageId = null;
  const keep = state.selected;
  clearSelection();
  return reloadList().then(() => select(Math.min(keep, Math.max(0, listCount(state.list) - 1))));
}

/** `to`: a folder's id, or the ids of a mailbox shown as one (an Online Archive twin, Mailboxes
 *  mode's mailbox joining every account's): each message goes to the one in its own account. */
async function moveSelected(to, label) {
  const sel = await selectionByFolder();
  if (!sel || !sel.count || !(await confirmMany(sel.count, "Move"))) return;
  const choices = Array.isArray(to) ? to : [to];
  const accountOf = (id) => state.folders.find((f) => f.id === id)?.account_id;
  try {
    let moved = 0;
    const done = [];
    for (const [from, ids] of sel.groups) {
      if (choices.includes(from)) continue;
      const to = choices.find((c) => accountOf(c) === accountOf(from)) ?? choices[0];
      moved += await invoke("move_messages", { ids, from, to });
      done.push({ ids, from, to });
    }
    remember({ groups: done, what: label });
    status(`${moved ? `Moved ${number.format(sel.count)} message${sel.count > 1 ? "s" : ""}` : "Already there"}: ${label}. (Edit ▸ Undo puts ${sel.count > 1 ? "them" : "it"} back.)`);
    await afterMove();
    if (moved) recountAfterChange();
  } catch (err) {
    showError("Moving messages", err);
  }
}

async function deleteSelected() {
  const sel = await selectionByFolder();
  if (!sel || !sel.count || !(await confirmMany(sel.count, "Delete"))) return;
  try {
    const done = [];
    for (const [from, ids] of sel.groups) {
      const trash = await invoke("delete_messages", { ids, from });
      if (trash !== from) done.push({ ids, from, to: trash });
    }
    if (!done.length) { status("Already in the Trash."); return; }
    remember({ groups: done, what: "deleted" });
    status(`${sel.count > 1 ? `${number.format(sel.count)} messages` : "Moved"} to the Trash. (Edit ▸ Undo puts ${sel.count > 1 ? "them" : "it"} back.)`);
    await afterMove();
    recountAfterChange();
  } catch (err) {
    showError("Deleting messages", err);
  }
}

/** Find Attachments (Pandora's): every file attached to mail, by name or kind, newest first;
 *  each opens, saves, or shows its message. */
async function findAttachments() {
  const dialog = el("dialog", "ask find-att");
  dialog.setAttribute("aria-label", tx("Find Attachments"));
  const x = el("button", "dlg-x", "✕");
  x.type = "button";
  x.title = tx("Close");
  x.setAttribute("aria-label", tx("Close"));
  x.addEventListener("click", () => dialog.close());
  const h = el("h2", "", tx("Find Attachments"));
  const name = el("input");
  name.type = "search";
  name.placeholder = tx("Words in the file's name");
  name.setAttribute("aria-label", tx("Words in the file's name"));
  const kind = el("select");
  kind.setAttribute("aria-label", tx("Kind of file"));
  for (const [v, label] of [["", "Any kind"], ["document", "Documents"], ["pdf", "PDF files"], ["spreadsheet", "Spreadsheets"], ["presentation", "Presentations"], ["image", "Pictures"], ["archive", "Archives (zip)"], ["audio", "Sound"], ["video", "Video"], ["calendar", "Calendar files"], ["contact", "Contact cards"], ["email", "Email messages"], ["program", "Programs"]]) {
    const o = el("option", "", tx(label));
    o.value = v;
    kind.append(o);
  }
  const go = el("button", "primary", tx("Find"));
  go.type = "button";
  const row = el("div", "find-att-row");
  row.append(name, kind, go);
  const said = el("p", "p-note");
  said.setAttribute("role", "status");
  const list = el("div", "find-att-list");
  dialog.append(x, h, row, said, list);
  const size = (n) => (n < 1024 ? `${n} B` : n < 1048576 ? `${Math.round(n / 1024)} KB` : `${(n / 1048576).toFixed(1)} MB`);
  const when = dateFormat({ year: "numeric", month: "short", day: "numeric" });
  async function find() {
    said.textContent = tx("Looking…");
    list.replaceChildren();
    let found;
    try { found = await invoke("find_attachments", { query: { name: name.value, kind: kind.value, limit: 500 } }); } catch (err) { said.textContent = String(err); return; }
    said.textContent = found.length ? tx("{n} files, newest first", { n: number.format(found.length) }) + (found.length >= 500 ? ` ${tx("(the first 500: narrow the search to see others)")}` : "") : tx("No files found.");
    for (const f of found) {
      const item = el("div", "find-att-item");
      const what = el("div", "find-att-what");
      what.append(el("b", "", f.name), el("span", "p-note", ` ${size(f.size)} · ${f.from} · ${f.date ? when.format(f.date * 1000) : ""} · ${f.subject}`));
      const open = el("button", "", tx("Open"));
      open.addEventListener("click", () => invoke("attachment_open", { id: f.message, part: f.part }).catch((err) => showError("Opening the attachment", err)));
      const save = el("button", "", tx("Save…"));
      save.addEventListener("click", () => saveAttachments({ id: f.message }, { part: f.part, name: f.name }));
      const show = el("button", "", tx("Show Message"));
      show.addEventListener("click", () => openInnerReader(f.message, f.subject));
      for (const b of [open, save, show]) b.type = "button";
      item.append(what, open, save, show);
      list.append(item);
    }
  }
  go.addEventListener("click", find);
  name.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); find(); } });
  kind.addEventListener("change", find);
  dialog.addEventListener("close", () => dialog.remove());
  document.body.append(dialog);
  dialog.showModal();
  name.focus();
  find();
}

/** Message ▸ Remind Me… (Pandora's Scheduled mailbox): the message comes back at a time chosen,
 *  with Open, Snooze, and Done. Reminders sync with your other computers. */
function localValue(d) {
  const pad = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}
function at8(daysAhead) {
  const d = new Date();
  d.setDate(d.getDate() + daysAhead);
  d.setHours(8, 0, 0, 0);
  return d;
}
async function remindAbout() {
  const m = current;
  if (!m) { status(tx("Open a message first: the reminder is about the message shown.")); return; }
  const box = el("div", "remind-box");
  const when = el("input");
  when.type = "datetime-local";
  when.value = localValue(new Date(Date.now() + 3600_000));
  when.setAttribute("aria-label", tx("When"));
  const quick = el("div", "remind-quick");
  const monday = (() => { const d = new Date(); const ahead = ((8 - d.getDay()) % 7) || 7; return at8(ahead); })();
  for (const [label, d] of [["In an hour", new Date(Date.now() + 3600_000)], ["This evening", (() => { const d = new Date(); d.setHours(18, 0, 0, 0); return d; })()], ["Tomorrow 8 AM", at8(1)], ["Next Monday 8 AM", monday], ["In a week", at8(7)]]) {
    const b = el("button", "", tx(label));
    b.type = "button";
    b.addEventListener("click", () => { when.value = localValue(d); });
    quick.append(b);
  }
  const note = el("input");
  note.type = "text";
  note.placeholder = tx("A note (optional)");
  note.setAttribute("aria-label", tx("A note (optional)"));
  box.append(quick, when, note);
  const answer = await ask({ title: tx("Remind me about this message"), text: `${m.subject || tx("(no subject)")}`, content: box, buttons: [{ label: tx("Remind Me"), value: "ok", primary: true }, { label: tx("Cancel"), value: null }] });
  if (answer !== "ok") return;
  const at = new Date(when.value);
  if (isNaN(at)) { status(tx("Choose when.")); return; }
  try {
    await invoke("remind", { id: m.id, at: Math.floor(at.getTime() / 1000), note: note.value });
    status(tx("You'll be reminded {when}.", { when: whenText(at, { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }) }));
  } catch (err) {
    showError("Setting the reminder", err);
  }
}

/** Message ▸ Reminders…: every reminder not yet done, soonest first. */
async function showReminders() {
  let list;
  try { list = await invoke("reminders_list"); } catch (err) { showError("Reading the reminders", err); return; }
  const box = el("div", "reminders-list");
  if (!list.length) box.append(el("p", "p-note", tx("No reminders. Message ▸ Remind Me… sets one on the message shown.")));
  const when = { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" };
  let dialogClose = null;
  for (const r of list) {
    const row = el("div", "find-att-item");
    const what = el("div", "find-att-what");
    what.append(el("b", "", r.subject || tx("(no subject)")), el("span", "p-note", ` ${whenText(new Date(r.at * 1000), when)} · ${r.from}${r.note ? ` · ${r.note}` : ""}`));
    const open = el("button", "", tx("Open"));
    open.disabled = r.message == null;
    open.addEventListener("click", () => { dialogClose?.(); openInnerReader(r.message, r.subject); });
    const done = el("button", "", tx("Done"));
    done.addEventListener("click", async () => { await invoke("reminder_set", { reminder: r.id, at: null, done: true }).catch((err) => showError("Reminders", err)); row.remove(); });
    const remove = el("button", "", tx("Delete"));
    remove.addEventListener("click", async () => { await invoke("reminder_delete", { reminder: r.id }).catch((err) => showError("Reminders", err)); row.remove(); });
    for (const b of [open, done, remove]) b.type = "button";
    row.append(what, open, done, remove);
    box.append(row);
  }
  const shown = ask({ title: tx("Reminders"), text: "", content: box, buttons: [{ label: tx("Close"), value: null, primary: true }] });
  dialogClose = () => document.querySelector("dialog.ask[open]")?.close();
  await shown;
}

/** Every half minute the main window looks for reminders whose time has come (each said once
 *  while it waits: Snooze or Done puts it away). */
const remindersSaid = new Set();
async function remindersDue() {
  if (typeof READER !== "undefined" && READER) return;
  let due;
  try { due = await invoke("reminders_due"); } catch { return; }
  for (const r of due) {
    if (remindersSaid.has(r.id)) continue;
    remindersSaid.add(r.id);
    window.__TAURI__?.window?.getCurrentWindow?.().requestUserAttention?.(2).catch?.(() => {});
    window.announce?.(tx("Reminder: {subject}", { subject: r.subject }));
    const answer = await ask({
      title: tx("Reminder: {subject}", { subject: r.subject || tx("(no subject)") }),
      text: `${r.from}${r.note ? `\n\n${r.note}` : ""}`,
      buttons: [{ label: tx("Open"), value: "open", primary: true }, { label: tx("Snooze 10 Minutes"), value: 600 }, { label: tx("Snooze an Hour"), value: 3600 }, { label: tx("Tomorrow 8 AM"), value: "tomorrow" }, { label: tx("Done"), value: "done" }],
    });
    try {
      if (answer === "open" || answer === "done") {
        await invoke("reminder_set", { reminder: r.id, at: null, done: true });
        if (answer === "open" && r.message != null) openInnerReader(r.message, r.subject);
      } else if (answer === "tomorrow") {
        await invoke("reminder_set", { reminder: r.id, at: Math.floor(at8(1).getTime() / 1000), done: false });
        remindersSaid.delete(r.id);
      } else if (typeof answer === "number") {
        await invoke("reminder_set", { reminder: r.id, at: Math.floor(Date.now() / 1000) + answer, done: false });
        remindersSaid.delete(r.id);
      } else {
        // (closed without an answer: asked again in 10 minutes)
        await invoke("reminder_set", { reminder: r.id, at: Math.floor(Date.now() / 1000) + 600, done: false });
        remindersSaid.delete(r.id);
      }
    } catch (err) {
      showError("Reminders", err);
    }
  }
}
setInterval(remindersDue, 30_000);
setTimeout(remindersDue, 15_000);

/** Tools ▸ Stationery… (Pandora's and classic Eudora's): messages kept to start from, with
 *  fill-ins the message window puts in. A list on the left, the one chosen to edit on the right. */
async function openStationery() {
  let list;
  try { list = await invoke("stationery_get"); } catch (err) { showError("Reading the stationery", err); return; }
  let chosen = list.length ? 0 : -1;
  const dialog = el("dialog", "ask stationery-box");
  dialog.setAttribute("aria-label", tx("Stationery"));
  const x = el("button", "dlg-x", "✕");
  x.type = "button";
  x.setAttribute("aria-label", tx("Close"));
  x.addEventListener("click", () => dialog.close());
  const names = el("div", "st-names");
  names.setAttribute("role", "listbox");
  names.setAttribute("aria-label", tx("Stationery"));
  const name = el("input");
  name.setAttribute("aria-label", tx("Name"));
  name.placeholder = tx("Name");
  const subject = el("input");
  subject.setAttribute("aria-label", tx("Subject"));
  subject.placeholder = tx("Subject (optional)");
  const body = el("div", "st-body");
  body.contentEditable = "true";
  body.setAttribute("role", "textbox");
  body.setAttribute("aria-multiline", "true");
  body.setAttribute("aria-label", tx("Text"));
  const hint = el("p", "p-note", tx("Fill-ins put in when it's used: {to-name}, {to-first}, {my-name}, {date}, {time}, {subject} (the original's), {original-sender}."));
  const editor = el("div", "st-editor");
  editor.append(name, subject, body, hint);
  const save = async () => {
    try { await invoke("stationery_set", { list }); status(tx("Stationery saved.")); } catch (err) { showError("Saving the stationery", err); }
  };
  const keep = () => {
    if (chosen < 0 || !list[chosen]) return;
    list[chosen] = { name: name.value.trim() || list[chosen].name, subject: subject.value, html: body.innerHTML };
  };
  const draw = () => {
    names.replaceChildren(...list.map((s, i) => {
      const o = el("div", "st-name" + (i === chosen ? " on" : ""), s.name);
      o.setAttribute("role", "option");
      o.setAttribute("aria-selected", String(i === chosen));
      o.tabIndex = 0;
      o.addEventListener("click", () => { keep(); chosen = i; draw(); });
      return o;
    }));
    const s = list[chosen];
    editor.hidden = !s;
    if (s) { name.value = s.name; subject.value = s.subject; body.innerHTML = s.html; }
  };
  const add = el("button", "", tx("New"));
  add.addEventListener("click", () => { keep(); list.push({ name: tx("New stationery"), subject: "", html: "" }); chosen = list.length - 1; draw(); name.focus(); name.select(); });
  const remove = el("button", "", tx("Delete"));
  remove.addEventListener("click", async () => {
    if (chosen < 0) return;
    if (!(await askYesNo(tx("Delete this stationery?"), list[chosen].name, tx("Delete"), tx("Cancel")))) return;
    list.splice(chosen, 1);
    chosen = Math.min(chosen, list.length - 1);
    draw();
    save();
  });
  const classic = el("button", "", tx("Import Classic Stationery…"));
  classic.addEventListener("click", async () => {
    let dir;
    try { dir = await invoke("pick_paths", { what: "folder", title: tx("Classic Eudora's folder (or its Stationery folder)"), kind: null }); } catch (err) { showError("Choosing a folder", err); return; }
    if (!dir?.length) return;
    keep();
    await save();
    try {
      const n = await invoke("stationery_classic", { dir: dir[0] });
      list = await invoke("stationery_get");
      chosen = list.length ? 0 : -1;
      draw();
      status(tx("{n} pieces of classic stationery came in.", { n }));
    } catch (err) { showError("Importing classic stationery", err); }
  });
  const done = el("button", "primary", tx("Save"));
  done.addEventListener("click", async () => { keep(); await save(); dialog.close(); });
  for (const b of [add, remove, classic, done]) b.type = "button";
  const left = el("div", "st-left");
  const row = el("div", "p-buttons");
  row.append(add, remove, classic);
  left.append(names, row);
  const main = el("div", "st-main");
  main.append(left, editor);
  const foot = el("div", "p-buttons");
  foot.append(done);
  dialog.append(x, el("h2", "", tx("Stationery")), main, foot);
  dialog.addEventListener("close", () => dialog.remove());
  document.body.append(dialog);
  draw();
  dialog.showModal();
}

/** Make Address Book Entry (classic's Ctrl+K; Pandora's contacts from several messages): each
 *  chosen message's sender into the address book New Contact uses, unless already there. */
async function makeAddressBookEntries() {
  let ids = [];
  try {
    const sel = await selectionByFolder();
    if (sel?.groups) for (const [, list] of sel.groups) ids.push(...list);
  } catch { /* (none chosen) */ }
  if (!ids.length && current) ids = [current.id];
  if (!ids.length) { status(tx("Choose the messages whose senders go into the address book.")); return; }
  try {
    const [added, known] = await invoke("contacts_from_messages", { ids, account: null });
    status(tx("{added} added to the address book; {known} already there.", { added: number.format(added), known: number.format(known) }));
  } catch (err) {
    showError("Making address book entries", err);
  }
}

/** A contact's photo beside the sender of the message shown, when the address book has one. */
async function showSenderPhoto(m) {
  $("m-from-photo")?.remove();
  const address = m.from?.[0]?.address;
  if (!address) return;
  let photo = null;
  try { photo = await invoke("contact_photo", { address }); } catch { return; }
  if (!photo || current?.id !== m.id) return;
  const img = el("img", "m-photo");
  img.id = "m-from-photo";
  img.src = photo;
  img.alt = "";
  $("m-from").before(img);
}

/** Mail on Server (classic Eudora's and Pandora's, for POP3): the messages waiting on the
 *  server, which Eleonora has, which were left for their size; Delete from Server, or Fetch a
 *  big one at the next check. */
async function mailOnServer(address) {
  const pops = (state.accounts?.accounts || []).filter((a) => a.kind === "pop3" && a.address);
  if (!pops.length) { tell(tx("Mail on Server"), tx("This is for POP3 accounts, whose mail waits on the server until it's downloaded. You have none.")); return; }
  address = address || pops[0].address;
  const dialog = el("dialog", "ask find-att");
  dialog.setAttribute("aria-label", tx("Mail on Server"));
  const x = el("button", "dlg-x", "✕");
  x.type = "button";
  x.setAttribute("aria-label", tx("Close"));
  x.addEventListener("click", () => dialog.close());
  const which = el("select");
  which.setAttribute("aria-label", tx("Account"));
  for (const a of pops) { const o = el("option", "", a.shown || a.address); o.value = a.address; which.append(o); }
  which.value = address;
  const said = el("p", "p-note");
  said.setAttribute("role", "status");
  const list = el("div", "find-att-list");
  const del = el("button", "", tx("Delete from Server…"));
  const fetch = el("button", "", tx("Fetch at the Next Check"));
  const all = el("button", "", tx("Choose the Ones Eleonora Has"));
  for (const b of [del, fetch, all]) b.type = "button";
  const row = el("div", "p-buttons");
  row.append(all, fetch, del);
  dialog.append(x, el("h2", "", tx("Mail on Server")), which, said, list, row);
  const size = (n) => (n < 1048576 ? `${Math.max(1, Math.round(n / 1024))} KB` : `${(n / 1048576).toFixed(1)} MB`);
  let items = [];
  const chosen = () => items.filter((i) => i.box.checked).map((i) => i.m.uidl);
  async function load() {
    said.textContent = tx("Signing in to the server and reading the list…");
    list.replaceChildren();
    let got;
    try { got = await invoke("pop3_on_server", { address: which.value }); } catch (err) { said.textContent = String(err); return; }
    const [messages, total] = got;
    said.textContent = tx("{n} messages on the server", { n: number.format(total) }) + (total > messages.length ? ` ${tx("(the newest {n} listed)", { n: number.format(messages.length) })}` : "");
    items = messages.map((m) => {
      const line = el("label", "find-att-item");
      const box = el("input");
      box.type = "checkbox";
      const what = el("div", "find-att-what");
      const state_ = m.here ? tx("in Eleonora") : m.asked ? tx("comes down at the next check") : m.big ? tx("left for its size") : tx("not downloaded yet");
      what.append(el("b", "", m.subject || tx("(no subject)")), el("span", "p-note", ` ${m.from} · ${size(m.size)} · ${state_}`));
      line.append(box, what);
      list.append(line);
      return { m, box };
    });
  }
  which.addEventListener("change", load);
  all.addEventListener("click", () => { for (const i of items) i.box.checked = i.m.here; });
  del.addEventListener("click", async () => {
    const uidls = chosen();
    if (!uidls.length) { said.textContent = tx("Tick the messages first."); return; }
    const notHere = items.filter((i) => i.box.checked && !i.m.here).length;
    const text = notHere ? tx("{n} of them aren't in Eleonora: deleting them from the server loses them for good.", { n: number.format(notHere) }) : tx("Eleonora keeps its own copies.");
    if (!(await askYesNo(tx("Delete {n} messages from the server?", { n: number.format(uidls.length) }), text, tx("Delete from Server"), tx("Cancel")))) return;
    try {
      const gone = await invoke("pop3_delete_on_server", { address: which.value, uidls });
      status(tx("{n} deleted from the server.", { n: number.format(gone) }));
      load();
    } catch (err) { showError("Deleting from the server", err); }
  });
  fetch.addEventListener("click", async () => {
    const uidls = items.filter((i) => i.box.checked && !i.m.here).map((i) => i.m.uidl);
    if (!uidls.length) { said.textContent = tx("Tick messages Eleonora doesn't have yet."); return; }
    try {
      await invoke("pop3_fetch_anyway", { address: which.value, uidls });
      ACTIONS.check?.();
      status(tx("They come down at the next check (checking now)."));
      load();
    } catch (err) { showError("Fetching from the server", err); }
  });
  dialog.addEventListener("close", () => dialog.remove());
  document.body.append(dialog);
  dialog.showModal();
  load();
}

/** Message ▸ Edit Message… (Pandora's; classic Eudora let you change a received message too):
 *  its text edited in a protected frame (no scripts run, no pictures fetched), attachments
 *  taken out or added. The original is kept byte for byte; the edit shows within seconds. */
async function editMessage() {
  const m = current;
  if (!m) { status(tx("Open a message first: Edit Message changes the message shown.")); return; }
  const dialog = el("dialog", "ask edit-message");
  dialog.setAttribute("aria-label", tx("Edit Message"));
  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", "allow-same-origin");
  frame.title = tx("The message's text");
  const esc = (t) => String(t ?? "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  frame.srcdoc = sandboxed(m.html || `<div style="white-space: pre-wrap; font: 13px 'Segoe UI', sans-serif">${esc(m.text || "")}</div>`);
  frame.addEventListener("load", () => { if (frame.contentDocument) frame.contentDocument.designMode = "on"; }, { once: true });
  const files = el("div", "edit-files");
  const keeps = (m.attachments || []).filter((a) => !a.inline).map((a) => {
    const l = el("label", "pp-row pp-check");
    const c = el("input");
    c.type = "checkbox";
    c.checked = true;
    l.append(c, el("span", "", a.name));
    files.append(l);
    return { a, c };
  });
  const added = [];
  const pick = el("input");
  pick.type = "file";
  pick.multiple = true;
  pick.hidden = true;
  const add = el("button", "", tx("Add a File…"));
  add.type = "button";
  add.addEventListener("click", () => pick.click());
  pick.addEventListener("change", async () => {
    for (const f of pick.files) {
      const data = await new Promise((ok) => { const r = new FileReader(); r.onload = () => ok(String(r.result).split(",")[1] || ""); r.readAsDataURL(f); });
      added.push({ name: f.name, mime: f.type || "application/octet-stream", data });
      const l = el("div", "p-note", `+ ${f.name}`);
      files.append(l);
    }
    pick.value = "";
  });
  const save = el("button", "primary", tx("Save the Edit"));
  const cancel = el("button", "", tx("Cancel"));
  for (const b of [save, cancel]) b.type = "button";
  cancel.addEventListener("click", () => dialog.close());
  save.addEventListener("click", async () => {
    const doc = frame.contentDocument;
    if (!doc?.body) return;
    const edit = { html: doc.body.innerHTML, text: doc.body.innerText, keep: keeps.filter((k) => k.c.checked).map((k) => k.a.part), add: added };
    try {
      await invoke("message_edit", { id: m.id, edit });
      dialog.close();
      status(tx("Saving the edit: it shows in a few seconds (the original is kept)."));
      const id = m.id;
      setTimeout(() => { if (current?.id === id) showMessage(id); }, 6000);
    } catch (err) { showError("Saving the edit", err); }
  });
  const side = el("div", "pp-side");
  const buttons = el("div", "p-buttons");
  buttons.append(save, cancel);
  side.append(el("h2", "", tx("Edit Message")), el("p", "p-note", tx("Change the text as you like. Only the copy in this library changes: the mail server keeps the message as it came, and Show the Original brings it back here.")), el("b", "", tx("Attachments")), files, add, pick, buttons);
  dialog.append(frame, side);
  dialog.addEventListener("close", () => dialog.remove());
  document.body.append(dialog);
  dialog.showModal();
}
/** S/MIME: says whether the message came encrypted and whose signature it carries (checked each
 *  time it's shown; `smime` in the core). */
function smimeBar(m) {
  const bar = $("m-smime");
  const s = m.smime;
  bar.hidden = !s;
  if (!s) return;
  const parts = [];
  let warn = false;
  if (s.encrypted) {
    if (s.locked) { parts.push(tx("🔒 Encrypted, and it can't be opened here: {why}.", { why: s.locked })); warn = true; }
    else parts.push(tx("🔒 Encrypted: only you and the people it was sent to can read it."));
  }
  const sig = s.signature;
  let useButton = null;
  if (sig) {
    const who = sig.cert ? `${sig.cert.name}${sig.cert.addresses?.length ? ` <${sig.cert.addresses.join(", ")}>` : ""}` : "";
    if (!sig.cert) {
      parts.push(tx("Signed, but the signature couldn't be checked: {why}.", { why: sig.problem || "" })); warn = true;
    } else if (!sig.intact) {
      parts.push(tx("⚠ The signature doesn't match: {why}.", { why: sig.problem || "" })); warn = true;
    } else if (!sig.sender_matches) {
      parts.push(tx("⚠ Signed by {who}, which isn't the address it's from.", { who })); warn = true;
    } else if (!sig.in_date) {
      parts.push(tx("⚠ Signed by {who} with a certificate that's out of date.", { who })); warn = true;
    } else {
      const until = new Date(sig.cert.not_after * 1000);
      parts.push(tx("✔ Signed by {who}: it wasn't changed after it was signed. Certificate from {issuer}, good until {date}.", { who, issuer: sig.cert.self_signed ? tx("themself (self-signed)") : sig.cert.issuer, date: dateText(until) }));
      parts.push(tx("Eleonora doesn't yet check whether a certificate authority vouches for it."));
      if (sig.differs) {
        parts.push(tx("Another certificate is kept for this address, and it's the one used when you encrypt to them."));
        warn = true;
        useButton = el("button", "", tx("Use This Certificate for Them"));
        useButton.type = "button";
        useButton.addEventListener("click", async () => {
          if (!(await askYesNo(tx("Use This Certificate"), tx("Encrypt to {who} with this message's certificate from now on? Only do this if you know they changed certificates: someone could send a forged signed message to put their own in its place.", { who }), tx("Use It")))) return;
          try { await invoke("smime_use_signer", { id: m.id }); status(tx("From now on, mail you encrypt to them uses this certificate.")); showMessage(m.id); }
          catch (err) { showError(tx("Using the certificate"), err); }
        });
      }
    }
  }
  bar.classList.toggle("warn", warn);
  bar.replaceChildren(el("span", "", parts.join(" ")), ...(useButton ? [useButton] : []));
}

$("m-edited-original").addEventListener("click", async () => {
  const m = current;
  if (!m) return;
  try {
    await invoke("message_show_original", { id: m.id });
    status(tx("Showing the original again in a few seconds (your edit is kept)."));
    setTimeout(() => { if (current?.id === m.id) showMessage(m.id); }, 6000);
  } catch (err) { showError("Showing the original", err); }
});

/** Shred (Shift+Delete, Pandora's): the chosen messages leave for good without waiting in the
 *  Trash, here and on their servers. Always asked first: it can't be undone. */
async function shredSelected() {
  const sel = await selectionByFolder();
  if (!sel || !sel.count) return;
  const what = sel.count > 1 ? tx("{n} messages", { n: number.format(sel.count) }) : tx("this message");
  if (!(await askYesNo(tx("Delete permanently?"), tx("Shred {what}? It skips the Trash and is deleted from the mail server too. This can't be undone.", { what }), tx("Shred"), tx("Cancel")))) return;
  try {
    let gone = 0;
    for (const [from, ids] of sel.groups) gone += await invoke("shred_messages", { ids, from });
    status(tx("Shredded {n}: deleted for good.", { n: number.format(gone) }));
    await afterMove();
    recountAfterChange();
  } catch (err) {
    showError("Shredding messages", err);
  }
}

/** Edit ▸ Undo (Ctrl+Z, the menu's key) acts where the cursor is: the typing, pasting, or
 *  formatting in a message being written or a text box, else the last move or delete. */
function undoHere() {
  const writing = activeComposer();
  if (writing) { writing.contentWindow.composeAction?.("undo"); return; }
  const f = document.activeElement;
  if (f && (f.tagName === "INPUT" || f.tagName === "TEXTAREA" || f.isContentEditable)) { document.execCommand("undo"); return; }
  undo();
}

/** Edit ▸ Redo: does again what Undo took back, where the cursor is (as undoHere). */
function redoHere() {
  const writing = activeComposer();
  if (writing) { writing.contentWindow.composeAction?.("redo"); return; }
  const f = document.activeElement;
  if (f && (f.tagName === "INPUT" || f.tagName === "TEXTAREA" || f.isContentEditable)) { document.execCommand("redo"); return; }
  redo();
}

async function redo() {
  const last = redoStack.pop();
  if (!last) { status("Nothing to redo."); return; }
  try {
    for (const g of last.groups) await invoke("move_messages", { ids: g.ids, from: g.from, to: g.to });
    undoStack.push(last);
    if (undoStack.length > UNDO_STEPS) undoStack.shift();
    status(`Done again (${last.what}).`);
    await reloadList();
  } catch (err) {
    showError("Redo", err);
  }
}

async function undo() {
  const last = undoStack.pop();
  if (!last) { status("Nothing to undo."); return; }
  try {
    for (const g of last.groups || [{ ids: last.ids, from: last.from, to: last.to }]) {
      await invoke("move_messages", { ids: g.ids, from: g.to, to: g.from });
    }
    redoStack.push({ groups: last.groups || [{ ids: last.ids, from: last.from, to: last.to }], what: last.what });
    status(`Undone (${last.what}).`);
    await reloadList();
  } catch (err) {
    showError("Undo", err);
  }
}

/** The folder the user is in: the open mailbox, else the folder of the message shown. */
function currentFolderId() {
  const list = state.list;
  if (!list) return null;
  if (list.kind === "folder" && list.folders?.length) return list.folders[0];
  return list.rows?.get(state.selected)?.labels?.[0]?.[0] ?? null;
}

/**
 * The mailbox chooser (Transfer To, Copy To, Open Mailbox): resolves to a folder, or null. A tree
 * like the sidebar's. Only one branch is open at a time; typing filters it (matches with the
 * folders above them). Keys: ↑ ↓ move, → opens / goes in, ← closes / goes up, Enter chooses.
 */
/** Chooses a mailbox. `opts` (moving a mailbox): `account` = only that account's tree, `skip` =
 *  a folder path left out with what's inside it, `top` = the account itself can be chosen (its
 *  top level: the target is `{ top: true }`). The Online Archive is never offered then. */
function pickFolder(title, okLabel = "OK", opts = {}) {
  return new Promise((resolve) => {
    const dialog = $("pick");
    $("pick-title").textContent = title;
    $("pick-ok").textContent = okLabel;
    // the tree: each account, its folders as the sidebar shows them (a folder and its Online
    // Archive twin are one choice: the mailbox's own, never moving mail out of the archive)
    const nodes = new Map();
    const roots = [];
    const byId = new Map(state.folders.map((f) => [f.id, f]));
    const own = state.accounts.accounts.filter((a) => a.kind !== "graph-shared");
    const shared = state.accounts.accounts.filter((a) => a.kind === "graph-shared");
    // Mailboxes mode: one tree, the joined mailboxes; choosing one files into this computer's
    // mailbox of that name (made when it's first used)
    if (mailboxesOn() && !opts.account) {
      const mbx = state.mailboxes.account;
      const root = { key: "#mbx", name: "Mailboxes", iconName: "inbox", account: { shown: "Mailboxes" }, parent: null, children: [], target: null, count: 0, text: "mailboxes" };
      nodes.set(root.key, root);
      roots.push(root);
      const add = (treeNode, parent) => {
        for (const c of mailboxOrder(treeNode)) {
          const local = c.folders.map((id) => byId.get(id)).find((f) => f && f.account_id === mbx);
          const node = {
            key: c.key, name: c.name, account: root.account, parent, children: [], count: c.messages, unread: c.unread,
            target: local ? { ...local, shown: c.path } : { id: null, mailboxPath: c.path, path: c.path, shown: c.path, account_id: mbx },
            text: `mailboxes › ${c.path}`.toLowerCase(),
          };
          nodes.set(node.key, node);
          parent.children.push(node);
          add(c, node);
        }
      };
      add(mailboxesTree(), root);
    }
    const accounts = opts.account ? state.accounts.accounts.filter((a) => a.id === opts.account) : mailboxesOn() ? shared : [...own, ...shared];
    const leftOut = (path) => opts.account && ((opts.skip && (path === opts.skip || path.startsWith(`${opts.skip}/`))) || path.startsWith("Online Archive"));
    for (const a of accounts) {
      const tree = folderTree(a);
      const root = {
        key: `#${a.id}`, name: opts.top ? `${a.shown} (top level)` : a.shown, iconName: "envelope", account: a, parent: null, children: [],
        target: opts.top ? { top: true, account_id: a.id, shown: "the top level" } : null, count: a.messages, text: a.shown.toLowerCase(),
      };
      nodes.set(root.key, root);
      roots.push(root);
      const add = (treeNode, parent) => {
        const children = [...treeNode.children.values()].sort((x, y) => x.name.localeCompare(y.name, undefined, { numeric: true, sensitivity: "base" }));
        for (const c of children) {
          if (leftOut(c.path)) continue;
          const folders = c.folders.map((id) => byId.get(id)).filter(Boolean);
          const f = folders.find((x) => !x.path.startsWith("Online Archive/")) || folders[0] || null;
          const node = {
            key: c.key, name: c.name, account: a, parent, children: [], count: c.messages, unread: c.unread,
            target: f ? { ...f, shown: c.path } : null, text: `${a.shown} › ${c.path}`.toLowerCase(),
          };
          nodes.set(node.key, node);
          parent.children.push(node);
          add(c, node);
        }
      };
      add(tree, root);
    }
    const ancestors = (node) => {
      const out = [];
      for (let n = node.parent; n; n = n.parent) out.push(n);
      return out;
    };
    // where it starts: the current folder, its branch open (else the current account)
    const here = opts.account ? null : state.folders.find((f) => f.id === currentFolderId());
    // (moving a mailbox: starting at the folder it's in now)
    const startKey = opts.account && opts.skip?.includes("/") ? `#${opts.account}/${opts.skip.slice(0, opts.skip.lastIndexOf("/"))}` : null;
    let cur = (startKey && nodes.get(startKey)) || (here && nodes.get(folderKey(here))) || (here && nodes.get(`#${here.account_id}`)) || roots[0];
    let open = new Set();
    const openOnly = (node) => {
      open = new Set([...ancestors(node), node].filter((n) => n.children.length).map((n) => n.key));
    };
    const close = (node) => {
      for (const k of [...open]) if (k === node.key || k.startsWith(`${node.key}/`)) open.delete(k);
    };
    // moving a mailbox is done by hand: only the account's own folders show, nothing opens by
    // itself, a click only chooses, the arrow opens or closes one folder without closing the
    // others, and the list scrolls only when you move with the keys
    const manual = !!opts.manual;
    let scrollTo = !manual;
    if (manual) { cur = null; open = new Set(roots.map((r) => r.key)); }
    if (cur && !manual) openOnly(cur.parent || cur);
    if (cur && cur.parent && !manual) open.delete(cur.key);
    // only the tree the message is in shows at first; one row shows the other accounts, and
    // typing searches every one
    let home = cur;
    while (home?.parent) home = home.parent;
    let others = roots.length <= 1 || !home;
    const othersRow = { key: "#others", name: `Other accounts (${roots.length - 1})`, iconName: "ellipsis", parent: null, children: [], target: null, count: 0, others: true };
    // hovering over a folder with folders inside opens it after two seconds, as classic Eudora's
    // Transfer menu did
    let hoverTimer = 0;
    // what shows: the open branch, or with words typed, every match and the folders above it
    let visible = [];
    const show = () => {
      const words = $("pick-filter").value.toLowerCase().split(/\s+/).filter(Boolean);
      visible = [];
      let shownSet = null;
      if (words.length) {
        shownSet = new Set();
        for (const n of nodes.values()) {
          if (words.every((w) => n.text.includes(w))) for (const x of [n, ...ancestors(n)]) shownSet.add(x.key);
        }
      }
      const walk = (list, depth) => {
        for (const n of list) {
          if (shownSet && !shownSet.has(n.key)) continue;
          visible.push({ n, depth });
          const expanded = shownSet ? n.children.some((c) => shownSet.has(c.key)) : open.has(n.key);
          if (expanded) walk(n.children, depth + 1);
        }
      };
      walk(shownSet || others ? roots : [home], 0);
      if (!shownSet && !others) visible.push({ n: othersRow, depth: 0 });
      if (shownSet && (!cur || !shownSet.has(cur.key) || !words.every((w) => cur.text.includes(w)))) {
        cur = visible.find((v) => v.n.target && words.every((w) => v.n.text.includes(w)))?.n || visible[0]?.n || null;
      }
      $("pick-list").replaceChildren(...visible.map(({ n, depth }) => {
        const row = el("div", `folder${n.parent ? "" : " account"}${n === cur ? " on" : ""}${n.target || !n.parent ? "" : " pick-parent"}`);
        row.style.setProperty("--depth", depth);
        const expanded = shownSet ? n.children.some((c) => shownSet.has(c.key)) : open.has(n.key);
        const twist = el("span", "twist");
        if (n.children.length) twist.append(icon(expanded ? "chevron-down" : "chevron-right"));
        twist.addEventListener("click", (e) => {
          e.stopPropagation();
          cur = n;
          if (open.has(n.key)) close(n); else if (manual) open.add(n.key); else openOnly(n);
          show();
        });
        const count = el("span", "f-count");
        count.append(el("span", "f-total", n.count ? number.format(n.count) : ""));
        if (n.unread) count.append(el("b", "f-unread", `(${number.format(n.unread)})`));
        row.append(twist, icon(n.iconName || folderIcon(n.name, expanded && n.children.length)), el("span", "f-name", n.name), count);
        if (n.others) {
          row.title = "Show every account's mailboxes";
          row.addEventListener("click", () => { others = true; cur = home; show(); });
          return row;
        }
        row.title = n.parent ? `${n.account.shown} › ${n.target?.shown || n.key.slice(n.key.indexOf("/") + 1)}` : accountTip(n.account);
        row.addEventListener("mouseenter", () => {
          clearTimeout(hoverTimer);
          if (manual || !n.children.length || open.has(n.key) || $("pick-filter").value) return;
          hoverTimer = setTimeout(() => { cur = n; openOnly(n); show(); }, 2000);
        });
        row.addEventListener("mouseleave", () => clearTimeout(hoverTimer));
        // a click picks it and opens it (one branch at a time; when moving a mailbox, only picks
        // it); a double-click chooses it
        row.addEventListener("click", () => {
          cur = n;
          if (!manual && n.children.length && !open.has(n.key)) openOnly(n);
          show();
        });
        row.addEventListener("dblclick", () => { if (n.target) done(n.target); });
        return row;
      }));
      $("pick-ok").disabled = !cur?.target;
      if (scrollTo) $("pick-list").querySelector(".folder.on")?.scrollIntoView({ block: "nearest" });
      scrollTo = !manual;
    };
    const done = async (folder) => {
      clearTimeout(hoverTimer);
      dialog.onclose = null;
      dialog.close();
      // a joined mailbox this computer doesn't have yet: made now, under that name
      if (folder && folder.id == null && folder.mailboxPath) {
        try {
          const id = await invoke("mailbox_folder", { path: folder.mailboxPath });
          await refresh(true);
          folder = { ...folder, id };
        } catch (err) { showError("Making the mailbox", err); folder = null; }
      }
      resolve(folder);
    };
    $("pick-filter").value = "";
    $("pick-filter").oninput = () => { scrollTo = true; show(); };
    $("pick-filter").onkeydown = (e) => {
      if (e.key.startsWith("Arrow") || e.key === "Enter") scrollTo = true;
      const at = visible.findIndex((v) => v.n === cur);
      const typing = $("pick-filter").value !== "";
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const next = visible[Math.max(0, Math.min(visible.length - 1, at + (e.key === "ArrowDown" ? 1 : -1)))];
        if (next) { cur = next.n; show(); }
      } else if (e.key === "ArrowRight" && !typing && cur?.children.length) {
        e.preventDefault();
        if (!open.has(cur.key)) { if (manual) open.add(cur.key); else openOnly(cur); }
        else cur = cur.children[0];
        show();
      } else if (e.key === "ArrowLeft" && !typing && cur) {
        e.preventDefault();
        if (open.has(cur.key)) close(cur);
        else if (cur.parent) { cur = cur.parent; }
        show();
      } else if (e.key === "Enter" && cur?.others) {
        e.preventDefault();
        others = true; cur = home; show();
      } else if (e.key === "Enter" && cur) {
        e.preventDefault();
        if (cur.target) done(cur.target);
        else if (cur.children.length) { if (open.has(cur.key)) close(cur); else if (manual) open.add(cur.key); else openOnly(cur); show(); }
      }
    };
    $("pick-ok").onclick = () => { if (cur?.target) done(cur.target); };
    $("pick-cancel").onclick = () => done(null);
    dialog.onclose = () => resolve(null);
    show();
    dialog.showModal();
    $("pick-filter").focus();
  });
}

async function transfer() {
  // (Ctrl+Shift+V in the Outlook, Gmail, and Yahoo looks: in a reply being written here, paste as plain text)
  const writing = activeComposer();
  if (writing) { writing.contentWindow.composeAction?.("transfer"); return; }
  if (!state.list || selectionCount() === 0) { status("Choose a message first."); return; }
  const f = await pickFolder("Transfer To", "Transfer");
  if (f) moveSelected(f.id, `to ${f.shown}`);
}

/** Asks for a new mailbox: which account (the open mailbox's first) and its name. */
function askNewMailbox(title) {
  return new Promise((resolve) => {
    const dialog = $("newbox");
    $("newbox-title").textContent = title;
    const here = state.list?.folders?.length ? state.folders.find((f) => f.id === state.list.folders[0])?.account_id : null;
    // (Mailboxes mode: a new mailbox is this computer's, for every account)
    const start = mailboxesOn() && state.mailboxes.account ? state.mailboxes.account : here;
    options($("newbox-account"), state.accounts.accounts.map((a) => [String(a.id), a.shown]), String(start ?? state.accounts.accounts[0]?.id ?? ""));
    $("newbox-name").value = "";
    const finish = (value) => {
      $("newbox-ok").onclick = $("newbox-cancel").onclick = $("newbox-name").onkeydown = null;
      dialog.close();
      resolve(value);
    };
    const ok = () => {
      const path = $("newbox-name").value.trim();
      if (!path) { $("newbox-name").focus(); return; }
      finish({ account: Number($("newbox-account").value), path });
    };
    $("newbox-ok").onclick = ok;
    $("newbox-cancel").onclick = () => finish(null);
    $("newbox-name").onkeydown = (e) => { if (e.key === "Enter") ok(); };
    dialog.onclose = () => resolve(null);
    dialog.showModal();
    $("newbox-name").focus();
  });
}

/** Mailbox ▸ New… (classic's) and Transfer ▸ New… (makes it, then moves the selection there). */
/** The menu's Rename / Delete Mailbox and Remove Account: they act
 *  on the mailbox (or account) open in the list. */
function openMailboxDo(what) {
  const m = /^#(\d+)(?:\/(.+))?$/.exec(state.list?.key || "");
  const account = m && state.accounts?.accounts.find((x) => x.id === Number(m[1]));
  if (what === "remove") {
    if (account && account.kind !== "dav") return removeAccount(account);
    // (nothing of an account open: Settings ▸ Accounts lists every account with its Remove… button)
    return openPrefs("accounts");
  }
  const path = m?.[2] || "";
  const f = account && path && !path.startsWith("#") && state.folders.find((x) => x.account_id === account.id && x.path === path);
  if (!f) { status(`Open the mailbox first (click it in the list of mailboxes on the left), then choose ${what === "rename" ? "Rename" : "Delete"} again.`); return; }
  if (specialFolder(path)) { status(`${path} is one of the server's own mailboxes: it can't be ${what === "rename" ? "renamed" : "deleted"}.`); return; }
  return what === "rename" ? renameMailbox(f, state.list.key) : deleteMailbox(f, state.list.key);
}

async function newMailbox(thenMove) {
  if (thenMove && (!state.list || selectionCount() === 0)) { status("Choose a message first."); return; }
  const made = await askNewMailbox(thenMove ? "Transfer to a New Mailbox" : "New Mailbox");
  if (!made) return;
  try {
    const id = await invoke("folder_create", made);
    await refresh(true);
    if (thenMove) moveSelected(id, `to ${made.path}`);
    else status(`Made the mailbox ${made.path}.`);
  } catch (err) {
    showError("Making the mailbox", err);
  }
}

async function copyTo() {
  if (!state.list || selectionCount() === 0) { status("Choose a message first."); return; }
  const f = await pickFolder("Copy To", "Copy");
  if (f) copySelected(f.id, f.shown);
}

/** Copies the chosen messages into a folder (`to`: its id, or the ids of a mailbox shown as one:
 *  each message to the one in its own account, as moveSelected). */
async function copySelected(to, shown) {
  try {
    const choices = Array.isArray(to) ? to : [to];
    const accountOf = (id) => state.folders.find((f) => f.id === id)?.account_id;
    const items = await selectedItems();
    if (!items.length || !(await confirmMany(items.length, "Copy"))) return;
    const groups = new Map();
    for (const i of items) {
      const t = choices.find((c) => accountOf(c) === accountOf(i.from)) ?? choices[0];
      if (!groups.has(t)) groups.set(t, []);
      groups.get(t).push(i.id);
    }
    let n = 0;
    for (const [t, ids] of groups) n += await invoke("copy_messages", { ids, to: t });
    status(n ? `Copied ${items.length > 1 ? `${number.format(n)} messages ` : ""}to ${shown}.` : `Already in ${shown}.`);
    refresh(true);
  } catch (err) {
    showError("Copying the message", err);
  }
}

async function openMailbox() {
  const f = await pickFolder("Open Mailbox", "Open");
  if (!f) return;
  const key = folderKey(f);
  // open the account and the folders above it, so it shows in the sidebar
  const parts = key.split("/");
  for (let i = 1; i < parts.length; i++) state.open.add(parts.slice(0, i).join("/"));
  state.open.add("#accounts");
  if (state.organize !== "folders") { state.organize = "folders"; store.set("organize", "folders"); applySkin(); }
  renderSidebar();
  openView(key);
}

async function showDrafts() {
  try {
    const drafts = await invoke("drafts");
    // Replies to review: what AI agents and Draft with AI wrote, first (docs/AI.md)
    let review = [];
    try { review = await invoke("ai_review"); } catch { /* (none) */ }
    const byAi = new Map(review.map((r) => [r.id, r.ai]));
    drafts.sort((a, b) => (byAi.has(b.id) ? 1 : 0) - (byAi.has(a.id) ? 1 : 0));
    const list = $("drafts-list");
    const heading = review.length ? [el("p", "p-note", `Replies to review: ${review.length} written by AI (✨), for you to send, change, or delete. Nothing was sent.`)] : [];
    list.replaceChildren(...heading, ...(drafts.length ? drafts.map((d) => {
      const row = el("div", "draft-row");
      const ai = byAi.get(d.id);
      const by = ai ? `✨ ${ai.model || ai.agent} · ` : "";
      const open = el("button", "pick-row", `${by}${d.draft.subject || "(no subject)"} · to ${d.draft.to || "nobody yet"} · ${whenText(d.saved * 1000)}`);
      if (ai) open.title = `Written by AI: ${ai.model || "a model it didn't name"}${ai.provider ? ` (${ai.provider})` : ""}, through ${ai.agent}${ai.task ? `, for ${ai.task}` : ""}`;
      open.addEventListener("click", () => { $("drafts-box").close(); invoke("open_compose", { mode: "draft", id: d.id }); });
      const remove = el("button", "", "Delete");
      remove.addEventListener("click", async () => { await invoke("delete_draft", { id: d.id }); showDrafts(); });
      row.append(open, remove);
      return row;
    }) : [el("p", "p-note", "No saved drafts.")]));
    if (!$("drafts-box").open) $("drafts-box").showModal();
  } catch (err) {
    showError("Reading the drafts", err);
  }
}
$("drafts-close").addEventListener("click", () => $("drafts-box").close());

// ---- the AI mark above a message an AI wrote (docs/AI.md: only the user sees it, never in what's
// sent; traced to the log)
async function showAiMark(id) {
  const bar = $("m-ai");
  bar.hidden = true;
  bar.dataset.for = String(id);
  let mark = null;
  try { mark = await invoke("ai_mark_message", { id }); } catch { return; }
  if (!mark || bar.dataset.for !== String(id)) return;
  const when = whenText(mark.created * 1000);
  const who = `${mark.model || "a model it didn't name"}${mark.provider ? ` (${mark.provider})` : ""}`;
  const line = el("span", "", `✨ Written by AI: ${who}, through ${mark.agent}, ${when}${mark.task ? `, for ${mark.task}` : ""}; ${mark.edited ? "you changed it before it went" : "sent as it was written"}. Only you see this.`);
  const log = el("button", "", "Show in the Log");
  log.addEventListener("click", async () => {
    try {
      const lines = await invoke("ai_mark_log", { mark: mark.id });
      const text = lines.length
        ? lines.map((l) => `${whenText(l.at * 1000)}  ${l.client_name || "Eleonora"}  ${l.method}${l.allowed ? "" : " (refused)"}: ${l.detail}`).join("\n")
        : "The log has no line for it (it was written before the log kept them).";
      await tell("What the AI did", text);
    } catch (err) { showError("Reading the log", err); }
  });
  bar.replaceChildren(line, document.createTextNode(" "), log);
  bar.hidden = false;
}

// ---- Settings ▸ AI models and agents (docs/AI.md: bring your own model; the connector)
async function renderPrefAi() {
  let o;
  try { o = await invoke("ai_providers"); } catch (err) { $("p-ai-list").textContent = `Couldn't read it: ${err}`; return; }
  const presets = o.presets || [];
  if (!$("p-ai-preset").options.length) {
    options($("p-ai-preset"), [["", "(type your own)"], ...presets.map((p, i) => [String(i), p.name])], "");
    $("p-ai-preset").addEventListener("change", () => {
      const p = presets[Number($("p-ai-preset").value)];
      if (!p) return;
      $("p-ai-name").value = p.name;
      $("p-ai-kind").value = p.kind;
      $("p-ai-url").value = p.base_url;
      $("p-ai-model").value = p.model;
      $("p-ai-key").focus();
    });
  }
  $("p-ai-list").replaceChildren(...(o.providers.length ? o.providers.map((p, i) => {
    const row = el("div", "p-api-client");
    const who = el("div", "p-who");
    // (Test's answer, or why not, said here in the row: the status bar is behind Settings)
    const said = el("div", "p-kind p-ai-test");
    said.setAttribute("role", "status");
    said.setAttribute("aria-live", "polite");
    who.append(
      el("div", "p-address", `${p.name}${i === 0 ? " (used by Draft with AI)" : ""}`),
      el("div", "p-kind", `${p.model || "(no model named)"} · ${p.kind === "anthropic" ? "Anthropic" : "OpenAI-compatible"} · ${p.local ? "on this computer: nothing leaves it" : "another company's computers"} · ${p.has_key ? "key kept" : p.local ? "no key needed" : "no key yet: Edit to add it"}`),
      el("div", "p-kind", p.base_url),
      said,
    );
    row.append(who);
    const test = el("button", "f-small", "Test");
    test.addEventListener("click", async () => {
      test.disabled = true;
      said.classList.remove("p-bad");
      const started = Date.now();
      const tick = () => { said.textContent = `Asking ${p.name}… ${Math.round((Date.now() - started) / 1000)} s`; };
      tick();
      const timer = setInterval(tick, 1000);
      try {
        const answer = await invoke("ai_provider_test", { id: p.id });
        said.textContent = `It answered in ${((Date.now() - started) / 1000).toFixed(1)} s: “${String(answer).trim().slice(0, 200)}”`;
      } catch (err) {
        said.textContent = `It didn't answer: ${err}`;
        said.classList.add("p-bad");
      } finally {
        clearInterval(timer);
        test.disabled = false;
      }
    });
    const edit = el("button", "f-small", "Edit");
    edit.addEventListener("click", () => editAiProvider(p));
    row.append(test, edit);
    if (i > 0) {
      const first = el("button", "f-small", "Use This One");
      first.title = "Draft with AI uses the first in the list";
      first.addEventListener("click", async () => {
        try { await invoke("ai_provider_save", { provider: p, key: null, first: true }); renderPrefAi(); } catch (err) { said.textContent = `Not changed: ${err}`; said.classList.add("p-bad"); }
      });
      row.append(first);
    }
    const remove = el("button", "f-small", "Remove");
    remove.addEventListener("click", async () => {
      if (!(await askYesNo("Remove model", `Remove ${p.name} and its key from this computer?`, "Remove"))) return;
      try { await invoke("ai_provider_remove", { id: p.id }); renderPrefAi(); } catch (err) { said.textContent = `Not removed: ${err}`; said.classList.add("p-bad"); }
    });
    row.append(remove);
    return row;
  }) : [el("p", "p-note", "No model yet: choose one under Start from, add its key, and Add Model.")]));
  // what an AI app's MCP settings need to start the connector
  invoke("cli_path").then((cli) => {
    $("p-ai-connector").textContent = JSON.stringify({ mcpServers: { eleonora: { command: cli, args: ["mcp"] } } }, null, 2);
  }).catch(() => { $("p-ai-connector").textContent = JSON.stringify({ mcpServers: { eleonora: { command: "eleonora-cli", args: ["mcp"] } } }, null, 2); });
}
// Edit: the form below the list takes the model's values (its key box empty: left empty, the key
// kept stays), and Save Changes keeps them under the same model
let aiEditing = null;
function editAiProvider(p) {
  aiEditing = p;
  $("p-ai-preset").value = "";
  $("p-ai-name").value = p.name;
  $("p-ai-kind").value = p.kind;
  $("p-ai-url").value = p.base_url;
  $("p-ai-model").value = p.model;
  $("p-ai-key").value = "";
  $("p-ai-key").placeholder = p.has_key ? "(kept: leave empty to keep it, or paste a new one)" : p.local ? "(none needed on this computer)" : "Paste its key";
  $("p-ai-save").textContent = "Save Changes";
  $("p-ai-cancel").hidden = false;
  $("p-ai-said").textContent = `Changing ${p.name}.`;
  $(p.has_key || p.local ? "p-ai-name" : "p-ai-key").focus();
}
function stopEditingAi() {
  aiEditing = null;
  for (const id of ["p-ai-name", "p-ai-url", "p-ai-model", "p-ai-key"]) $(id).value = "";
  $("p-ai-key").placeholder = "(none for a model on this computer)";
  $("p-ai-preset").value = "";
  $("p-ai-save").textContent = "Add Model";
  $("p-ai-cancel").hidden = true;
}
$("p-ai-cancel").addEventListener("click", () => { stopEditingAi(); $("p-ai-said").textContent = ""; });
$("p-ai-save").addEventListener("click", async () => {
  const editing = aiEditing;
  const provider = { id: editing?.id || "", name: $("p-ai-name").value, kind: $("p-ai-kind").value, base_url: $("p-ai-url").value, model: $("p-ai-model").value };
  const said = $("p-ai-said");
  said.classList.remove("p-bad");
  try {
    // (kept in its place in the list when changed; a new one goes last)
    await invoke("ai_provider_save", { provider, key: $("p-ai-key").value || null, first: false });
    stopEditingAi();
    said.textContent = editing ? `${provider.name} changed. Test checks it answers.` : `${provider.name} added. Test checks it answers.`;
    renderPrefAi();
  } catch (err) {
    said.textContent = `${editing ? "Not changed" : "Not added"}: ${err}`;
    said.classList.add("p-bad");
  }
});
$("p-ai-copy").addEventListener("click", async () => {
  try { await navigator.clipboard.writeText($("p-ai-connector").textContent); status("Copied: paste it into the AI app's MCP settings."); } catch (err) { showError("Copying", err); }
});

function viewSource() {
  if (!current) return;
  state.sourceCopy = null;
  setView("source");
  renderBody();
}

// ------------------------------------------------------------------ filters (rules)

const FIELDS = ["From:", "To:", "Cc:", "Subject:", "Reply-To:", "List-Id:", "«Any Header»", "«Any Recipient»", "«From or Any Recipient»", "«Body»", "«Anywhere»", "«Personality»", "«Alias»", "«Age in Days»", "«Status»", "«Attachments»", "«Attachment Name»", "«Mailbox»", "«Spam Filter»", "«Sender in Address Book»"];
const VERBS = [
  ["contains", "contains"], ["not_contains", "doesn't contain"], ["contains_word", "contains the whole word"], ["not_contains_word", "doesn't contain the whole word"], ["is", "is"], ["is_not", "isn't"],
  ["starts_with", "starts with"], ["ends_with", "ends with"], ["appears", "appears"], ["not_appears", "doesn't appear"],
  ["regex", "matches regex"], ["regex_ignore_case", "matches regex (any case)"], ["greater", "greater than"], ["less", "less than"],
];
const DOES = [
  ["transfer", "Transfer to"], ["copy", "Copy to"], ["delete", "Delete"], ["sort", "Sort with the spam filter"], ["stop", "Skip the rest"],
  ["label", "Label"], ["priority", "Priority"], ["status", "Status"], ["junk", "Junk (spam)"],
  ["subject", "Change subject"], ["forward", "Forward to"], ["redirect", "Redirect to"], ["reply", "Reply with"], ["notify", "Notify me"], ["speak", "Speak"], ["sound", "Play a sound"], ["plugin", "Run a plugin"],
];

const filters = { rules: [], at: -1 };

function options(select, pairs, value) {
  select.replaceChildren(...pairs.map(([v, label]) => { const o = el("option", "", label); o.value = v; return o; }));
  select.value = value;
}

/** A rule's tests in words, its groups in parentheses: "(A and B) or (C and not D)". */
function testsSummary(all, tests, groups) {
  const parts = (tests || []).map((x) => `${x.unless ? "unless " : ""}${x.field} ${VERBS.find((v) => v[0] === x.verb)?.[1] || x.verb} “${x.value}”`);
  for (const g of groups || []) {
    const inner = testsSummary(g.all, g.tests, g.groups);
    if (inner) parts.push(`${g.not ? "not " : ""}(${inner})`);
  }
  return parts.join(all ? " and " : " or ");
}

function ruleSummary(r) {
  const t = testsSummary(r.all, r.tests, r.groups);
  const said = (list) => (list || []).map((x) => x.do === "transfer" || x.do === "copy" ? `${x.do} → ${x.folder}` : x.do).join(", ");
  const otherwise = said(r.otherwise);
  return `${t || "(no tests)"} → ${said(r.actions) || "(nothing)"}${otherwise ? `; otherwise → ${otherwise}` : ""}`;
}

function renderRuleList() {
  const list = $("f-list");
  list.replaceChildren(...filters.rules.map((r, i) => {
    const row = el("label", `f-item${i === filters.at ? " on" : ""}`);
    const on = el("input");
    on.type = "checkbox";
    on.checked = r.enabled;
    on.title = "On / off";
    on.addEventListener("change", () => { r.enabled = on.checked; });
    const text = el("span", "", r.name || "(no name)");
    text.title = ruleSummary(r);
    row.append(on, text);
    row.addEventListener("click", (e) => { if (e.target !== on) { saveEditor(); filters.at = i; renderRuleList(); renderEditor(); } });
    return row;
  }));
  $("f-list").children[filters.at]?.scrollIntoView({ block: "nearest" });
}

/** Rows editing a list of tests (field, verb, value; classic rules also have "unless"),
 *  shared by the Filters and the Mail Filter Rules windows. `changed` runs after any edit. */
function testRows(tests, rerender, withUnless, changed = () => {}) {
  ensureFieldList();
  return tests.map((t, i) => {
    const row = el("div", "f-test");
    if (withUnless) {
      const unless = el("label", "f-unless");
      const u = el("input");
      u.type = "checkbox";
      u.checked = t.unless;
      u.addEventListener("change", () => { t.unless = u.checked; changed(); });
      unless.append(u, document.createTextNode(" unless"));
      row.append(unless);
    }
    const field = el("input");
    field.setAttribute("list", "f-fields");
    field.value = t.field;
    field.title = "Any header by name, custom ones too (X-Whatever:), or «Any Header», «Any Recipient», «From or Any Recipient», «Body», «Anywhere» (every header and the text), «Personality», «Alias» (the alias it was sent to)";
    field.addEventListener("input", () => { t.field = field.value; changed(); });
    const verb = el("select");
    options(verb, VERBS, t.verb);
    verb.addEventListener("change", () => { t.verb = verb.value; changed(); });
    const value = el("input");
    value.value = t.value;
    value.addEventListener("input", () => { t.value = value.value; changed(); });
    const remove = el("button", "f-x", "×");
    remove.title = "Remove";
    remove.addEventListener("click", () => { tests.splice(i, 1); changed(); rerender(); });
    row.append(field, verb, value, remove);
    return row;
  });
}

function ensureFieldList() {
  if ($("f-fields")) return;
  const dl = el("datalist");
  dl.id = "f-fields";
  dl.append(...FIELDS.map((f) => { const o = el("option"); o.value = f; return o; }));
  document.body.append(dl);
}

/** Every header the open message carries (custom ones included) joins the field list, after
 * the usual fields, so a rule can test any of them; any other header can be typed by name. */
async function fieldsFromMessage(id) {
  ensureFieldList();
  const dl = $("f-fields");
  dl.querySelectorAll("option[data-from-message]").forEach((o) => o.remove());
  if (!id || id < 0) return;
  let names = [];
  try {
    names = await invoke("header_names", { id });
  } catch {
    return;
  }
  const have = new Set(FIELDS.map((f) => f.toLowerCase()));
  for (const n of names) {
    const value = `${n}:`;
    if (have.has(value.toLowerCase())) continue;
    have.add(value.toLowerCase());
    const o = el("option");
    o.value = value;
    o.label = tx("In the open message");
    o.dataset.fromMessage = "1";
    dl.append(o);
  }
}

function renderEditor() {
  const r = filters.rules[filters.at];
  $("f-edit").hidden = !r;
  if (!r) return;
  $("f-name").value = r.name;
  $("f-incoming").checked = r.incoming;
  $("f-manual").checked = r.manual;
  $("f-outgoing").checked = r.outgoing;
  $("f-all").value = r.all ? "1" : "0";
  r.groups ||= [];
  r.otherwise ||= [];
  $("f-tests").replaceChildren(...testRows(r.tests, renderEditor, true, ruleChanged), ...r.groups.map((g, i) => groupBox(g, r.groups, i, 1)));
  $("f-actions").replaceChildren(...actionRows(r.actions));
  $("f-otherwise").replaceChildren(...actionRows(r.otherwise));
  $("f-otherwise-none").hidden = r.otherwise.length > 0;
  showRuleText();
}

/** A group of tests in parentheses: all / any of them, "doesn't match" (NOT), its own tests and
 *  groups inside it, as deep as wanted. */
function groupBox(g, list, i, depth) {
  g.tests ||= [];
  g.groups ||= [];
  const box = el("fieldset", `f-group${g.not ? " f-group-not" : ""}`);
  box.setAttribute("role", "group");
  const head = el("legend", "f-group-head");
  const match = el("select");
  options(match, [["1", "all of these"], ["0", "any of these"]], g.all ? "1" : "0");
  match.setAttribute("aria-label", tx("Group {n}: matches when", { n: i + 1 }));
  match.addEventListener("change", () => { g.all = match.value === "1"; ruleChanged(); });
  const notLabel = el("label", "f-unless");
  const not = el("input");
  not.type = "checkbox";
  not.checked = !!g.not;
  not.addEventListener("change", () => { g.not = not.checked; box.classList.toggle("f-group-not", g.not); ruleChanged(); });
  notLabel.append(not, document.createTextNode(" " + tx("Doesn't match (NOT)")));
  const remove = el("button", "f-x", "×");
  remove.title = "Remove this group";
  remove.setAttribute("aria-label", tx("Remove group {n}", { n: i + 1 }));
  remove.addEventListener("click", () => { list.splice(i, 1); ruleChanged(); renderEditor(); });
  head.append(document.createTextNode((depth > 1 ? tx("Group inside:") : tx("Group:")) + " "), match, notLabel, remove);
  const addTest = el("button", "f-small", "+ Test");
  addTest.addEventListener("click", () => { g.tests.push(newTest()); ruleChanged(); renderEditor(); });
  const addGroup = el("button", "f-small", "+ Group");
  addGroup.addEventListener("click", () => { g.groups.push(newGroup()); ruleChanged(); renderEditor(); });
  const buttons = el("div", "f-group-buttons");
  buttons.append(addTest, addGroup);
  box.append(head, ...testRows(g.tests, renderEditor, false, ruleChanged), ...g.groups.map((x, k) => groupBox(x, g.groups, k, depth + 1)), buttons);
  return box;
}

const newGroup = () => ({ all: true, not: false, tests: [newTest()], groups: [] });

/** The tests changed: the text form follows (unless it's being typed in). */
function ruleChanged() {
  showRuleText();
}

let ruleTextAsked = 0;
async function showRuleText() {
  const r = filters.rules[filters.at];
  const box = $("f-logic");
  if (!r || document.activeElement === box) return;
  const ask = ++ruleTextAsked;
  try {
    const t = await invoke("rule_text", { rule: r });
    if (ask === ruleTextAsked && document.activeElement !== box) { box.value = t; $("f-logic-note").textContent = ""; }
  } catch { /* (shown again at the next change) */ }
}

$("f-logic-use").addEventListener("click", async () => {
  const r = filters.rules[filters.at];
  if (!r) return;
  try {
    const read = await invoke("rule_parse", { text: $("f-logic").value });
    r.all = read.all;
    r.tests = read.tests;
    r.groups = read.groups;
    $("f-logic").blur();
    renderEditor();
    $("f-logic-note").textContent = "The tests above now say this.";
  } catch (err) {
    $("f-logic-note").textContent = tx("Couldn't read it: {why}", { why: String(err) });
  }
});
$("f-logic").addEventListener("keydown", (e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); $("f-logic-use").click(); } });

/** Rows editing a list of actions (a rule's Then or its Otherwise). */
function actionRows(list) {
  const r = filters.rules[filters.at];
  return list.map((a, i) => {
    const row = el("div", "f-action");
    const does = el("select");
    options(does, DOES, a.do);
    does.addEventListener("change", () => {
      const next = { do: does.value };
      if (["transfer", "copy"].includes(next.do)) { next.account = a.account ?? null; next.folder = a.folder ?? ""; }
      if (next.do === "label") next.label = "";
      if (next.do === "priority") next.level = 3;
      if (next.do === "status") next.status = "";
      if (next.do === "subject") next.text = "^";
      if (["forward", "redirect"].includes(next.do)) next.to = "";
      if (next.do === "reply") next.with = "";
      if (next.do === "plugin") { next.plugin = ""; next.command = ""; }
      if (next.do === "speak") { next.who = true; next.subject = true; }
      if (next.do === "sound") next.file = "";
      list[i] = next;
      renderEditor();
    });
    row.append(does);
    if (a.do === "transfer" || a.do === "copy") {
      const where = el("button", "f-folder", a.folder ? `${a.account ? a.account + " › " : ""}${a.folder}` : "Choose a mailbox…");
      where.addEventListener("click", async () => {
        const f = await pickFolder(a.do === "copy" ? "Copy To" : "Transfer To");
        if (!f) return;
        const acct = state.accounts.accounts.find((x) => x.id === f.account_id);
        a.account = acct?.address || null;
        a.folder = f.path;
        renderEditor();
      });
      row.append(where);
    }
    // what the other actions need: a label, a priority, a status, words or addresses
    const choose = (pairs, value, set) => {
      const s = el("select");
      options(s, pairs, value);
      s.addEventListener("change", () => set(s.value));
      row.append(s);
    };
    const text = (value, placeholder, set, title = "") => {
      const t = el("input", "f-value");
      t.value = value ?? "";
      t.placeholder = placeholder;
      t.title = title;
      t.addEventListener("input", () => set(t.value));
      row.append(t);
    };
    if (a.do === "label") {
      const names = (state.labelDefs || []).map((l) => [l.name, l.name]);
      if (a.label && !names.some(([n]) => n === a.label)) names.push([a.label, a.label]);
      choose([["", "(choose a label)"], ...names], a.label || "", (v) => { a.label = v; });
    } else if (a.do === "priority") {
      choose([["1", "Highest"], ["2", "High"], ["3", "Normal"], ["4", "Low"], ["5", "Lowest"], ["-1", "Raise"], ["-2", "Lower"]], String(a.level ?? 3), (v) => { a.level = Number(v); });
    } else if (a.do === "status") {
      // (Pandora's "Not …" statuses only in its look, or on a rule that already sets one)
      const statusChoices = [["", "(choose)"], ["unread", "Unread"], ["read", "Read"], ["replied", "Replied"], ["forwarded", "Forwarded"], ["redirected", "Redirected"]];
      if (state.skin === "pandora" || (a.status || "").toLowerCase().startsWith("not ")) {
        statusChoices.push(["not replied", "Not Replied"], ["not forwarded", "Not Forwarded"], ["not redirected", "Not Redirected"]);
      }
      choose(statusChoices, (a.status || "").toLowerCase(), (v) => { a.status = v; });
    } else if (a.do === "subject") {
      text(a.text, "New subject (^ = the old one)", (v) => { a.text = v; }, "^ stands for the subject it had: \"[Client] ^\"");
    } else if (a.do === "forward" || a.do === "redirect") {
      text(a.to, "To (addresses)", (v) => { a.to = v; }, "Sent at once through the Out mailbox; never for automatic, bulk or list mail");
    } else if (a.do === "reply") {
      text(a.with, "Reply text, or a classic stationery file", (v) => { a.with = v; }, "At most one reply a day to the same sender; never to automatic, bulk or list mail");
    } else if (a.do === "speak") {
      // classic Eudora's Speak: who it's from and / or its subject, with the speech chosen in
      // Settings ▸ Accessibility and sound ▸ Read aloud and voices
      choose([["both", "who it's from and its subject"], ["who", "who it's from"], ["subject", "its subject"]], a.who && a.subject ? "both" : a.who ? "who" : "subject", (v) => { a.who = v !== "subject"; a.subject = v !== "who"; });
    } else if (a.do === "sound") {
      const b = el("button", "f-folder", a.file ? a.file.split(/[\\/]/).pop() : "The new-mail sound");
      b.title = a.file || "The sound chosen in Settings ▸ Accessibility and sound ▸ New mail sound; click for a sound file of your own";
      b.addEventListener("click", async () => {
        let chosen;
        try { chosen = await invoke("pick_paths", { what: "file", title: "A sound for this rule", kind: "sound" }); } catch { /* (canceled) */ }
        a.file = chosen?.[0] || "";
        renderEditor();
      });
      row.append(b);
    } else if (a.do === "plugin") {
      const actions = state.plugins.flatMap((p) => p.manifest.rule_actions.map((c) => [`${p.manifest.id}|${c.id}`, `${p.manifest.name}: ${c.title}`]));
      const now = a.plugin ? `${a.plugin}|${a.command}` : "";
      if (now && !actions.some(([v]) => v === now)) actions.push([now, `${a.plugin}: ${a.command} (not installed)`]);
      choose([["", actions.length ? "(choose)" : "(no plugin offers rule actions)"], ...actions], now, (v) => { [a.plugin, a.command] = v.split("|"); });
    }
    const remove = el("button", "f-x", "×");
    remove.addEventListener("click", () => { list.splice(i, 1); renderEditor(); });
    row.append(remove);
    return row;
  });
}

function saveEditor() {
  const r = filters.rules[filters.at];
  if (!r) return;
  r.name = $("f-name").value;
  r.incoming = $("f-incoming").checked;
  r.manual = $("f-manual").checked;
  r.all = $("f-all").value === "1";
}
$("f-all").addEventListener("change", () => { saveEditor(); ruleChanged(); });

/** Try / Run name the mailbox they act on: the one open in the main window; none open = off, saying
 *  why. */
function labelRuleButtons() {
  const list = state.list;
  const folder = list?.kind === "folder" ? (state.folders || []).find((f) => f.id === list.folders[0]) : null;
  const name = folder ? `${shownPath(folder.path)}${(state.accounts?.accounts || []).length > 1 ? ` (${folder.account})` : ""}` : "";
  for (const [id, verb] of [["f-try", "Try"], ["f-run", "Run"]]) {
    const b = $(id);
    b.textContent = folder ? `${verb} on ${name}` : `${verb} on a Mailbox`;
    b.disabled = !folder;
    b.title = folder
      ? `${verb === "Try" ? "Shows what the rules would do to" : "Runs the rules on"} the mailbox open in the main window: ${name}. To use another, open it in the main window first.`
      : "Open a mailbox in the main window first: these run the rules on the mailbox that's open there.";
  }
}

async function openFilters(newRule) {
  labelRuleButtons();
  try {
    filters.rules = await invoke("rules_get");
  } catch (err) {
    showError("Reading the rules", err);
    return;
  }
  filters.at = filters.rules.length ? 0 : -1;
  if (newRule) {
    filters.rules.push(newRule);
    filters.at = filters.rules.length - 1;
  }
  options($("f-imp-account"), [["", "each message's own account"], ...state.accounts.accounts.filter((a) => a.address).map((a) => [a.address, `${a.shown} (${a.kind_name})`])],
    state.accounts.accounts.find((a) => a.kind === "eudora")?.address || "");
  ensureFieldList();
  fieldsFromMessage(state.messageId);
  $("f-report").textContent = "";
  try {
    $("f-arriving-on").checked = (await invoke("setting", { key: "incoming-rules" })) === "on";
  } catch {
    $("f-arriving-on").checked = false;
  }
  try {
    $("f-make-mailboxes").checked = await invoke("rules_make_mailboxes");
  } catch {
    $("f-make-mailboxes").checked = false;
  }
  renderRuleList();
  renderEditor();
  if (!$("filters").open) $("filters").showModal();
}

$("f-arriving-on").addEventListener("change", async () => {
  try {
    await invoke("set_setting", { key: "incoming-rules", value: $("f-arriving-on").checked ? "on" : "off" });
    $("f-report").textContent = $("f-arriving-on").checked
      ? "Rules marked “Mail arrives” now run on new mail as the download brings it in."
      : "Rules no longer run on arriving mail.";
  } catch (err) {
    $("f-report").textContent = `Not changed: ${err}`;
  }
});

$("f-make-mailboxes").addEventListener("change", async () => {
  try {
    await invoke("rules_make_mailboxes_set", { on: $("f-make-mailboxes").checked });
    $("f-report").textContent = $("f-make-mailboxes").checked
      ? "A rule now makes a mailbox it names when it isn't there (under its plain name: “Business.fol/Clients” becomes Business/Clients)."
      : "Rules no longer make mailboxes: a message whose mailbox isn't there stays where it is.";
  } catch (err) {
    $("f-report").textContent = `Not changed: ${err}`;
  }
});

function newRule(name = "New rule") {
  return { name, enabled: true, incoming: true, outgoing: false, manual: true, all: true, tests: [{ field: "From:", verb: "contains", value: "", unless: false }], groups: [], actions: [{ do: "transfer", account: null, folder: "" }, { do: "stop" }], otherwise: [] };
}

$("f-new").addEventListener("click", () => { saveEditor(); filters.rules.push(newRule()); filters.at = filters.rules.length - 1; renderRuleList(); renderEditor(); $("f-name").select(); });
$("f-del").addEventListener("click", async () => {
  if (filters.at < 0) return;
  if (!(await askYesNo("Delete rule", `Delete the rule “${filters.rules[filters.at].name}”?`, "Delete it"))) return;
  filters.rules.splice(filters.at, 1);
  filters.at = Math.min(filters.at, filters.rules.length - 1);
  renderRuleList();
  renderEditor();
});
for (const [id, step] of [["f-up", -1], ["f-down", 1]]) {
  $(id).addEventListener("click", () => {
    const to = filters.at + step;
    if (filters.at < 0 || to < 0 || to >= filters.rules.length) return;
    saveEditor();
    [filters.rules[filters.at], filters.rules[to]] = [filters.rules[to], filters.rules[filters.at]];
    filters.at = to;
    renderRuleList();
  });
}
$("f-add-test").addEventListener("click", () => { filters.rules[filters.at]?.tests.push({ field: "Subject:", verb: "contains", value: "", unless: false }); renderEditor(); });
$("f-add-group").addEventListener("click", () => { const r = filters.rules[filters.at]; if (!r) return; (r.groups ||= []).push(newGroup()); renderEditor(); });
$("f-add-action").addEventListener("click", () => { filters.rules[filters.at]?.actions.push({ do: "transfer", account: null, folder: "" }); renderEditor(); });
$("f-add-otherwise").addEventListener("click", () => { const r = filters.rules[filters.at]; if (!r) return; (r.otherwise ||= []).push({ do: "label", label: "" }); renderEditor(); });
$("f-name").addEventListener("input", () => { saveEditor(); renderRuleList(); });
$("f-imp-go").addEventListener("click", async () => {
  try {
    // classic Eudora's Filters.pce or Pandora's Filters.xml: what couldn't be carried over is said
    const read = await invoke("rules_import_classic", { path: $("f-imp-path").value, account: $("f-imp-account").value });
    const classic = read.rules;
    saveEditor();
    // a filter that does the same as a rule already here isn't added again (its name and whether
    // it's on don't count), so importing the same Filters.pce twice adds nothing
    const what = (r) => JSON.stringify([r.tests, r.groups || [], r.actions, r.otherwise || [], r.all, r.incoming, r.outgoing, r.manual]);
    const have = new Set(filters.rules.map(what));
    const added = classic.filter((r) => !have.has(what(r)) && have.add(what(r)));
    filters.rules.push(...added);
    filters.at = Math.min(filters.rules.length - added.length, Math.max(filters.rules.length - 1, 0));
    renderRuleList();
    renderEditor();
    $("f-report").textContent = added.length === classic.length
      ? tx("Read {n} classic rules (added at the end; Save to keep them).", { n: classic.length })
      : tx("Read {n} classic rules: {m} added at the end (Save to keep them), {k} left out because the same rule is already here.", { n: classic.length, m: added.length, k: classic.length - added.length });
    if (read.notes.length) $("f-report").textContent += " " + read.notes.join(". ") + ".";
  } catch (err) {
    $("f-report").textContent = `Couldn't read them: ${err}`;
  }
});

function reportText(r, dry) {
  const lines = [`${number.format(r.checked)} messages checked, ${number.format(r.matched)} matched: ${number.format(r.moved)} ${dry ? "would be moved" : "moved"}, ${number.format(r.copied)} copied, ${number.format(r.deleted)} deleted.`];
  const top = r.by_rule.filter(([, n]) => n > 0).sort((a, b) => b[1] - a[1]).slice(0, 6).map(([name, n]) => `${name} (${number.format(n)})`);
  if (top.length) lines.push(`Most: ${top.join(", ")}.`);
  if (r.acted?.length) lines.push(`Also: ${r.acted.map(([w, n]) => `${w} (${n})`).join(", ")}.`);
  if (r.not_done.length) lines.push(`Couldn't: ${r.not_done.map(([w, n]) => `${w} (${n})`).join(", ")}.`);
  if (r.missing_folders.length) lines.push(`Mailboxes not found: ${r.missing_folders.slice(0, 5).join(", ")}.`);
  if (r.sorted?.length) lines.push(`Spam filter: ${r.sorted.map(([c, n]) => `${number.format(n)} ${c}`).join(", ")}.`);
  return lines.join(" ");
}

/** The rules on a selection anywhere (search results too: each message from its own folder). */
async function runRulesOnSelection(dry) {
  const items = (await selectedItems()).filter((i) => i.from != null);
  if (!items.length) { status("Choose a message first."); return null; }
  if (!dry && !(await confirmMany(items.length, "Filter"))) return null;
  status(dry ? "Trying the rules…" : `Running the rules on ${number.format(items.length)} messages…`);
  try {
    const r = await invoke("rules_run_items", { items: items.map((i) => [i.id, i.from]), dryRun: dry });
    status(reportText(r, dry));
    if (!dry && (r.moved || r.deleted)) await reloadList();
    return r;
  } catch (err) {
    showError("Running the rules", err);
    return null;
  }
}

async function runRules(dry, ids = null) {
  const list = state.list;
  if (list?.kind !== "folder") { status("Open a mailbox first: the rules run on a mailbox."); return null; }
  status(dry ? "Trying the rules…" : "Running the rules…");
  try {
    const r = await invoke("rules_run", { folder: list.folders[0], ids, dryRun: dry });
    status(reportText(r, dry));
    if (!dry && (r.moved || r.deleted)) await reloadList();
    return r;
  } catch (err) {
    showError("Running the rules", err);
    return null;
  }
}

async function saveFilters() {
  saveEditor();
  try {
    await invoke("rules_set", { rules: filters.rules });
    return true;
  } catch (err) {
    $("f-report").textContent = `Not saved: ${err}`;
    return false;
  }
}

// (another mailbox opened meanwhile: the names follow it)
$("filters").addEventListener("pointerenter", labelRuleButtons);
$("filters").addEventListener("focusin", labelRuleButtons);
$("f-try").addEventListener("click", async () => {
  if (!(await saveFilters())) return;
  const r = await runRules(true);
  if (r) $("f-report").textContent = reportText(r, true);
});
$("f-run").addEventListener("click", async () => {
  if (!(await saveFilters())) return;
  const r = await runRules(false);
  if (r) $("f-report").textContent = reportText(r, false);
});
$("f-save").addEventListener("click", async () => { if (await saveFilters()) { $("filters").close(); status(`${filters.rules.length} rules saved.`); } });
$("f-close").addEventListener("click", () => $("filters").close());

/** High priority senders:
 *  addresses and @domains; their mail stays in the Inbox whatever the spam filter, the rules, or
 *  a server's Junk folder would do (rules.rs, triage_decide.rs). Synced like the whitelist. */
state.highPriority = new Set();
async function loadHighPriority() {
  try {
    state.highPriority = new Set((await invoke("high_priority_list")).map((p) => p.toLowerCase()));
  } catch {
    // (a library that can't answer: nothing marked)
  }
}
/** The entry `address` is on (itself or its domain), else "". */
function highPriorityOf(address) {
  const a = String(address || "").trim().toLowerCase();
  if (!a) return "";
  if (state.highPriority.has(a)) return a;
  const domain = a.split("@")[1] || "";
  let best = "";
  for (const p of state.highPriority) {
    if (!p.startsWith("@")) continue;
    const d = p.slice(1);
    if ((domain === d || domain.endsWith(`.${d}`)) && p.length > best.length) best = p;
  }
  return best;
}
/** Mail providers everyone uses: "everyone at" them would be everyone. */
const SHARED_DOMAINS = new Set(["gmail.com", "googlemail.com", "outlook.com", "hotmail.com", "live.com", "msn.com", "yahoo.com", "aol.com", "icloud.com", "me.com", "mac.com", "proton.me", "protonmail.com", "gmx.com", "comcast.net", "verizon.net", "att.net"]);
async function setHighPriority(pattern, on) {
  try {
    await invoke("high_priority_set", { pattern, on });
    await loadHighPriority();
    status(on
      ? tx("{who} is a high priority sender: their mail always stays in the Inbox.", { who: pattern })
      : tx("{who} is no longer a high priority sender.", { who: pattern }));
    if (current) renderFromTools(current);
  } catch (err) {
    showError("Changing high priority senders", err);
  }
}
/** The right-click menu on an address (the message's From, To, and Cc lines). */
function addressMenu(e, address, name) {
  if (!address) return;
  e.preventDefault();
  e.stopPropagation();
  const a = address.toLowerCase();
  const domain = a.split("@")[1] || "";
  const items = [];
  if (state.highPriority.has(a)) items.push([tx("Remove {who} from High Priority Senders", { who: address }), () => setHighPriority(a, false)]);
  else items.push([tx("Mark {who} as a High Priority Sender", { who: address }), () => setHighPriority(a, true)]);
  if (domain && !SHARED_DOMAINS.has(domain)) {
    if (state.highPriority.has(`@${domain}`)) items.push([tx("Remove Everyone at {domain} from High Priority Senders", { domain }), () => setHighPriority(`@${domain}`, false)]);
    else items.push([tx("Mark Everyone at {domain} as High Priority", { domain }), () => setHighPriority(`@${domain}`, true)]);
  }
  items.push(["Copy Address", () => copyText(address, "the email address")]);
  items.push(["New Message To Them", () => invoke("open_compose", { mode: "new", to: addressEntry(name, address) }).catch((err) => showError("Opening a message window", err))]);
  folderMenu.replaceChildren(...items.map(([text, act]) => {
    const b = el("button", "", text);
    b.addEventListener("click", () => { folderMenu.hidden = true; act(); });
    return b;
  }));
  folderMenu.hidden = false;
  folderMenu.style.left = `${Math.min(e.clientX, innerWidth - folderMenu.offsetWidth - 8)}px`;
  folderMenu.style.top = `${Math.min(e.clientY, innerHeight - folderMenu.offsetHeight - 8)}px`;
  folderMenu.querySelector("button")?.focus();
}
for (const id of ["m-from", "m-to", "m-cc"]) {
  $(id).addEventListener("contextmenu", (e) => {
    const span = e.target.closest("[data-address]");
    if (span?.dataset.address) addressMenu(e, span.dataset.address, span.dataset.name || "");
  });
}
/** The message list's right-click: its sender high priority, or not any more. */
async function toggleHighPrioritySender() {
  const s = needMessage();
  if (!s) return;
  const from = String(current?.id === s.row.id ? personText(current.from?.[0] || {}) : s.row.from || "");
  const address = (from.match(/<([^>]+)>/)?.[1] || from).trim().toLowerCase();
  if (!address.includes("@")) { status("This message's sender has no address."); return; }
  const on = highPriorityOf(address);
  await setHighPriority(on || address, !on);
}

/** Make Filter: a rule from the selected message (its sender), then choose where it goes. */
async function makeFilter() {
  const s = needMessage();
  if (!s) return;
  const address = (s.row.from.match(/<([^>]+)>/)?.[1] || s.row.from).trim();
  const r = newRule(`From: ${address}`);
  r.tests[0].value = address;
  await openFilters(r);
}

/** Filter Messages: the rules (by hand) on the selected message, or on the whole mailbox. */
async function filterMessages() {
  if (state.list?.kind === "folder" && selectionCount() > 0) await runRules(false, (await selectedItems()).map((i) => i.id));
  else if (state.list && selectionCount() > 0) await runRulesOnSelection(false); // search results, All Mail, labels
  else await runRules(false);
}

/** Edit ▸ Select All (Ctrl+A) acts where the cursor is: the text being typed in, a message
 *  being written, the message being read, or else the messages in the list. */
let lastArea = "list";
document.addEventListener("mousedown", (e) => {
  lastArea = e.target.closest("#message-pane") ? "reader" : e.target.closest("#list, #list-pane") ? "list" : e.target.closest("#folders-pane") ? "sidebar" : lastArea;
}, true);

function selectAll() {
  if (state.contactsOn && !["INPUT", "TEXTAREA"].includes(document.activeElement?.tagName)) { selectAllContacts(); return; }
  const writing = activeComposer();
  if (writing) { writing.contentWindow.composeAction?.("select-all"); return; }
  const f = document.activeElement;
  if (f && (f.tagName === "INPUT" || f.tagName === "TEXTAREA")) { f.select(); return; }
  if (f?.isContentEditable) { document.execCommand("selectAll"); return; }
  if (lastArea === "reader" && !$("message").hidden) {
    const body = $("message").querySelector("iframe");
    if (body?.contentDocument) {
      body.contentWindow.focus();
      body.contentDocument.execCommand("selectAll");
    } else {
      const range = document.createRange();
      range.selectNodeContents($("message"));
      getSelection().removeAllRanges();
      getSelection().addRange(range);
    }
    return;
  }
  selectAllMessages();
}

/** Tools ▸ Mailboxes (classic Eudora): shows or hides the Mailboxes pane. Showing it opens
 *  the folder view with every account expanded and puts the keyboard in it. */
function toggleMailboxes() {
  const hide = !document.body.classList.contains("no-mailboxes");
  document.body.classList.toggle("no-mailboxes", hide);
  store.set("hideMailboxes", hide);
  syncMenuChecks();
  if (hide) {
    status("Mailboxes hidden: Tools ▸ Mailboxes shows them again.");
    return;
  }
  if (state.organize !== "folders") {
    state.organize = "folders";
    store.set("organize", "folders");
    applySkin();
  }
  state.open.add("#accounts");
  for (const a of state.accounts.accounts) state.open.add(`#${a.id}`);
  store.set("openFolders", [...state.open]);
  renderSidebar();
  $("folders").focus();
}

// ------------------------------------------------------------------ pause

let pauseMode = "none";

/** The download's buttons on the status bar show only what can be done next: running = Pause (old mail waits, new mail still comes)
 *  and Stop (nothing downloads); paused = Resume and Stop; stopped = Resume. */
function showPause() {
  const pause = $("pause-dl");
  const stop = $("stop-dl");
  if (pauseMode === "none") {
    pause.textContent = "⏸ Pause";
    pause.title = "Pause the download of older mail; new mail still comes in (Inbox and Sent, every 5 minutes).";
  } else {
    pause.textContent = "▶ Resume";
    pause.title = pauseMode === "all" ? "Start downloading again, where it stopped." : "Download older mail again, where it paused.";
  }
  stop.textContent = "⏹ Stop";
  stop.title = "Stop everything Eleonora does in the background until Resume: downloading (new mail too), changes to the servers, sorting into Views, maintenance, a spam-filter run. Mail you send still goes.";
  stop.hidden = pauseMode === "all";
}

async function setPause(mode) {
  try {
    await invoke("set_pause", { mode });
    pauseMode = mode;
    showPause();
    status({
      old: "Old mail paused: new mail still comes in (Inbox and Sent, every 5 minutes). Resume any time.",
      all: "Stopped: nothing runs in the background (downloads, server changes, Views, maintenance). Resume any time: it continues where it was.",
      none: "Downloading resumed: it continues where it was.",
    }[mode]);
    setTimeout(showDownload, 1500);
  } catch (err) {
    showError("Pausing the download", err);
  }
}

$("pause-dl").addEventListener("click", () => setPause(pauseMode === "none" ? "old" : "none"));
$("stop-dl").addEventListener("click", () => {
  invoke("sort_stop").catch(() => {}); // (a spam-filter run in the window stops too)
  setPause("all");
});
showPause();

/** Check Mail: the running download looks in every account now (new accounts included);
 *  the list updates as the mail comes in. */
async function checkMail() {
  try {
    if (pauseMode === "all") {
      status("Downloading is paused: Resume to check for mail.");
      return;
    }
    // an inactive shared mailbox's folder open: Check Mail brings that folder up to date (once;
    // the mailbox stays inactive)
    const list = state.list;
    if (list?.kind === "folder" && list.folders.some((id) => sharedInactive(state.folders.find((f) => f.id === id)?.account_id))) {
      await invoke("look_now", { folders: list.folders });
    }
    // a mailbox checked only when asked is open: Check Mail checks it too (the others of its
    // account stay as they are)
    const manualHere = list?.kind === "folder" ? list.folders.filter((id) => checkManual(state.folders.find((f) => f.id === id)?.account_id)) : [];
    if (manualHere.length) await invoke("check_now", { folders: manualHere, accounts: [] });
    const running = await invoke("check_mail");
    status(running
      ? "Checking every account for new mail… New messages show up here as they arrive."
      : "Check Mail is waiting for the download to start (download.cmd); it checks as soon as it runs.");
    setTimeout(() => refresh(true), 5000);
    setTimeout(() => refresh(true), 20000);
  } catch (err) {
    showError("Checking mail", err);
  }
}

// ------------------------------------------------------------------ back up / restore

const gbText = (bytes) => `${(bytes / 1e9).toFixed(1)} GB`;

/** Follows the running backup or restore until it ends (`bar`, `line`: its progress). */
function followJob(prefix, done) {
  const timer = setInterval(async () => {
    let j;
    try { j = await invoke("job_state"); } catch { return; }
    if (!j) return;
    $(`${prefix}-progress`).hidden = false;
    $(`${prefix}-bar`).max = j.total || 1;
    $(`${prefix}-bar`).value = j.total ? j.done : 0;
    if (!j.total) $(`${prefix}-bar`).removeAttribute("value");
    // (an import's line in two: this mailbox, then all of them)
    $(`${prefix}-line`).textContent = j.running ? (j.line || "").replace(" · all mailboxes: ", "\nAll mailboxes: ") : j.result;
    $(`${prefix}-line`).classList.toggle("bk-failed", !!j.failed);
    $(`${prefix}-stop`).hidden = !j.running;
    $(`${prefix}-go`).disabled = j.running;
    if (!j.running) {
      clearInterval(timer);
      $(`${prefix}-bar`).max = 1;
      $(`${prefix}-bar`).value = j.failed ? 0 : 1;
      status((j.result || "").split("\n")[0]);
      done?.(j);
    }
  }, 500);
}

async function openBackup() {
  const box = $("backup-box");
  $("bk-progress").hidden = true;
  $("bk-go").disabled = false;
  $("bk-pass").value = $("bk-pass2").value = $("bk-agree").value = "";
  box.showModal();
  try {
    const info = await invoke("backup_info");
    const s = info.sizes;
    if (!$("bk-dest").value) $("bk-dest").value = info.suggested;
    $("bk-sizes").textContent = `Messages ${gbText(s.messages)} · database ${gbText(s.database)} · other ${gbText(s.other)} · search indexes ${gbText(s.indexes)} (optional). Make sure the place you save to has room for about ${gbText(s.messages + s.database + s.other)}, or ${gbText(s.messages + s.database + s.other + s.indexes)} with the indexes.`;
    $("bk-indexes-label").textContent = `Include the search indexes (${gbText(s.indexes)} more; a quicker restore, else they're rebuilt there)`;
  } catch (err) {
    $("bk-sizes").textContent = `Couldn't measure the library (${err}).`;
  }
  const running = await invoke("job_state").catch(() => null);
  if (running?.running && running.kind === "backup") followJob("bk");
}

function showAgree() {
  $("bk-agree-box").hidden = !($("bk-passwords").checked && !$("bk-pass").value);
}

$("bk-passwords").addEventListener("change", showAgree);
$("bk-pass").addEventListener("input", showAgree);
$("bk-split").addEventListener("change", () => {
  const custom = $("bk-split").value === "custom";
  $("bk-split-gb").hidden = $("bk-split-unit").hidden = !custom;
});
$("bk-go").addEventListener("click", async () => {
  const password = $("bk-pass").value;
  if (password !== $("bk-pass2").value) { status("The two passwords aren't the same."); $("bk-pass2").focus(); return; }
  if (password && password.length < 8) { status("The backup's password needs at least 8 characters."); return; }
  const split = $("bk-split").value;
  const partGb = split === "custom" ? Number($("bk-split-gb").value) : Number(split);
  try {
    await invoke("backup_start", {
      dest: $("bk-dest").value, password: password || null, indexes: $("bk-indexes").checked,
      passwords: $("bk-passwords").checked, agreed: $("bk-agree").value.trim(), partGb: partGb || null,
    });
    followJob("bk");
  } catch (err) {
    showError("Backing up", err);
  }
});
$("bk-stop").addEventListener("click", () => invoke("job_cancel"));
$("bk-cancel").addEventListener("click", () => $("backup-box").close());

// ------------------------------------------------------------------ Copy to a Phone

/** File ▸ Copy to a Phone: a QR code the phone scans, then this library streamed to it. */
async function openPhoneSend() {
  const box = $("phone-box");
  const running = await invoke("job_state").catch(() => null);
  const sending = running?.running && running.kind === "send";
  $("ph-start").hidden = sending;
  $("ph-offer").hidden = !sending || !$("ph-qr").firstChild;
  $("ph-progress").hidden = !sending;
  $("ph-go").hidden = sending;
  $("ph-go").disabled = false;
  box.showModal();
  if (sending) { followJob("ph", phoneSendEnded); return; }
  fillPhoneNetworks();
  try {
    const s = (await invoke("backup_info")).sizes;
    $("ph-indexes-label").textContent = `Include the search indexes (${gbText(s.indexes)} more, ${gbText(s.messages + s.database + s.other + s.indexes)} in all; the phone can search at once instead of building them, which takes long on a big library)`;
  } catch { /* the plain label */ }
}

/** The networks the phone may reach this computer on; a choice only when there's more than one. */
async function fillPhoneNetworks() {
  const sel = $("ph-net");
  const nets = await invoke("phone_networks").catch(() => []);
  sel.replaceChildren();
  if (nets.length > 1) {
    const all = document.createElement("option");
    all.value = "";
    all.textContent = "Every network (the phone uses the first it reaches)";
    sel.append(all);
  }
  for (const n of nets) {
    const o = document.createElement("option");
    o.value = n.ip;
    const device = n.device && n.device !== n.name ? ` (${n.device})` : "";
    const note = n.phone ? ": the phone's USB tethering (fastest)" : n.usual ? ": usual" : n.direct ? ": cable straight to a phone" : "";
    o.textContent = `${n.name}${device}: ${n.ip}${note}`;
    sel.append(o);
  }
  $("ph-net-row").hidden = nets.length < 2;
  const note = $("ph-net-note");
  note.hidden = nets.length < 2;
  note.textContent = "This computer is on more than one network. With the phone on a USB cable (USB tethering on Android, Personal Hotspot on an iPhone) or a USB Ethernet cable, choose that one: it's faster and doesn't use the Wi-Fi. An iPhone plugged in also gets the copy over its cable with no network at all.";
}

function phoneSendEnded() {
  $("ph-offer").hidden = true;
  $("ph-qr").replaceChildren();
  $("ph-go").hidden = false;
  $("ph-go").textContent = "Show a New Code";
  $("ph-start").hidden = false;
}

/** Copy to a Phone on Windows: when the firewall would keep the phone out, offer to open it for
 *  this copy only. Windows asks once; Eleonora's helper closes it again when the copy ends. */
async function openFirewallForPhone() {
  status("Checking whether the firewall lets the phone in…");
  const state = await invoke("phone_firewall").catch(() => "closed");
  status("");
  if (!["closed", "blocked"].includes(state)) return;
  const yes = await askYesNo(
    "Open the firewall for this copy?",
    (state === "blocked"
      ? "Windows' firewall has a rule blocking Eleonora (made when Windows asked about Eleonora before and the answer was Cancel), so the phone can't reach this computer. "
      : "Windows' firewall would keep the phone from reaching this computer. ")
      + "Eleonora can let phones on this network in to Eleonora only, for this copy: Windows asks you to allow the change, and Eleonora closes the firewall again by itself when the copy ends, is stopped, or Eleonora closes."
      + (state === "blocked" ? " The rule blocking Eleonora is switched off during the copy and back on after it." : ""),
    "Open It for This Copy",
    "Not Now",
  );
  if (!yes) return;
  status("Waiting for Windows: allow the change in its permission prompt…");
  try {
    await invoke("phone_firewall_open");
    status("The firewall lets the phone in until this copy ends.");
  } catch (err) {
    status("");
    showError("Opening the firewall", `${err}. The phone may still reach this computer over a USB cable; otherwise Windows' firewall needs to let Eleonora in.`);
  }
}

$("ph-go").addEventListener("click", async () => {
  $("ph-go").disabled = true;
  await openFirewallForPhone();
  let offer;
  try {
    offer = await invoke("phone_send_start", { indexes: $("ph-indexes").checked, address: $("ph-net").value || null });
  } catch (err) {
    $("ph-go").disabled = false;
    showError("Copy to a Phone", err);
    return;
  }
  // (an SVG made by Eleonora itself, holding only the code)
  $("ph-qr").innerHTML = offer.qr;
  $("ph-address").textContent = offer.address;
  $("ph-code").textContent = offer.code;
  $("ph-start").hidden = true;
  $("ph-go").hidden = true;
  $("ph-offer").hidden = false;
  followJob("ph", phoneSendEnded);
});

async function stopPhoneSend() {
  const j = await invoke("job_state").catch(() => null);
  if (!j?.running || j.kind !== "send") return true;
  const sending = j.total > 0;
  const ok = await askYesNo(sending ? "Stop sending to the phone?" : "Stop waiting for the phone?",
    sending ? "The phone is part way through: what it has so far is thrown away there, and the code stops working." : "The code stops working: show a new one to try again.",
    "Stop", "Keep Going");
  if (ok) await invoke("job_cancel");
  return ok;
}

$("ph-stop").addEventListener("click", () => { stopPhoneSend(); });
$("ph-cancel").addEventListener("click", async () => { if (await stopPhoneSend()) $("phone-box").close(); });
$("phone-box").addEventListener("cancel", async (e) => {
  e.preventDefault();
  if (await stopPhoneSend()) $("phone-box").close();
});

// ------------------------------------------------------------------ views: which mailboxes

async function chooseViewMailboxes() {
  let list;
  try { list = await invoke("views_accounts"); } catch (err) { showError("Reading the mailboxes", err); return; }
  const box = $("views-accounts-list");
  box.replaceChildren(...list.filter(([, address]) => address).map(([, address, shown, on]) => {
    const label = el("label", "sr-mailbox");
    const tick = el("input");
    tick.type = "checkbox";
    tick.value = address;
    tick.checked = on;
    label.append(tick, el("span", "", shown));
    label.title = address;
    return label;
  }));
  $("views-accounts-box").showModal();
}

$("views-accounts-save").addEventListener("click", async () => {
  const addresses = [...$("views-accounts-list").querySelectorAll("input:checked")].map((b) => b.value);
  try {
    await invoke("views_accounts_set", { addresses });
    $("views-accounts-box").close();
    state.viewCounts.delete("combined");
    renderSidebar();
    if (state.list?.kind === "view" && !state.list.accounts) openView(state.list.key);
  } catch (err) {
    showError("Saving the mailboxes for Views", err);
  }
});
$("views-accounts-cancel").addEventListener("click", () => $("views-accounts-box").close());

// ------------------------------------------------------------------ statistics

async function openStats(fresh = false) {
  // (the copy the background counted comes at once; only a count asked for, or none kept yet, takes time)
  if (fresh) $("stats-body").prepend(el("p", "p-note", "Counting now… (up to half a minute on a large library)"));
  else $("stats-body").replaceChildren();
  if (!$("stats-box").open) $("stats-box").showModal();
  $("stats-recount").disabled = true;
  let s;
  try { s = await invoke("mail_stats", { fresh }); } catch (err) { $("stats-body").replaceChildren(el("p", "p-note", `Couldn't count (${err}).`)); $("stats-recount").disabled = false; return; }
  const n = (x) => number.format(x);
  const table = (head, rows) => {
    const tbl = el("table", "stats-table");
    const tr = el("tr");
    for (const h of head) tr.append(el("th", "", h));
    tbl.append(tr);
    for (const r of rows) {
      const row = el("tr");
      for (const c of r) row.append(el("td", "", c));
      tbl.append(row);
    }
    return tbl;
  };
  const bars = (pairs) => {
    const max = Math.max(1, ...pairs.map(([, v]) => v));
    const box = el("div", "stats-bars");
    for (const [label, value] of pairs) {
      const row = el("div", "stats-bar");
      const fill = el("span", "stats-fill");
      fill.style.width = `${(value / max) * 100}%`;
      const track = el("span", "stats-track");
      track.append(fill);
      row.append(el("span", "stats-label", label), track, el("span", "stats-n", n(value)));
      box.append(row);
    }
    return box;
  };
  const years = s.oldest && s.newest ? ` from ${new Date(s.oldest * 1000).getFullYear()} to ${new Date(s.newest * 1000).getFullYear()}` : "";
  const parts = [el("p", "", `${n(s.messages)} messages${years}, each counted once.`)];
  parts.push(el("h3", "", "Received and sent"), table(["", "Received", "Sent"], s.periods.map((p) => [p.label, n(p.received), n(p.sent)])));
  parts.push(el("h3", "", "Busiest days ever"), bars(s.busiest_days.map(([d, c]) => [dateText(d + "T12:00:00", { year: "numeric", month: "short", day: "numeric", weekday: "short" }), c])));
  parts.push(el("h3", "", "Last 12 months by weekday"), bars(["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].map((d, i) => [d, s.weekdays[i] || 0])));
  if (s.sorted) {
    parts.push(el("h3", "", `Kinds of mail (the ${n(s.sorted)} message${s.sorted === 1 ? "" : "s"} the spam filter has sorted)`),
      bars(s.kinds.map(([k, c]) => [`${k} ${(c * 100 / s.sorted).toFixed(1)}%`, c])));
  }
  if (s.sorted < 1000) {
    parts.push(el("p", "p-note", "The share of personal mail, notifications, marketing and spam comes from the spam filter's decisions: it fills in as the filter sorts mail (on arrival, or Special ▸ Sort with the Spam Filter)."));
  }
  const st = s.storage, gb = (b) => `${(b / 1e9).toFixed(1)} GB`;
  parts.push(el("h3", "", "Storage"), table(["", "Size"], [
    ["Messages, uncompressed", gb(st.messages_uncompressed)],
    ["Other original copies kept, uncompressed", gb(st.copies_uncompressed)],
    ["Stored compressed (packs)", `${gb(st.packs)} (${((st.messages_uncompressed + st.copies_uncompressed) / Math.max(1, st.packs)).toFixed(1)}× smaller)`],
    ["Database", gb(st.database)],
    ["Search index", gb(st.search_index)],
    ["Header search", gb(st.header_index)],
  ]));
  if (s.counted) parts.unshift(el("p", "p-note", `Counted ${whenText(s.counted * 1000, { dateStyle: "medium", timeStyle: "short" })} (Eleonora counts again in the background every hour).`));
  $("stats-recount").disabled = false;
  $("stats-body").replaceChildren(...parts);
}

$("stats-close").addEventListener("click", () => $("stats-box").close());

/** What's new in this version, in About: its part of the manual's What's New
 *  (help/whats-new.html, one <h2 id="v0-1-3"> per version); a link in it opens the manual there. */
async function showWhatsNew(version) {
  const box = $("about-new");
  try {
    const html = await (await fetch("help/whats-new.html")).text();
    const doc = new DOMParser().parseFromString(html, "text/html");
    const head = doc.getElementById(`v${version.replaceAll(".", "-")}`);
    const list = head?.nextElementSibling;
    if (!list) { box.replaceChildren(el("p", "p-note", `Version ${version}.`)); return; }
    $("about-new-title").textContent = `What's new in ${version}`;
    const copy = document.importNode(list, true);
    for (const a of copy.querySelectorAll("a[href^='#']")) {
      a.addEventListener("click", (e) => { e.preventDefault(); invoke("open_help", { topic: a.getAttribute("href").slice(1) }).catch(() => {}); });
    }
    box.replaceChildren(copy);
  } catch { box.replaceChildren(); }
}
$("about-history").addEventListener("click", () => invoke("open_help", { topic: "whats-new" }).catch((err) => showError("Opening the manual", err)));

/** Help ▸ About, with how fast things are. */
async function openAbout() {
  const box = $("about-speed");
  box.replaceChildren();
  if (!$("about-box").open) $("about-box").showModal();
  // version and build date, from the program itself, so it always shows
  invoke("app_version").then((v) => {
    const built = v.built ? whenText(v.built * 1000, { dateStyle: "long", timeStyle: "short" }) : "";
    $("about-version").textContent = `Version ${v.version}${built ? `, built ${built}` : ""}`;
    // where this copy runs from and which library it has open (two copies can be installed)
    $("about-program").textContent = v.program || "unknown";
    $("about-library").textContent = v.library || "none open";
    $("about-own").textContent = v.own_files || "unknown";
    showWhatsNew(v.version);
  }).catch((err) => { $("about-version").textContent = `Version unknown (${err})`; });
  let s;
  try { s = await invoke("speed_stats"); } catch (err) { box.replaceChildren(el("p", "p-note", `Couldn't read them (${err}).`)); return; }
  const ms = (x) => (x < 1 ? "under 1 ms" : x < 1000 ? `${Math.round(x)} ms` : x < 60_000 ? `${(x / 1000).toFixed(1)} s` : `${(x / 60_000).toFixed(1)} min`);
  const table = (title, rows) => {
    if (!rows.length) return [];
    const tbl = el("table", "stats-table");
    const head = el("tr");
    for (const h of ["", "Times", "Usual", "Slow ones", "Slowest", "Last"]) head.append(el("th", "", h));
    tbl.append(head);
    for (const r of [...rows].sort((a, b) => b.count - a.count)) {
      const tr = el("tr");
      for (const c of [r.kind, number.format(r.count), ms(r.median_ms), ms(r.p95_ms), ms(r.max_ms), ms(r.last_ms)]) tr.append(el("td", "", c));
      tbl.append(tr);
    }
    return [el("h4", "", title), tbl];
  };
  const parts = [...table("In this window", s.window), ...table("In the background download", s.download)];
  box.replaceChildren(...(parts.length ? parts : [el("p", "p-note", "Nothing timed yet.")]));
}
$("about-close").addEventListener("click", () => $("about-box").close());
$("stats-recount").addEventListener("click", () => openStats(true));

// ------------------------------------------------------------------ the Out mailbox

/** Mailbox ▸ Out (Ctrl+0): in Mailboxes mode the Mailboxes tree's Out (the mail sent, with what
 *  waits above it), else the list of what waits to be sent. */
async function openOut() {
  if (!mailboxesOn()) return openOutbox();
  await warnUnsent();
  state.open.add("#mbx");
  renderSidebar();
  if (state.views.has(OUT_KEY)) return openView(OUT_KEY);
  status("Nothing has been sent or is waiting to be sent yet.");
}

async function openOutbox() {
  await renderOutbox();
  if (!$("out-box").open) $("out-box").showModal();
}

async function renderOutbox() {
  let list;
  try { list = await invoke("outbox_list"); } catch (err) { showError("Reading the Out mailbox", err); return; }
  if (list.map((q) => `${q.id}:${q.state}`).join(",") !== (state.outbox || []).map((q) => `${q.id}:${q.state}`).join(",")) {
    state.outbox = list;
    renderSidebar();
  }
  $("out-list").replaceChildren(...(list.length ? list.map((q) => outboxRow(q, renderOutbox)) : [el("p", "p-note", "Nothing waiting.")]));
  renderOutWaiting();
}

/** One message waiting in Out: what, to whom, when (or why it hasn't gone), Send now, Change.
 *  `after`: redraws what shows it. */
function outboxRow(q, after) {
  const when = (t) => t ? whenText(t * 1000, { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" }) : "with Send Queued Messages";
  const row = el("div", `out-row${q.state === "failed" ? " out-row-failed" : ""}`);
  const what = el("div", "out-what");
  what.append(el("div", "p-address", q.subject || "(no subject)"), el("div", "p-kind", `To ${q.to} · from ${q.from}`));
  const state = q.state === "sending"
    ? "Being sent (or cut short: check Sent before sending it again)"
    : q.state === "failed" ? `Not sent yet (${q.last_error || "error"}); tried again soon` : when(q.send_at);
  const edit = el("button", "f-small", "Change");
  edit.title = "Back to a draft, to change it (then Send or Send Later again)";
  edit.addEventListener("click", async () => {
    try {
      const id = await invoke("outbox_unqueue", { id: q.id });
      invoke("open_compose", { mode: "draft", id });
      after();
    } catch (err) { showError("Changing the message", err); }
  });
  const now = el("button", "f-small", "Send now");
  now.addEventListener("click", async () => {
    if (q.state === "sending" && !(await askYesNo("May have been sent already", "This one may have gone already (its sending was cut short). Send it again?", "Send it again", "Don't send"))) return;
    try { await invoke("outbox_reschedule", { id: q.id, sendAt: Math.floor(Date.now() / 1000) - 1 }); sendQueued(); } catch (err) { showError("Sending", err); }
  });
  row.append(what, el("span", "p-kind", state), now, edit);
  return row;
}

/** Mailboxes mode's Out: the messages waiting to be sent, each marked Q (queued) or ! (not sent), above
 *  the mail sent. */
function renderOutWaiting() {
  const band = $("out-waiting");
  const waiting = state.outbox || [];
  const show = mailboxesOn() && state.list?.key === OUT_KEY && waiting.length > 0;
  band.hidden = !show;
  if (!show) { band.replaceChildren(); return; }
  const head = el("div", "out-waiting-head");
  const send = el("button", "f-small", "Send Queued Messages");
  send.title = "Send every message waiting here now (Ctrl+T)";
  send.addEventListener("click", sendQueued);
  head.append(el("span", null, `Waiting to be sent: ${waiting.length}`), send);
  band.replaceChildren(head, ...waiting.map((q) => {
    const row = outboxRow(q, () => warnUnsent());
    const mark = el("span", "out-mark", q.state === "failed" ? "!" : "Q");
    mark.title = q.state === "failed" ? "Not sent: the server or the network refused it" : "Queued: waiting to be sent";
    row.prepend(mark);
    return row;
  }));
}

async function sendQueued() {
  status("Sending the queued messages…");
  try {
    const notes = await invoke("outbox_send_now");
    status(notes.length ? notes.join(" · ") : "Nothing was waiting in the Out mailbox.");
  } catch (err) {
    showError("Sending queued messages", err);
  }
  if ($("out-box").open) renderOutbox();
}

$("out-send").addEventListener("click", sendQueued);
$("out-close").addEventListener("click", () => $("out-box").close());
// a link clicked in a message, handed over by the app (the Mac's WebKit runs no click listener
// inside the message's frame: links_go_to_eleonora in lib.rs)
window.__TAURI__.webviewWindow.getCurrentWebviewWindow().listen("link-clicked", (e) => openLink(String(e.payload || "")));

window.__TAURI__.webviewWindow.getCurrentWebviewWindow().listen("outbox", (e) => {
  status(e.payload.join(" · "));
  syncShownFlags(); // (a reply or forward just sent marks its original)
  if ($("out-box").open) renderOutbox();
  warnUnsent();
});

// A message that couldn't be sent is never left quietly in Out: each failure is said in a
// window of its own, whoever tried to send it (this window, or the download while the window
// was closed). One the server or the message itself refused comes back as a draft, open to be
// corrected; one held up by the network (it goes by itself once the connection is back) asks
// first, once per message and reason. The Out mailbox shows in the sidebar while anything waits
// in it.
const warnedSends = new Set();
let warningSends = false;
function sendWillRetry(error) {
  return /^network|offline|timed out|\b(429|503|504)\b|throttl|try again later/i.test(error || "");
}
async function warnUnsent() {
  if (READER || warningSends) return;
  let list;
  try { list = await invoke("outbox_list"); } catch { return; }
  const shape = (l) => l.map((q) => `${q.id}:${q.state}`).join(",");
  if (shape(list) !== shape(state.outbox || [])) {
    state.outbox = list;
    renderSidebar();
    renderOutWaiting();
  }
  const failed = list.filter((q) => q.state === "failed" && !warnedSends.has(`${q.id}:${q.last_error}`));
  if (!failed.length) return;
  warningSends = true;
  try {
    for (const q of failed) {
      warnedSends.add(`${q.id}:${q.last_error}`);
      const what = `“${q.subject || "(no subject)"}” to ${q.to}`;
      let fix;
      if (sendWillRetry(q.last_error)) {
        fix = await askYesNo("A message is waiting to be sent",
          `${what} couldn't be sent yet: ${q.last_error}.\n\nIt's in the Out mailbox and goes by itself once the connection is back. Change it instead?`,
          "Change It", "Keep Trying");
      } else {
        await tell("A message wasn't sent",
          `${what} couldn't be sent: ${q.last_error || "an error"}.\n\nIt opens again now so you can correct it and Send it again.`,
          "Correct It");
        fix = true;
      }
      if (fix) {
        try {
          const id = await invoke("outbox_unqueue", { id: q.id });
          invoke("open_compose", { mode: "draft", id });
        } catch (err) { showError("Changing the message", err); }
      }
    }
  } finally {
    warningSends = false;
    try { state.outbox = await invoke("outbox_list"); renderSidebar(); } catch {}
    if ($("out-box").open) renderOutbox();
  }
}
if (!READER) {
  setTimeout(warnUnsent, 8000);
  setInterval(warnUnsent, 120000);
}

function openOldAttachments() {
  $("oa-progress").hidden = true;
  $("oa-go").disabled = false;
  $("oa-box").showModal();
}

$("oa-go").addEventListener("click", async () => {
  const folder = $("oa-folder").value.trim();
  try {
    await invoke("find_old_attachments", { folders: folder ? [folder] : [] });
    followJob("oa", () => { if (state.messageId) showMessage(state.messageId); });
  } catch (err) {
    showError("Finding old attachments", err);
  }
});
$("oa-stop").addEventListener("click", () => invoke("job_cancel"));
$("oa-list").addEventListener("click", async () => {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "folder", title: tx("Save the list of missing files into…"), kind: null }); } catch (err) { showError(tx("Choosing a folder"), err); return; }
  if (!chosen?.length) return;
  try {
    const [file, n] = await invoke("old_attachments_missing_save", { dir: chosen[0] });
    const text = n ? tx("Saved {n} paths to {file}.").replace("{n}", number.format(n)).replace("{file}", file)
      : tx("No attached files are missing (if you haven't looked yet, choose Look first). The file is empty: {file}").replace("{file}", file);
    const open = await ask({ title: tx("Missing files"), text, buttons: [{ label: tx("Close"), value: false }, { label: tx("Open Folder"), value: true, primary: true }] });
    if (open) invoke("open_folder", { path: chosen[0] }).catch((err) => showError(tx("Opening the folder"), err));
  } catch (err) { showError(tx("Saving the list"), err); }
});
$("oa-cancel").addEventListener("click", () => $("oa-box").close());

/** Restoring from the Welcome window: into the library just made, without asking to replace it. */
let restoreFresh = false;

async function openRestore({ fresh = false } = {}) {
  $("rs-progress").hidden = true;
  $("rs-go").disabled = false;
  restoreFresh = fresh && !state.accounts?.accounts?.length;
  if (restoreFresh && state.libraryPath) {
    $("rs-dest").value = state.libraryPath;
  } else if (!$("rs-dest").value) {
    try { $("rs-dest").value = await invoke("restore_suggested"); } catch { /* typed by the user */ }
  }
  $("restore-box").showModal();
  const running = await invoke("job_state").catch(() => null);
  if (running?.running && running.kind === "restore") followJob("rs");
}

async function lookAtBackup() {
  try {
    const d = await invoke("restore_describe", { path: $("rs-file").value });
    const s = d.sizes;
    $("rs-about").textContent = `Made ${whenText(d.created * 1000)}: ${gbText(s.messages + s.database + s.indexes + s.other)} in ${d.parts} file${d.parts > 1 ? "s" : ""}`
      + `${d.encrypted ? ", with a password" : ", no password"}${d.passwords ? ", passwords included" : ""}${d.indexes ? ", search indexes included" : " (the search index is built after restoring)"}.`;
    return d;
  } catch (err) {
    $("rs-about").textContent = String(err);
    return null;
  }
}

$("rs-check").addEventListener("click", lookAtBackup);
$("rs-go").addEventListener("click", async () => {
  const d = await lookAtBackup();
  if (!d) return;
  if (d.encrypted && !$("rs-pass").value) { status("This backup has a password: type it first."); $("rs-pass").focus(); return; }
  // a phone's backup isn't the whole thing
  if (d.device === "phone") {
    let limit = "";
    try {
      const v = JSON.parse(d.limit || "null");
      if (v && v.mb) limit = `up to ${v.mb >= 1000 ? `${(v.mb / 1000).toFixed(1).replace(/\.0$/, "")} GB` : `${v.mb} MB`}`;
      else if (v && v.days) limit = `the last ${v.days} days`;
    } catch { /* fine */ }
    const anyway = await askYesNo("This backup is from a phone",
      `It isn't complete: your rules aren't in it (they run on your computers)${limit ? `, and it holds only the mail that phone kept (${limit})` : ""}. Use it only when no backup from a Mac, PC, or Linux computer is available.`,
      "Restore It Anyway", "Cancel");
    if (!anyway) return;
  }
  // a folder that isn't empty: an Eleonora library there (a restore left half done too) is
  // replaced if the user says so;
  // other files are never touched
  const dest = $("rs-dest").value.trim();
  let replace = false;
  try {
    const there = await invoke("restore_destination", { dest });
    if (there.kind === "other") {
      await tell("Choose another folder", `${dest} has other files in it, not an Eleonora library, so Eleonora won't restore over it. Choose an empty folder, or type a new folder's name.`);
      return;
    }
    if (there.kind === "open" && restoreFresh) {
      replace = true; // (the empty library this window just made: nothing to lose)
    } else if (there.kind === "open") {
      replace = await askYesNo(
        "Replace the library Eleonora has open?",
        `${dest} is the library Eleonora has open (${gbText(there.bytes)}). The backup is restored beside it first, and your library stays as it is while that runs. When you restart Eleonora afterward, the restored library takes its place and the old one is deleted. That can't be undone.`,
        "Restore and replace it",
      );
      if (!replace) return;
    } else if (there.kind === "library") {
      replace = await askYesNo(
        "Replace the library there?",
        `${dest} already holds an Eleonora library (${gbText(there.bytes)}, ${numberFormat().format(there.items)} files and folders). Restoring deletes everything in that folder first, then puts the backup there. This can't be undone.`,
        "Delete it and restore",
      );
      if (!replace) return;
    }
  } catch (err) {
    await tell("Can't restore there", String(err));
    return;
  }
  try {
    await invoke("restore_start", { path: $("rs-file").value, dest, password: $("rs-pass").value || null, replace });
    // the restored folder is Eleonora's library from now on: offer to switch to it at once
    followJob("rs", async (j) => {
      if (j.failed) return;
      // said plainly that it worked; after the restart, checkSignIns asks
      const now = await askYesNo("Successfully restored", `${j.result}\n\nRestart Eleonora now on the restored library? It then asks you to sign in again to the accounts this computer has no sign-in for yet.`, "Restart Now", "Later");
      if (now) invoke("library_switch", { path: dest }).catch((err) => tell("Couldn't switch", String(err)));
    });
  } catch (err) {
    showError("Restoring", err);
  }
});
$("rs-stop").addEventListener("click", () => invoke("job_cancel"));
$("rs-cancel").addEventListener("click", () => $("restore-box").close());

// ------------------------------------------------------------------ Classic and Modern modes

/** Classic mode's icons: one table, so an icon is changed in one place. The files are made by scripts/classic_icons.sh. */
const CLASSIC_ICONS = {
  delete: "delete", "mailbox-in": "in", outbox: "out", check: "check-mail", new: "new-message",
  reply: "reply", "reply-all": "reply-all", forward: "forward", redirect: "redirect", "send-again": "send-again",
  send: "send", "send-queued": "send-queued", previous: "previous", next: "next", attach: "attach",
  "check-spelling": "spelling", print: "print", about: "help", "mailbox-trash": "trash", "mailbox-junk": "junk",
  transfer: "transfer", "find-text": "find-text", find: "find-messages",
  // (the Pandora look's toolbar has these too: its own icons, pandora/*.svg)
  "filter-messages": "filter", "make-address-book-entry": "make-card", "address-book": "address-book",
  "previous-unread": "previous-unread", "next-unread": "next-unread", "add-account": "new-personality", exit: "quit",
};

/** Pandora's own toolbar, as it comes (Pandora's main window, default buttons): each button's
 *  name under its icon, as Pandora shows it. "|" = a gap. */
const PANDORA_TOOLBAR = [
  ["check", "Check Mail (Ctrl+M)", "Check Mail"], "|",
  ["reply", "Reply (Ctrl+R)", "Reply"], ["forward", "Forward (Ctrl+F)", "Forward"], ["redirect", "Redirect", "Redirect"],
  ["send-again", "Send Again (Ctrl+G)", "Send Again"], ["filter-messages", "Filter Message(s) (Ctrl+Y)", "Filter Message(s)"], ["delete", "Delete (Ctrl+D)", "Delete"], "|",
  ["new", "New Message (Ctrl+N)", "New Message"], ["attach", "Attach File (Ctrl+H)", "Attach File"], ["send-queued", "Send Queued Messages", "Send Queued"], "|",
  ["make-address-book-entry", "Make a Card from the sender", "Make a Card"], ["address-book", "Address Book (Ctrl+F1)", "Address Book"], "|",
  ["previous", "Previous Message", "Previous Message"], ["next", "Next Message", "Next Message"],
  ["previous-unread", "Previous unread message in this mailbox", "Previous Unread"], ["next-unread", "Next unread message in this mailbox", "Next Unread"], "|",
  ["add-account", "New Personality (add an account)", "New Personality"], ["exit", "Quit (Ctrl+Q)", "Quit"],
];

/** The toolbar a classic look starts with: Pandora's in its look, else Classic Eudora's. */
function classicToolbarSet() {
  return state.skin === "pandora" ? PANDORA_TOOLBAR : CLASSIC_TOOLBAR;
}

/** Classic Eudora 7.1's toolbar, in its order (mainfrm.cpp's buttons[]); "|" = a gap, plus Send
 *  Again after Forward. The Address Book button comes with the contacts phase. */
const CLASSIC_TOOLBAR = [
  ["delete", "Delete (Ctrl+D)"], "|",
  ["mailbox-in", "In (Ctrl+1)"], ["outbox", "Out (Ctrl+0)"], "|",
  ["check", "Check Mail (Ctrl+M)"], "|",
  ["new", "New Message (Ctrl+N)"], ["reply", "Reply (Ctrl+R)"], ["reply-all", "Reply to All (Ctrl+Shift+R)"], ["forward", "Forward"], ["send-again", "Send Again"], "|",
  ["previous", "Previous Message"], ["next", "Next Message"], "|",
  ["attach", "Attach File (Ctrl+H)"], "|",
  ["find", "Find Messages (Ctrl+F)"], "|",
  ["print", "Print (Ctrl+P)"], "|",
  ["about", "Help"],
];

/** The folder a classic-style toolbar's icons and the list's status / priority marks come from: the Pandora look has its own, redrawn
 *  from Pandora's, the same names as Classic Eudora's. */
function classicIconFolder() {
  return state.skin === "pandora" ? "pandora" : "classic";
}

function classicIcon(act) {
  const img = document.createElement("img");
  img.dataset.icon = CLASSIC_ICONS[act] || "help";
  img.src = `${classicIconFolder()}/${img.dataset.icon}.svg`;
  img.alt = "";
  img.className = "classic-icon";
  return img;
}

function buildClassicToolbar() {
  const bar = $("classic-actions");
  // (made again when the look changes between Classic Eudora's and Pandora's: their buttons differ)
  const kind = state.skin === "pandora" ? "pandora" : "classic";
  if (!bar || (bar.childElementCount && bar.dataset.kind === kind)) return;
  bar.replaceChildren();
  bar.dataset.kind = kind;
  for (const b of classicToolbarSet()) {
    if (b === "|") { bar.append(el("span", "classic-gap")); continue; }
    const [act, title, label] = b;
    const button = el("button", "tool classic-tool");
    button.dataset.act = act;
    button.title = title;
    button.append(classicIcon(act));
    // (Pandora shows each button's name under it)
    if (label) { button.append(el("span", "classic-label", label)); button.setAttribute("aria-label", label); }
    button.addEventListener("click", () => ACTIONS[act]?.());
    bar.append(button);
  }
  if (typeof applyToolbarOrder === "function") applyToolbarOrder();
}

state.uiMode = { classic: false, ctrl_r_all: false, ctrl_j_junk: false, ctrl1_opens_always: false, menus: "eudora" };

/** The mode follows the look (Classic Eudora = Classic): the menu bar, the toolbar and the
 *  wording change with it. */
async function applyMode() {
  const classic = !!skin().classic;
  // whose menus the menu bar has: Outlook's for the Lookout looks, Thunderbird's, Gmail's, Yahoo's
  const menus = state.skin.startsWith("lookout") ? "outlook" : ["thunderbird", "gmail", "yahoo", "mac-mail", "pandora"].includes(state.skin) ? state.skin : "eudora";
  state.uiMode = { ...state.uiMode, classic, menus };
  menuMailboxesSent = ""; // (a new menu bar: the mailbox tree and the list's menus go again)
  listMenusSent = "";
  setTimeout(() => { sendMenuMailboxes(); sendListMenus(); }, 0);
  // (a toolbar built for one classic look shows the other's icons when the look changes)
  for (const img of document.querySelectorAll("img.classic-icon[data-icon], img.classic-mark[data-icon]")) img.src = `${classicIconFolder()}/${img.dataset.icon}.svg`;
  try { await invoke("ui_mode_set", { mode: state.uiMode }); } catch { /* the menu stays as it was */ }
  toolbarForLook();
}

/** The toolbar and the right-click menu in the look's words (a message window too: it has the
 *  toolbar, but the menu bar is the main window's). */
function toolbarForLook() {
  const classic = !!skin().classic;
  buildClassicToolbar();
  // labels in the look's own word (Categorize, Tag, Label as, Label)
  const words = labelWords();
  const rowItem = rowMenu?.querySelector('[data-act="label-menu"]');
  if (rowItem) rowItem.textContent = `${words.verb} ▸`;
  for (const b of document.querySelectorAll('#toolbar [data-act="label-menu"]')) {
    b.title = `${words.verb}: give the selected messages a label, or take one off`;
    const text = b.querySelector(".label");
    if (text) text.textContent = words.verb;
  }
  // the wording that differs: Junk (Classic) / Spam (Modern)
  const spam = rowMenu?.querySelector('[data-act="mark-spam"]'), notSpam = rowMenu?.querySelector('[data-act="mark-not-spam"]');
  if (spam) spam.textContent = classic ? "Junk" : "Spam";
  if (notSpam) notSpam.textContent = classic ? "Not Junk" : "Not Spam";
  applyToolbarOrder();
  // a message window's Spam button, in the look's own word
  const junkWord = { gmail: "Report spam", yahoo: "Spam", eudora: "Spam" }[state.skin] || "Junk";
  for (const b of document.querySelectorAll('#toolbar [data-act="mark-spam"]')) {
    const text = b.querySelector(".label");
    if (text) text.textContent = junkWord;
    b.title = `${junkWord}: to the Spam mailbox, and this sender's mail from now on`;
  }
}

async function loadMode() {
  try { state.uiMode = await invoke("ui_mode_get"); } catch { /* defaults */ }
  // a mode kept from another computer (synced) chooses the matching look here
  if (state.uiMode.classic && !skin().classic) { state.skin = "eudora-classic"; store.set("skin", state.skin); applySkin(); followLookOrder(); }
  await applyMode();
}

/** Classic's Mailbox ▸ In / Junk / Trash: that mailbox of every account, together. */
function openRole(role) {
  const key = roleView(role);
  if (!key) { status(`No ${{ in: "In", junk: "Junk", trash: "Trash", sent: "Sent" }[role]} mailbox yet.`); return; }
  openView(key);
}

/** Classic's In / Junk / Trash as a view ("#role:in"; not in the sidebar, so made again after it's
 *  drawn and at the start); null when no account has that mailbox. */
function roleView(role) {
  const wanted = { in: "inbox", junk: "ban", trash: "trash-can", sent: "paper-plane" }[role];
  if (!wanted) return null;
  const folders = state.folders.filter((f) => {
    const name = folderName(f);
    return folderIcon(name) === wanted && !((role === "in" || role === "sent") && /^(old|archive)/i.test(name)) && !(role === "sent" && /^out$/i.test(name));
  }).map((f) => f.id);
  if (!folders.length) return null;
  const key = `#role:${role}`;
  state.views.set(key, { kind: "label", folders, title: { in: "In", junk: "Junk", trash: "Trash", sent: "Sent" }[role] });
  return key;
}

/** Quits Eleonora (File ▸ Exit, Ctrl+Q, Pandora's Quit button): every window goes, so every
 *  message being written is asked about first. */
let quitting = false;
async function askToQuit() {
  if (quitting) return;
  quitting = true;
  const drafts = await draftsAllowClosing(true);
  quitting = false;
  if (drafts === false) return;
  invoke("quit_now").catch(() => {});
}

/** Pandora's Previous / Next Unread: the nearest unread message before or after the one chosen,
 *  in the open list as far as it's read; said when there's none. */
function stepUnread(by) {
  const list = state.list;
  if (!list) return;
  const n = listCount(list);
  for (let i = (state.selected < 0 ? (by > 0 ? -1 : n) : state.selected) + by; i >= 0 && i < n; i += by) {
    const row = list.rows.get(i);
    if (!row) break; // (not read yet: the list reads ahead as you go)
    if (row.flags & UNREAD) { select(i, true, "only"); return; }
  }
  status(by > 0 ? tx("No unread message after this one.") : tx("No unread message before this one."));
}

/** Previous / Next Message (classic's toolbar arrows). */
function stepMessage(by) {
  const list = state.list;
  if (!list) return;
  // a message open in a window inside Eleonora (double-clicked, Maximize) shows the one before
  // or after, as classic's arrows did; they had only moved the list behind it
  const open = [...document.querySelectorAll(".cw-reader:not(.min)")].sort((a, b) => (+b.style.zIndex || 0) - (+a.style.zIndex || 0))[0];
  const key = open?.querySelector("iframe[data-reader]")?.dataset.reader;
  const id = list.rows.get(state.selected)?.id;
  if (key && id != null) { readerStep(key, id, by); return; }
  const next = Math.min(listCount(list) - 1, Math.max(0, (state.selected < 0 ? -1 : state.selected) + by));
  select(next, true, "only");
}

// ------------------------------------------------------------------ classic's Alt+arrows In a
// message, Alt+Left / Alt+Up opens the previous message of the list and Alt+Right / Alt+Down the
// next, as classic Eudora's message windows did ("AltArrows", on by default; msgframe.cpp
// PreTranslateMessage). The list in the main window moves with it. In the main window itself they
// step through the list, as Previous / Next Message do.

/** The message `by` rows from message `id` in the open list (its page read when it isn't yet). */
async function neighborMessage(id, by) {
  const list = state.list;
  if (!list) return null;
  let at = -1;
  for (const [i, r] of list.rows) if (r?.id === id) { at = i; break; }
  if (at < 0) return null;
  const to = at + by;
  if (to < 0 || to >= listCount(list)) return null;
  if (!list.rows.get(to)) {
    try { await loadPage(Math.floor(to / PAGE)); } catch { return null; }
  }
  const row = list.rows.get(to);
  return row ? { index: to, row } : null;
}

/** A message window asked for the message before or after its own (main window). */
async function readerStep(target, id, by) {
  const n = await neighborMessage(id, by);
  if (!n) {
    status(by < 0 ? "That's the first message of the list." : "That's the last message of the list.");
    return null;
  }
  select(n.index, true, "only");
  if (typeof target === "string") {
    // a message window inside Eleonora: shown in it, its title too
    const frame = document.querySelector(`iframe[data-reader="${target}"]`);
    frame?.contentWindow?.showReaderMessage?.(n.row.id);
    const title = frame?.closest(".cw")?.querySelector(".cw-title");
    if (title) title.textContent = n.row.subject || "(no subject)";
  }
  return n.row;
}
window.readerStep = readerStep;

/** In a message window: shows another message (Alt+arrows). */
window.showReaderMessage = (id) => {
  showMessage(id);
};

document.addEventListener("keydown", (e) => {
  if (!e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  const by = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[e.key];
  if (!by) return;
  if (e.target.closest?.("input, textarea, select, [contenteditable], dialog")) return;
  e.preventDefault();
  if (!READER) { stepMessage(by); return; }
  if (state.messageId == null) return;
  if (READER_FRAME) { window.parent.readerStep?.(READER_FRAME, state.messageId, by); return; }
  // a message window of its own: the main window knows the list
  const label = window.__TAURI__.webviewWindow.getCurrentWebviewWindow().label;
  window.__TAURI__.event.emit("reader-step", { label, id: state.messageId, by }).catch(() => {});
});
if (!READER) {
  // a message window of its own asked: the message to show goes back to it
  window.__TAURI__.event.listen("reader-step", async (e) => {
    const { label, id, by } = e.payload || {};
    const row = await readerStep(null, id, by);
    if (row) window.__TAURI__.event.emit("reader-show", { label, id: row.id, subject: row.subject || "" }).catch(() => {});
  });
} else if (!READER_FRAME) {
  window.__TAURI__.event.listen("reader-show", (e) => {
    const me = window.__TAURI__.webviewWindow.getCurrentWebviewWindow();
    if (e.payload?.label !== me.label) return;
    showMessage(e.payload.id);
    me.setTitle(e.payload.subject || "Message").catch(() => {});
  });
}

// ------------------------------------------------------------------ classic's Alt-click
// Alt-click on a message gathers every message with the same value in the column clicked (the
// same subject, sender, date…) next to it, in the list's order, and selects them; Shift+Alt-click
// only selects them where they are (classic 7.1's SameItemSelect, "AltClickMoveSummary" on by
// default). The gathered order lasts until the list is sorted again or its mail changes, as
// classic's did; eleonora_core::gather works it out.

/** The columns Alt-click gathers by (the list's column → what's compared). */
const GATHER_KEYS = new Set(["subject", "from", "to", "cc", "date", "added", "size", "attachments", "status", "priority", "label", "list"]);

/** The column under the pointer in a row; looks with no columns gather by subject. */
function columnAt(e) {
  const cell = e.target.closest?.(".cell");
  const m = cell?.className.match(/\bc-([\w-]+)/);
  if (m) return m[1];
  return skin().stacked || skin().line ? "subject" : null;
}

/** A subject as matched: no "Re:" / "Fwd:", spaces evened, any case (as the core). */
function gatherSubject(s) {
  let t = String(s || "").trim();
  for (;;) {
    const m = t.match(/^(re|fw|fwd|aw|wg|sv|tr)\s?:\s*/i);
    if (!m) break;
    t = t.slice(m[0].length);
  }
  return t.replace(/\s+/g, " ").toLowerCase();
}

/** Search results (all here): gathered in the window. */
function gatherRowsHere(list, index, key, selectOnly) {
  const day = (t) => new Date(t * 1000).toDateString();
  const value = {
    subject: (r) => gatherSubject(r.subject), from: (r) => String(r.from || "").trim().toLowerCase(), to: (r) => String(r.to || "").trim().toLowerCase(),
    cc: (r) => String(r.cc || "").trim().toLowerCase(), date: (r) => day(r.date), added: (r) => day(r.added), size: (r) => Math.floor((r.size || 0) / 1024),
    attachments: (r) => r.attachments, status: (r) => r.flags & 15, priority: (r) => (r.flags >> 8) & 7, list: (r) => String(r.list_id || ""),
    label: (r) => (r.labels || []).map((l) => l.name ?? l).sort().join(","),
  }[key];
  const rows = [...list.rows.values()];
  const want = value(rows[index]);
  const same = (r) => value(r) === want;
  const matched = rows.map((r, i) => (same(r) ? i : -1)).filter((i) => i >= 0);
  if (selectOnly) return { matched };
  const order = [...rows.slice(0, index).filter((r) => !same(r)), ...rows.filter(same), ...rows.slice(index + 1).filter((r) => !same(r))];
  const first = rows.slice(0, index).filter((r) => !same(r)).length;
  list.rows = new Map(order.map((r, i) => [i, r]));
  return { matched, first, count: matched.length, anchor: first + matched.indexOf(index) };
}

async function gatherAt(index, column, selectOnly) {
  const list = state.list;
  const row = list?.rows.get(index);
  if (!list || !row || !column) return;
  const key = column === "who" ? sortKeyOf("who") : column === "attach" ? "attachments" : column;
  if (!GATHER_KEYS.has(key)) {
    status(`Alt-click gathers messages by their subject, sender, recipients, date, size, status, priority, label, or mailing list, not by ${columnTitle(column)}.`);
    return;
  }
  const what = { subject: "the same subject", from: "the same sender", to: "the same recipient", cc: "the same Cc", date: "the same date", added: "the same day added", size: "the same size", attachments: "as many attachments", status: "the same status", priority: "the same priority", label: "the same labels", list: "the same mailing list" }[key];
  let g;
  try {
    if (list.kind === "search") {
      g = gatherRowsHere(list, index, key, selectOnly);
    } else {
      if (list.total > 50_000) status(`Gathering the messages with ${what} among ${number.format(list.total)}…`);
      const sort = listSort();
      g = await invoke("gather_list", {
        ...listArgs(list), sort: sort.custom ? sort.key : null, ascending: sort.custom ? sort.asc : null,
        total: list.total, anchor: row.id, key, utcOffset: -new Date().getTimezoneOffset() * 60, selectOnly,
      });
      if (state.list !== list) return;
    }
  } catch (err) { showError("Gathering the messages", err); return; }
  if (selectOnly) {
    state.allSel = false;
    state.sel = new Set(g.matched);
    state.anchor = index;
    state.selected = index;
    showSelection();
    window.announce?.(`${g.matched.length} messages with ${what} selected`);
    status(`${number.format(g.matched.length)} messages with ${what} selected where they are.`);
    return;
  }
  if (list.kind !== "search") {
    list.gather = { key: g.key, total: list.total };
    list.rows = new Map();
    list.stale = null;
    list.pending = new Set();
    list.cached = false;
  }
  clearRows();
  state.allSel = false;
  state.sel = new Set(Array.from({ length: g.count }, (_, i) => g.first + i));
  state.anchor = g.first;
  state.selected = g.anchor;
  // the message clicked stays where it was on screen
  const box = $("list");
  box.scrollTop = Math.max(0, g.anchor * rowHeight - (index * rowHeight - box.scrollTop));
  renderList(true);
  showSelection();
  window.announce?.(`${g.count} messages with ${what} gathered together and selected`);
  status(`${number.format(g.count)} message${g.count === 1 ? "" : "s"} with ${what} gathered together and selected (Shift+Alt-click selects them without moving them; sorting the list puts them back).`);
}

/** F7, classic's "Blah Blah Blah": every header of the message shown, and back. */
function toggleHeaders() {
  if (!current) { status("Open a message first."); return; }
  setView(state.view === "headers" ? "message" : "headers");
  renderBody();
}

// ------------------------------------------------------------------ Find Text, Print, Check Spelling

/** Where the message shown keeps its text: its own frame (HTML mail) or the page. */
function messagePlaces() {
  const frame = $("m-body").querySelector("iframe");
  const doc = frame?.contentDocument;
  return doc?.body ? [{ doc, root: doc.body }] : [{ doc: document, root: $("m-body") }];
}
const messageFinder = textFinder(messagePlaces);
const messageFind = findBar({ bar: "m-find", input: "m-find-text", count: "m-find-count", prev: "m-find-prev", next: "m-find-next", close: "m-find-close" }, messageFinder);

/** Edit ▸ Find Text: in the message being written when there is one, else the one shown. */
function findText(again = false) {
  const writing = activeComposer();
  if (writing) { writing.contentWindow.composeAction?.(again ? "find-again" : "find-text"); return; }
  if (!current) { status("Open a message first: Find Text looks inside it (Find Messages searches them all)."); return; }
  if (again) messageFind.again(1); else messageFind.open();
}

function checkSpellingAction() {
  const writing = activeComposer();
  if (writing) writing.contentWindow.composeAction?.("check-spelling");
  else status("Check Spelling works on a message being written.");
}

/** How messages print (Pandora's print templates; File ▸ Print Preview ▸ Print Setup…): which
 *  header lines, the text size, the attachments' names, quoted text shaded, a line at the top
 *  with the mailbox and when it was printed. Setting `print` (synced). */
const PRINT_DEFAULT = { headers: "brief", size: 13, attachments: true, shade_quotes: true, top_line: false };
async function printTemplate() {
  try { return { ...PRINT_DEFAULT, ...(JSON.parse((await invoke("setting", { key: "print" })) || "{}") || {}) }; } catch { return { ...PRINT_DEFAULT }; }
}

/** The message as it prints, into `frame` (sandboxed, no scripts); calls `ready` once drawn. */
function printInto(frame, m, t, ready) {
  const esc = (s) => String(s ?? "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  const size = Math.max(8, Math.min(24, Number(t.size) || 13));
  const lines = [`<div class="eleonora-print-head" style="font:${size}px 'Segoe UI', sans-serif; margin-bottom: 12px">`];
  if (t.top_line) lines.push(`<div style="font-size: ${size - 2}px; color: #555; border-bottom: 1px solid #999; margin-bottom: 8px">${esc(state.list?.title || "")} · ${esc(tx("Printed"))} ${esc(fullFormat.format(new Date()))}</div>`);
  if (t.headers !== "none") {
    lines.push(`<div style="font-size: ${size + 4}px; font-weight: 600; margin-bottom: 6px">${esc(m.subject || tx("(no subject)"))}</div>`);
    if (t.headers === "all" && m.headers) lines.push(`<pre style="white-space: pre-wrap; font: ${size - 1}px Consolas, monospace; margin: 0">${esc(m.headers)}</pre>`);
    else {
      lines.push(`<div><b>${esc(tx("From:"))}</b> ${esc(people(m.from))}</div>`);
      if (m.to.length) lines.push(`<div><b>${esc(tx("To:"))}</b> ${esc(people(m.to))}</div>`);
      if (m.cc.length) lines.push(`<div><b>${esc(tx("Cc:"))}</b> ${esc(people(m.cc))}</div>`);
      lines.push(`<div><b>${esc(tx("Date:"))}</b> ${esc(m.date ? fullFormat.format(new Date(m.date * 1000)) : "")}</div>`);
    }
  }
  const files = (m.attachments || []).filter((a) => !a.inline);
  if (t.attachments && files.length) lines.push(`<div><b>${esc(tx("Attachments:"))}</b> ${esc(files.map((a) => a.name).join(", "))}</div>`);
  lines.push(`<hr></div>`);
  const css = `<style>body{font-size:${size}px}${t.shade_quotes ? "blockquote{background:#f2f2f2;border-left:3px solid #999;margin-left:0;padding-left:8px}" : ""}</style>`;
  frame.srcdoc = m.html ? sandboxed(m.html) : `<!doctype html><meta charset="utf-8"><style>body{cursor:${IBEAM}}</style><pre style="white-space: pre-wrap; font: ${size}px 'Segoe UI', sans-serif">${esc(m.text || "")}</pre>`;
  frame.addEventListener("load", () => {
    const doc = frame.contentDocument;
    if (!doc?.body) return;
    doc.head?.insertAdjacentHTML("beforeend", css);
    doc.body.insertAdjacentHTML("afterbegin", lines.join(""));
    ready?.(frame);
  }, { once: true });
}

/** File ▸ Print: the message shown, as Print Setup says, through the system's print dialog. */
async function printMessage() {
  const m = current;
  if (!m) { status("Open a message first: Print prints the message shown."); return; }
  const t = await printTemplate();
  $("print-frame")?.remove();
  const frame = document.createElement("iframe");
  frame.id = "print-frame";
  frame.setAttribute("aria-hidden", "true");
  frame.tabIndex = -1;
  frame.setAttribute("sandbox", "allow-same-origin allow-modals");
  frame.style.cssText = "position: fixed; width: 0; height: 0; border: 0; left: -9999px";
  printInto(frame, m, t, (f) => f.contentWindow.print());
  document.body.append(frame);
}

/** File ▸ Print Preview: the page as it prints, with Print Setup beside it (changes show at once). */
async function printPreview() {
  const m = current;
  if (!m) { status("Open a message first: Print Preview shows the message shown."); return; }
  let t = await printTemplate();
  const dialog = el("dialog", "ask print-preview");
  dialog.setAttribute("aria-label", tx("Print Preview"));
  const frame = document.createElement("iframe");
  frame.setAttribute("sandbox", "allow-same-origin allow-modals");
  frame.title = tx("Print Preview");
  const side = el("div", "pp-side");
  const field = (label, input) => { const l = el("label", "pp-row"); l.append(el("span", "", tx(label)), input); return l; };
  const headers = el("select");
  for (const [v, label] of [["brief", "From, To, Cc, Date, and Subject"], ["all", "Every header line"], ["none", "No header lines"]]) {
    const o = el("option", "", tx(label));
    o.value = v;
    headers.append(o);
  }
  const size = el("input");
  size.type = "number";
  size.min = "8";
  size.max = "24";
  const check = (label) => { const l = el("label", "pp-row pp-check"); const c = el("input"); c.type = "checkbox"; l.append(c, el("span", "", tx(label))); return [l, c]; };
  const [attRow, att] = check("The attachments' names");
  const [shadeRow, shade] = check("Quoted text shaded");
  const [topRow, top] = check("A line at the top: the mailbox and when it was printed");
  const fill = () => { headers.value = t.headers; size.value = t.size; att.checked = t.attachments; shade.checked = t.shade_quotes; top.checked = t.top_line; };
  fill();
  const draw = () => printInto(frame, m, t);
  const changed = () => {
    t = { headers: headers.value, size: Number(size.value) || 13, attachments: att.checked, shade_quotes: shade.checked, top_line: top.checked };
    invoke("set_setting", { key: "print", value: JSON.stringify(t) }).catch((err) => showError("Saving Print Setup", err));
    draw();
  };
  for (const i of [headers, size, att, shade, top]) i.addEventListener("change", changed);
  const print = el("button", "primary", tx("Print…"));
  print.addEventListener("click", () => frame.contentWindow?.print());
  const close = el("button", "", tx("Close"));
  close.addEventListener("click", () => dialog.close());
  const buttons = el("div", "p-buttons");
  buttons.append(print, close);
  side.append(el("h2", "", tx("Print Setup")), field("Header lines", headers), field("Text size", size), attRow, shadeRow, topRow, buttons);
  dialog.append(frame, side);
  dialog.addEventListener("close", () => dialog.remove());
  document.body.append(dialog);
  draw();
  dialog.showModal();
  print.focus();
}

document.addEventListener("keydown", (e) => {
  // (F3 itself is the menu's Find Again; Shift+F3 goes back)
  if (e.key === "F3" && e.shiftKey) { e.preventDefault(); if (activeComposer()) activeComposer().contentWindow.composeAction?.("find-previous"); else messageFind.again(-1); }
});

// ------------------------------------------------------------------ Browse…, Import, Open File

/** Browse… beside a path: the system's Open dialog fills it in. */
for (const b of document.querySelectorAll("[data-browse]")) {
  b.addEventListener("click", async (e) => {
    e.preventDefault();
    const field = $(b.dataset.browse);
    let chosen;
    try { chosen = await invoke("pick_paths", { what: b.dataset.what, title: b.title || b.textContent.replace("…", ""), kind: b.dataset.kind || null }); } catch (err) { showError("Choosing", err); return; }
    if (!chosen.length) return;
    if (b.dataset.keepName && field.value) {
      // a file path: the folder chosen, the same file name
      const name = field.value.split(/[\\/]/).pop();
      field.value = `${chosen[0].replace(/[\\/]$/, "")}\\${name}`;
    } else {
      field.value = chosen.join(" | ");
    }
    field.dispatchEvent(new Event("input"));
  });
}

// ------------------------------------------------------------------ address suggestions

/** Settings ▸ Writing ▸ Address completion ▸ Edit the List. */
const completionList = { timer: 0 };

async function openCompletionList() {
  $("cl-find").value = "";
  $("completion-box").showModal();
  await renderCompletionList();
  $("cl-find").focus();
}

async function renderCompletionList() {
  let r, banned;
  try {
    [r, banned] = await Promise.all([invoke("completion_list", { query: $("cl-find").value, limit: 500 }), invoke("completion_banned")]);
  } catch (err) { showError("Reading the suggestions", err); return; }
  $("cl-count").textContent = r.total > r.people.length
    ? `${number.format(r.people.length)} of ${number.format(r.total)} shown: find to narrow it`
    : `${number.format(r.total)} ${r.total === 1 ? "person" : "people"}`;
  const list = $("cl-list");
  list.replaceChildren(...r.people.map((p) => {
    const row = el("div", "cl-row");
    row.setAttribute("role", "listitem");
    const name = el("input");
    name.type = "text";
    name.value = p.name;
    name.placeholder = "(no name)";
    name.setAttribute("aria-label", `Name suggested for ${p.address}`);
    name.addEventListener("change", async () => {
      try { await invoke("completion_set", { address: p.address, name: name.value }); status(`${p.address} is suggested as “${name.value || p.address}”.`); }
      catch (err) { showError("Changing the name", err); }
    });
    const when = p.last ? dateText(p.last * 1000) : "";
    const remove = el("button", "", "×");
    remove.title = `Don't suggest ${p.address} again`;
    remove.setAttribute("aria-label", `Don't suggest ${p.address} again`);
    remove.addEventListener("click", async () => {
      try { await invoke("completion_ban", { address: p.address }); await renderCompletionList(); }
      catch (err) { showError("Taking it out", err); }
    });
    row.append(name, el("span", "cl-addr", p.address), el("span", "cl-when", `${p.sent ? `written to ${number.format(p.sent)}×` : "never written to"}${when ? `, ${when}` : ""}`), remove);
    return row;
  }));
  if (!r.people.length) list.append(el("p", "p-note", $("cl-find").value ? "No one matches." : "No one yet: everyone you write to is added."));
  const out = $("cl-banned");
  out.replaceChildren(...banned.map((a) => {
    const row = el("div", "cl-row");
    row.setAttribute("role", "listitem");
    const back = el("button", "", "Allow Again");
    back.setAttribute("aria-label", `Allow ${a} in the suggestions again`);
    back.addEventListener("click", async () => {
      try { await invoke("completion_unban", { address: a }); await renderCompletionList(); }
      catch (err) { showError("Allowing it again", err); }
    });
    row.append(el("span", "cl-addr", a), back);
    return row;
  }));
  if (!banned.length) out.append(el("p", "p-note", "None: × beside a suggestion (or Shift+Delete) puts an address here."));
}

$("p-comp-edit").addEventListener("click", () => openCompletionList());
$("cl-find").addEventListener("input", () => { clearTimeout(completionList.timer); completionList.timer = setTimeout(renderCompletionList, 200); });
$("cl-add").addEventListener("click", async () => {
  const address = $("cl-new-address").value.trim();
  if (!address.includes("@")) { status("Type the address to add."); $("cl-new-address").focus(); return; }
  try {
    await invoke("completion_set", { address, name: $("cl-new-name").value });
    $("cl-new-name").value = $("cl-new-address").value = "";
    $("cl-find").value = address;
    await renderCompletionList();
  } catch (err) { showError("Adding them", err); }
});
$("cl-close").addEventListener("click", () => $("completion-box").close());

// ------------------------------------------------------------------ Import from Classic Eudora

/** One window for everything in a classic Eudora folder, each part ticked or not: mailboxes one by one, personalities as accounts, filters, nicknames, signatures,
 *  labels. A job (the window holds its download while the mail comes in). */
const classicSettings = { read: null };

function openClassicSettings(path = "") {
  classicSettings.read = null;
  $("cs-found").hidden = true;
  $("cs-progress").hidden = true;
  $("cs-done").hidden = true;
  $("cs-go").disabled = true;
  $("cs-note").textContent = "";
  if (path) $("cs-path").value = path;
  $("classic-settings-box").showModal();
  // an import already running (the window closed and opened again): its progress, and Import
  // stays off until it ends
  invoke("job_state").then((j) => { if (j?.running && j.kind === "import") { csRunning = true; $("cs-go").disabled = true; followJob("cs", () => { csRunning = false; }); } }).catch(() => {});
  if (path) return readClassicSettings();
  $("cs-path").focus();
}
let csRunning = false;

function csMailCount() {
  const ticks = [...$("cs-mailboxes").querySelectorAll("input.cs-mbx")];
  const on = ticks.filter((t) => t.checked);
  const bytes = on.reduce((n, t) => n + Number(t.dataset.bytes || 0), 0);
  // a first guess at the time, from the size chosen: measured on a very fast
  // computer, the whole import (mail, classic's marks, attachments, search) ran at about 13 MB
  // a second; an older computer or a spinning hard disk can take several times as long. While
  // it runs, the window says the time left from the pace measured on this computer.
  const secs = bytes / 13e6;
  const guess = !bytes ? "" : secs < 60 ? "under a minute" : secs < 3600 ? `about ${Math.round(secs / 60)} minute${Math.round(secs / 60) === 1 ? "" : "s"}` : `about ${(secs / 3600).toFixed(1)} hours`;
  $("cs-mail-count").textContent = `${on.length} of ${ticks.length} mailboxes, ${bigSize(bytes)}${guess ? `: ${guess} on a very fast computer, several times as long on an older one or with a spinning hard disk` : ""}`;
  $("cs-mail").checked = on.length > 0;
  csTreeTicks();
  // (All and None do nothing when everything, or nothing, is ticked already: shown off then)
  $("cs-all").disabled = on.length === ticks.length;
  $("cs-none").disabled = on.length === 0;
}

/** Each branch's tick: on when every mailbox under it is, partly when some are. */
function csTreeTicks() {
  for (const t of $("cs-mailboxes").querySelectorAll("input.cs-fol")) {
    const under = [...t.closest(".cs-node").querySelectorAll(":scope > .cs-kids input.cs-mbx")];
    const on = under.filter((u) => u.checked).length;
    t.checked = on > 0 && on === under.length;
    t.indeterminate = on > 0 && on < under.length;
  }
}

/** Opens or closes one branch of the mailbox tree. */
function csTwist(open, kids, show) {
  kids.hidden = !show;
  open.textContent = show ? "\u25BE" : "\u25B8";
  open.setAttribute("aria-expanded", String(show));
}

/** The mailboxes as a tree by classic's folders: a
 *  branch's tick ticks or unticks everything under it; branches open and close (top level open). */
function csMailboxTree(mailboxes) {
  const root = { kids: new Map(), boxes: [] };
  for (const m of mailboxes) {
    const parts = (m.shown || "Inbox").split("/");
    let node = root;
    for (const part of parts.slice(0, -1)) {
      if (!node.kids.has(part)) node.kids.set(part, { kids: new Map(), boxes: [] });
      node = node.kids.get(part);
    }
    node.boxes.push({ ...m, name: parts[parts.length - 1] });
  }
  const total = (node) => {
    let n = node.boxes.length, bytes = node.boxes.reduce((b, m) => b + Number(m.bytes || 0), 0);
    for (const k of node.kids.values()) { const [a, b] = total(k); n += a; bytes += b; }
    return [n, bytes];
  };
  const byName = (a, b) => a.localeCompare(b, undefined, { sensitivity: "base", numeric: true });
  const draw = (node, into, depth) => {
    for (const name of [...node.kids.keys()].sort(byName)) {
      const kid = node.kids.get(name);
      const [n, bytes] = total(kid);
      const branch = el("div", "cs-node");
      branch.setAttribute("role", "treeitem");
      const row = el("div", "cs-row");
      const open = el("button", "cs-twisty");
      open.type = "button";
      open.setAttribute("aria-label", `Show the mailboxes in ${name}`);
      const kids = el("div", "cs-kids");
      kids.setAttribute("role", "group");
      csTwist(open, kids, false);
      open.addEventListener("click", () => csTwist(open, kids, kids.hidden));
      const label = el("label", "cs-label");
      const tick = el("input", "cs-fol");
      tick.type = "checkbox";
      tick.addEventListener("change", () => {
        for (const t of kids.querySelectorAll("input.cs-mbx")) t.checked = tick.checked;
        csMailCount();
      });
      label.append(tick, ` ${name}`, el("span", "p-note", ` ${number.format(n)} ${n === 1 ? "mailbox" : "mailboxes"}, ${bigSize(bytes)}`));
      row.append(open, label);
      branch.append(row, kids);
      into.append(branch);
      draw(kid, kids, depth + 1);
    }
    for (const m of node.boxes.sort((a, b) => byName(a.name, b.name))) {
      const row = el("div", "cs-row cs-leaf");
      row.setAttribute("role", "treeitem");
      const label = el("label", "cs-label");
      const tick = el("input", "cs-mbx");
      tick.type = "checkbox";
      tick.checked = true;
      tick.dataset.folder = m.folder;
      tick.dataset.bytes = m.bytes;
      tick.addEventListener("change", csMailCount);
      label.append(tick, ` ${m.name}`, el("span", "p-note", ` ${bigSize(m.bytes)}${m.toc || m.loose ? "" : " \u00B7 no .toc file"}`));
      row.append(label);
      into.append(row);
    }
  };
  const boxes = $("cs-mailboxes");
  boxes.replaceChildren();
  boxes.setAttribute("role", "tree");
  draw(root, boxes, 0);
}

async function readClassicSettings() {
  const path = $("cs-path").value.trim();
  if (!path) { $("cs-note").textContent = "Choose classic Eudora's folder first."; return; }
  // each step as it goes, with the seconds so far
  let step = "Reading classic Eudora's folder";
  const started = Date.now();
  const show = () => {
    const secs = Math.round((Date.now() - started) / 1000);
    $("cs-note").textContent = `${step}…${secs >= 2 ? ` (${secs} s)` : ""}`;
  };
  show();
  const tick = setInterval(show, 1000);
  const unlisten = await window.__TAURI__.event.listen("classic-read", (e) => { step = String(e.payload); show(); }).catch(() => null);
  const done = () => { clearInterval(tick); unlisten?.(); };
  let s;
  try {
    s = await invoke("classic_settings_read", { path });
  } catch (err) {
    done();
    $("cs-note").textContent = `Couldn't read it: ${err}`;
    return;
  }
  done();
  classicSettings.read = s;
  // mail: every mailbox, ticked
  csMailboxTree(s.mailboxes);
  if (!s.mailboxes.length) $("cs-mailboxes").append(el("p", "p-note", "No mailboxes in this folder."));
  $("cs-mail-title").textContent = `Mail (${s.mailboxes.length} mailboxes)`;
  csMailCount();
  $("cs-mail").disabled = !s.mailboxes.length;
  $("cs-attach-label").textContent = `Attachments and pictures in the Attach and Embedded folders (${number.format(s.attachment_files)} files)`;
  $("cs-attach").checked = s.attachment_files > 0;
  // personalities
  const list = $("cs-accounts");
  list.replaceChildren();
  for (const p of s.personalities) {
    const c = p.config;
    const row = el("div", "cs-account");
    const label = el("label", "p-row");
    const tick = el("input");
    tick.type = "checkbox";
    tick.checked = !p.exists;
    tick.disabled = p.exists;
    tick.dataset.address = p.address;
    const kind = c.protocol === "pop3" ? "POP3" : "IMAP";
    label.append(tick, ` ${p.persona === "Dominant" ? "Main personality" : p.persona}: ${p.address} (${kind}, ${c.server || "no server"}${c.server ? `:${c.port}` : ""}${p.exists ? "; already in Eleonora, left as it is" : ""})`);
    row.append(label);
    if (!p.exists) {
      const pw = el("input");
      pw.type = "password";
      pw.autocomplete = "off";
      pw.placeholder = "password";
      pw.dataset.password = p.address;
      pw.setAttribute("aria-label", `Password for ${p.address}`);
      row.append(pw);
    }
    for (const n of p.notes) row.append(el("div", "p-note", n));
    list.append(row);
  }
  if (!s.personalities.length) list.append(el("p", "p-note", "No personalities with an email address in eudora.ini."));
  $("cs-check-label").textContent = s.check_minutes > 0
    ? `Check for mail as often as classic Eudora did (every ${s.check_minutes} minutes)`
    : "Check for mail as often as classic Eudora did (it checked only when asked: Eleonora's usual 5 minutes stays)";
  $("cs-check").checked = s.check_minutes > 0;
  // filters
  $("cs-filters-title").textContent = `Filters (${number.format(s.filters)} in Filters.pce)`;
  $("cs-filters").checked = s.filters > 0;
  $("cs-filters").disabled = s.filters === 0;
  options($("cs-filters-into"), [["", "each message's own account (each personality's mail in its own mailboxes)"],
    ...s.personalities.map((p) => [p.address, p.address])], "");
  // nicknames
  $("cs-nicks-title").textContent = `Nicknames (${number.format(s.nicknames)})`;
  $("cs-nicks").checked = s.nicknames > 0;
  $("cs-nicks").disabled = s.nicknames === 0;
  // which account gets the mail
  $("cs-note").textContent = "Listing your accounts…";
  const here = (await invoke("accounts", { counts: false }).catch(() => null))?.accounts || [];
  const ownAccounts = here.filter((a) => ["graph", "gmail", "imap", "pop3", "eudora", "mailboxes"].includes(a.kind));
  const personas = s.personalities.filter((p) => !ownAccounts.some((a) => (a.address || "").toLowerCase() === p.address.toLowerCase()));
  options($("cs-mail-into"), [
    ["personality", `the main personality's account${s.owner ? ` (${s.owner})` : ""}: In becomes its Inbox`],
    ...personas.filter((p) => p.address !== s.owner).map((p) => [`address:${p.address}`, `the personality ${p.persona}: ${p.address} (added by this import)`]),
    ...ownAccounts.map((a) => [`account:${a.id}`, `${a.label || a.address || a.name} (already in Eleonora${a.kind_name ? `, ${a.kind_name}` : ""})`]),
    ["own", "an account of its own, named as in classic Eudora"],
  ], "personality");
  $("cs-note").textContent = "Listing your address books…";
  const { targets } = await contactTargets();
  options($("cs-nicks-into"), [["", "the main personality (on this computer)"],
    ...targets.map((t) => [String(t.account), `${t.address} (${t.service})`])], "");
  // other settings
  $("cs-sigs-label").textContent = s.signatures.length ? `Signatures (${s.signatures.join(", ")})` : "Signatures (none in Sigs)";
  $("cs-sigs").checked = s.signatures.length > 0;
  $("cs-sigs").disabled = !s.signatures.length;
  $("cs-labels-label").textContent = s.labels.length ? `Label names and colors (${s.labels.map((l) => l.name).join(", ")})` : "Label names and colors (classic's own seven)";
  $("cs-labels").checked = s.labels.length > 0;
  $("cs-labels").disabled = !s.labels.length;
  const ownWords = s.dictionary + s.dictionary_pairs;
  $("cs-dictionary-label").textContent = ownWords
    ? `Spelling dictionary (${number.format(s.dictionary)} words you added${s.dictionary_pairs ? ` and ${number.format(s.dictionary_pairs)} Always change pairs` : ""})`
    : "Spelling dictionary (nothing of your own in classic's dictionary)";
  $("cs-dictionary").checked = ownWords > 0;
  $("cs-dictionary").disabled = !ownWords;
  $("cs-typos-label").textContent = s.typos ? `Classic's typo list as Always change pairs (${number.format(s.typos)}: “teh” → “the”)` : "Classic's typo list (not in this folder)";
  $("cs-typos").checked = false;
  $("cs-typos").disabled = !s.typos;
  // the look and feel the person had chosen in classic (eudora.ini): offered, ticked
  const own = classicLookWords(s.look || {});
  $("cs-like-own-row").hidden = !own.length;
  $("cs-like-own-list").textContent = own.join("; ");
  $("cs-like-own").checked = own.length > 0 && $("cs-like").checked;
  // what's missing or can't be read: said here, and those parts are simply left out
  const left = [...s.missing];
  if (s.stationery) left.push(`${number.format(s.stationery)} stationery files aren't brought in (Eleonora has no stationery; a filter that replies with one still reads it from classic's folder).`);
  const leftBox = $("cs-left");
  leftBox.replaceChildren();
  if (left.length) {
    leftBox.append(el("div", "", "Won't be imported:"));
    const ul = el("ul");
    for (const l of left) ul.append(el("li", "", l));
    leftBox.append(ul);
  }
  $("cs-found").hidden = false;
  $("cs-go").disabled = csRunning;
  $("cs-note").textContent = `Found ${s.mailboxes.length} mailboxes, ${s.personalities.length} ${s.personalities.length === 1 ? "personality" : "personalities"}, ${number.format(s.filters)} filters, and ${number.format(s.nicknames)} nicknames. Untick anything you don't want, then Import.`;
}

$("p-classic-settings").addEventListener("click", () => openClassicSettings());
$("im-classic-settings").addEventListener("click", (e) => { e.preventDefault(); const p = $("im-paths").value.split("|")[0].trim(); $("import-box").close(); openClassicSettings(p); });
$("cs-read").addEventListener("click", () => readClassicSettings());
$("cs-path").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); readClassicSettings(); } });
$("cs-open-all").addEventListener("click", () => { for (const b of $("cs-mailboxes").querySelectorAll(".cs-twisty")) csTwist(b, b.closest(".cs-node").querySelector(":scope > .cs-kids"), true); });
$("cs-close-all").addEventListener("click", () => { for (const b of $("cs-mailboxes").querySelectorAll(".cs-twisty")) csTwist(b, b.closest(".cs-node").querySelector(":scope > .cs-kids"), false); });
$("cs-all").addEventListener("click", () => { for (const t of $("cs-mailboxes").querySelectorAll("input.cs-mbx")) t.checked = true; csMailCount(); });
$("cs-none").addEventListener("click", () => { for (const t of $("cs-mailboxes").querySelectorAll("input.cs-mbx")) t.checked = false; csMailCount(); });
$("cs-mail").addEventListener("change", () => {
  for (const t of $("cs-mailboxes").querySelectorAll("input.cs-mbx")) t.checked = $("cs-mail").checked;
  csMailCount();
});
$("cs-cancel").addEventListener("click", () => $("classic-settings-box").close());
$("cs-save-log").addEventListener("click", async () => {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "folder", title: "Save the import log in", kind: null }); } catch (err) { showError("Choosing", err); return; }
  if (!chosen?.length) return;
  try { $("cs-log-note").textContent = `Saved as ${await invoke("import_log_save", { folder: chosen[0] })}`; } catch (err) { showError("Saving the log", err); }
});
$("cs-stop").addEventListener("click", () => invoke("job_cancel"));
$("cs-go").addEventListener("click", async () => {
  const s = classicSettings.read;
  if (!s || csRunning) return;
  const accounts = [...$("cs-accounts").querySelectorAll("input[type=checkbox]:checked:not(:disabled)")].map((t) => ({
    address: t.dataset.address,
    password: $("cs-accounts").querySelector(`input[data-password="${CSS.escape(t.dataset.address)}"]`)?.value || null,
  }));
  const ticks = [...$("cs-mailboxes").querySelectorAll("input.cs-mbx")];
  const chosen = ticks.filter((t) => t.checked).map((t) => t.dataset.folder);
  const into = $("cs-nicks-into").value;
  const choice = {
    accounts,
    leave_on_server: $("cs-leave").checked,
    check_every: $("cs-check").checked,
    filters: $("cs-filters").checked,
    filters_into: $("cs-filters-into").value || null,
    replace_rules: $("cs-replace").checked,
    make_mailboxes: $("cs-make").checked,
    run_on_arrival: $("cs-arrival").checked,
    nicknames: $("cs-nicks").checked,
    nicknames_into: into ? Number(into) : null,
    mail: chosen.length > 0,
    mailboxes: chosen.length === ticks.length ? null : chosen,
    mail_into_personality: $("cs-mail-into").value !== "own",
    mail_into_account: $("cs-mail-into").value.startsWith("account:") ? Number($("cs-mail-into").value.slice(8)) : null,
    mail_into_address: $("cs-mail-into").value.startsWith("address:") ? $("cs-mail-into").value.slice(8) : null,
    marks: $("cs-marks").checked,
    ignore_toc: $("cs-unlisted").checked,
    attachments: $("cs-attach").checked,
    signatures: $("cs-sigs").checked,
    labels: $("cs-labels").checked,
    dictionary: $("cs-dictionary").checked || $("cs-typos").checked,
    typos: $("cs-typos").checked,
  };
  $("cs-go").disabled = true;
  if (choice.replace_rules && choice.filters && !(await askYesNo("Replace your rules?", "The rules already in Eleonora are replaced by classic Eudora's filters.", "Replace Them", "Cancel"))) { $("cs-go").disabled = false; return; }
  $("cs-note").textContent = "";
  await workLikeClassic();
  try {
    $("cs-go").disabled = true;
    csRunning = true;
    $("cs-done").hidden = true;
    await invoke("classic_import", { path: $("cs-path").value.trim(), choice });
    followJob("cs", async (j) => {
      csRunning = false;
      csShowDone(j);
      // finished: Import stays off, so the same mail isn't imported twice by a second click;
      // reading a folder again, or opening the window again, turns it back on
      if (!j.failed) $("cs-go").disabled = true;
      if (!j.failed && /The mail waits for your answer/.test(j.result || "")) {
        const merge = await ask({
          title: "That address has an account already",
          text: `${(j.result || "").replace(/^[\s\S]*The mail waits for your answer: /, "")}\n\nAdd classic Eudora's mail to it, or keep it as an account of its own?`,
          buttons: [{ label: "Keep It Apart", value: false }, { label: "Add to It", value: true, primary: true }],
        });
        if (merge != null) {
          // only the mail (and its marks and attachments) again: the settings are done
          const mailOnly = { ...choice, accounts: [], filters: false, nicknames: false, signatures: false, labels: false, check_every: false, merge_account: merge };
          try { await invoke("classic_import", { path: $("cs-path").value.trim(), choice: mailOnly }); followJob("cs", (k) => { if (!k.failed) $("cs-go").disabled = true; refresh(true); }); } catch (err) { showError("Importing", err); }
        }
      }
      if (j.failed) {
        if (/already has an account|merge/i.test(j.result || "")) {
          const merge = await ask({
            title: "That address has an account already",
            text: `${j.result}\n\nAdd classic Eudora's mail to it, or keep it as an account of its own?`,
            buttons: [{ label: "Keep It Apart", value: false }, { label: "Add to It", value: true, primary: true }],
          });
          if (merge != null) {
            try { await invoke("classic_import", { path: $("cs-path").value.trim(), choice: { ...choice, accounts: [], merge_account: merge } }); followJob("cs", (k) => { if (!k.failed) $("cs-go").disabled = true; refresh(true); }); } catch (err) { showError("Importing", err); }
          }
        }
        return;
      }
      if (choice.accounts.length) invoke("check_mail").catch(() => {});
      await refresh(true);
      await loadAccounts(true);
      renderSidebar();
      // and again shortly: the mailboxes showed only later, after Done
      for (const ms of [3000, 15000]) setTimeout(async () => { await refresh(true); await loadAccounts(true); renderSidebar(); }, ms);
      if ($("prefs").open) openPrefs();
    });
  } catch (err) { csRunning = false; $("cs-go").disabled = false; showError("Importing", err); }
});

/** A finished import: "Done" in large letters where the bar was, then the report, a line each
 *  (what came in, with counts and the time; then what needs a look), as written in its log. */
function csShowDone(j) {
  if (j.failed || !j.result) return;
  $("cs-progress").hidden = true;
  const report = $("cs-report");
  report.replaceChildren();
  let list = null;
  for (const line of j.result.split("\n")) {
    if (line.startsWith("\u2022 ")) {
      if (!list) { list = el("ul"); report.append(list); }
      list.append(el("li", "", line.slice(2)));
    } else {
      list = null;
      const look = line === "Needs a look:";
      report.append(el(look ? "h4" : "p", look ? "cs-look" : "", line));
    }
  }
  $("cs-log-note").textContent = "";
  $("cs-done").hidden = false;
  $("cs-done-title").focus();
}

/** After mail from a classic Eudora folder came in: the rest of it (its personalities, filters,
 *  nicknames, signatures, labels) is offered, in the Import from Classic Eudora window. */
async function offerClassicSettings(paths) {
  const folder = paths.find((p) => !/\.(mbx|mbox|eml|txt)$/i.test(p));
  if (!folder) return;
  let s;
  try { s = await invoke("classic_settings_read", { path: folder }); } catch { return; }
  if (!s.personalities.length && !s.filters && !s.nicknames && !s.signatures.length) return;
  const more = await askYesNo(
    "Bring in classic Eudora's settings too?",
    `This folder also has ${s.personalities.length} ${s.personalities.length === 1 ? "personality" : "personalities"}, ${number.format(s.filters)} filters, ${number.format(s.nicknames)} nicknames, and ${s.signatures.length} signatures. Choose which to bring in?`,
    "Choose What to Bring In",
    "Not Now",
  );
  if (!more) return;
  $("import-box").close();
  await openClassicSettings(folder);
  // (the mail just came in)
  for (const t of $("cs-mailboxes").querySelectorAll("input.cs-mbx")) t.checked = false;
  csMailCount();
  $("cs-attach").checked = false;
}

/** Import from Classic Eudora ▸ Work like classic Eudora: each part
 *  ticked is put in effect as the import starts. */
async function workLikeClassic() {
  if (!$("cs-like").checked) return;
  const done = [];
  // one set of mailboxes (Mailboxes mode): chosen here, so the Classic look doesn't ask about
  // it again
  if (state.mailboxes && $("cs-like-mailboxes").checked !== !!state.mailboxes.mode.on) {
    await setMailboxesMode($("cs-like-mailboxes").checked);
  } else if (state.mailboxes && !state.mailboxes.mode.asked) {
    try { await invoke("mailboxes_mode_set", { on: $("cs-like-mailboxes").checked }); await loadMailboxesMode(); } catch { /* (asked later instead) */ }
  }
  if ($("cs-like-mailboxes").checked) done.push("one set of mailboxes");
  if ($("cs-like-look").checked) {
    setSkin("eudora-classic");
    done.push("the Classic Eudora look and keys");
  }
  if ($("cs-like-quote").checked) {
    try { await invoke("set_setting", { key: "reply-quoting", value: "classic" }); done.push("“>” quoting"); }
    catch (err) { showError("Setting classic quoting", err); }
  }
  if ($("cs-like-attach").checked) {
    try {
      const now = await invoke("attachment_files");
      const o = now.options || {};
      // (classic's own "Delete attachments when emptying Trash", TidyAttach, comes along)
      const tidy = !!classicSettings.read?.tidy_attach;
      // pictures shown in messages: in Embedded as classic kept them, else in Attach
      const embedded = $("cs-like-embedded").checked;
      await invoke("attachment_files_set", { options: { on: true, min_kb: o.min_kb ?? 0, pictures: embedded ? true : (o.pictures ?? true), programs: o.programs ?? false, folder: "Attach", embedded_folder: embedded ? "Embedded" : "", delete_on_empty: tidy || !!o.delete_on_empty } });
      done.push(embedded ? "attachments as files in Attach, pictures in Embedded" : "attachments as files in Attach");
    } catch (err) { showError("Keeping attachments as files", err); }
  }
  if ($("cs-like-pictures").checked) {
    pictures.everyMessage = true;
    try { await savePictureSettings(); done.push("pictures from the web in every message"); } catch (err) { showError("Showing pictures in every message", err); }
  }
  if ($("cs-like-own").checked && !$("cs-like-own-row").hidden) {
    try { done.push(...(await takeClassicLook(classicSettings.read?.look || {}))); } catch (err) { showError("Taking on classic Eudora's display settings", err); }
  }
  if (done.length) status(`Working like classic Eudora: ${done.join(", ")}.`);
}

/** Classic Eudora's own display settings (its eudora.ini's look and feel), in words. */
function classicLookWords(look) {
  const words = [];
  if (look.preview_pane != null) words.push(look.preview_pane ? "the preview pane shown" : "no preview pane");
  if (look.window_tabs != null) words.push(look.window_tabs ? "window tabs" : "no window tabs");
  if (look.ctrl_r_all) words.push("Ctrl+R replies to all");
  if (look.ctrl_j_junk) words.push("Ctrl+J marks Junk");
  if (look.message_font || look.message_font_points) {
    words.push(`messages written in ${[look.message_font, look.message_font_points ? `${look.message_font_points} points` : ""].filter(Boolean).join(", ")}`);
  }
  return words;
}

/** Takes on classic's display settings. */
async function takeClassicLook(look) {
  const done = [];
  if (look.preview_pane != null) {
    store.set("previewOff", !look.preview_pane);
    applyPreview();
    done.push(look.preview_pane ? "the preview pane" : "no preview pane");
  }
  if (look.window_tabs != null) {
    windowTabChoices["eudora-classic"] = look.window_tabs;
    await invoke("set_setting", { key: "ui:window-tabs", value: JSON.stringify(windowTabChoices) });
    window.updateWinTabs?.();
    done.push(look.window_tabs ? "window tabs" : "no window tabs");
  }
  if (look.ctrl_r_all != null || look.ctrl_j_junk != null) {
    state.uiMode = { ...state.uiMode, ctrl_r_all: !!look.ctrl_r_all, ctrl_j_junk: !!look.ctrl_j_junk };
    await applyMode();
    done.push("classic's key choices");
  }
  if (look.message_font || look.message_font_points) {
    const known = MAIL_FONTS.find(([name]) => name.toLowerCase() === String(look.message_font || "").toLowerCase());
    const d = {};
    if (look.message_font) d.family = known ? known[1] : `'${look.message_font.replace(/'/g, "")}', Arial, sans-serif`;
    if (look.message_font_points) d.size = look.message_font_points;
    await invoke("set_setting", { key: "compose-font", value: JSON.stringify(d) });
    window.__TAURI__.event.emit("compose-font", d).catch(() => {});
    done.push("classic's message font");
  }
  return done;
}
const CS_LIKE = ["cs-like-look", "cs-like-mailboxes", "cs-like-quote", "cs-like-attach", "cs-like-pictures"];
for (const id of CS_LIKE) {
  $(id).addEventListener("change", () => { $("cs-like").checked = CS_LIKE.some((x) => $(x).checked); });
}
$("cs-like").addEventListener("change", () => { for (const id of [...CS_LIKE, "cs-like-embedded", "cs-like-own"]) $(id).checked = $("cs-like").checked; syncEmbeddedChoice(); });
// (the Embedded folder only means something with attachments kept as files)
function syncEmbeddedChoice() { $("cs-like-embedded").disabled = !$("cs-like-attach").checked; }
$("cs-like-attach").addEventListener("change", syncEmbeddedChoice);

/** The Import window's buttons: off while an import or a look runs, and after an import has
 *  finished, until other files or another folder are chosen (Import clicked again on a
 *  finished .pst had said nothing about it being done). */
const importWindow = { finished: false };
function importButtons(running) {
  const stop = running || importWindow.finished;
  $("im-go").disabled = stop;
  $("im-look").disabled = stop;
}
function importFinished(on) {
  importWindow.finished = on;
  $("im-done").hidden = !on;
  $("im-cancel").classList.toggle("primary", on);
  $("im-go").classList.toggle("primary", !on);
  importButtons(false);
}

async function openImport(paths = "") {
  $("im-progress").hidden = true;
  $("im-survey").hidden = true;
  importFinished(false);
  if (paths) $("im-paths").value = paths;
  $("import-box").showModal();
  // (an import still running from before: shown, its buttons off)
  const running = await invoke("job_state").catch(() => null);
  if (running?.running && running.kind === "import") { importButtons(true); followImport([]); }
}
// other files or another place: Import and Look Through It again
for (const id of ["im-paths", "im-account", "im-into", "im-merge", "im-only-new"]) {
  $(id).addEventListener(id === "im-merge" || id === "im-only-new" ? "change" : "input", () => {
    if (importWindow.finished) { importFinished(false); $("im-progress").hidden = true; $("im-survey").hidden = true; }
  });
}
$("im-cancel").addEventListener("click", () => $("import-box").close());
$("im-stop").addEventListener("click", () => invoke("job_cancel"));
function followImport(paths) {
  followJob("im", async (j) => {
    if (!j.failed && !/\bstopped\b|canceled/i.test(j.result || "")) {
      importFinished(true);
      $("im-done-title").focus();
      await refresh(true); await loadAccounts(true); renderSidebar();
      await offerClassicSettings(paths);
      offerClassic();
    } else {
      importButtons(false);
      if (/already has an account|AccountExists|merge/i.test(j.result || "")) $("im-merge").focus();
    }
  });
}
$("im-go").addEventListener("click", async () => {
  if (importWindow.finished) return;
  const merge = $("im-merge").value;
  const paths = $("im-paths").value.split("|").map((p) => p.trim()).filter(Boolean);
  if (!paths.length) { status("Choose a folder or files to import first."); $("im-paths").focus(); return; }
  importButtons(true);
  $("im-survey").hidden = true;
  try {
    await invoke("import_files", {
      paths,
      into: $("im-into").value || null,
      account: $("im-account").value || null,
      merge: merge === "merge" ? true : merge === "separate" ? false : null,
      onlyNew: $("im-only-new").checked,
    });
  } catch (err) { importButtons(false); showError("Importing", err); return; }
  followImport(paths);
});


/** Look Through It: what
 *  an import of the paths would bring in, and how much of it the library has already. */
$("im-look").addEventListener("click", async () => {
  const paths = $("im-paths").value.split("|").map((p) => p.trim()).filter(Boolean);
  $("im-survey").hidden = true;
  try {
    await invoke("import_survey", { paths });
  } catch (err) { showError("Looking through", err); return; }
  importButtons(true);
  followJob("im", (j) => {
    importButtons(false);
    if (j.failed) return;
    let s;
    try { s = JSON.parse(j.result); } catch { return; }
    $("im-line").textContent = "";
    showImportSurvey(s);
  });
});

function showImportSurvey(s) {
  const n = (v) => number.format(v);
  const box = $("im-survey");
  const line = (text, strong) => {
    const p = document.createElement("div");
    if (strong) p.className = "im-survey-new";
    p.textContent = text;
    box.append(p);
  };
  box.replaceChildren();
  line(tx("Found {messages} messages in {mailboxes} mailboxes ({size}).", { messages: n(s.messages), mailboxes: n(s.mailboxes), size: sizeText(s.bytes) }));
  for (const k of s.kinds) line("• " + tx("{kind}: {messages} messages in {mailboxes} mailboxes", { kind: tx(k.kind), messages: n(k.messages), mailboxes: n(k.mailboxes) }));
  if (s.classic_owner) line(tx("A classic Eudora folder: {address}'s mail.", { address: s.classic_owner }));
  line(tx("Already in the library: {n}", { n: n(s.already) }));
  line(tx("There more than once: {n}", { n: n(s.repeated) }));
  line(tx("New: {n}", { n: n(s.new) }), true);
  if (s.without_id) line(tx("{n} of the new ones have no Message-ID: any that are the same as a stored message, byte for byte, are still recognized while importing.", { n: n(s.without_id) }));
  if (s.skipped.length) {
    line(tx("Left out, not mail: {n}", { n: n(s.skipped.length) }));
    box.lastChild.title = s.skipped.slice(0, 40).map(([f, why]) => `${f}: ${why}`).join("\n");
  }
  box.hidden = false;
}

// ------------------------------------------------------------------ Import from an Eleonora backup

/** File ▸ Import from an Eleonora Backup…: another computer's mail merged in (not a restore). Read
 *  It lists the backup's accounts (from its database alone); Import brings in those ticked. */
const backupImport = { read: "", finished: false };
function openBackupImport() {
  $("bi-progress").hidden = true;
  backupImport.finished = false;
  $("bi-go").disabled = !backupImport.read || backupImport.read !== $("bi-path").value.trim();
  $("bimport-box").showModal();
  $("bi-path").focus();
}
for (const id of ["bi-path", "bi-password"]) {
  $(id).addEventListener("input", () => {
    backupImport.read = "";
    backupImport.finished = false;
    $("bi-found").hidden = true;
    $("bi-go").disabled = true;
  });
}
$("bi-close").addEventListener("click", () => $("bimport-box").close());
$("bi-stop").addEventListener("click", () => invoke("job_cancel"));
$("bi-read").addEventListener("click", async () => {
  const path = $("bi-path").value.trim();
  if (!path) { status("Choose the backup first."); $("bi-path").focus(); return; }
  $("bi-found").hidden = true;
  try {
    await invoke("backup_import_look", { path, password: $("bi-password").value || null });
  } catch (err) { showError("Reading the backup", err); return; }
  $("bi-read").disabled = true;
  followJob("bi", (j) => {
    $("bi-read").disabled = false;
    $("bi-go").disabled = true;
    if (j.failed) return;
    let look;
    try { look = JSON.parse(j.result); } catch { return; }
    $("bi-line").textContent = "";
    $("bi-progress").hidden = true;
    showBackupLook(look);
    backupImport.read = path;
  });
});

function showBackupLook(look) {
  const n = (v) => number.format(v);
  const about = [tx("Made {when} by {app}.", { when: whenText(look.created * 1000), app: look.app })];
  if (look.device === "phone") about.push(tx("It was made on a phone, which may have kept only recent mail."));
  if (look.same_library) about.push(tx("It's a backup of this library: everything in it is here already, unless it was deleted since."));
  if (look.space_free != null && look.space_free < look.space_needed + 2 ** 30) {
    about.push(tx("Reading it needs {size} free beside the library; there's {free}.", { size: sizeText(look.space_needed + 2 ** 30), free: sizeText(look.space_free) }));
  }
  if (!look.accounts.length) about.push(tx("It holds no mail."));
  $("bi-about").textContent = about.join(" ");
  const list = $("bi-accounts");
  list.replaceChildren();
  for (const a of look.accounts) {
    const row = el("label", "p-row");
    const box = document.createElement("input");
    box.type = "checkbox";
    box.value = a.id;
    box.checked = a.suggested;
    const name = a.label || a.address || tx(a.kind_name);
    const where = a.joins ? tx("goes into {account} here", { account: a.joins }) : tx("a new account here");
    const parts = [tx("{messages} messages in {folders} folders", { messages: n(a.messages), folders: n(a.folders) }), where];
    if (a.in_trash) parts.push(tx("{n} in Trash, Junk, or Spam", { n: n(a.in_trash) }));
    if (!a.suggested) parts.push(tx("on a server: its mail comes from there"));
    row.append(box, ` ${name} (${tx(a.kind_name)}): ${parts.join(" · ")}`);
    list.append(row);
    box.addEventListener("change", () => { $("bi-go").disabled = backupImport.finished || !list.querySelector("input:checked"); });
  }
  $("bi-found").hidden = false;
  $("bi-go").disabled = !list.querySelector("input:checked");
}

$("bi-go").addEventListener("click", async () => {
  if (backupImport.finished) return;
  const accounts = [...$("bi-accounts").querySelectorAll("input:checked")].map((b) => Number(b.value));
  if (!accounts.length) { status("Tick the accounts to import."); return; }
  $("bi-go").disabled = true;
  $("bi-read").disabled = true;
  try {
    await invoke("backup_import_run", { path: $("bi-path").value.trim(), password: $("bi-password").value || null, accounts, leaveOutTrash: $("bi-trash").checked });
  } catch (err) { $("bi-go").disabled = false; $("bi-read").disabled = false; showError("Importing from the backup", err); return; }
  followJob("bi", async (j) => {
    $("bi-read").disabled = false;
    if (!j.failed && !/\bstopped\b|canceled/i.test(j.result || "")) {
      // (finished: Import stays off until another backup is chosen)
      backupImport.finished = true;
      $("bi-go").disabled = true;
      await refresh(true); await loadAccounts(true); renderSidebar();
    } else {
      $("bi-go").disabled = false;
    }
  });
});

// ------------------------------------------------------------------ Export to Classic Eudora

/** File ▸ Export ▸ Classic Eudora…: a folder classic Eudora 7 opens (a job: only reads the library). */
/** The mailboxes, grouped as the sidebar shows them and in name order. */
async function openExportClassic() {
  $("ec-progress").hidden = true;
  const list = $("ec-accounts");
  list.replaceChildren();
  try { if (!state.accounts) await loadAccounts(true); } catch {}
  const all = state.accounts?.accounts || [];
  const name = (a) => a.label || a.address || a.name || "";
  // (a CardDAV / CalDAV account holds no mail)
  const mail = all.filter((a) => a.kind !== "dav");
  const servers = ["graph", "gmail", "imap", "pop3"];
  const groups = [
    ["Your accounts", mail.filter((a) => servers.includes(a.kind))],
    ["Shared mailboxes", mail.filter((a) => a.kind === "graph-shared")],
    ["Mail imported from files", mail.filter((a) => a.kind !== "graph-shared" && !servers.includes(a.kind))],
  ].filter(([, members]) => members.length);
  const one = mail.length === 1;
  for (const [title, members] of groups) {
    const group = el("div", "ec-group");
    group.setAttribute("role", "group");
    const head = el("div", "ec-group-title", title);
    head.id = `ec-g-${title.replace(/\W+/g, "-")}`;
    group.setAttribute("aria-labelledby", head.id);
    group.append(head);
    for (const a of [...members].sort((x, y) => name(x).localeCompare(name(y), undefined, { sensitivity: "base" }))) {
      const label = el("label", "p-row");
      const box = document.createElement("input");
      box.type = "checkbox";
      box.checked = one;
      box.value = String(a.id);
      box.addEventListener("change", ecReady);
      const shown = a.label && a.address && a.label !== a.address ? `${a.label} (${a.address})` : name(a);
      label.append(box, ` ${shown} · ${a.kind_name}${a.messages != null ? ` · ${number.format(a.messages)} messages` : ""}`);
      group.append(label);
    }
    list.append(group);
  }
  if (!$("ec-dest").value) {
    try { $("ec-dest").value = (await invoke("classic_mirror")).suggested; } catch {}
  }
  ecReady();
  $("export-classic-box").showModal();
  (one ? $("ec-dest") : list.querySelector("input[type=checkbox]") || $("ec-dest")).focus();
}
/** Export works only once a mailbox is ticked and a folder named. */
function ecReady() {
  const ticked = $("ec-accounts").querySelector("input[type=checkbox]:checked");
  $("ec-none").hidden = !!ticked;
  $("ec-go").disabled = !ticked || !$("ec-dest").value.trim();
}
$("ec-dest").addEventListener("input", ecReady);
$("ec-cancel").addEventListener("click", () => $("export-classic-box").close());
$("ec-stop").addEventListener("click", () => invoke("job_cancel"));
$("ec-go").addEventListener("click", async () => {
  const boxes = [...$("ec-accounts").querySelectorAll("input[type=checkbox]")];
  const chosen = boxes.filter((b) => b.checked).map((b) => Number(b.value));
  if (!chosen.length) { ecReady(); return; }
  const dest = $("ec-dest").value.trim();
  try {
    await invoke("export_classic", {
      dest: $("ec-dest").value,
      // (every account ticked = every account, including ones added later in the copy kept current)
      accounts: chosen.length === boxes.length ? [] : chosen,
      rules: $("ec-rules").checked,
      contacts: $("ec-contacts").checked,
    });
    followJob("ec", async (j) => {
      ecReady();
      if (j.failed) return;
      const open = await ask({
        title: "Export successful",
        text: j.result || `Exported to classic Eudora in ${dest}.`,
        buttons: [{ label: "Close", value: false }, { label: "Open Folder", value: true, primary: true }],
      });
      if (open) invoke("open_folder", { path: dest }).catch((err) => showError("Opening the folder", err));
    });
  } catch (err) { showError("Exporting to classic Eudora", err); }
});

/** Settings ▸ Data Files ▸ Import and export: how it's set. */
async function showClassicMirror() {
  try {
    const v = await invoke("classic_mirror");
    $("p-classic-on").checked = !!v.settings.on;
    $("p-classic-folder").value = v.settings.folder || v.suggested;
    $("p-classic-state").textContent = v.settings.on
      ? `Kept current in ${v.settings.folder}. New mail goes there within minutes; Tools ▸ Activity shows how it's going.`
      : "Off.";
  } catch {}
}
async function saveClassicMirror() {
  const on = $("p-classic-on").checked;
  try {
    const s = await invoke("classic_mirror_set", { on, folder: $("p-classic-folder").value, accounts: [] });
    $("p-classic-state").textContent = s.on
      ? `Kept current in ${s.folder}. The first copy is written a batch at a time in the background (Tools ▸ Activity shows how far it is). Changes made in classic Eudora don't come back.`
      : "Off. The classic folder stays as it is.";
    status(s.on ? "A classic Eudora copy is kept current." : "The classic Eudora copy is no longer kept current.");
  } catch (err) {
    $("p-classic-on").checked = false;
    $("p-classic-state").textContent = "Off.";
    showError("Keep a classic Eudora copy current", err);
  }
}
$("p-classic-on").addEventListener("change", saveClassicMirror);

/** A spelling language's name in the window's language ("en_GB" → "English (United Kingdom)"). */
function spellLanguageName(code) {
  try { return new Intl.DisplayNames([navigator.language || "en"], { type: "language" }).of(code.replace(/_/g, "-")) || code; } catch { return code; }
}

/** Fills a list with "Default (…)" and every installed spelling language, the chosen one selected
 *  (setting `spell-language`, this computer only; empty or one no longer installed = the default). */
async function fillSpellLanguages(select) {
  let known, chosen;
  try {
    [known, chosen] = await Promise.all([invoke("spell_languages"), invoke("setting", { key: "spell-language" }).catch(() => "")]);
  } catch (err) {
    select.replaceChildren(el("option", "", "Not available on this computer"));
    select.disabled = true;
    return;
  }
  chosen = String(chosen || "").replace(/"/g, "");
  const others = known.installed.filter((c) => c !== known.default).sort((a, b) => spellLanguageName(a).localeCompare(spellLanguageName(b)));
  const def = el("option", "", `Default (${spellLanguageName(known.default)})`);
  def.value = "";
  select.replaceChildren(def, ...others.map((c) => { const o = el("option", "", spellLanguageName(c)); o.value = c; return o; }));
  select.value = others.includes(chosen) ? chosen : "";
  select.disabled = false;
}
/** Settings ▸ Writing ▸ Spelling ▸ Your Dictionary: the words added and those always ignored, one
 *  a line, to change, add, or remove, and classic Eudora's dictionary to bring in. */
$("p-spell-words").addEventListener("click", async () => {
  let lists;
  try { lists = await invoke("spell_words"); } catch (err) { showError("Reading your dictionary", err); return; }
  const box = el("div", "spell-words");
  const area = (id, label, words, note) => {
    // (a section each: its name above, the list filling its width, what it takes below)
    const part = el("div", `sw-part ${id}`);
    const l = el("label", "sw-label", label);
    l.htmlFor = id;
    const t = el("textarea");
    t.id = id;
    t.rows = 9;
    t.spellcheck = false;
    t.value = words.join("\n");
    t.setAttribute("aria-describedby", `${id}-note`);
    const n = el("p", "p-note", note);
    n.id = `${id}-note`;
    part.append(l, t, n);
    return [part];
  };
  box.append(
    ...area("sw-words", `Words in your dictionary (${number.format(lists.words.length)})`, lists.words, "One a line, spelled as it's right: “Eleonora” is also right as “ELEONORA”, but “eleonora” is still flagged."),
    ...area("sw-ignored", `Words always ignored (${number.format(lists.ignored.length)})`, lists.ignored, "One a line: never flagged, in any capitals."),
    ...area("sw-changes", `Always change (${number.format(lists.changes.length)})`, lists.changes.map(([from, to]) => `${from} → ${to}`), "One a line, the wrong word, an arrow (→, ->, or a colon), then what it becomes: “teh → the”. Check Spelling changes these by itself, and so does typing when Fix spelling as you type is on. Capitals follow the word typed: “Teh” becomes “The”."),
  );
  const classic = el("button", "sw-classic", "Bring In Classic Eudora's Dictionary…");
  classic.type = "button";
  classic.addEventListener("click", async () => {
    const chosen = await invoke("pick_paths", { what: "folder", title: "Classic Eudora's folder (the one with eudora.ini and uignore.tlx)", kind: null }).catch((err) => { showError("Choosing a folder", err); return null; });
    const folder = chosen?.[0];
    if (!folder) return;
    try {
      const typos = await ask({
        title: "Classic Eudora's typo list too?",
        text: "Classic Eudora came with a list of about 350 common typos and their fixes (“teh” → “the”, “adn” → “and”). Add them to your Always change list too?",
        buttons: [{ label: "Cancel", value: null }, { label: "Only My Own", value: "own" }, { label: "Add the Typos Too", value: "typos", primary: true }],
      });
      if (!typos) return;
      const r = await invoke("spell_import_classic", { folder, typos: typos === "typos" });
      if (!r.files.length && !r.typos) { tell("No dictionary there", "There's no uignore.tlx (classic Eudora's own dictionary) in that folder. It's in classic Eudora's mail folder, beside eudora.ini."); return; }
      const now = await invoke("spell_words");
      $("sw-words").value = now.words.join("\n");
      $("sw-changes").value = now.changes.map(([from, to]) => `${from} → ${to}`).join("\n");
      tell("Classic Eudora's dictionary", `${number.format(r.found)} words found, ${number.format(r.added)} new to your dictionary; ${number.format(r.added_pairs)} new Always change pairs (${number.format(r.pairs)} of your own${typos === "typos" ? `, ${number.format(r.typos)} from classic's typo list` : ""}).`);
    } catch (err) { showError("Bringing in classic Eudora's dictionary", err); }
  });
  box.append(classic);
  const answer = await ask({ title: "Your Dictionary", text: "", content: box, buttons: [{ label: "Cancel", value: null }, { label: "Save", value: "save", primary: true }] });
  if (answer !== "save") return;
  const lines = (id) => $(id).value.split(/\r?\n/).map((w) => w.trim()).filter(Boolean);
  const changes = [];
  const unread = [];
  for (const line of lines("sw-changes")) {
    const pair = line.split(/\s*(?:→|->|:)\s*/);
    if (pair.length === 2 && pair[0] && pair[1]) changes.push(pair); else unread.push(line);
  }
  try {
    const kept = await invoke("spell_words_set", { words: { words: lines("sw-words"), ignored: lines("sw-ignored"), changes } });
    status(`Your dictionary: ${number.format(kept.words.length)} words, ${number.format(kept.ignored.length)} always ignored, ${number.format(kept.changes.length)} always changed.`);
    if (unread.length) tell("Some changes weren't kept", `These lines aren't a word, an arrow, and its fix, so they were left out:\n\n${unread.slice(0, 20).join("\n")}`);
  } catch (err) { showError("Saving your dictionary", err); }
});
// Edge's own shortcuts (Diagnostics): off unless turned on here; applied to every window
$("p-edge-keys").addEventListener("change", (e) => {
  const on = e.target.checked;
  invoke("set_setting", { key: "edge-keys", value: on ? "on" : "off" })
    .then(() => invoke("edge_keys_set", { on }))
    .then(() => status(on ? "Edge's own shortcuts are on in Eleonora's windows (Shift+Esc, F12, F5…)." : "Edge's own shortcuts are off in Eleonora's windows."))
    .catch((err) => showError("Saving Edge's shortcuts", err));
});
// (on at start only when turned on here; they're off unless so)
if (!READER) invoke("setting", { key: "edge-keys" }).then((v) => { if (v === "on") invoke("edge_keys_set", { on: true }); }).catch(() => {});
// the red wavy lines while writing; setting `spell-underline`, unset = on; message windows read
// it when they get the focus classic Eudora 7.1's UTF-8 kept as Windows-1252 ("cafÃ©"), shown
// right; setting `repair-classic-utf8`, unset = on; the message shown is drawn again
$("p-repair-utf8").addEventListener("change", (e) => {
  invoke("set_setting", { key: "repair-classic-utf8", value: e.target.checked ? "on" : "off" })
    .then(() => {
      status(e.target.checked ? "Accented letters classic Eudora stored wrongly are put right when shown." : "Classic Eudora's messages are shown exactly as stored.");
      if (state.messageId) showMessage(state.messageId);
    })
    .catch((err) => showError("Saving the classic accented letters choice", err));
});
$("p-spell-underline").addEventListener("change", (e) => {
  invoke("set_setting", { key: "spell-underline", value: e.target.checked ? "on" : "off" })
    .then(() => status(e.target.checked ? "Misspelled words are underlined as you type." : "Misspelled words aren't underlined as you type; Check Spelling still checks a message when you ask."))
    .catch((err) => showError("Saving Underline misspelled words", err));
});
$("p-autocorrect").addEventListener("change", (e) => {
  invoke("set_setting", { key: "autocorrect", value: e.target.checked ? "on" : "off" })
    .then(() => status(e.target.checked ? "Words on your Always change list are fixed as you type." : "Words on your Always change list are fixed only by Check Spelling."))
    .catch((err) => showError("Saving Fix spelling as you type", err));
});
$("p-spell-language").addEventListener("change", (e) => {
  invoke("set_setting", { key: "spell-language", value: e.target.value })
    .then(() => status(`Spelling is checked in ${e.target.selectedOptions[0].textContent}.`))
    .catch((err) => showError("Saving the spelling language", err));
});
// Settings ▸ Writing ▸ Subjects: Let me edit the subjects of messages (this computer only)
// Before sending (Pandora's checks): `send-checks` {attachment, spam}, both on at first
async function loadWritingHelp() {
  let c = { words: true, emoji: true, blank_lines: true };
  try { c = { ...c, ...(JSON.parse((await invoke("setting", { key: "writing-help" })) || "{}") || {}) }; } catch { /* (the defaults) */ }
  $("p-help-words").checked = c.words !== false;
  $("p-help-emoji").checked = c.emoji !== false;
  $("p-blank-lines").checked = c.blank_lines !== false;
}
for (const id of ["p-help-words", "p-help-emoji", "p-blank-lines"]) {
  $(id).addEventListener("change", () => {
    const value = JSON.stringify({ words: $("p-help-words").checked, emoji: $("p-help-emoji").checked, blank_lines: $("p-blank-lines").checked });
    invoke("set_setting", { key: "writing-help", value }).catch((err) => showError("Saving word completion", err));
  });
}
async function loadSendChecks() {
  let c = { attachment: true, spam: true };
  try { c = { ...c, ...(JSON.parse((await invoke("setting", { key: "send-checks" })) || "{}") || {}) }; } catch { /* (the defaults) */ }
  $("p-check-attachment").checked = c.attachment !== false;
  $("p-check-spam").checked = c.spam !== false;
}
for (const id of ["p-check-attachment", "p-check-spam"]) {
  $(id).addEventListener("change", () => {
    const value = JSON.stringify({ attachment: $("p-check-attachment").checked, spam: $("p-check-spam").checked });
    invoke("set_setting", { key: "send-checks", value }).catch((err) => showError("Saving the checks before sending", err));
  });
}
$("p-edit-subjects").addEventListener("change", (e) => {
  invoke("set_setting", { key: "edit-subjects", value: e.target.checked ? "on" : "off" })
    .then(() => document.body.classList.toggle("edit-subjects", e.target.checked))
    .then(() => status(e.target.checked ? "You can edit subjects now: click the subject above a message." : "Subjects can no longer be edited (the ones you changed stay as they are)."))
    .catch((err) => showError("Saving Subjects", err));
});

// Settings ▸ Data Files ▸ Attachments as files (setting attachments-as-files; this computer only):
// the font new messages start in (Settings ▸ Font for new messages; setting "compose-font" =
// {family, size, color}): every message window takes a change at once
fillFontSelect($("p-cfont-family"), "font");
fillFontSelect($("p-cfont-size"), "size");
async function loadComposeFont() {
  let d = {};
  try { d = JSON.parse((await invoke("setting", { key: "compose-font" })) || "{}") || {}; } catch { /* (none yet) */ }
  $("p-cfont-family").value = d.family || "";
  $("p-cfont-size").value = Number(d.size) > 7 ? String(d.size) : "";
  $("p-cfont-color-on").checked = !!d.color;
  $("p-cfont-color").value = d.color || "#000000";
  $("p-cfont-color").disabled = !d.color;
  showComposeFontSample();
}
function showComposeFontSample() {
  const box = $("p-cfont-family");
  box.style.fontFamily = box.value || "";
}
async function saveComposeFont() {
  const d = {};
  if ($("p-cfont-family").value) d.family = $("p-cfont-family").value;
  if ($("p-cfont-size").value) d.size = Number($("p-cfont-size").value);
  if ($("p-cfont-color-on").checked) d.color = $("p-cfont-color").value;
  $("p-cfont-color").disabled = !$("p-cfont-color-on").checked;
  showComposeFontSample();
  try {
    await invoke("set_setting", { key: "compose-font", value: JSON.stringify(d) });
    window.__TAURI__.event.emit("compose-font", d).catch(() => {});
    status("New messages start in this font.");
  } catch (err) { showError("Saving the font for new messages", err); }
}
for (const id of ["p-cfont-family", "p-cfont-size", "p-cfont-color", "p-cfont-color-on"]) $(id).addEventListener("change", saveComposeFont);

// attachments written once each into Attachments/<year>/<month>, the message files without them;
// the download moves new mail's out, and older mail's when asked, a batch each round
let filesTimer = null;
// what's saved, so the boxes below the main one (shown unchecked while it's off) keep their choices
let filesSaved = null;
function showAttachmentFiles(v) {
  const o = v.options;
  filesSaved = { ...o };
  // the boxes that only mean something while attachments are kept as files show unchecked and
  // can't be used while that's off; a file kept before can still go with Empty Trash
  const trashMeans = !!o.on || v.detached > 0;
  $("p-files-on").checked = !!o.on;
  $("p-files-min").value = String(o.min_kb || 0);
  $("p-files-pictures").checked = !!o.on && !!o.pictures;
  $("p-files-programs").checked = !!o.on && !!o.programs;
  $("p-files-trash").checked = trashMeans && !!o.delete_on_empty;
  $("p-files-trash").disabled = !trashMeans;
  if (document.activeElement !== $("p-files-folder")) $("p-files-folder").value = o.folder;
  const ownFolder = !!(o.embedded_folder || "").trim();
  $("p-files-embedded-on").checked = !!o.on && !!o.pictures && ownFolder;
  if (document.activeElement !== $("p-files-embedded")) $("p-files-embedded").value = ownFolder ? o.embedded_folder : "Embedded/%year%/%month%";
  $("p-files-embedded").disabled = !o.on || !o.pictures || !ownFolder;
  $("p-files-embedded-on").disabled = !o.on || !o.pictures;
  $("p-files-embedded-example").textContent = !o.on ? "Off: attachments and pictures stay inside their messages." : !o.pictures ? "Off: pictures stay inside their messages." : ownFolder ? `For example: ${v.embedded_example}. The same variables work here.` : "Off: pictures go into the attachments' folder.";
  $("p-files-example").textContent = `For example: ${v.example}. A file that came in several messages is kept once, where the first one put it; changing the folder applies to files written from then on.`;
  const vars = $("p-files-vars");
  if (!vars.childElementCount) for (const [name, what] of v.variables) vars.append(el("li", "", `${name}: ${what}`));
  for (const id of ["p-files-min", "p-files-pictures", "p-files-programs", "p-files-folder"]) $(id).disabled = !o.on;
  const job = v.job;
  const running = !!job.kind;
  $("p-files-out").disabled = running || !o.on;
  $("p-files-back").disabled = running || v.detached === 0;
  $("p-files-stop").hidden = !running;
  const bar = $("p-files-progress");
  bar.hidden = !running;
  const total = Math.max(job.total, job.done);
  if (running) { bar.max = Math.max(total, 1); bar.value = job.done; }
  const kept = `${number.format(v.detached)} message${v.detached === 1 ? "" : "s"} have their attachments as files: ${number.format(v.files)} file${v.files === 1 ? "" : "s"}, ${sizeText(v.bytes)}.`;
  let line;
  if (running) {
    line = `${job.kind === "out" ? "Moving attachments out of older mail" : "Putting attachments back"}: message ${number.format(job.done)} of ${number.format(total)} (${total ? Math.floor((job.done * 100) / total) : 0}%), newest first. ${number.format(job.changed)} written again so far. It goes on in the background while you work; closing Eleonora pauses it.`;
  } else if (job.finished && job.last === "out") {
    line = `Older mail done ${whenText(job.finished * 1000)}: ${number.format(job.changed)} message${job.changed === 1 ? "" : "s"} written again, ${number.format(job.files)} file${job.files === 1 ? "" : "s"} written. ${kept} Maintenance gives back the space in the message files.`;
  } else if (job.finished && job.last === "back") {
    line = `Attachments put back ${whenText(job.finished * 1000)}: ${number.format(job.changed)} message${job.changed === 1 ? "" : "s"} whole again. The files in the Attachments folder are still there; delete them yourself if you don't want them.`;
  } else if (job.finished && job.last === "stop") {
    line = `Stopped. ${kept}`;
  } else {
    line = o.on ? `On for new mail. ${kept}` : (v.detached ? `Off for new mail. ${kept}` : "Off.");
  }
  $("p-files-state").textContent = line;
  clearTimeout(filesTimer);
  if (running && $("prefs").open) filesTimer = setTimeout(loadAttachmentFiles, 2000);
}
async function loadAttachmentFiles() {
  try { showAttachmentFiles(await invoke("attachment_files")); } catch {}
}
async function saveAttachmentFiles(e) {
  const on = $("p-files-on").checked;
  const was = filesSaved || {};
  // the main box just turned on: the boxes below come back as they were chosen; while it's off,
  // their (unchecked) look isn't a choice and the saved ones stay
  const shown = on && was.on;
  const options = {
    on,
    min_kb: Math.max(0, parseInt($("p-files-min").value, 10) || 0),
    pictures: shown ? $("p-files-pictures").checked : was.pictures ?? true,
    programs: shown ? $("p-files-programs").checked : !!was.programs,
    delete_on_empty: $("p-files-trash").disabled ? !!was.delete_on_empty : $("p-files-trash").checked,
    folder: $("p-files-folder").value.trim(),
    embedded_folder: shown
      ? ($("p-files-embedded-on").checked ? ($("p-files-embedded").value.trim() || "Embedded/%year%/%month%") : "")
      : was.embedded_folder || "",
  };
  try {
    showAttachmentFiles(await invoke("attachment_files_set", { options }));
    status(options.on ? "Attachments of new mail are kept as files from now on." : "Attachments of new mail stay inside their messages.");
  } catch (err) { showError("Saving Attachments as files", err); loadAttachmentFiles(); }
}
for (const id of ["p-files-on", "p-files-min", "p-files-pictures", "p-files-programs", "p-files-folder", "p-files-trash", "p-files-embedded-on", "p-files-embedded"]) $(id).addEventListener("change", saveAttachmentFiles);
async function runAttachmentFiles(kind) {
  try {
    showAttachmentFiles(await invoke("attachment_files_run", { kind }));
    if (kind !== "stop") status(kind === "out" ? "Moving attachments out of older mail: Settings ▸ Data Files and Tools ▸ Activity show how far it is." : "Putting attachments back: Settings ▸ Data Files and Tools ▸ Activity show how far it is.");
  } catch (err) { showError("Attachments as files", err); }
}
// the folder in the system's file manager: the part of the setting before its first variable,
// inside the library
$("p-files-open").addEventListener("click", async () => {
  const root = state.libraryPath || "";
  if (!root) return;
  const sep = root.includes("\\") ? "\\" : "/";
  const fixed = ($("p-files-folder").value || "Attachments").split(/[\\/]/).filter(Boolean);
  const at = fixed.findIndex((p) => p.includes("%"));
  const parts = at < 0 ? fixed : fixed.slice(0, at);
  const dir = [root.replace(/[\\/]+$/, ""), ...parts].join(sep);
  try { await invoke("open_folder", { path: dir }); }
  catch { status(tx("There's no attachments folder yet: it's made when the first attachment is kept as a file.")); }
});
$("p-files-out").addEventListener("click", async () => {
  const sure = await askYesNo(
    "Move attachments out of older mail?",
    "Eleonora will write each attachment of your older mail as a file in the Attachments folder, once each, and write its message again without it, newest mail first. Nothing changes on your mail servers, and every message still reads exactly as it came. With a large library this takes hours; it goes on in the background while Eleonora is open, and Stop ends it at any time. The space in the message files comes back at the next maintenance.",
    "Move Them Out",
    "Not Now",
  );
  if (sure) runAttachmentFiles("out");
});
$("p-files-back").addEventListener("click", async () => {
  const sure = await askYesNo(
    "Put attachments back into their messages?",
    "Eleonora will write every message whose attachments are files whole again, with its attachments inside it, newest first, in the background. The files in the Attachments folder stay where they are.",
    "Put Them Back",
    "Not Now",
  );
  if (sure) runAttachmentFiles("back");
});
$("p-files-stop").addEventListener("click", () => runAttachmentFiles("stop"));
$("p-classic-folder").addEventListener("change", () => { if ($("p-classic-on").checked) saveClassicMirror(); });
/** File ▸ Open File: messages, calendar files (.ics, .cal), and contact files open in windows of
 *  their own; mailbox files are brought in under Imports (classic's Open). */
async function openFile() {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "files", title: "Open messages, mailboxes, calendar or contact files", kind: "open" }); } catch (err) { showError("Choosing files", err); return; }
  if (!chosen.length) return;
  let rest = chosen;
  try { rest = await invoke("open_paths", { paths: chosen }); } catch (err) { showError("Opening the files", err); return; }
  if (rest.length) openImport(rest.join(" | "));
}

// ------------------------------------------------------------------ Optimize, Forget Sign-ins, Work Offline, Activity

function openOptimize() {
  $("op-progress").hidden = true;
  $("op-go").disabled = false;
  $("optimize-box").showModal();
}
$("op-cancel").addEventListener("click", () => $("optimize-box").close());
$("op-stop").addEventListener("click", () => invoke("job_cancel"));
$("op-go").addEventListener("click", async () => {
  try {
    await invoke("optimize_library", { vacuum: $("op-vacuum").checked });
    followJob("op");
  } catch (err) { showError("Optimizing", err); }
});

async function forgetSignIns() {
  let list;
  try { list = await invoke("sign_ins", { forget: false }); } catch (err) { showError("Reading the sign-ins", err); return; }
  if (!list.length) { status("No sign-ins or passwords are kept on this computer."); return; }
  if (!(await askYesNo("Forget sign-ins", `Forget these on this computer?\n\n• ${list.join("\n• ")}\n\nDownloading and sending wait until you sign in or type the passwords again. Your mail, settings and sync key stay.`, "Forget them"))) return;
  try {
    const done = await invoke("sign_ins", { forget: true });
    status(`Forgotten: ${done.length} sign-ins and passwords.`);
  } catch (err) { showError("Forgetting the sign-ins", err); }
}

async function toggleOffline() {
  try {
    const now = await invoke("offline", { on: null });
    const offline = await invoke("offline", { on: !now });
    showOffline(offline);
    status(offline
      ? "Working offline: nothing is downloaded or sent, and changes wait for the servers. Messages you send wait in Out."
      : "Online again: sending what waits in Out and checking for mail.");
  } catch (err) { showError("Work Offline", err); }
}

function showOffline(offline) {
  document.body.classList.toggle("offline", offline);
  $("offline-badge")?.toggleAttribute("hidden", !offline);
}

/** The status bar's note of background work: the jobs that did something in the
 *  last 20 s, else changes still waiting for the servers; a click opens Activity. */
const BG_RECENT = 20;
async function showBackgroundWork() {
  const b = $("bg-text");
  let a = null;
  try { a = await invoke("background_jobs"); } catch { /* (none) */ }
  // the window's own job (the spam filter deciding for many messages): its count and Stop
  let job = null;
  try { job = await invoke("sort_progress"); } catch { /* (none) */ }
  $("job-stop").hidden = !job;
  const now = Math.floor(Date.now() / 1000);
  // (a long step, ANALYZE on a big database, can go a while without a word)
  const fresh = a && (now - a.updated < 60 || (a.jobs.some((j) => j.working) && now - a.updated < 1800));
  const busy = fresh ? a.jobs.filter((j) => now - j.active <= BG_RECENT && j.last > 0 && !j.working) : [];
  const waiting = fresh ? a.jobs.filter((j) => j.left > 0) : [];
  // a long job working now (maintenance): its step as it goes
  const working = fresh ? a.jobs.filter((j) => j.working) : [];
  const sep = $("download").hidden ? "" : " · ";
  const quiet = !job && !working.length && !busy.length;
  if (job) {
    b.replaceChildren(document.createTextNode(sep), el("span", "bg-spin"), document.createTextNode(` Spam filter: deciding ${number.format(job[0])} of ${number.format(job[1])}`));
  } else if (working.length) {
    b.replaceChildren(document.createTextNode(sep), el("span", "bg-spin"), document.createTextNode(` ${working.map((j) => `${j.name.replace(/\s*\(.*\)$/, "")}: ${jobStep(j)}`).join(" · ")}`));
  } else if (busy.length) {
    b.replaceChildren(document.createTextNode(sep), el("span", "bg-spin"), document.createTextNode(` ${busy.map((j) => `${j.name} (${number.format(j.last)})`).join(" · ")}`));
  } else if (waiting.length) {
    b.replaceChildren(document.createTextNode(sep + waiting.map((j) => `${number.format(j.left)} waiting: ${j.name.replace(/\s*\(.*\)$/, "")}`).join(" · ")));
  } else {
    b.replaceChildren();
  }
  b.classList.toggle("quiet", quiet);
  showStatusWork();
}

/** The status bar's right side shows when there's anything to say (it always opens Activity). */
function showStatusWork() {
  $("bg-work").hidden = $("download").hidden && !$("bg-text").textContent;
}
$("job-stop").addEventListener("click", async () => {
  try { await invoke("sort_stop"); status("Stopping the spam filter: nothing has moved."); } catch (err) { showError("Stopping", err); }
});
$("bg-work").addEventListener("click", () => openActivity());
if (!READER) {
  setTimeout(showBackgroundWork, 3000);
  setInterval(showBackgroundWork, 3000);
}

/** A long job's step in words: "Step 2 of 5: giving back the space… (400 of 9,000)". */
function jobStep(j) {
  return `${j.now || "starting"}${j.of > 5 ? ` (${number.format(j.done)} of ${number.format(j.of)})` : ""}`;
}

// The user is here (said at most once a minute): scheduled maintenance waits until Eleonora hasn't
// been used for a while
let lastInput = Date.now();
let lastSaid = 0;
for (const kind of ["keydown", "mousedown", "wheel"]) window.addEventListener(kind, () => { lastInput = Date.now(); }, { passive: true, capture: true });
if (!READER) {
  invoke("user_active").catch(() => {});
  setInterval(() => {
    if (lastInput > lastSaid) {
      lastSaid = Date.now();
      invoke("user_active").catch(() => {});
    }
  }, 60_000);
}

/** Activity's table of background jobs. */
async function renderJobs(a) {
  const table = $("ac-jobs");
  if (!a?.jobs?.length) { table.replaceChildren(el("tr", "", "Nothing has run in the background yet (the download reports here every few seconds).")); return; }
  const now = Math.floor(Date.now() / 1000);
  const ago = (t) => (!t ? "not yet" : now - t < 60 ? "just now" : now - t < 3600 ? `${Math.round((now - t) / 60)} min ago` : timeFormat.format(new Date(t * 1000)));
  // (when it runs next instead of "not yet")
  const inTime = (t) => {
    const s = t - now;
    if (s <= 15) return "in a few seconds";
    if (s < 90) return `in ${s} seconds`;
    if (s < 5400) return `in ${Math.round(s / 60)} minutes`;
    if (s < 129600) return `in ${Math.round(s / 3600)} hours`;
    return `in ${Math.round(s / 86400)} days`;
  };
  const head = el("tr");
  for (const h of ["", "Job", "Last did", "When", "This session", "Waiting", ""]) head.append(el("th", "", h));
  // the download first (the main job), then the busiest
  const order = (j) => (j.key === "download" ? 0 : 1);
  const rows = [...a.jobs].sort((x, y) => order(x) - order(y) || (y.active || 0) - (x.active || 0)).map((j) => {
    const busy = !j.paused && (j.working || (now - j.active <= BG_RECENT && j.last > 0));
    const tr = el("tr", busy ? "busy" : j.paused ? "paused" : "");
    const mark = el("td", "");
    if (busy) mark.append(el("span", "bg-spin"));
    const took = j.took == null ? "" : ` (took ${j.took < 60 ? `${j.took} s` : `${Math.round(j.took / 60)} min`})`;
    const did = j.paused ? `Paused${j.said ? ` · last: ${j.said}` : ""}`
      : j.working ? `Now: ${jobStep(j)}${j.started ? ` (started ${ago(j.started)})` : ""}` : `${j.said || "—"}${took}`;
    const when = j.paused ? "paused"
      : j.working ? "now"
      : [j.active ? ago(j.active) : "", j.next ? `next ${inTime(j.next)}` : ""].filter(Boolean).join(" · ") || "—";
    // the next move for this job: the download as the status bar's, the others Pause / Resume
    const act = el("td", "ac-act");
    if (j.key === "download") {
      if (pauseMode === "none") act.append(jobButton("⏸ Pause", () => setPause("old")), jobButton("⏹ Stop", () => setPause("all"), true));
      else if (pauseMode === "old") act.append(jobButton("▶ Resume", () => setPause("none")), jobButton("⏹ Stop", () => setPause("all"), true));
      else act.append(jobButton("▶ Resume", () => setPause("none")));
    } else if (j.key !== "stats") {
      act.append(j.paused ? jobButton("▶ Resume", () => pauseJob(j.key, false)) : jobButton("⏸ Pause", () => pauseJob(j.key, true)));
    }
    // what it did to each message (the jobs that act on messages)
    if (DETAILED.has(j.key)) act.append(jobButton("Details", () => showDetails(j.key, j.name)));
    tr.append(mark, el("td", "", j.name), el("td", "", did), el("td", "", when), el("td", "num", number.format(j.total)), el("td", "num", j.left == null ? "" : number.format(j.left)), act);
    return tr;
  });
  // the window's own spam-filter run, with its Stop
  let sortJob = null;
  try { sortJob = await invoke("sort_progress"); } catch { /* (none) */ }
  if (sortJob) {
    const tr = el("tr", "busy");
    const mark = el("td", "");
    mark.append(el("span", "bg-spin"));
    const act = el("td", "ac-act");
    act.append(jobButton("⏹ Stop", () => invoke("sort_stop").then(renderActivity), true));
    tr.append(mark, el("td", "", "Spam filter (Sort with the Spam Filter)"), el("td", "", `Now: deciding ${number.format(sortJob[0])} of ${number.format(sortJob[1])}; nothing moves until you choose Move`), el("td", "", "now"), el("td", "num", ""), el("td", "num", ""), act);
    rows.splice(1, 0, tr);
  }
  // the user's own runs (Sort with the Spam Filter, Filter Messages): their details too
  for (const [key, name] of [["sort", "Sort with the Spam Filter (your own runs)"], ["filter", "Filter Messages (your own runs)"]]) {
    const tr = el("tr", "");
    const act = el("td", "ac-act");
    act.append(jobButton("Details", () => showDetails(key, name)));
    tr.append(el("td", ""), el("td", "", name), el("td", "", "—"), el("td", "", ""), el("td", "num", ""), el("td", "num", ""), act);
    rows.push(tr);
  }
  table.replaceChildren(head, ...rows);
}
/** The jobs that log what they did to each message (Activity ▸ Details). */
const DETAILED = new Set(["rules", "server", "archive", "views", "alerts"]);

/** A button in Activity's table. */
function jobButton(label, onClick, stop = false) {
  const b = el("button", stop ? "dl-btn stop" : "dl-btn", label);
  b.type = "button";
  b.addEventListener("click", async () => { await onClick(); renderActivity(); });
  return b;
}

/** Pauses or resumes one background job (the download passes it over until resumed). */
async function pauseJob(key, paused) {
  try {
    await invoke("job_pause", { key, paused });
    status(paused ? "Paused: that job waits until you resume it (Activity)." : "Resumed.");
  } catch (err) { showError("Pausing the job", err); }
}

/** Activity, docked above the status bar: the status bar's click and Tools ▸ Activity open it, or
 *  close it when open; its height is kept. The mail stays usable meanwhile. */
let activityTimer = 0;
async function openActivity() {
  const dock = $("activity-box");
  if (!dock.hidden) { closeActivity(); return; }
  dock.style.height = `${store.get("activityHeight", 300)}px`;
  dock.hidden = false;
  await renderActivity();
  clearInterval(activityTimer);
  activityTimer = setInterval(() => { if (!dock.hidden && $("ac-details").hidden) renderActivity(); }, 2000);
}
function closeActivity() {
  $("activity-box").hidden = true;
  clearInterval(activityTimer);
}
$("ac-close").addEventListener("click", closeActivity);
// its top edge: dragged to make it taller or shorter
$("ac-grip").addEventListener("mousedown", (e) => {
  e.preventDefault();
  const dock = $("activity-box");
  const startY = e.clientY;
  const start = dock.offsetHeight;
  document.body.classList.add("dragging");
  const move = (ev) => { dock.style.height = `${Math.max(120, Math.min(window.innerHeight - 200, start + startY - ev.clientY))}px`; };
  const up = () => {
    document.body.classList.remove("dragging");
    window.removeEventListener("mousemove", move);
    window.removeEventListener("mouseup", up);
    store.set("activityHeight", dock.offsetHeight);
  };
  window.addEventListener("mousemove", move);
  window.addEventListener("mouseup", up);
});
// its height by keyboard too (WCAG 2.5.7): ↑ taller, ↓ shorter (Shift: more), Home / End
(() => {
  const grip = $("ac-grip");
  grip.tabIndex = 0;
  grip.setAttribute("role", "separator");
  grip.setAttribute("aria-orientation", "horizontal");
  grip.setAttribute("aria-label", "Height of the Activity panel");
  grip.addEventListener("keydown", (e) => {
    const dock = $("activity-box");
    const most = window.innerHeight - 200;
    const now = dock.offsetHeight;
    const step = e.shiftKey ? 80 : 20;
    const to = { ArrowUp: now + step, ArrowDown: now - step, Home: 120, End: most }[e.key];
    if (to === undefined) return;
    e.preventDefault();
    const h = Math.max(120, Math.min(most, to));
    dock.style.height = `${h}px`;
    store.set("activityHeight", h);
    announce(`Activity ${h} pixels tall`);
  });
})();

// ---- a job's details
const details = { job: null, before: null };
async function showDetails(job, name) {
  details.job = job;
  details.before = null;
  $("ac-details-title").textContent = name;
  $("ac-details-list").replaceChildren();
  $("ac-main").hidden = true;
  $("ac-details").hidden = false;
  await moreDetails();
}
const runFormat = dateFormat({ month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
async function moreDetails() {
  let page;
  try { page = await invoke("job_details", { job: details.job, before: details.before, runs: details.before == null ? 1 : 3 }); } catch (err) { showError("Reading the details", err); return; }
  const table = $("ac-details-list");
  if (!table.children.length) {
    const head = el("tr");
    for (const h of ["When", "From", "Subject", "What was done"]) head.append(el("th", "", h));
    table.append(head);
    if (!page.entries.length) table.append(el("tr", "", "Nothing logged yet: details are kept from now on, for 30 days."));
  }
  let run = null;
  for (const e of page.entries) {
    if (e.run !== run) {
      run = e.run;
      const count = page.entries.filter((x) => x.run === run).length;
      const tr = el("tr", "ac-run");
      const td = el("td", "", `Run at ${runFormat.format(new Date(run * 1000))}: ${number.format(count)} item${count === 1 ? "" : "s"}`);
      td.colSpan = 4;
      tr.append(td);
      table.append(tr);
    }
    const tr = el("tr", e.message && e.subject ? "ac-open" : "");
    tr.append(el("td", "", timeFormat.format(new Date(e.at * 1000))), el("td", "", e.from || ""), el("td", "", e.subject || (e.message ? "(no longer here)" : "")), el("td", "", e.what));
    if (e.message && e.subject) {
      tr.title = "Open this message";
      tr.addEventListener("click", () => openInnerReader(e.message, e.subject));
    }
    table.append(tr);
  }
  details.before = page.more;
  $("ac-more").hidden = page.more == null;
}
$("ac-more").addEventListener("click", moreDetails);
$("ac-back").addEventListener("click", () => {
  $("ac-details").hidden = true;
  $("ac-main").hidden = false;
  renderActivity();
});
$("ac-maintain").addEventListener("click", async () => {
  try {
    await invoke("maintenance_now");
    status("Maintenance asked for: the background download starts it within seconds; each step shows here and on the status bar.");
  } catch (err) { showError("Running maintenance", err); }
});

async function renderActivity() {
  let a;
  try { a = await invoke("activity"); } catch (err) { $("ac-summary").textContent = `Couldn't read it: ${err}`; return; }
  const lines = [];
  const d = a.download;
  if (a.offline) lines.push("Working offline (File ▸ Work Offline): nothing is downloaded or sent.");
  lines.push(d ? `Download: ${d.state}${d.line ? ` · ${d.line}` : ""}` : "Download: not running.");
  lines.push(`Waiting for the servers: ${number.format(a.moves_waiting)} moves, ${number.format(a.changes_waiting)} status / label / delete changes${a.given_up ? ` (${number.format(a.given_up)} given up after errors${a.last_error ? `: ${a.last_error}` : ""})` : ""}.`);
  lines.push(`Out mailbox: ${number.format(a.out_waiting)} waiting to be sent.`);
  if (a.job) lines.push(`${a.job.running ? "Running" : "Last job"}: ${a.job.running ? a.job.line : a.job.result}`);
  $("ac-summary").replaceChildren(...lines.map((l) => el("div", "", l)));
  await renderJobs(a.background);
  const log = $("ac-log");
  const atBottom = log.scrollTop + log.clientHeight >= log.scrollHeight - 4;
  log.textContent = a.log.join("\n");
  if (atBottom) log.scrollTop = log.scrollHeight;
}

// ------------------------------------------------------------------ the local API: asking, sending, the log

const PERMISSIONS = {
  "accounts.read": "see your accounts' addresses and names",
  "mail.headers.read": "see who your mail is from, its subjects and dates (not the text)",
  "mail.bodies.read": "read the full text of your mail",
  "mail.attachments.read": "open your attachments",
  "mail.search": "search your mail",
  "mail.change": "file mail, mark it read or unread, change labels and priority",
  "mail.delete": "delete mail",
  "mail.send": "send mail as you (each message shown to you first)",
  "rules.read": "see your rules",
  "rules.write": "change your rules",
  "mail.compose": "write mail: drafts, replies and forwards (with the message they answer), spelling, address suggestions",
  "spam.filter": "use and change the spam filter (it moves mail)",
  "settings.read": "see your preferences (labels, signatures, views, the window's choices)",
  "settings.write": "change your preferences",
  "accounts.manage": "add and change accounts and their servers, and sign in or out (it can make Eleonora connect to servers it names)",
  "status.read": "see what Eleonora is doing (downloads, changes waiting, sync, statistics)",
  "library.manage": "run your library: check mail, pause, work offline, back up (copying all your mail to a file), restore, import, optimize, sync, plugins",
  "contacts.read": "see your address book (names, addresses, phone numbers, notes)",
  "contacts.write": "add, change, merge and delete your contacts, on the servers too",
};
const SENSITIVE = new Set(["mail.bodies.read", "mail.attachments.read", "mail.send", "mail.delete", "rules.write", "spam.filter", "settings.write", "accounts.manage", "library.manage", "contacts.read", "contacts.write"]);
const api = { busy: false };

function grantText(g) {
  let s = PERMISSIONS[g.permission] || g.permission;
  if (g.accounts?.length) s += ` (only ${g.accounts.join(", ")})`;
  if (g.folders?.length) s += ` (only the folders ${g.folders.join(", ")})`;
  return s;
}

/** Shows what waits for the user: a program asking for access, a message a program wants sent. */
async function checkApi() {
  if (api.busy || document.querySelector("dialog[open]")) return;
  let waiting;
  try { waiting = await invoke("api_waiting"); } catch { return; }
  const [requests, sends] = waiting;
  if (requests.length) { api.busy = true; showGrant(requests[0]); } else if (sends.length) { api.busy = true; showSend(sends[0]); }
}

function showGrant(r) {
  $("ag-title").textContent = `“${r.name}” asks to use your mail`;
  $("ag-who").textContent = r.kind === "agent"
    ? `An AI agent, “${r.publisher}” (as it says), through Eleonora's connector, asking now. Whatever it writes is saved as a draft for you to review, with the AI mark; it can't send mail. Untick what you don't want it to read or do.`
    : `${r.kind === "plugin" ? "A plugin" : "A program"} from “${r.publisher}” (as it says), asking now.`;
  $("ag-reason").textContent = `Why, in its words: “${r.reason}”`;
  $("ag-list").replaceChildren(...r.asked.map((g, i) => {
    const line = el("label", `ag-line${SENSITIVE.has(g.permission) ? " sensitive" : ""}`);
    const box = el("input");
    box.type = "checkbox";
    // the strongest ones start unticked: the user ticks them on purpose
    box.checked = !SENSITIVE.has(g.permission);
    box.dataset.i = i;
    box.addEventListener("change", warn);
    line.append(box, el("span", "", grantText(g)));
    return line;
  }));
  function warn() {
    const ticked = r.asked.filter((_, i) => $("ag-list").querySelector(`input[data-i="${i}"]`).checked).map((g) => g.permission);
    const reads = ticked.includes("mail.bodies.read") || ticked.includes("mail.attachments.read");
    const msg = reads && ticked.includes("mail.send")
      ? "It could read your mail and send it on. Allow both only for a program you trust completely; each message it sends is still shown to you first."
      : reads ? "It could read the full text of your mail. Eleonora logs every message it reads." : "";
    $("ag-warning").textContent = msg;
    $("ag-warning").hidden = !msg;
  }
  warn();
  const done = async (grants) => {
    try { await invoke("api_answer", { request: r.id, grants }); } catch (err) { showError("Answering the program", err); }
    $("api-grant-box").close();
    api.busy = false;
    status(grants ? `“${r.name}” may now use what you allowed (Settings ▸ Privacy and security ▸ Programs and plugins).` : `“${r.name}” was refused.`);
  };
  $("ag-allow").onclick = () => {
    const grants = r.asked.filter((_, i) => $("ag-list").querySelector(`input[data-i="${i}"]`).checked);
    done(grants.length ? grants : null);
  };
  $("ag-refuse").onclick = () => done(null);
  $("api-grant-box").showModal();
}

function showSend(s) {
  const d = s.draft;
  $("as-title").textContent = `“${s.client_name}” wants to send a message`;
  $("as-head").replaceChildren(...[["From", d.from], ["To", d.to], ["Cc", d.cc], ["Bcc", d.bcc], ["Subject", d.subject]]
    .filter(([, v]) => v).map(([k, v]) => { const row = el("div"); row.append(el("b", "", `${k}: `), document.createTextNode(v)); return row; }));
  $("as-body").textContent = d.text || (d.html ? new DOMParser().parseFromString(d.html, "text/html").body.innerText : "(no text)");
  $("as-trust").textContent = `Send, and allow all from “${s.client_name}”`;
  const answer = async (ok, trust) => {
    try { await invoke("api_answer_send", { send: s.id, ok, trust }); } catch (err) { showError("Answering", err); }
    $("api-send-box").close();
    api.busy = false;
    status(ok ? `Sent for “${s.client_name}”${trust ? "; it may send without asking from now on" : ""}.` : `Not sent (“${s.client_name}” is told).`);
  };
  $("as-send").onclick = () => answer(true, false);
  $("as-trust").onclick = async () => {
    if (await askYesNo("Allow sending without asking", `From now on “${s.client_name}” may send mail as you without showing it to you first. (You can take that back in Settings ▸ Privacy and security ▸ Programs and plugins.)`, "Allow it", "Don't allow")) answer(true, true);
  };
  $("as-refuse").onclick = () => answer(false, false);
  $("api-send-box").showModal();
}
for (const id of ["api-grant-box", "api-send-box"]) $(id).addEventListener("close", () => { api.busy = false; });
if (!READER) setInterval(checkApi, 3000); // (the main window answers programs, not message windows)

async function renderPrefApi() {
  let o;
  try { o = await invoke("api_overview"); } catch (err) { $("p-api-state").textContent = `Couldn't read it: ${err}`; return; }
  $("p-api-on").checked = o.settings.with_window;
  $("p-api-closed").checked = o.settings.without_window;
  $("p-api-state").textContent = o.state;
  const shown = o.clients.filter((c) => c.granted || c.revoked);
  $("p-api-clients").replaceChildren(...(shown.length ? shown.map((c) => {
    const row = el("div", "p-api-client");
    const who = el("div", "p-who");
    who.append(
      el("div", "p-address", `${c.name}${c.revoked ? " (revoked)" : ""}`),
      el("div", "p-kind", `${c.kind} from ${c.publisher} · ${c.last_used ? `last used ${whenText(c.last_used * 1000)}` : "not used yet"}`),
      el("div", "p-kind", c.grants.map(grantText).join(" · ") || "nothing"),
    );
    row.append(who);
    if (!c.revoked) {
      const log = el("select");
      options(log, [["full", "Log everything"], ["changes", "Log changes only"], ["refusals", "Log refusals only"]], c.log_level);
      log.title = "How much of what it does is logged (refusals always are)";
      const trust = el("label");
      const box = el("input");
      box.type = "checkbox";
      box.checked = c.send_without_asking;
      trust.append(box, document.createTextNode(" sends without asking"));
      const save = () => invoke("api_set_trust", { client: c.id, log: log.value, sendWithoutAsking: box.checked }).catch((err) => showError("Changing it", err));
      log.addEventListener("change", save);
      box.addEventListener("change", save);
      const revoke = el("button", "f-small", "Revoke");
      revoke.addEventListener("click", async () => {
        if (!(await askYesNo("Revoke", `Take every permission away from “${c.name}”? It stops working with Eleonora at once.`, "Revoke"))) return;
        try { await invoke("api_revoke", { client: c.id }); renderPrefApi(); } catch (err) { showError("Revoking", err); }
      });
      const logBtn = el("button", "f-small", "Log…");
      logBtn.addEventListener("click", () => openApiLog(c.id));
      row.append(log, trust, logBtn, revoke);
    }
    return row;
  }) : [el("p", "p-note", "No program or plugin has been allowed yet.")]));
}
const saveApiSettings = async () => {
  try {
    await invoke("api_settings_set", { settings: { with_window: $("p-api-on").checked, without_window: $("p-api-closed").checked } });
    renderPrefApi();
  } catch (err) { showError("Changing the API", err); }
};
$("p-api-on").addEventListener("change", saveApiSettings);
$("p-api-closed").addEventListener("change", saveApiSettings);
$("p-api-log").addEventListener("click", () => openApiLog(null));

async function openApiLog(client) {
  let o;
  try { o = await invoke("api_overview"); } catch { o = { clients: [] }; }
  options($("al-client"), [["", "Every program and plugin"], ...o.clients.map((c) => [String(c.id), c.name])], client == null ? "" : String(client));
  await renderApiLog();
  if (!$("api-log-box").open) $("api-log-box").showModal();
}
async function renderApiLog() {
  const client = $("al-client").value ? Number($("al-client").value) : null;
  let lines;
  try { lines = await invoke("api_log", { client, limit: 1000 }); } catch (err) { $("al-list").textContent = `Couldn't read the log: ${err}`; return; }
  $("al-list").replaceChildren(...(lines.length ? lines.map((l) => {
    const row = el("div", `al-row${l.allowed ? "" : " refused"}${l.write ? " write" : ""}`);
    row.append(
      el("span", "al-at", whenText(l.at * 1000)),
      el("span", "al-who", l.client_name || "Eleonora"),
      el("span", "al-what", `${l.method}${l.allowed ? "" : " (refused)"}`),
      el("span", "al-detail", l.detail),
    );
    return row;
  }) : [el("p", "p-note", "Nothing logged yet.")]));
}
$("al-client").addEventListener("change", renderApiLog);
$("al-close").addEventListener("click", () => $("api-log-box").close());

// ------------------------------------------------------------------ plugins (Tools ▸ Plugins)

state.plugins = [];

async function loadPlugins() {
  try { state.plugins = await invoke("plugins_list"); } catch { state.plugins = []; }
}

async function openPlugins() {
  await loadPlugins();
  renderPlugins();
  if (!$("plugins-box").open) $("plugins-box").showModal();
}

function renderPlugins() {
  $("pl-list").replaceChildren(...(state.plugins.length ? state.plugins.map((p) => {
    const m = p.manifest;
    const row = el("div", "pl-row");
    const who = el("div", "p-who");
    who.append(
      el("div", "p-address", `${m.name} ${m.version}`),
      el("div", "p-kind", `from ${m.publisher}${m.description ? ` · ${m.description}` : ""}`),
      el("div", "p-kind", p.granted ? "Allowed (Settings ▸ Privacy and security ▸ Programs and plugins shows what)" : "Waiting for you to say what it may do"),
    );
    row.append(who);
    for (const c of m.commands) {
      const run = el("button", "f-small", c.title);
      run.disabled = !p.enabled;
      run.addEventListener("click", () => runPlugin(m.id, c.id, c.title));
      row.append(run);
    }
    const on = el("label");
    const box = el("input");
    box.type = "checkbox";
    box.checked = p.enabled;
    box.addEventListener("change", async () => { await invoke("plugin_enable", { id: m.id, on: box.checked }).catch((err) => showError("Switching the plugin", err)); await openPlugins(); });
    on.append(box, document.createTextNode(" on"));
    const remove = el("button", "f-small", "Remove");
    remove.addEventListener("click", async () => {
      if (!(await askYesNo("Remove plugin", `Remove the plugin “${m.name}”? Its permissions go with it (its log stays).`, "Remove it"))) return;
      try { await invoke("plugin_remove", { id: m.id }); await openPlugins(); } catch (err) { showError("Removing the plugin", err); }
    });
    row.append(on, remove);
    return row;
  }) : [el("p", "p-note", "No plugins yet.")]));
}

$("pl-close").addEventListener("click", () => $("plugins-box").close());
$("pl-install").addEventListener("click", async () => {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "file", title: "Install a plugin (.wasm)", kind: null }); } catch (err) { showError("Choosing the plugin", err); return; }
  if (!chosen.length) return;
  if (!(await askYesNo("Unsigned plugin", "Eleonora can't check who made this plugin (plugins aren't signed yet). It will run sealed off, with only what you allow it next, and everything it does is logged.", "Install it", "Don't install"))) return;
  try {
    const m = await invoke("plugin_install", { path: chosen[0] });
    await openPlugins();
    status(`Installed “${m.name}”: say what it may do in the window that opens.`);
    $("plugins-box").close();
    api.busy = false;
    checkApi();
  } catch (err) { showError("Installing the plugin", err); }
});

/** Runs a plugin's command on the selection; its answer goes to the status bar or a view. */
async function runPlugin(id, command, title) {
  const items = await selectedItems().catch(() => []);
  const list = state.list;
  const context = { ids: items.map((i) => i.id), folder: list?.kind === "folder" ? list.folders[0] : null };
  status(`Running ${title}…`);
  try {
    const out = await invoke("plugin_run", { id, command, context });
    if (out.error) status(`${title}: ${out.error}`);
    else if (out.message) status(`${title}: ${out.message}`);
    else status(`${title}: done.`);
    if (out.html) {
      $("pv-title").textContent = title;
      // its page shows without scripts, pictures from the web or links that open anything
      $("pv-frame").srcdoc = `<!doctype html><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:"><style>body{cursor:${IBEAM}}</style>${out.html}`;
      $("plugin-view-box").showModal();
    }
  } catch (err) { showError(title, err); }
}
$("pv-close").addEventListener("click", () => $("plugin-view-box").close());

/** The plugins' message commands, in the right-click menu. */
function fillPluginMenu() {
  const items = [];
  for (const p of state.plugins.filter((x) => x.enabled)) {
    for (const c of p.manifest.commands.filter((c) => (c.where || []).includes("message"))) {
      const b = el("button", "", `${c.title} (${p.manifest.name})`);
      b.addEventListener("click", () => { rowMenu.hidden = true; runPlugin(p.manifest.id, c.id, c.title); });
      items.push(b);
    }
  }
  $("row-menu-plugins").replaceChildren(...(items.length ? [el("hr"), ...items] : []));
}

// ------------------------------------------------------------------ Tools ▸ Signatures

const sigs = { data: null, at: 0, changed: false };

/** Settings' own Save keeps the signature editor's changes too. */
async function keepSignaturesIfChanged() {
  if (!sigs.changed || !sigs.data) return true;
  keepEditing();
  try {
    await invoke("signatures_set", { signatures: sigs.data });
    sigs.changed = false;
    return true;
  } catch (err) { showError("Keeping the signatures", err); return false; }
}

/** Before the signatures are closed or Settings canceled: unsaved changes are saved, dropped, or
 *  kept open, as the user says.
 *  True = go ahead and close. */
async function signaturesMayClose() {
  if (!sigs.changed) return true;
  const answer = await ask({
    title: "Unsaved signature changes",
    text: "You changed the signatures. Save the changes before closing?",
    buttons: [{ label: "Keep Editing", value: "stay" }, { label: "Don't Save", value: "drop" }, { label: "Save Changes", value: "save", primary: true }],
  });
  if (answer === "save") return keepSignaturesIfChanged();
  if (answer === "drop") { sigs.changed = false; sigs.data = null; return true; }
  return false;
}

async function openSignatures() {
  // (back on the page with changes not saved yet: they're still here)
  if (sigs.changed && sigs.data) { renderSignatures(); if (!$("sig-box").open) $("sig-box").showModal(); return; }
  try { sigs.data = await invoke("signatures"); } catch (err) { showError("Reading the signatures", err); return; }
  if (!sigs.data.list.length) sigs.data.list.push({ name: "Signature", html: "" });
  sigs.at = 0;
  sigs.changed = false;
  renderSignatures();
  // (shown inside Settings ▸ Signatures it's open already: settings.js)
  if (!$("sig-box").open) $("sig-box").showModal();
}

function keepEditing() {
  const s = sigs.data?.list[sigs.at];
  if (!s) return;
  s.name = $("sig-name").value;
  s.html = $("sig-editor").innerHTML;
}

async function renderSignatures() {
  const d = sigs.data;
  $("sig-list").replaceChildren(...d.list.map((s, i) => {
    const b = el("button", i === sigs.at ? "on" : "", s.name || "(no name)");
    b.addEventListener("click", () => { keepEditing(); sigs.at = i; renderSignatures(); });
    return b;
  }));
  const s = d.list[sigs.at];
  $("sig-name").value = s?.name || "";
  $("sig-editor").innerHTML = s?.html || "";
  // each address the user writes from, and the one for any other
  let identities = [];
  try { identities = (await invoke("identities")).filter((i) => i.can_send); } catch { /* none */ }
  const pick = (value, set) => {
    const select = el("select");
    select.append(el("option", "", "No signature"));
    select.firstChild.value = "";
    for (const x of d.list) { const o = el("option", "", x.name); o.value = x.name; select.append(o); }
    select.value = value || "";
    select.addEventListener("change", () => { set(select.value); sigs.changed = true; });
    return select;
  };
  const rows = [];
  for (const i of identities) {
    const key = i.address.toLowerCase();
    rows.push(el("span", "", i.address), pick(d.defaults[key] ?? d.fallback, (v) => { d.defaults[key] = v; }));
  }
  rows.push(el("span", "", "Any other address"), pick(d.fallback, (v) => { d.fallback = v; }));
  $("sig-defaults").replaceChildren(...rows);
}

$("sig-add").addEventListener("click", () => {
  keepEditing();
  sigs.data.list.push({ name: `Signature ${sigs.data.list.length + 1}`, html: "" });
  sigs.changed = true;
  sigs.at = sigs.data.list.length - 1;
  renderSignatures();
  $("sig-name").focus();
  $("sig-name").select();
});
$("sig-remove").addEventListener("click", () => {
  sigs.data.list.splice(sigs.at, 1);
  sigs.changed = true;
  sigs.at = Math.max(0, sigs.at - 1);
  renderSignatures();
});
$("sig-name").addEventListener("input", () => {
  const s = sigs.data.list[sigs.at];
  if (!s) return;
  // the defaults follow a renamed signature
  for (const [a, n] of Object.entries(sigs.data.defaults)) if (n === s.name) sigs.data.defaults[a] = $("sig-name").value;
  if (sigs.data.fallback === s.name) sigs.data.fallback = $("sig-name").value;
  sigs.changed = true;
  s.name = $("sig-name").value;
  $("sig-list").children[sigs.at].textContent = s.name || "(no name)";
});
$("sig-editor").addEventListener("input", () => { sigs.changed = true; });
for (const b of document.querySelectorAll("[data-sig-cmd]")) {
  b.addEventListener("mousedown", (e) => e.preventDefault());
  b.addEventListener("click", () => document.execCommand(b.dataset.sigCmd));
}
$("sig-link").addEventListener("mousedown", (e) => e.preventDefault());
$("sig-link").addEventListener("click", async () => {
  // (the question takes the focus: the text chosen for the link is put back first)
  const sel = window.getSelection();
  const range = sel.rangeCount ? sel.getRangeAt(0).cloneRange() : null;
  const url = await askText("Add a link", "Link to (web address):", "https://", "Add link");
  if (!url) return;
  if (range) { sel.removeAllRanges(); sel.addRange(range); }
  document.execCommand("createLink", false, url);
});
$("sig-cancel").addEventListener("click", async () => { if (await signaturesMayClose()) $("sig-box").close(); });
$("sig-box").addEventListener("cancel", (e) => {
  e.preventDefault();
  signaturesMayClose().then((ok) => { if (ok) $("sig-box").close(); });
});
$("sig-save").addEventListener("click", async () => {
  keepEditing();
  try {
    await invoke("signatures_set", { signatures: sigs.data });
    sigs.changed = false;
    $("sig-box").close();
    status("Signatures saved.");
  } catch (err) { showError("Keeping the signatures", err); }
});

// ------------------------------------------------------------------ status, priority, labels

const UNREAD = 1, REPLIED = 2, FORWARDED = 4, REDIRECTED = 8;
const FLAGGED = 1 << 11; // flagged as a To Do (Outlook's flag on Microsoft 365 mail)
const priorityOf = (flags) => (flags >> 8) & 7;
const PRIORITY_NAMES = ["", "Highest", "High", "Normal", "Low", "Lowest"];

async function loadLabels() {
  try { state.labelDefs = await invoke("label_list"); } catch { state.labelDefs = []; }
  // (the menu bar's Label submenu lists them by name)
  if (!READER) invoke("menu_labels", { names: state.labelDefs.map((l) => l.name) }).catch(() => {});
}

function labelColor(name) {
  return labelDef(name)?.color || "#808080";
}
function labelDef(name) {
  return state.labelDefs?.find((l) => l.name.toLowerCase() === name.toLowerCase());
}

/** Whether rows take their label's color: "look" (the first time) = in
 *  the Classic Eudora look; "on" / "off" = in every look. This computer only. */
function labelRowsOn() {
  const choice = store.get("labelRows", "look");
  return choice === "on" || (choice === "look" && !!skin().classic);
}
/** A color's relative luminance (WCAG). */
function luminance(hex) {
  const n = parseInt((hex || "#808080").slice(1), 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
/** Text that reads on a color: white on dark ones, near-black on light ones. */
function textOn(hex) {
  return luminance(hex) > 0.4 ? "#111" : "#fff";
}
/** A reversed label's background: white in light mode, black in dark mode, unless the label's color is too
 *  close to it to read (contrast under 3:1: a yellow on white, a navy on black), then the other. */
function reverseBackground(hex) {
  const l = luminance(hex);
  const onWhite = 1.05 / (l + 0.05);
  const onBlack = (l + 0.05) / 0.05;
  const preferBlack = darkNow.matches;
  const [first, firstRatio, second] = preferBlack ? ["#000", onBlack, "#fff"] : ["#fff", onWhite, "#000"];
  return firstRatio >= 3 ? first : second;
}
/** A row in its label's color: a tint of it, or (a reversed label) the color itself with text
 *  that reads on it. Several labels: the first in the label list. */
function paintLabelRow(e, row) {
  e.classList.remove("labeled", "reverse");
  e.style.removeProperty("--row-label");
  e.style.removeProperty("--row-label-text");
  const cats = row.categories || [];
  if (!cats.length || !labelRowsOn()) return;
  const order = state.labelDefs || [];
  const first = order.find((l) => cats.some((c) => c.toLowerCase() === l.name.toLowerCase())) || { name: cats[0], color: "#808080" };
  e.classList.add("labeled");
  e.classList.toggle("reverse", !!first.reverse);
  e.style.setProperty("--row-label", first.color);
  e.style.setProperty("--row-label-text", textOn(first.color));
  if (first.reverse) e.style.setProperty("--row-label-bg", reverseBackground(first.color));
  else e.style.removeProperty("--row-label-bg");
}

/** Message ▸ Edit Subject… (and a click on the subject above the message, when Settings ▸ Writing ▸ Subjects
 *  lets subjects be edited): a subject of the user's own, in Eleonora only; empty = the
 *  original again. */
async function editSubject() {
  const m = current;
  if (!m) { status("Choose a message first."); return; }
  if (m.id < 0) { status("A message opened from a file isn't in your library, so its subject can't be changed."); return; }
  const on = String((await invoke("setting", { key: "edit-subjects" }).catch(() => "")) || "").replace(/"/g, "") === "on";
  if (!on) {
    const yes = await askYesNo(
      "Edit subjects?",
      "Editing the subjects of messages is off. Turn it on? You can turn it off again in Settings ▸ Writing ▸ Subjects.",
      "Turn It On",
      "Not Now",
    );
    if (!yes) return;
    try { await invoke("set_setting", { key: "edit-subjects", value: "on" }); } catch (err) { showError("Turning on subject editing", err); return; }
    if ($("p-edit-subjects")) $("p-edit-subjects").checked = true;
    document.body.classList.add("edit-subjects");
  }
  const note = m.original_subject != null ? ` It came with “${m.original_subject || "(no subject)"}”.` : "";
  const text = await askText("Edit Subject", `A subject of your own, in Eleonora only. Leave it empty to go back to the one the message came with.${note}`, m.subject, "Save");
  if (text == null) return;
  try {
    const now = await invoke("change_subject", { id: m.id, subject: text.trim() || null });
    if (current?.id === m.id) {
      const original = m.original_subject ?? m.subject;
      current.original_subject = now === original ? null : original;
      current.subject = now;
      $("m-subject").textContent = now || "(no subject)";
      $("m-subject").title = current.original_subject != null ? `Originally: ${current.original_subject || "(no subject)"}` : "";
    }
    patchRows([m.id], (row) => { row.subject = now; });
    status(`Subject changed to “${now}” (in Eleonora only).`);
  } catch (err) { showError("Editing the subject", err); }
}
$("m-subject").addEventListener("click", async () => {
  if (!current || current.id < 0) return;
  const on = String((await invoke("setting", { key: "edit-subjects" }).catch(() => "")) || "").replace(/"/g, "") === "on";
  if (on) editSubject();
});

/** The rows shown with these ids changed by `change` (a row object), drawn again. */
/** The rows on screen read again: status (Replied, Forwarded, read / unread), priority, and flag,
 *  changed by a send, a rule, the download, or another device, show within seconds without
 *  redrawing the list. Only rows whose flags changed are redrawn. */
let syncingFlags = false;
async function syncShownFlags() {
  if (syncingFlags || !state.list || document.hidden) return;
  const shown = new Map();
  for (const index of rowPool.keys()) {
    const row = state.list.rows.get(index);
    if (row) shown.set(row.id, row.flags);
  }
  if (!shown.size) return;
  syncingFlags = true;
  try {
    const fresh = await invoke("flags_of_ids", { ids: [...shown.keys()] });
    const changed = new Map(fresh.filter(([id, flags]) => shown.get(id) !== flags));
    if (changed.size) patchRows([...changed.keys()], (r) => { r.flags = changed.get(r.id); });
  } catch { /* (tried again in a moment) */ } finally {
    syncingFlags = false;
  }
}

function patchRows(ids, change) {
  const wanted = new Set(ids);
  for (const row of state.list?.rows.values() || []) if (wanted.has(row.id)) change(row);
  for (const [index, e] of rowPool) {
    const row = state.list?.rows.get(index);
    if (row && wanted.has(row.id)) {
      const fresh = makeRow(index, row);
      e.replaceWith(fresh);
      rowPool.set(index, fresh);
    }
  }
}

async function selectedIds() {
  const items = await selectedItems();
  if (!items.length) status("Choose a message first.");
  return items.map((i) => i.id);
}

/** Message ▸ Flag as To Do (Ctrl+Shift+G, Insert): the selection becomes To Do tasks, each
 *  linked to its message (Outlook's flag on Microsoft 365 mail); flagged ones are unflagged. */
/** Add to Trips (right-click): the selected emails read for flights, trains, stays, rentals…,
 *  for travel mail Eleonora didn't recognize by itself. */
async function addToTrips() {
  const items = await selectedItems();
  if (!items.length) { status("Choose a message first."); return; }
  let found = 0;
  try {
    for (const i of items) found += await invoke("trips_from_message", { id: i.id });
  } catch (err) { showError("Adding to Trips", err); return; }
  if (!found) {
    await tell("Add to Trips", "Eleonora couldn't find a flight, train, bus, ferry, hotel stay, car rental or booked ride in this email.");
    return;
  }
  status(`${found} ${found === 1 ? "reservation" : "reservations"} added to Trips (Calendar ▸ Trips); flights and trains go on your calendar.`);
  window.calTripsCount?.();
}

async function flagAsTodo() {
  const items = await selectedItems();
  if (!items.length) { status("Choose a message first."); return; }
  const ids = items.map((i) => i.id);
  const rows = ids.map((id) => [...(state.list?.rows.values() || [])].find((r) => r.id === id)).filter(Boolean);
  const on = !rows.length || !rows.every((r) => r.flags & FLAGGED);
  try {
    await invoke("todo_flag", { ids, on });
    patchRows(ids, (r) => { r.flags = on ? r.flags | FLAGGED : r.flags & ~FLAGGED; });
    status(on
      ? `${ids.length === 1 ? "Flagged" : `${number.format(ids.length)} messages flagged`} as To Do: in To Do (left), and flagged in Outlook for Microsoft 365 mail.`
      : `Flag taken off ${ids.length === 1 ? "the message" : `${number.format(ids.length)} messages`}; its task is done.`);
    window.todoRefresh?.();
  } catch (err) { showError("Flagging as To Do", err); }
}

async function changeStatus(name) {
  const ids = await selectedIds();
  if (!ids.length) return;
  try {
    // (the folders' unread numbers follow at once, from the rows on screen that change)
    const shown = [...(state.list?.rows.values() || [])].filter((r) => ids.includes(r.id));
    const before = shown.filter((r) => r.flags & UNREAD);
    const n = await invoke("set_status", { ids, status: name });
    const bits = { unread: UNREAD, replied: REPLIED, forwarded: FORWARDED, redirected: REDIRECTED };
    const off = { "not replied": REPLIED, "not forwarded": FORWARDED, "not redirected": REDIRECTED, "clear all": REPLIED | FORWARDED | REDIRECTED }[name];
    if (name === "unread") adjustUnread(shown.filter((r) => !before.includes(r)), +1);
    else if (name === "read") adjustUnread(before, -1);
    // (a "Not …" takes its mark off and leaves read / unread as it was)
    patchRows(ids, (r) => { r.flags = off ? r.flags & ~off : name === "unread" ? r.flags | UNREAD : (r.flags & ~UNREAD) | (bits[name] || 0); });
    status(`${number.format(n)} ${n === 1 ? "message" : "messages"} marked ${name}.`);
  } catch (err) { showError("Changing the status", err); }
}

async function changePriority(level, shift = null) {
  const ids = await selectedIds();
  if (!ids.length) return;
  try {
    await invoke("set_priority", { ids, level, shift });
    patchRows(ids, (r) => {
      const now = priorityOf(r.flags) || 3;
      const next = shift ? Math.min(5, Math.max(1, now + shift)) : level;
      r.flags = (r.flags & ~(7 << 8)) | (next << 8);
    });
    status(shift ? (shift < 0 ? "Priority raised." : "Priority lowered.") : level ? `Priority: ${PRIORITY_NAMES[level]}.` : "Priority as the message says.");
  } catch (err) { showError("Changing the priority", err); }
}

/** Shown messages are marked read after a moment on screen (as Outlook's reading pane does). */
function markReadSoon(id) {
  // a message window (inside Eleonora or of its own) has no list: it marks its message read
  // itself and tells the main window, whose list row loses its unread mark
  if (READER) {
    if (!current?.unread) return;
    setTimeout(async () => {
      if (state.messageId !== id || !current?.unread) return;
      try {
        await invoke("set_status", { ids: [id], status: "read" });
        current.unread = false;
        if (READER_FRAME) window.parent.messageRead?.(id);
        else window.__TAURI__.event.emit("message-read", { id }).catch(() => {});
      } catch { /* tried again next time it's shown */ }
    }, 1200);
    return;
  }
  // (with the reading pane off nothing is on screen: selecting doesn't read it)
  if (document.body.classList.contains("no-preview")) return;
  const row = [...(state.list?.rows.values() || [])].find((r) => r.id === id);
  if (!row || !(row.flags & UNREAD)) return;
  setTimeout(async () => {
    if (state.messageId !== id || !(row.flags & UNREAD)) return;
    try {
      await invoke("set_status", { ids: [id], status: "read" });
      adjustUnread([row], -1);
      patchRows([id], (r) => { r.flags &= ~UNREAD; });
    } catch { /* tried again next time it's shown */ }
  }, 1200);
}
/** A message window marked its message read: its row here shows it, and the counts follow. */
window.messageRead = (id) => {
  const row = [...(state.list?.rows.values() || [])].find((r) => r.id === id);
  if (!row || !(row.flags & UNREAD)) return;
  adjustUnread([row], -1);
  patchRows([id], (r) => { r.flags &= ~UNREAD; });
};
if (!READER) window.__TAURI__.event.listen("message-read", (e) => window.messageRead(e.payload?.id)).catch?.(() => {});

async function openLabelPicker() {
  const ids = await selectedIds();
  if (!ids.length) return;
  await loadLabels();
  const rows = (await labelsOf(ids)).map((categories) => ({ categories }));
  const has = (name) => rows.filter((r) => (r.categories || []).includes(name)).length;
  $("label-note").textContent = ids.length > 1 ? `${number.format(ids.length)} messages: a tick gives the label to all of them, an empty box takes it off.` : "A tick gives the message the label; several labels are fine.";
  $("label-list").replaceChildren(...state.labelDefs.map((l, i) => {
    const line = el("label", "label-pick");
    const box = el("input");
    box.type = "checkbox";
    const n = has(l.name);
    box.checked = n > 0;
    box.indeterminate = n > 0 && n < rows.length;
    box.addEventListener("change", async () => {
      try {
        await invoke("set_label", { ids, label: l.name, on: box.checked });
        labelsChanged(ids, (r) => {
          const set = new Set(r.categories || []);
          if (box.checked) set.add(l.name); else set.delete(l.name);
          r.categories = [...set];
        });
      } catch (err) { showError("Changing the label", err); }
    });
    const dot = el("span", "label-dot");
    dot.style.background = l.color;
    line.append(box, dot, el("span", "", `${i < LABEL_KEY_NAMES.length ? `${LABEL_KEY_NAMES[i]}. ` : ""}${l.name}`));
    return line;
  }));
  $("label-none").onclick = async () => {
    try {
      await invoke("set_label", { ids, label: null, on: false });
      labelsChanged(ids, (r) => { r.categories = []; });
      $("label-box").close();
    } catch (err) { showError("Taking the labels off", err); }
  };
  $("label-box").showModal();
}
$("label-done").addEventListener("click", () => $("label-box").close());

/** What each look calls labels, and its words in the quick label menu: Outlook's Categorize (Clear All Categories, All Categories…), Thunderbird's Tag
 *  (Remove All Tags, Manage Tags…), Gmail's Label as (Manage labels), Classic Eudora's Label. */
function labelWords() {
  const k = state.skin || "eudora";
  if (k.startsWith("lookout")) return { verb: "Categorize", none: "Clear All Categories", edit: "All Categories…" };
  if (k === "thunderbird") return { verb: "Tag", none: "Remove All Tags", edit: "Manage Tags…" };
  if (k === "gmail") return { verb: "Label as", none: "Remove all labels", edit: "Manage labels" };
  if (k === "yahoo") return { verb: "Label", none: "Remove all labels", edit: "Manage labels" };
  if (classicLook(k)) return { verb: "Label", none: "None", edit: "Edit Labels…" };
  return { verb: "Label", none: "No labels", edit: "Edit Labels…" };
}

/** The labels each chosen message has, read from the library (a message window has no list,
 *  and a large selection isn't all loaded): one array per id, in the order given. */
async function labelsOf(ids) {
  let found = [];
  try { found = await invoke("labels_on", { ids }); } catch { /* (none known) */ }
  const by = new Map(found);
  return ids.map((id) => by.get(id) || []);
}
/** After a label change: the list's rows (here, or in the main window when this is a message
 *  window) show it. */
function labelsChanged(ids, change) {
  if (state.list) patchRows(ids, change);
  if (READER) window.__TAURI__.event.emit("labels-changed", { ids }).catch?.(() => {});
}
/** Gives the selected messages a label, or takes it off (all of them have it: off; else on). */
async function toggleLabelOn(name) {
  const ids = await selectedIds();
  if (!ids.length) return;
  const has = await labelsOf(ids);
  const on = !has.every((cats) => cats.some((c) => c.toLowerCase() === name.toLowerCase()));
  try {
    await invoke("set_label", { ids, label: name, on });
    labelsChanged(ids, (r) => {
      const set = new Set(r.categories || []);
      if (on) set.add(name); else set.delete(name);
      r.categories = [...set];
    });
    status(`${on ? "Labeled" : "Label taken off"}: ${name}${ids.length > 1 ? ` (${number.format(ids.length)} messages)` : ""}.`);
  } catch (err) { showError("Changing the label", err); }
}
async function clearLabels() {
  const ids = await selectedIds();
  if (!ids.length) return;
  try {
    await invoke("set_label", { ids, label: null, on: false });
    labelsChanged(ids, (r) => { r.categories = []; });
    status(ids.length > 1 ? `Labels taken off ${number.format(ids.length)} messages.` : "Labels taken off.");
  } catch (err) { showError("Taking the labels off", err); }
}
// a message window changed labels: the main window's rows catch up
if (!READER) {
  window.__TAURI__.event.listen("labels-changed", async (e) => {
    const ids = e.payload?.ids || [];
    if (!ids.length || !state.list) return;
    const has = await labelsOf(ids);
    const now = new Map(ids.map((id, i) => [id, has[i]]));
    patchRows(ids, (r) => { r.categories = now.get(r.id) || []; });
  });
}

/** The quick label menu: every label with a tick when the selection has it, then take them all
 *  off and edit the list. Opened by the toolbar's label button, the right-click menu, and the
 *  look's own key (Gmail L). */
const labelMenu = el("div", "popup-menu label-menu");
labelMenu.hidden = true;
labelMenu.setAttribute("role", "menu");
document.body.append(labelMenu);
async function openLabelMenu(x, y) {
  await loadLabels();
  const ids = await selectedIds();
  if (!ids.length) return;
  const rows = (await labelsOf(ids)).map((categories) => ({ categories }));
  const words = labelWords();
  const items = state.labelDefs.map((l, i) => {
    const n = rows.filter((r) => (r.categories || []).includes(l.name)).length;
    const b = el("button", "label-menu-item");
    b.type = "button";
    b.setAttribute("role", "menuitemcheckbox");
    b.setAttribute("aria-checked", n === 0 ? "false" : n === rows.length ? "true" : "mixed");
    const mark = el("span", "label-menu-mark", n === 0 ? "" : n === rows.length ? "✓" : "–");
    const dot = el("span", "label-dot");
    dot.style.background = l.color;
    if (l.reverse) dot.classList.add("reverse");
    b.append(mark, dot, el("span", "", l.name));
    if (i < LABEL_KEY_NAMES.length) b.append(el("span", "c-menu-key", LABEL_KEY_NAMES[i]));
    b.addEventListener("click", () => { labelMenu.hidden = true; toggleLabelOn(l.name); });
    return b;
  });
  const none = el("button", "", words.none);
  none.type = "button";
  none.addEventListener("click", () => { labelMenu.hidden = true; clearLabels(); });
  const edit = el("button", "", words.edit);
  edit.type = "button";
  edit.addEventListener("click", () => { labelMenu.hidden = true; openPrefs("labels"); });
  labelMenu.replaceChildren(el("div", "label-menu-title", words.verb), ...(items.length ? items : [el("div", "p-note", "No labels yet.")]), el("hr"), none, edit);
  labelMenu.hidden = false;
  const { innerWidth, innerHeight } = window;
  labelMenu.style.left = `${Math.max(4, Math.min(x, innerWidth - labelMenu.offsetWidth - 8))}px`;
  labelMenu.style.top = `${Math.max(4, Math.min(y, innerHeight - labelMenu.offsetHeight - 8))}px`;
  labelMenu.querySelector("button")?.focus();
}
labelMenu.addEventListener("keydown", (e) => {
  const items = [...labelMenu.querySelectorAll("button")];
  const i = items.indexOf(document.activeElement);
  if (e.key === "ArrowDown") { e.preventDefault(); items[(i + 1) % items.length]?.focus(); }
  else if (e.key === "ArrowUp") { e.preventDefault(); items[(i - 1 + items.length) % items.length]?.focus(); }
  else if (e.key === "Escape") { e.preventDefault(); labelMenu.hidden = true; $("list").focus(); }
  else if (labelKeyIndex(e) >= 0) { e.preventDefault(); labelMenu.querySelectorAll(".label-menu-item")[labelKeyIndex(e)]?.click(); }
});
document.addEventListener("mousedown", (e) => { if (!labelMenu.contains(e.target) && !e.target.closest?.('[data-act="label-menu"]')) labelMenu.hidden = true; });
/** The toolbar's label button (and the right-click menu's): the menu under it, or at the pointer. */
function labelMenuFrom(anchor) {
  const box = anchor?.getBoundingClientRect?.();
  if (box && box.width) openLabelMenu(box.left, box.bottom + 2);
  else {
    const row = rowPool.get(state.selected)?.getBoundingClientRect();
    openLabelMenu(row ? row.left + 40 : 200, row ? row.bottom : 200);
  }
}
$("label-edit").addEventListener("click", () => {
  $("label-box").close();
  openPrefs("labels");
});
$("label-box").addEventListener("keydown", (e) => {
  // 1 to 0, -, = tick the first twelve labels, as in the message list
  const i = labelKeyIndex(e);
  if (i >= 0 && !e.ctrlKey && !e.altKey && !e.metaKey) {
    e.preventDefault();
    const box = $("label-list").querySelectorAll("input")[i];
    if (box) { box.checked = !box.checked; box.dispatchEvent(new Event("change")); }
  }
});

/** Keeps the labels being edited in Settings when they differ from the ones kept (Settings' Save). */
let labelsPending = () => null;
function renderPrefLabels() {
  const defs = (state.labelDefs || []).map((l) => ({ ...l, was: l.name }));
  const draw = () => {
    $("p-labels").replaceChildren(...defs.map((l, i) => {
      const row = el("div", "p-label");
      const color = el("input");
      color.type = "color";
      color.value = l.color;
      color.addEventListener("input", () => { l.color = color.value; });
      const name = el("input");
      name.type = "text";
      name.value = l.name;
      name.setAttribute("aria-label", "Label name");
      const preview = el("span", "p-label-preview");
      const showPreview = () => {
        preview.textContent = l.name || "Label";
        preview.classList.toggle("reverse", !!l.reverse);
        preview.style.setProperty("--row-label", l.color);
        preview.style.setProperty("--row-label-text", textOn(l.color));
        preview.style.setProperty("--row-label-bg", reverseBackground(l.color));
      };
      name.addEventListener("input", () => { l.name = name.value; showPreview(); });
      color.addEventListener("input", showPreview);
      const reverse = el("label", "p-label-reverse");
      const box = el("input");
      box.type = "checkbox";
      box.checked = !!l.reverse;
      box.addEventListener("change", () => { l.reverse = box.checked; showPreview(); });
      reverse.append(box, document.createTextNode(" Reverse"));
      reverse.title = "The row's words in the label's color, on white (black in dark mode, or whichever the color stands out on): easier to tell apart from a tinted label of the same color";
      showPreview();
      const remove = el("button", "f-small", "Remove");
      remove.title = "Take it out of the list (messages that have it keep it until you take it off them)";
      remove.addEventListener("click", () => { defs.splice(i, 1); draw(); });
      // the order is the labels' numbers: their keys, and which color a row with several takes
      // (the lowest number's)
      const move = (by, text, what) => {
        const b = el("button", "f-small p-label-move", text);
        b.setAttribute("aria-label", `${what}: ${l.name || "label"}`);
        b.title = `${what} (its number and key change; with several labels on a message, the lowest number's color shows)`;
        b.disabled = i + by < 0 || i + by >= defs.length;
        b.addEventListener("click", () => {
          [defs[i], defs[i + by]] = [defs[i + by], defs[i]];
          draw();
          $("p-labels").children[i + by]?.querySelector(`.p-label-move:nth-of-type(${by < 0 ? 1 : 2})`)?.focus();
        });
        return b;
      };
      const number = el("span", "p-label-number");
      numberLabel(number, i);
      // a handle to drag the label to its place; Up / Down on it move it too
      const grip = el("span", "p-label-grip");
      grip.append(icon("bars"));
      grip.tabIndex = 0;
      grip.setAttribute("role", "button");
      grip.setAttribute("aria-label", `Move ${l.name || "label"}: drag, or press Up or Down`);
      grip.title = "Drag to put the label in its place (its number and key change; with several labels on a message, the lowest number's color shows)";
      grip.addEventListener("pointerdown", (e) => dragLabel(e, row));
      grip.addEventListener("keydown", (e) => {
        const by = e.key === "ArrowUp" ? -1 : e.key === "ArrowDown" ? 1 : 0;
        if (!by || i + by < 0 || i + by >= defs.length) return;
        e.preventDefault();
        [defs[i], defs[i + by]] = [defs[i + by], defs[i]];
        draw();
        $("p-labels").children[i + by]?.querySelector(".p-label-grip")?.focus();
        announce(`${l.name || "Label"} is now label ${i + by + 1}.`);
      });
      row.dataset.index = String(i);
      row.append(grip, number, color, name, reverse, preview, move(-1, "↑", "Move up"), move(1, "↓", "Move down"), remove);
      return row;
    }));
  };
  // a label's number beside it: its place in the list (and the key that gives it)
  const numberLabel = (number, i) => {
    number.textContent = i < LABEL_KEY_NAMES.length ? LABEL_KEY_NAMES[i] : String(i + 1);
    number.title = i < LABEL_KEY_NAMES.length ? `Label ${i + 1}: the ${LABEL_KEY_NAMES[i]} key gives it` : `Label ${i + 1}`;
  };
  // dragging by the handle: the row moves among the others as the pointer goes, every number
  // following its new place; let go = the list in that order
  const dragLabel = (e, row) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const list = $("p-labels");
    row.classList.add("dragging");
    list.classList.add("dragging-labels");
    const renumber = () => [...list.children].forEach((r, n) => {
      const number = r.querySelector(".p-label-number");
      if (number) numberLabel(number, n);
    });
    const moveTo = (ev) => {
      const others = [...list.children].filter((r) => r !== row);
      const at = others.findIndex((r) => {
        const box = r.getBoundingClientRect();
        return ev.clientY < box.top + box.height / 2;
      });
      const before = at < 0 ? null : others[at];
      if (row.nextElementSibling !== before || (before === null && list.lastElementChild !== row)) {
        list.insertBefore(row, before);
        renumber();
      }
    };
    const done = () => {
      window.removeEventListener("pointermove", moveTo);
      window.removeEventListener("pointerup", done);
      window.removeEventListener("pointercancel", done);
      row.classList.remove("dragging");
      list.classList.remove("dragging-labels");
      const order = [...list.children].map((r) => defs[Number(r.dataset.index)]);
      const moved = order.indexOf(defs[Number(row.dataset.index)]);
      defs.splice(0, defs.length, ...order);
      draw();
      list.children[moved]?.querySelector(".p-label-grip")?.focus();
    };
    window.addEventListener("pointermove", moveTo);
    window.addEventListener("pointerup", done);
    window.addEventListener("pointercancel", done);
  };
  draw();
  $("p-label-rows").value = store.get("labelRows", "look");
  // (kept with Settings' Save, put back with Cancel)
  $("p-label-add").onclick = () => {
    defs.push({ name: `Label ${defs.length + 1}`, color: "#3498db", reverse: false, was: null });
    draw();
    $("p-labels").lastElementChild?.querySelector('input[type="text"]')?.select();
  };
  // (Settings' own Save keeps the labels too, not only Keep these labels)
  labelsPending = () => {
    const now = JSON.stringify(defs.filter((l) => l.name.trim()).map((l) => [l.name.trim(), l.color, !!l.reverse]));
    return now !== JSON.stringify((state.labelDefs || []).map((l) => [l.name, l.color, !!l.reverse])) ? saveLabels() : null;
  };
  const saveLabels = async () => {
    const list = defs.filter((l) => l.name.trim()).map((l) => ({ name: l.name.trim(), color: l.color, reverse: !!l.reverse }));
    const renamed = defs.filter((l) => l.was && l.name.trim() && l.was !== l.name.trim()).map((l) => [l.was, l.name.trim()]);
    try {
      await invoke("label_list_set", { list, renamed });
      await loadLabels();
      renderPrefLabels();
      renderList(true);
      status(renamed.length ? `Labels kept; ${renamed.length} renamed on the messages that have them.` : "Labels kept.");
    } catch (err) { showError("Keeping the labels", err); }
  };
}

async function openEmptyTrash() {
  let list;
  try { list = await invoke("trash_summary"); } catch (err) { showError("Reading the Trash", err); return; }
  const rows = list.filter((t) => t.messages > 0 || t.archive_kept > 0);
  if (!rows.length) { status("Every Trash is empty."); return; }
  $("trash-list").replaceChildren(...rows.map((t) => {
    const line = el("label", "trash-line");
    const box = el("input");
    box.type = "checkbox";
    box.checked = t.messages > 0;
    box.disabled = t.messages === 0;
    box.dataset.account = t.account;
    const what = el("span");
    const where = t.on_server ? "deleted where it came from too (Microsoft 365, Outlook.com or Google)" : "in Eleonora (the server, if any, keeps its copy)";
    what.textContent = `${t.shown} › ${t.path}: ${number.format(t.messages)} messages, ${where}`;
    if (t.archive_kept) what.append(el("div", "p-note", `${number.format(t.archive_kept)} in the Online Archive's Deleted Items are kept: Eleonora never deletes from the archive.`));
    line.append(box, what);
    return line;
  }));
  $("trash-box").showModal();
}
$("trash-cancel").addEventListener("click", () => $("trash-box").close());
$("trash-go").addEventListener("click", async () => {
  const accounts = [...$("trash-list").querySelectorAll("input:checked")].map((b) => Number(b.dataset.account));
  if (!accounts.length) { $("trash-box").close(); return; }
  try {
    $("trash-go").disabled = true;
    const n = await invoke("empty_trash", { accounts });
    $("trash-box").close();
    status(`Emptied the Trash: ${number.format(n)} messages deleted.`);
    refresh(true);
    recountAfterChange();
  } catch (err) { showError("Emptying the Trash", err); }
  finally { $("trash-go").disabled = false; }
});


// ------------------------------------------------------------------ the Address Book

const ab = { rows: [], at: null, timer: 0, sel: new Set(), anchor: null, dupes: false };
const CARD_KINDS = { work: "Work", home: "Home", mobile: "Mobile", fax: "Fax", other: "" };

/** Back to the mail (or another page) from Contacts. */
function closeContacts() {
  if (!state.contactsOn) return;
  state.contactsOn = false;
  setSearchTarget("mail");
  document.body.classList.remove("contacts-mode");
  $("contacts").hidden = true;
}
window.closeContacts = closeContacts;

async function openAddressBook(account) {
  // (in front of a message open over the list)
  if (!READER) showMailbox(false);
  const accounts = state.accounts?.accounts || [];
  const select = $("ab-account");
  // (from the sidebar: that account's; from the menu or the toolbar, the last choice)
  const keep = typeof account === "number" ? String(account) : account === null ? "" : select.value;
  select.replaceChildren(el("option", "", "Every account"), ...accounts.map((a) => {
    const o = el("option", "", a.shown || a.address || `Account ${a.id}`);
    o.value = String(a.id);
    return o;
  }));
  select.firstChild.value = "";
  select.value = keep;
  // a page in the right-hand panel, like the calendar
  window.closeCalendar?.();
  window.closeTodo?.();
  state.contactsOn = true;
  setSearchTarget("contacts");
  document.body.classList.add("contacts-mode");
  $("contacts").hidden = false;
  renderSidebar();
  await loadAddressBook();
  $("query").focus();
}

/** The address book shown at once from the last copy (this session's, else the last start's),
 *  filtered here as you type; the fresh copy read in the background replaces it. */
const abCache = new Map(); // account id or "all" → rows
const abFresh = new Map(); // account id or "all" → when last read
function abFilter(rows, query) {
  const q = query.toLowerCase();
  if (!q) return rows;
  return rows.filter((r) => (r.shown || "").toLowerCase().includes(q) || JSON.stringify(r.card).toLowerCase().includes(q));
}

async function loadAddressBook(force = false) {
  if (force === true) abFresh.clear(); // (after an edit, a new contact, a deletion: read again now)
  const account = $("ab-account").value ? Number($("ab-account").value) : null;
  const key = account ?? "all";
  let rows = abCache.get(key) ?? (key === "all" ? store.get("abCache", null) : null);
  if (rows) {
    abCache.set(key, rows);
    renderAddressBook(abFilter(rows, searchText("contacts")));
  }
  // the fresh copy (not more than once a minute, never per keystroke)
  if (rows && Date.now() - (abFresh.get(key) || 0) < 60_000) return;
  abFresh.set(key, Date.now());
  const fresh = invoke("cards_list", { query: "", account })
    .then((list) => {
      abCache.set(key, list);
      if (key === "all") { try { store.set("abCache", list); } catch { /* (too big for the browser's storage: this session only) */ } }
      const now = $("ab-account").value ? Number($("ab-account").value) : null;
      if ((now ?? "all") === key && state.contactsOn) renderAddressBook(abFilter(list, searchText("contacts")));
    })
    .catch((err) => { abFresh.delete(key); if (!rows) showError("Reading the address book", err); });
  if (!rows) await fresh;
}

/** A contact's first and last names (from its parts, else its shown name's first and last words). */
function abNames(r) {
  const words = (r.shown || "").trim().split(/\s+/).filter(Boolean);
  const first = (r.card.given || "").trim() || (words.length > 1 ? words[0] : "");
  const last = (r.card.family || "").trim() || (words.length > 1 ? words[words.length - 1] : words[0] || "");
  return { first, last };
}

/** The order chosen: empty values last, then by the shown name. */
function abSorted(rows) {
  const by = $("ab-sort").value;
  // (leading punctuation left out: "(Cleaner)" sorts under C)
  const bare = (s) => s.replace(/^[^\p{L}\p{N}]+/u, "");
  const key = (r) => {
    const { first, last } = abNames(r);
    const name = (r.shown || "").toLowerCase();
    if (by === "last") return [bare(last.toLowerCase()), bare(first.toLowerCase()), bare(name)];
    if (by === "company") return [bare((r.card.company || "").trim().toLowerCase()), bare(name), ""];
    return [bare(first.toLowerCase()) || bare(name), bare(last.toLowerCase()), bare(name)];
  };
  const keyed = rows.map((r) => [key(r), r]);
  keyed.sort(([a], [b]) => {
    for (let i = 0; i < 3; i++) {
      if (a[i] === b[i]) continue;
      if (!a[i]) return 1;
      if (!b[i]) return -1;
      return a[i].localeCompare(b[i]);
    }
    return 0;
  });
  return keyed.map(([, r]) => r);
}

function renderAddressBook(rows) {
  ab.rows = abSorted(rows);
  $("ab-count").textContent = `${number.format(ab.rows.length)} contacts`;
  $("ab-empty").hidden = ab.rows.length > 0 || !!searchText("contacts");
  const byLast = $("ab-sort").value === "last";
  $("ab-list").replaceChildren(...ab.rows.slice(0, 3000).map((r) => {
    const row = el("div", `ab-row${ab.sel.size > 1 ? (ab.sel.has(r.id) ? " on" : "") : r.id === ab.at ? " on" : ""}`);
    row.dataset.id = r.id;
    const c = r.card;
    // the name (last name first when sorted so),
    // the job and company, the first address and phone
    const { first, last } = abNames(r);
    const name = byLast && first && last ? `${last}, ${first}` : r.shown || "(no name)";
    row.append(el("div", "ab-name", name));
    const job = [c.title, c.company].filter(Boolean).join(", ");
    if (job) row.append(el("div", "ab-sub", job));
    const reach = [c.emails[0]?.value, c.phones[0]?.value].filter(Boolean).join(" · ");
    if (reach) row.append(el("div", "ab-sub", reach));
    row.id = `ab-${r.id}`;
    row.setAttribute("role", "option");
    row.setAttribute("aria-label", [name, job, c.emails[0]?.value, c.phones[0]?.value, r.account_address && `in ${r.account_address}`].filter(Boolean).join(", "));
    row.title = [r.shown, job, ...c.emails.map((e) => e.value), ...c.phones.map((p) => `${CARD_KINDS[p.kind] ? `${CARD_KINDS[p.kind]}: ` : ""}${p.value}`), r.account_address && `In ${r.account_address}${r.book ? ` › ${r.book}` : ""}`].filter(Boolean).join("\n");
    row.addEventListener("click", (e) => pickContact(r, e));
    return row;
  }));
  // (several chosen: those still shown stay chosen)
  const shown = new Set(ab.rows.map((r) => r.id));
  ab.sel = new Set([...ab.sel].filter((id) => shown.has(id)));
  if (ab.dupes) return; // (Find Duplicates stays in the pane until a contact is clicked)
  if (ab.sel.size > 1) { showChosenContacts(); return; }
  const current = ab.rows.find((r) => r.id === ab.at) || ab.rows[0];
  if (current) showCard(current); else $("ab-card").replaceChildren(el("p", "p-note", ab.rows.length ? "Choose a contact." : ""));
}

/** A click on a contact: one (shown), Ctrl adds or takes it out, Shift a run from the last one
 *  clicked. */
function pickContact(r, e) {
  ab.dupes = false;
  if (e.ctrlKey || e.metaKey) {
    if (!ab.sel.size && ab.at != null) ab.sel.add(ab.at);
    if (ab.sel.has(r.id)) ab.sel.delete(r.id); else ab.sel.add(r.id);
    ab.anchor = r.id;
  } else if (e.shiftKey && ab.anchor != null) {
    const ids = ab.rows.map((x) => x.id);
    const [a, b] = [ids.indexOf(ab.anchor), ids.indexOf(r.id)].sort((x, y) => x - y);
    if (a >= 0) ab.sel = new Set(ids.slice(a, b + 1));
  } else {
    ab.sel = new Set([r.id]);
    ab.anchor = r.id;
  }
  for (const row of $("ab-list").children) row.classList.toggle("on", ab.sel.has(Number(row.dataset.id)));
  abAria();
  if (ab.sel.size > 1) showChosenContacts();
  else if (ab.sel.size === 1) showCard(ab.rows.find((x) => x.id === [...ab.sel][0]) || r);
  else $("ab-card").replaceChildren(el("p", "p-note", "Choose a contact."));
}

/** The contacts for a screen reader: which are chosen, which has the keyboard. */
function abAria() {
  const list = $("ab-list");
  for (const row of list.children) {
    const id = Number(row.dataset.id);
    row.setAttribute("aria-selected", String(ab.sel.size > 1 ? ab.sel.has(id) : id === ab.at));
  }
  const at = ab.anchor ?? ab.at;
  if (at != null && $(`ab-${at}`)) list.setAttribute("aria-activedescendant", `ab-${at}`);
}

// the contacts by keyboard: ↑ ↓ Home End move (Shift: choose a run), Ctrl+A all, Enter to the
// card, Delete deletes the one shown, typing a name jumps to it
const abTyped = { text: "", at: 0 };
$("ab-list").addEventListener("keydown", (e) => {
  if (!ab.rows.length) return;
  const ids = ab.rows.map((r) => r.id);
  const now = ids.indexOf(ab.anchor ?? ab.at ?? ids[0]);
  const page = 10;
  const to = { ArrowDown: now + 1, ArrowUp: now - 1, PageDown: now + page, PageUp: now - page, Home: 0, End: ids.length - 1 }[e.key];
  if (to !== undefined) {
    const r = ab.rows[Math.max(0, Math.min(ids.length - 1, to))];
    pickContact(r, { shiftKey: e.shiftKey, ctrlKey: false, metaKey: false });
    if (!e.shiftKey) ab.anchor = r.id;
    abAria();
    $(`ab-${r.id}`)?.scrollIntoView({ block: "nearest" });
  } else if (e.key.toLowerCase() === "a" && (e.ctrlKey || e.metaKey)) {
    selectAllContacts();
  } else if (e.key === "Enter") {
    $("ab-card").querySelector("button, a")?.focus();
  } else if (e.key.length === 1 && /\S/.test(e.key) && !e.ctrlKey && !e.altKey && !e.metaKey) {
    const t = Date.now();
    abTyped.text = t - abTyped.at > 1000 ? e.key : abTyped.text + e.key;
    abTyped.at = t;
    const want = abTyped.text.toLowerCase();
    const found = ab.rows.find((r, i) => i > (abTyped.text.length === 1 ? now : now - 1) && (r.shown || "").toLowerCase().startsWith(want)) || ab.rows.find((r) => (r.shown || "").toLowerCase().startsWith(want));
    if (found) { pickContact(found, {}); ab.anchor = found.id; abAria(); $(`ab-${found.id}`)?.scrollIntoView({ block: "nearest" }); }
  } else return;
  e.preventDefault();
});

/** Ctrl+A in the Address Book: every contact shown. */
function selectAllContacts() {
  ab.sel = new Set(ab.rows.map((r) => r.id));
  for (const row of $("ab-list").children) row.classList.add("on");
  if (ab.sel.size > 1) showChosenContacts();
}

/** Several contacts chosen: how many, from where, and what can be done with them. */
function showChosenContacts() {
  const chosen = ab.rows.filter((r) => ab.sel.has(r.id));
  const box = $("ab-card");
  box.replaceChildren(el("h3", "", `${number.format(chosen.length)} contacts chosen`));
  const from = new Map();
  for (const r of chosen) from.set(r.account_address, (from.get(r.account_address) || 0) + 1);
  for (const [address, n] of from) box.append(el("div", "ab-what", `${number.format(n)} from ${address}`));
  box.append(el("p", "p-note", chosen.slice(0, 12).map((r) => r.shown || "(no name)").join(", ") + (chosen.length > 12 ? `, and ${number.format(chosen.length - 12)} more` : "")));
  const tools = el("div", "ab-tools");
  const go = el("button", "", "Move or Copy…");
  go.title = "Put these contacts into another account's address book";
  go.addEventListener("click", () => moveContacts(chosen));
  const clear = el("button", "", "Clear the choice");
  clear.addEventListener("click", () => {
    ab.sel.clear();
    for (const row of $("ab-list").children) row.classList.remove("on");
    const first = ab.rows.find((r) => r.id === ab.at) || ab.rows[0];
    if (first) showCard(first);
  });
  const merge = el("button", "", "Merge…");
  merge.title = "Make these contacts one (nothing any of them holds is lost)";
  merge.addEventListener("click", () => mergeContacts(chosen));
  tools.append(go, merge, clear);
  box.append(tools, el("p", "p-note", "Ctrl+click adds or takes out one, Shift+click a run, Ctrl+A every contact shown."));
}

/** The accounts a contact can go into (empty ones too) and the one a new contact starts in. */
async function contactTargets() {
  return invoke("card_targets").catch(() => ({ targets: [], new_in: null }));
}

function targetLabel(t) {
  return `${t.address} (${t.service}${t.count ? `, ${number.format(t.count)} contacts` : ", empty"})`;
}

/** Move or Copy contacts into another account's address book, asking where and how, then
 *  confirming. */
async function moveContacts(rows) {
  if (!rows.length) return;
  const { targets } = await contactTargets();
  const fromAccounts = new Set(rows.map((r) => r.account));
  const places = targets.filter((t) => !(fromAccounts.size === 1 && fromAccounts.has(t.account)));
  if (!places.length) {
    tell("No other address book", "Contacts can go into a Microsoft 365, Outlook.com, Google, or CardDAV address book. Add one in Settings ▸ Accounts.");
    return;
  }
  const form = el("div", "ask-form");
  const to = el("select");
  for (const t of places) { const o = el("option", "", targetLabel(t)); o.value = String(t.account); to.append(o); }
  const toLabel = el("label", "", "Into ");
  toLabel.append(to);
  const how = el("div");
  const radio = (value, text, on) => {
    const l = el("label", "");
    const i = el("input");
    i.type = "radio"; i.name = "ab-how"; i.value = value; i.checked = on;
    l.append(i, ` ${text}`);
    how.append(l, el("br"));
    return i;
  };
  const moveIn = radio("move", "Move: take them out of where they are now", true);
  radio("copy", "Copy: keep them where they are too", false);
  const skipLabel = el("label", "");
  const skip = el("input");
  skip.type = "checkbox"; skip.checked = true;
  skipLabel.append(skip, " Leave out contacts already in that account (an email address in common)");
  form.append(toLabel, how, skipLabel);
  const n = rows.length;
  const what = n === 1 ? rows[0].shown || "this contact" : `${number.format(n)} contacts`;
  const go = await ask({
    title: `Move or copy ${what}`,
    text: "They're added to that account's address book here at once, and on its server with the next check.",
    content: form,
    buttons: [{ label: "Cancel", value: false }, { label: "Continue…", value: true, primary: true }],
  });
  if (!go) return;
  const target = places.find((t) => t.account === Number(to.value));
  const moving = moveIn.checked;
  const from = [...new Set(rows.map((r) => r.account_address))].join(", ");
  const ok = await askYesNo(
    `${moving ? "Move" : "Copy"} ${what} to ${target.address}?`,
    `${moving ? "Moving" : "Copying"} ${what} from ${from} into ${target.address}'s “${target.book_name}” address book.` +
      (moving ? ` Each is deleted from ${from} once it's copied (the server keeps deleted contacts for a while, and Eleonora keeps a copy of each as it was).` : " They stay where they are too.") +
      (skip.checked ? " Contacts already in that account are left out." : " Contacts already in that account get a second copy.") +
      " Photos and fields Eleonora doesn't edit aren't carried over.",
    moving ? `Move ${n === 1 ? "it" : number.format(n)}` : `Copy ${n === 1 ? "it" : number.format(n)}`,
  );
  if (!ok) return;
  try {
    const done = await invoke("cards_copy", { ids: rows.map((r) => r.id), account: target.account, moveThem: moving, skipExisting: skip.checked });
    const parts = [];
    if (done.moved) parts.push(`${number.format(done.moved)} moved`);
    if (done.joined) parts.push(`${number.format(done.joined)} already in ${target.address}: joined into the contact there (anything it lacked added) and taken out of ${from}`);
    if (done.copied) parts.push(`${number.format(done.copied)} copied`);
    if (done.skipped) parts.push(`${number.format(done.skipped)} already in ${target.address}, so not copied again`);
    if (done.failed.length) parts.push(`${number.format(done.failed.length)} couldn't be ${moving ? "moved" : "copied"}: ${done.failed.map((f) => f[1]).slice(0, 5).join("; ")}`);
    const summary = parts.join(".\n") || "Nothing to do";
    status(`Contacts to ${target.address}: ${parts.length ? parts.map((x) => x.split(":")[0]).join(", ") : "nothing to do"}.`);
    // (said in a box, not only on the status bar)
    tell(done.failed.length ? "Some contacts weren't moved" : `${moving ? "Moved" : "Copied"} to ${target.address}`, `${summary}.\n\nThe changes reach the servers with the next check.`);
    ab.sel.clear();
    await loadAddressBook(true);
    loadCardCounts();
  } catch (err) { showError("Moving the contacts", err); }
}

// ---- merging duplicates

/** What a merge does, account by account: which contact becomes the merged one, how many
 *  copies are deleted. */
function mergePlan(rows, keep) {
  const byAccount = new Map();
  for (const r of rows) {
    if (!byAccount.has(r.account)) byAccount.set(r.account, []);
    byAccount.get(r.account).push(r);
  }
  return [...byAccount.values()].map((here) => {
    const keeper = here.find((r) => r.id === keep) || here[0];
    const extra = here.length - 1;
    return `In ${keeper.account_address}: “${keeper.shown || "(no name)"}” becomes the merged contact${extra ? `, and ${extra === 1 ? "the other copy is" : `${extra} other copies are`} deleted` : ""}.`;
  });
}

/** The single-value fields a merge chooses between, and their names. */
const MERGE_FIELDS = [
  ["name", "Name shown"], ["prefix", "Before the name (Dr., Ms.)"], ["given", "First name"], ["middle", "Middle name"],
  ["family", "Last name"], ["suffix", "After the name (Jr., PhD)"], ["nickname", "Nickname"], ["company", "Company"],
  ["department", "Department"], ["title", "Job title"], ["birthday", "Birthday"],
];
const mergeSame = (s) => String(s || "").split(/\s+/).filter(Boolean).join(" ").toLowerCase();

/** A field's different values among the contacts: [{value, from: [names]}], the same text in
 *  other capitals or spacing counted once; empty values left out. */
function mergeValues(rows, field) {
  const out = [];
  for (const r of rows) {
    const v = String(r.card[field] || "").trim();
    if (!v) continue;
    const there = out.find((o) => mergeSame(o.value) === mergeSame(v));
    const from = `${r.shown || "(no name)"} (${r.account_address})`;
    if (there) there.from.push(from); else out.push({ value: v, from: [from] });
  }
  return out;
}

/** The fields where the contacts differ (as the core's `card_differences`). */
function mergeDifferences(rows) {
  return [...MERGE_FIELDS.map(([f]) => f), "notes"].filter((f) => mergeValues(rows, f).length > 1);
}

/** Merge contacts. What they share, and what only one has, merges by itself; each
 *  field that differs offers its values to choose, with the choice editable; every address,
 *  number, website, and category is listed ticked, to untick any not wanted. Then what happens
 *  in each account, asked once more. Returns true when merged. */
async function mergeContacts(rows, possible = false) {
  if (rows.length < 2) { tell("Merge contacts", "Choose two contacts or more to merge (Ctrl+click adds one)."); return false; }
  const ids = rows.map((r) => r.id);
  // (chosen by hand: no email address or phone number in common = maybe not the same person)
  if (!possible) {
    const seen = new Set();
    let shared = false;
    for (const r of rows) {
      const keys = new Set([
        ...r.card.emails.map((e) => `e:${e.value.trim().toLowerCase()}`),
        ...r.card.phones.map((p) => p.value.replace(/\D/g, "")).filter((d) => d.length >= 7).map((d) => `p:${d.slice(-10)}`),
      ]);
      for (const k of keys) { if (seen.has(k)) shared = true; }
      for (const k of keys) seen.add(k);
    }
    possible = !shared;
  }
  // the fullest contact keeps its place in its account (and leads where nothing is chosen)
  const filled = (c) => Object.values(c).reduce((n, v) => n + (Array.isArray(v) ? v.length : String(v || "").trim() ? 1 : 0), 0);
  const keep = rows.reduce((best, r) => (filled(r.card) > filled(best.card) ? r : best), rows[0]).id;
  let base;
  try { base = await invoke("cards_merge_preview", { ids, keep }); } catch (err) { showError("Merging the contacts", err); return false; }
  const form = el("div", "ask-form ab-mergeform");
  if (possible) form.append(el("p", "ab-warn", "These contacts share only a name: no email address or phone number. Merge them only if you know they're the same person."));
  const pick = {}; // field → () => the value chosen
  const auto = [];
  let n = 0;
  for (const [field, label] of MERGE_FIELDS) {
    const values = mergeValues(rows, field);
    if (values.length === 0) { pick[field] = () => ""; continue; }
    if (values.length === 1) { auto.push(`${label}: ${values[0].value}`); pick[field] = () => values[0].value; continue; }
    // a choice: one radio per value (where it came from in its label), and the box to edit it
    const set = el("fieldset", "ab-choice");
    set.append(el("legend", "", `${label}: they differ`));
    const box = el("input");
    box.type = "text";
    box.value = (values.find((v) => mergeSame(v.value) === mergeSame(base[field])) || values[0]).value;
    const group = `ab-m-${field}`;
    for (const v of values) {
      const l = el("label", "ab-opt");
      const i = el("input");
      i.type = "radio"; i.name = group; i.checked = v.value === box.value;
      i.addEventListener("change", () => { if (i.checked) box.value = v.value; });
      l.append(i, ` ${v.value}`, el("span", "ab-from", ` from ${v.from.join(", ")}`));
      set.append(l);
    }
    const none = el("label", "ab-opt");
    const ni = el("input");
    ni.type = "radio"; ni.name = group;
    ni.addEventListener("change", () => { if (ni.checked) box.value = ""; });
    none.append(ni, " None (leave it empty)");
    set.append(none);
    const edit = el("label", "ab-edit", "Keep: ");
    box.setAttribute("aria-label", `${label} to keep (you can edit it)`);
    edit.append(box);
    set.append(edit);
    form.append(set);
    pick[field] = () => box.value.trim();
    n++;
  }
  // notes: each different one ticked, all of them kept together unless unticked; editable
  const notes = mergeValues(rows, "notes");
  let notesOf = () => notes.map((v) => v.value).join("\n\n");
  if (notes.length === 1) auto.push("Notes: kept");
  if (notes.length > 1) {
    const set = el("fieldset", "ab-choice");
    set.append(el("legend", "", "Notes: they differ (the ones ticked are kept, one after another)"));
    const area = el("textarea");
    area.rows = 4;
    area.setAttribute("aria-label", "Notes to keep (you can edit them)");
    const ticks = notes.map((v) => {
      const l = el("label", "ab-opt");
      const t = el("input");
      t.type = "checkbox"; t.checked = true;
      l.append(t, ` ${v.value.length > 80 ? `${v.value.slice(0, 80)}…` : v.value}`, el("span", "ab-from", ` from ${v.from.join(", ")}`));
      set.append(l);
      return [t, v.value];
    });
    const fill = () => { area.value = ticks.filter(([t]) => t.checked).map(([, v]) => v).join("\n\n"); };
    for (const [t] of ticks) t.addEventListener("change", fill);
    fill();
    set.append(area);
    form.append(set);
    notesOf = () => area.value.trim();
    n++;
  }
  // lists: every value of every contact, each once, ticked
  const lists = [
    ["emails", "Email addresses", (e) => e.value],
    ["phones", "Phone numbers", (p) => `${CARD_KINDS[p.kind] ? `${CARD_KINDS[p.kind]}: ` : ""}${p.value}`],
    ["addresses", "Addresses", (a) => [a.street, a.city, a.region, a.postal_code, a.country].filter(Boolean).join(", ")],
    ["websites", "Websites", (w) => w],
    ["categories", "Categories", (c) => c],
  ];
  const kept = {};
  const listsBox = el("fieldset", "ab-choice");
  listsBox.append(el("legend", "", "Kept from all of them (untick any you don't want)"));
  let anyList = false;
  for (const [field, label, show] of lists) {
    const items = base[field] || [];
    if (!items.length) { kept[field] = () => []; continue; }
    anyList = true;
    listsBox.append(el("div", "ab-sub", label));
    const ticks = items.map((item) => {
      const l = el("label", "ab-opt");
      const t = el("input");
      t.type = "checkbox"; t.checked = true;
      l.append(t, ` ${show(item)}`);
      listsBox.append(l);
      return [t, item];
    });
    kept[field] = () => ticks.filter(([t]) => t.checked).map(([, item]) => item);
  }
  if (anyList) form.append(listsBox);
  if (auto.length) {
    const same = el("details", "ab-auto");
    same.append(el("summary", "", `Merged by itself (the same, or only one has it): ${auto.length} ${auto.length === 1 ? "field" : "fields"}`));
    for (const a of auto) same.append(el("div", "ab-sub", a));
    form.append(same);
  }
  const plan = mergePlan(rows, keep);
  form.append(el("p", "p-note", plan.join(" ")));
  const go = await ask({
    title: `Merge ${number.format(rows.length)} contacts`,
    text: n ? `${n === 1 ? "One field differs" : `${n} fields differ`}: choose what the merged contact keeps (and edit it if you like). Everything they have in common, and what only one of them has, is merged by itself.` : "They don't differ anywhere: everything merges by itself. Untick any address or number you don't want.",
    content: form,
    buttons: [{ label: "Cancel", value: false }, { label: "Merge…", value: true, primary: true }],
  });
  if (!go) return false;
  const card = { ...base };
  for (const [field] of MERGE_FIELDS) card[field] = pick[field]();
  card.notes = notesOf();
  for (const [field] of lists) card[field] = kept[field]();
  if (!(await askYesNo(
    `Merge ${number.format(rows.length)} contacts into one?`,
    `${plan.join(" ")} The changes reach the servers with the next check. Eleonora keeps every contact as it was, so Find Duplicates ▸ Recent merges can undo it.`,
    "Merge them",
  ))) return false;
  try {
    const done = await invoke("cards_merge", { ids, keep, card });
    status(`Merged ${number.format(rows.length)} contacts: ${number.format(done.updated)} kept as the merged contact, ${number.format(done.deleted)} deleted${done.failed.length ? `, ${number.format(done.failed.length)} left as they were (${done.failed[0][1]})` : ""}. Undo it from Find Duplicates.`);
    ab.sel.clear();
    ab.at = keep;
    await loadAddressBook(true);
    loadCardCounts();
    return true;
  } catch (err) { showError("Merging the contacts", err); return false; }
}

/** Find Duplicates: every set of contacts that look like one person, with why, each to merge
 *  (or every set at once), and the recent merges to undo. Shown in the contact pane. */
async function showDuplicates() {
  ab.dupes = true;
  const box = $("ab-card");
  box.replaceChildren(el("h3", "", "Duplicate contacts"), el("p", "p-note", "Looking…"));
  const account = $("ab-account").value ? Number($("ab-account").value) : null;
  let groups, merges;
  try {
    [groups, merges] = await Promise.all([invoke("card_duplicates", { account }), invoke("card_merges").catch(() => [])]);
  } catch (err) { showError("Finding duplicate contacts", err); return; }
  box.replaceChildren(el("h3", "", "Duplicate contacts"));
  const sure = groups.filter((g) => !g.possible);
  const maybe = groups.filter((g) => g.possible);
  box.append(el("p", "p-note", sure.length
    ? `${number.format(sure.length)} ${sure.length === 1 ? "set" : "sets"} of contacts share an email address or phone number${account ? " in this account" : ""}. Untick any that aren't the same person, then Merge.`
    : `No duplicates${account ? " in this account" : ""}: no two contacts share an email address or a phone number.`));
  const sets = [];
  const easy = sure.filter((g) => !g.differences.length).length;
  if (easy > 1) {
    const all = el("button", "", `Merge All ${number.format(easy)} Sets That Don't Differ…`);
    all.title = "Sets whose contacts hold no different values merge by themselves; sets that differ wait for your choices";
    all.addEventListener("click", () => mergeAllDuplicates(sets));
    const tools = el("div", "ab-tools");
    tools.append(all);
    box.append(tools);
  }
  for (const g of groups) {
    if (g === maybe[0]) {
      box.append(el("h4", "", "Maybe the same person: only the name matches"));
      box.append(el("p", "p-note", "These contacts have the same name but no email address or phone number in common, so they may be different people. Merge one only when you know it's the same person."));
    }
    const set = el("div", `ab-dupe${g.possible ? " maybe" : ""}`);
    set.setAttribute("role", "group");
    set.setAttribute("aria-label", `${g.possible ? "Maybe the same person" : "Duplicates"}: ${g.merged.name || g.cards[0].shown || "no name"}, ${g.cards.length} contacts`);
    set.append(el("div", "ab-name", g.merged.name || g.cards[0].shown || "(no name)"));
    set.append(el("div", "ab-sub", `Why: ${g.why.join("; ") || "linked through each other"}`));
    const ticks = [];
    for (const r of g.cards) {
      const l = el("label", "ab-dupe-card");
      const t = el("input");
      t.type = "checkbox"; t.checked = true;
      ticks.push([t, r]);
      const c = r.card;
      l.append(t, ` ${r.shown || "(no name)"} · ${r.account_address}${r.book ? ` › ${r.book}` : ""}`);
      const reach = [...c.emails.map((e) => e.value), ...c.phones.map((p) => p.value)].join(", ");
      if (reach) l.append(el("div", "ab-sub", reach));
      set.append(l);
    }
    const chosen = () => ticks.filter(([t]) => t.checked).map(([, r]) => r);
    sets.push({ group: g, chosen });
    if (g.differences.length) {
      const names = Object.fromEntries([...MERGE_FIELDS, ["notes", "Notes"]]);
      set.append(el("div", "ab-sub", `They differ in: ${g.differences.map((f) => names[f] || f).join(", ")} (you choose)`));
    }
    const tools = el("div", "ab-tools");
    const merge = el("button", "", "Merge…");
    merge.setAttribute("aria-label", `Merge ${g.merged.name || g.cards[0].shown || "these contacts"}…`);
    merge.addEventListener("click", async () => { if (await mergeContacts(chosen(), g.possible)) showDuplicates(); });
    const open = el("button", "", "Show");
    open.title = "Show these contacts in the list";
    open.addEventListener("click", () => {
      ab.sel = new Set(g.cards.map((r) => r.id));
      for (const row of $("ab-list").children) row.classList.toggle("on", ab.sel.has(Number(row.dataset.id)));
      $("ab-list").querySelector(".ab-row.on")?.scrollIntoView({ block: "nearest" });
    });
    tools.append(merge, open);
    set.append(tools);
    box.append(set);
  }
  if (merges.length) {
    box.append(el("h4", "", "Recent merges"));
    for (const m of merges.slice(0, 20)) {
      const line = el("div", "ab-field");
      const when = whenText(m.at * 1000, { dateStyle: "medium", timeStyle: "short" });
      line.append(el("span", "", `${m.name || "(no name)"}: ${number.format(m.cards)} contacts, ${when} `));
      const undo = el("button", "", "Undo");
      undo.addEventListener("click", async () => {
        if (!(await askYesNo(`Undo the merge of ${m.name || "this contact"}?`, "Each contact is put back as it was before the merge: the merged one changed back, the copies deleted made again (on the servers with the next check).", "Undo the merge"))) return;
        try {
          const n = await invoke("card_merge_undo", { merge: m.merge });
          status(`Undid the merge: ${number.format(n)} contacts as they were.`);
          await loadAddressBook(true);
          loadCardCounts();
          showDuplicates();
        } catch (err) { showError("Undoing the merge", err); }
      });
      line.append(undo);
      box.append(line);
    }
  }
}

/** Merge every set shown at once (the ticked contacts of each, the fullest leading), asked once. */
async function mergeAllDuplicates(sets) {
  // only sets sharing an address or number whose ticked contacts hold no different values:
  // the others wait for the user's choices (and a shared name alone never merges by itself)
  const sure = sets.filter((s) => !s.group.possible).map((s) => s.chosen()).filter((rows) => rows.length > 1);
  const todo = sure.filter((rows) => !mergeDifferences(rows).length);
  const waiting = sure.length - todo.length;
  if (!todo.length) { tell("Nothing merges by itself", "Every set has a field that differs: merge them one at a time to choose what each keeps."); return; }
  const contacts = todo.reduce((n, rows) => n + rows.length, 0);
  if (!(await askYesNo(
    `Merge ${number.format(todo.length)} sets of contacts?`,
    `${number.format(contacts)} contacts become ${number.format(todo.length)}. Their contacts hold no different values, so nothing is lost or chosen: every email address, phone number, address, and note is kept, one contact stays in each account and its other copies are deleted.` +
      (waiting ? ` ${number.format(waiting)} ${waiting === 1 ? "set differs" : "sets differ"} and ${waiting === 1 ? "waits" : "wait"} for you to merge ${waiting === 1 ? "it" : "them"} one at a time.` : "") +
      " The changes reach the servers with the next check; each merge can be undone from Recent merges.",
    `Merge ${number.format(todo.length)} sets`,
  ))) return;
  let merged = 0, failed = 0;
  for (const [i, rows] of todo.entries()) {
    status(`Merging contacts: set ${number.format(i + 1)} of ${number.format(todo.length)}…`);
    try { await invoke("cards_merge", { ids: rows.map((r) => r.id), keep: null, card: null }); merged++; } catch { failed++; }
  }
  status(`Merged ${number.format(merged)} sets of contacts${failed ? `; ${number.format(failed)} couldn't be` : ""}. The changes reach the servers with the next check.`);
  await loadAddressBook(true);
  loadCardCounts();
  showDuplicates();
}

function showCard(r) {
  ab.at = r.id;
  for (const e of $("ab-list").children) e.classList.toggle("on", Number(e.dataset.id) === r.id);
  abAria();
  const c = r.card;
  const box = $("ab-card");
  box.replaceChildren(el("h3", "", r.shown || "(no name)"));
  if (c.photo) {
    const img = el("img", "ab-photo");
    img.src = c.photo;
    img.alt = tx("Photo of {name}", { name: r.shown || "" });
    box.prepend(img);
  }
  const what = [c.title, c.department, c.company].filter(Boolean).join(", ");
  if (what) box.append(el("div", "ab-what", what));
  const field = (kind, content) => {
    const line = el("div", "ab-field");
    line.append(el("span", "ab-kind", kind), content);
    box.append(line);
  };
  // each value with its buttons
  const withTools = (value, ...buttons) => {
    const line = el("span", "ab-value");
    line.append(value, ...buttons);
    return line;
  };
  for (const e of c.emails) {
    const write = () => invoke("open_compose", { mode: "new", to: addressEntry(r.shown, e.value) }).catch((err) => showError("Opening a message window", err));
    const a = el("a", "", e.value);
    a.title = `Write to ${e.value}`;
    a.addEventListener("click", write);
    field(CARD_KINDS[e.kind] || "Email", withTools(a, miniButton("envelope", `Write to ${e.value}`, write), miniButton("copy", `Copy ${e.value}`, () => copyText(e.value, "the email address"))));
  }
  for (const p of c.phones) {
    const call = () => invoke("dial", { number: p.value }).then(() => status(`Calling ${p.value} with your phone app…`)).catch((err) => showError("Calling", err));
    field(CARD_KINDS[p.kind] || "Phone", withTools(el("span", "", p.value), miniButton("phone", `Call ${p.value}`, call), miniButton("copy", `Copy ${p.value}`, () => copyText(p.value, "the phone number"))));
  }
  for (const a of c.addresses) {
    const text = [a.street, [a.city, a.region, a.postal_code].filter(Boolean).join(" "), a.country].filter(Boolean).join("\n");
    field(CARD_KINDS[a.kind] || "Address", withTools(el("span", "ab-notes", text), miniButton("copy", "Copy the address", () => copyText(text, "the address"))));
  }
  for (const w of c.websites) field("Web", el("span", "", w));
  if (c.nickname) field("Nickname", el("span", "", c.nickname));
  if (c.birthday) field("Birthday", el("span", "", c.birthday));
  if (c.categories.length) field("Categories", el("span", "", c.categories.join(", ")));
  if (c.notes) field("Notes", el("span", "ab-notes", c.notes));
  // where it came from, and how it stands with its server; Edit, Delete
  const where = el("div", "ab-where", `From ${r.account_address} › ${r.book}`);
  box.append(where);
  invoke("card_origin", { id: r.id }).then((o) => {
    if (ab.at !== r.id) return;
    const when = o.updated ? whenText(o.updated * 1000, { dateStyle: "medium", timeStyle: "short" }) : "";
    where.textContent = `From ${o.service} · ${o.address} · address book “${o.book}”` +
      (o.waiting ? ` · ${o.waiting}${o.last_error ? ` (last try: ${o.last_error})` : ""}` : o.on_server ? ` · up to date with the server${when ? ` (${when})` : ""}` : "") +
      (o.editable ? "" : " · its address book can't be changed from Eleonora");
    // (no Edit or Delete that couldn't reach its server; Move or Copy can still copy it)
    edit.hidden = !o.editable;
    del.hidden = !o.editable;
  }).catch(() => {});
  const tools = el("div", "ab-tools");
  const edit = el("button", "", "Edit");
  edit.addEventListener("click", () => editCard(r));
  // Share: a new message with the contact attached as a vCard, to address and send
  const share = el("button", "", "Share…");
  share.title = "A new message with this contact attached as a vCard (Outlook, Apple, Google and phones read it)";
  share.addEventListener("click", async () => {
    try {
      const draft = await invoke("card_share", { id: r.id });
      await openComposer("draft", draft);
    } catch (err) { showError("Sharing the contact", err); }
  });
  const move = el("button", "", "Move or Copy…");
  move.title = "Put this contact into another account's address book";
  move.addEventListener("click", () => moveContacts([r]));
  const del = el("button", "danger", "Delete…");
  del.addEventListener("click", () => deleteCard(r));
  tools.append(edit, share, move, del);
  box.append(tools);
}

const CARD_KIND_CHOICES = {
  emails: [["work", "Work"], ["home", "Home"], ["other", "Other"]],
  phones: [["mobile", "Mobile"], ["work", "Work"], ["home", "Home"], ["fax", "Fax"], ["other", "Other"]],
  addresses: [["work", "Work"], ["home", "Home"], ["other", "Other"]],
};

/** The contact editor, every field of a contact (`r` null: a new contact; saved at once here, it
 *  goes to its server through the download's queue): sections (Name, Work, Email, Phone, Address, More, Notes), labels above full-width
 *  fields in a grid that reflows with the window, emails and phones as rows, addresses as small
 *  cards, Save and Cancel always in view (Ctrl+S or Ctrl+Enter saves, Esc cancels). "Shown as"
 *  follows the first and last name until it's changed. */
async function editCard(r, person = null) {
  ab.dupes = false;
  const targets = r ? null : await contactTargets();
  const c = r ? structuredClone(r.card) : { name: "", given: "", middle: "", family: "", prefix: "", suffix: "", nickname: "", company: "", department: "", title: "", emails: [{ kind: "work", value: "" }], phones: [{ kind: "mobile", value: "" }], addresses: [], websites: [], birthday: "", notes: "", categories: [] };
  // a new contact from a message's sender (Add contact beside From): its name and address
  if (!r && person) {
    const name = (person.name || "").replace(/^["']|["']$/g, "").trim();
    // ("Smith, Ann" is Ann Smith)
    const [given, ...rest] = name.includes(",") ? name.split(",").map((s) => s.trim()).reverse().join(" ").split(/\s+/) : name.split(/\s+/);
    if (name && !name.includes("@")) { c.given = given || ""; c.family = rest.join(" "); }
    c.emails = [{ kind: "work", value: person.address || "" }];
  }
  for (const k of ["emails", "phones", "addresses", "websites", "categories"]) c[k] = c[k] || [];
  const box = $("ab-card");
  const form = el("form", "ce");
  form.setAttribute("aria-labelledby", "ce-title");
  form.noValidate = true;
  let uid = 0;
  const id = () => `ce-${++uid}`;

  // the heading: who, and which address book
  const head = el("div", "ce-head");
  const title = el("h3", "", r ? r.shown || "Contact" : "New contact");
  title.id = "ce-title";
  head.append(title);
  if (r) head.append(el("div", "ce-sub", `Editing · ${r.account_address || "address book"}`));
  form.append(head);
  // the photo (Pandora's contact photos): chosen from a file, made small (160 pixels at most)
  const photoBox = el("div", "ce-photo");
  const photoImg = el("img", "ab-photo");
  photoImg.alt = tx("Photo");
  const photoPick = el("button", "", tx("Choose a Photo…"));
  const photoRemove = el("button", "", tx("Remove the Photo"));
  const photoFile = el("input");
  photoFile.type = "file";
  photoFile.accept = "image/*";
  photoFile.hidden = true;
  for (const b of [photoPick, photoRemove]) b.type = "button";
  const photoShow = () => { photoImg.hidden = !c.photo; photoImg.src = c.photo || ""; photoRemove.hidden = !c.photo; };
  photoPick.addEventListener("click", () => photoFile.click());
  photoRemove.addEventListener("click", () => { c.photo = ""; photoShow(); });
  photoFile.addEventListener("change", () => {
    const f = photoFile.files?.[0];
    if (!f) return;
    const url = URL.createObjectURL(f);
    const img = new Image();
    img.onload = () => {
      const scale = Math.min(1, 160 / Math.max(img.width, img.height));
      const canvas = document.createElement("canvas");
      canvas.width = Math.round(img.width * scale);
      canvas.height = Math.round(img.height * scale);
      canvas.getContext("2d").drawImage(img, 0, 0, canvas.width, canvas.height);
      c.photo = canvas.toDataURL("image/jpeg", 0.85);
      URL.revokeObjectURL(url);
      photoShow();
    };
    img.src = url;
  });
  photoShow();
  photoBox.append(photoImg, photoPick, photoRemove, photoFile);
  form.append(photoBox);

  // a field: label above, the control full width
  const field = (label, control, wide = false) => {
    const wrap = el("div", wide ? "ce-f ce-wide" : "ce-f");
    control.id = control.id || id();
    const l = el("label", "", label);
    l.htmlFor = control.id;
    wrap.append(l, control);
    return wrap;
  };
  const input = (key, type = "text", placeholder = "") => {
    const i = el("input");
    i.type = type;
    i.value = c[key] || "";
    if (placeholder) i.placeholder = placeholder;
    i.addEventListener("input", () => { c[key] = i.value; });
    return i;
  };
  const section = (legend, ...children) => {
    const fs = el("fieldset", "ce-section");
    fs.append(el("legend", "", legend), ...children);
    form.append(fs);
    return fs;
  };
  const grid = (...children) => {
    const g = el("div", "ce-grid");
    g.append(...children);
    return g;
  };

  // a new one: which address book (every account that takes contacts, empty ones too; it starts
  // on the one used last time, else the main Microsoft account)
  let accountSel = null;
  if (!r) {
    if (!targets.targets.length) { tell("No address book", "Contacts go into a Microsoft 365, Outlook.com, Google, or CardDAV address book, or an IMAP / POP3 account's address book on this computer. Add an account in Settings ▸ Accounts."); return; }
    accountSel = el("select");
    for (const t of targets.targets) {
      const o = el("option", "", targetLabel(t));
      o.value = String(t.account);
      accountSel.append(o);
    }
    const shown = $("ab-account").value;
    accountSel.value = targets.targets.some((t) => String(t.account) === shown) ? shown : String(targets.new_in ?? targets.targets[0].account);
    section("Address book", grid(field("Save it in", accountSel, true)));
  }

  // Name: "Shown as" follows first and last until it's changed by hand
  const given = input("given"), middle = input("middle"), family = input("family");
  const shownAs = input("name", "text", "First and last name");
  const auto = () => [c.prefix, c.given, c.middle, c.family, c.suffix].map((x) => (x || "").trim()).filter(Boolean).join(" ");
  let follows = !c.name || c.name === auto();
  shownAs.addEventListener("input", () => { follows = !shownAs.value.trim(); });
  const follow = () => { if (follows) { c.name = auto(); shownAs.value = c.name; } };
  const prefix = input("prefix", "text", "Dr., Ms.");
  const suffix = input("suffix", "text", "Jr., PhD");
  for (const i of [given, middle, family, prefix, suffix]) i.addEventListener("input", follow);
  section("Name", grid(
    field("Title", prefix), field("First name", given), field("Middle name", middle), field("Last name", family), field("Suffix", suffix),
    field("Shown as", shownAs), field("Nickname", input("nickname")),
  ));
  section("Work", grid(field("Company", input("company")), field("Department", input("department")), field("Job title", input("title"))));

  // emails and phones: a row each (kind, value, remove), and Add
  const rows = (legend, key, type, placeholder, addLabel) => {
    const list = el("div", "ce-rows");
    const fs = section(legend, list);
    const add = el("button", "ce-add", `+ ${addLabel}`);
    add.type = "button";
    fs.append(add);
    const draw = (focusLast = false) => {
      list.replaceChildren();
      c[key].forEach((item, n) => {
        const row = el("div", "ce-row");
        const kind = el("select");
        kind.setAttribute("aria-label", `${legend} ${n + 1}: kind`);
        for (const [v, t] of CARD_KIND_CHOICES[key]) {
          const o = el("option", "", t);
          o.value = v;
          kind.append(o);
        }
        kind.value = item.kind || CARD_KIND_CHOICES[key][0][0];
        kind.addEventListener("change", () => { item.kind = kind.value; });
        const value = el("input");
        value.type = type;
        value.value = item.value || "";
        value.placeholder = placeholder;
        value.setAttribute("aria-label", `${legend} ${n + 1}`);
        value.addEventListener("input", () => { item.value = value.value; });
        const remove = el("button", "ce-remove", "✕");
        remove.type = "button";
        remove.title = remove.ariaLabel = `Remove ${legend.toLowerCase()} ${n + 1}`;
        remove.setAttribute("aria-label", remove.title);
        remove.addEventListener("click", () => {
          c[key].splice(n, 1);
          draw();
          announce(`${legend} ${n + 1} removed.`);
          (list.querySelector("input") || add).focus();
        });
        row.append(kind, value, remove);
        list.append(row);
      });
      if (focusLast) list.querySelector(".ce-row:last-child input")?.focus();
    };
    add.addEventListener("click", () => { c[key].push({ kind: CARD_KIND_CHOICES[key][0][0], value: "" }); draw(true); });
    draw();
  };
  rows("Email", "emails", "email", "name@example.com", "Add email");
  rows("Phone", "phones", "tel", "+1 555 0100", "Add phone");

  // addresses: a small card each
  {
    const list = el("div", "ce-cards");
    const fs = section("Address", list);
    const add = el("button", "ce-add", "+ Add address");
    add.type = "button";
    fs.append(add);
    const draw = (focusLast = false) => {
      list.replaceChildren();
      c.addresses.forEach((item, n) => {
        const card = el("div", "ce-card");
        const top = el("div", "ce-card-top");
        const kind = el("select");
        kind.setAttribute("aria-label", `Address ${n + 1}: kind`);
        for (const [v, t] of CARD_KIND_CHOICES.addresses) {
          const o = el("option", "", t);
          o.value = v;
          kind.append(o);
        }
        kind.value = item.kind || "home";
        kind.addEventListener("change", () => { item.kind = kind.value; });
        const remove = el("button", "ce-remove", "✕");
        remove.type = "button";
        remove.title = `Remove address ${n + 1}`;
        remove.setAttribute("aria-label", remove.title);
        remove.addEventListener("click", () => { c.addresses.splice(n, 1); draw(); announce(`Address ${n + 1} removed.`); add.focus(); });
        top.append(kind, remove);
        const part = (label, f, tag = "input") => {
          const i = el(tag);
          i.value = item[f] || "";
          i.addEventListener("input", () => { item[f] = i.value; });
          if (tag === "textarea") i.rows = 2;
          return field(label, i, f === "street");
        };
        card.append(top, grid(part("Street", "street", "textarea"), part("City", "city"), part("State or region", "region"), part("ZIP or postal code", "postal_code"), part("Country", "country")));
        list.append(card);
      });
      if (focusLast) list.querySelector(".ce-card:last-child textarea")?.focus();
    };
    add.addEventListener("click", () => { c.addresses.push({ kind: "home", street: "", city: "", region: "", postal_code: "", country: "" }); draw(true); });
    draw();
  }

  // More, and Notes
  const web = el("input");
  web.type = "text";
  web.placeholder = "example.com";
  web.value = c.websites.join(", ");
  web.addEventListener("input", () => { c.websites = web.value.split(/[,\s]+/).filter(Boolean); });
  const cats = el("input");
  cats.placeholder = "Separated by commas";
  cats.value = c.categories.join(", ");
  cats.addEventListener("input", () => { c.categories = cats.value.split(",").map((x) => x.trim()).filter(Boolean); });
  section("More", grid(field("Website", web), field("Birthday", input("birthday", "date")), field("Categories", cats)));
  const notes = el("textarea", "ce-notes");
  notes.value = c.notes || "";
  notes.rows = 4;
  notes.addEventListener("input", () => { c.notes = notes.value; });
  section("Notes", grid(field("Notes", notes, true)));

  // always in view: Cancel and Save
  const foot = el("div", "ce-foot");
  const cancel = el("button", "", "Cancel");
  cancel.type = "button";
  const leave = () => (r ? showCard(r) : loadAddressBook());
  cancel.addEventListener("click", leave);
  const save = el("button", "primary", r ? "Save" : "Add contact");
  save.type = "submit";
  foot.append(el("span", "ce-hint", "Ctrl+S saves · Esc cancels"), cancel, save);
  form.append(foot);

  form.addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && (e.key === "s" || e.key === "Enter")) { e.preventDefault(); form.requestSubmit(); }
    else if (e.key === "Escape" && !e.defaultPrevented) { e.preventDefault(); e.stopPropagation(); leave(); }
  });
  form.addEventListener("submit", async (e) => {
    e.preventDefault();
    // (empty rows left out)
    c.emails = c.emails.filter((x) => (x.value || "").trim());
    c.phones = c.phones.filter((x) => (x.value || "").trim());
    c.addresses = c.addresses.filter((x) => [x.street, x.city, x.region, x.postal_code, x.country].some((v) => (v || "").trim()));
    if (![c.name, c.given, c.family, c.company].some((v) => (v || "").trim()) && !c.emails.length) { tell("Nothing to save", "Give it a name, a company, or an email address."); return; }
    save.disabled = true;
    try {
      if (r) {
        await invoke("card_update", { id: r.id, card: c });
        status(`Saved ${c.name || c.given || c.company || "the contact"}: it goes to the server with the next check.`);
        ab.at = r.id;
      } else {
        ab.at = await invoke("card_create", { account: Number(accountSel.value), book: null, card: c });
        status("Added: it's made on the server with the next check.");
      }
      await loadAddressBook(true);
      loadCardCounts();
    } catch (err) { save.disabled = false; showError("Saving the contact", err); }
  });
  box.replaceChildren(form);
  box.scrollTop = 0;
  (r ? given : accountSel || given).focus();
}

/** Delete, after asking (the server keeps it in Deleted Items; Eleonora keeps it in its history). */
async function deleteCard(r) {
  const ok = await askYesNo(
    `Delete ${r.shown || "this contact"}?`,
    `It's deleted here now and from ${r.account_address}'s address book on the server with the next check (Exchange keeps it in Deleted Items for a while). Eleonora keeps a copy of it as it was.`,
    "Delete contact",
  );
  if (!ok) return;
  try {
    await invoke("card_delete", { id: r.id });
    if (ab.at === r.id) ab.at = null;
    status(`Deleted ${r.shown || "the contact"}.`);
    await loadAddressBook(true);
    loadCardCounts();
  } catch (err) { showError("Deleting the contact", err); }
}

async function exportAddressBook(ext) {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "folder", title: "Export the address book into this folder", kind: null }); } catch (err) { showError("Choosing a folder", err); return; }
  if (!chosen?.length) return;
  const sep = chosen[0].includes("\\") ? "\\" : "/";
  const path = `${chosen[0].replace(/[\\/]+$/, "")}${sep}Eleonora contacts.${ext}`;
  const account = $("ab-account").value ? Number($("ab-account").value) : null;
  try {
    const n = await invoke("cards_export", { path, account });
    status(`Exported ${number.format(n)} contacts to ${path}.`);
  } catch (err) { showError("Exporting the address book", err); }
}

$("ab-account").addEventListener("change", () => { loadAddressBook(); if (ab.dupes) showDuplicates(); });
// the order kept for next time
try { $("ab-sort").value = store.get("abSort", "first") || "first"; } catch { /* (the default) */ }
$("ab-sort").addEventListener("change", () => { store.set("abSort", $("ab-sort").value); loadAddressBook(); });
$("ab-export-vcf").addEventListener("click", () => exportAddressBook("vcf"));
$("ab-export-csv").addEventListener("click", () => exportAddressBook("csv"));
$("ab-new").addEventListener("click", () => editCard(null));
$("ab-dupes").addEventListener("click", showDuplicates);
$("ab-move").addEventListener("click", () => {
  // the contacts chosen, else every contact shown (all of them into one account)
  const chosen = ab.rows.filter((r) => ab.sel.has(r.id));
  moveContacts(chosen.length > 1 ? chosen : ab.rows);
});

/** Why in these Views?: every View's points for the message, each reason. */
async function viewsWhy() {
  const id = state.messageId ?? (await selectedItems())[0]?.id;
  if (id == null) { status("Choose a message first."); return; }
  let scores;
  try { scores = await invoke("view_why", { id }); } catch (err) { showError("Reading the Views' points", err); return; }
  $("vwhy-list").replaceChildren(...(scores.length ? scores.map((s) => {
    const box = el("div", `vwhy-view${s.hit ? " in" : ""}`);
    box.append(el("div", "vwhy-name", `${s.name}: ${s.points.toFixed(1).replace(/\.0$/, "")} points, ${s.hit ? "in this View" : "not enough to be in it"}`));
    const reasons = el("ul", "vwhy-reasons");
    reasons.append(...s.reasons.map((r) => el("li", "", r)));
    box.append(reasons);
    return box;
  }) : [el("p", "p-note", "No View sees anything in this message.")]));
  $("vwhy-box").showModal();
}
$("vwhy-close").addEventListener("click", () => $("vwhy-box").close());

// Subscriptions: every legitimate list, notification and marketing sender, and unsubscribing
const subs = { list: [] };

/** Shows what the window is doing while it reads or counts: a spinner, the step with its
 *  seconds, the hourglass pointer; none = done. */
function subsBusy(text) {
  subs.busy = text || null;
  clearInterval(subs.busyTick);
  const box = $("subs-busy");
  if (!text) {
    box.hidden = true;
    $("subs-box").classList.remove("busy");
    return;
  }
  if (!subs.busyStarted) subs.busyStarted = Date.now();
  const show = () => {
    const s = Math.round((Date.now() - subs.busyStarted) / 1000);
    box.replaceChildren(el("span", "bg-spin"), el("span", "", `${subs.busy}${s >= 2 ? ` (${s} s)` : ""}`));
  };
  box.hidden = false;
  $("subs-box").classList.add("busy");
  show();
  subs.busyTick = setInterval(show, 1000);
}
function subsIdle() { subs.busyStarted = 0; subsBusy(null); }

async function openSubscriptions() {
  $("subs-list").replaceChildren();
  $("subs-count").textContent = "";
  if (!$("subs-box").open) $("subs-box").showModal();
  subs.busyStarted = 0;
  subsBusy("Reading the last 12 months of mailing lists, newsletters, and notices…");
  try {
    subs.list = await invoke("subscriptions");
    subs.tops = await invoke("auto_sort_folders").catch(() => null);
    subsCategoryTicks();
    for (const x of subs.list) if (!x.kind_choice) x.autoKind = x.kind;
    subsAccountTicks();
    subsIdle();
    // the mailing lists' counts, when a day old, are counted again in the background; the list
    // shows what was counted last meanwhile, then again with the new counts
    countListsThenRefresh(false);
  } catch (err) {
    subsIdle();
    $("subs-list").replaceChildren(el("p", "p-note", `Couldn't read them: ${err}`));
    return;
  }
  renderSubscriptions();
}

/** Counts the mailing lists again in the background (when due, or `force`), with how far it is
 *  in the window's count line, then shows the list again. */
async function countListsThenRefresh(force) {
  let counted = false;
  try { counted = await invoke("list_count", { force }); } catch (err) { subsIdle(); status(`Counting the mailing lists: ${err}`); return; }
  if (counted && $("subs-box").open) {
    subsBusy("Mailing lists counted: showing them…");
    subs.list = await invoke("subscriptions").catch(() => subs.list);
    for (const x of subs.list) if (!x.kind_choice) x.autoKind = x.kind;
    subsAccountTicks();
    subsIdle();
    renderSubscriptions();
    status("Mailing lists counted again.");
  } else {
    subsIdle();
    if ($("subs-box").open) renderSubscriptions();
  }
}
window.__TAURI__.webviewWindow.getCurrentWebviewWindow().listen("list-count", (e) => {
  if ($("subs-box").open) {
    subsBusy(e.payload);
    if (!subs.list.some((x) => x.kind === "Mailing list")) renderSubscriptions();
  }
}).catch(() => {});

/** The Kind cell: for a list, a choice that sticks, with the numbers it's judged by; else the kind in words. */
function subsKindCell(s) {
  // any row's kind can be corrected; Mailing list only for mail with a List-Id
  const td = el("td", "subs-kind-cell");
  const pick = el("select");
  pick.setAttribute("aria-label", `What kind of mail is ${subsTitle(s)}?`);
  const kinds = [["", s.autoKind ? `${s.autoKind} (Eleonora's guess)` : "Eleonora's guess"]];
  if (s.list_id || s.list_address) kinds.push(["list", "Mailing list"]);
  kinds.push(["notifications", "Notifications"], ["marketing", "Marketing"], ...(subs.tops?.custom || []).map((c) => [`cat:${c.name}`, c.name]));
  options(pick, kinds, s.kind_choice || "");
  pick.title = "Eleonora guesses from its mail; your choice wins, here and in the spam filter, which files its new mail by it. A mailing list is one people write to and answer each other on.";
  pick.addEventListener("change", async () => {
    const kind = pick.value || null;
    try {
      await invoke("subscription_kind_set", { key: s.key, listId: s.list_address || s.list_id || null, kind });
      s.kind_choice = kind;
      s.kind = kind === "list" ? "Mailing list" : kind === "notifications" ? "Notifications" : kind === "marketing" ? "Marketing" : kind?.startsWith("cat:") ? kind.slice(4) : (s.autoKind || s.kind);
      status(kind ? `${subsTitle(s)} is ${s.kind === "Mailing list" ? "a mailing list" : s.kind} from now on: new mail is filed that way. Auto-Sort moves a mailing list's mail already here.` : `${subsTitle(s)}: Eleonora's guess again.`);
      renderSubscriptions();
    } catch (err) { showError("Saving its kind", err); }
  });
  td.append(pick);
  if (s.list_stats) td.append(el("div", "p-note", s.list_stats));
  return td;
}

/** A tick for each category of yours, beside Mailing lists, Notifications, and Marketing. */
function subsCategoryTicks() {
  const box = document.querySelector(".subs-kinds");
  box.querySelectorAll(".subs-kind-own").forEach((l) => l.remove());
  for (const c of subs.tops?.custom || []) {
    const label = el("label", "subs-kind-own");
    const tick = el("input", "subs-kind");
    tick.type = "checkbox";
    tick.value = c.name;
    tick.checked = true;
    tick.addEventListener("change", renderSubscriptions);
    label.append(tick, ` ${c.name}`);
    box.append(label);
  }
}

/** The accounts ticked (none ticked or every one = every account). */
function subsChosenAccounts() {
  const boxes = [...document.querySelectorAll(".subs-account")];
  const on = boxes.filter((b) => b.checked).map((b) => b.value);
  return on.length === boxes.length ? [] : on;
}
/** A row's counts in the accounts ticked: [12 months, 30 days]. */
function subsCounts(s) {
  const chosen = subsChosenAccounts();
  if (!chosen.length) return [s.year, s.month];
  let year = 0, month = 0;
  for (const a of chosen) { const c = s.accounts?.[a]; if (c) { year += c[0]; month += c[1]; } }
  return [year, month];
}
/** The account ticks, from every account the subscriptions arrive in (remembered). */
function subsAccountTicks() {
  const all = [...new Set(subs.list.flatMap((s) => Object.keys(s.accounts || {})))].sort();
  // shared mailboxes (other people's, or a team's such as noc@) are unticked at first
  const shared = new Set((state.accounts?.accounts || []).filter((a) => a.kind === "graph-shared").map((a) => (a.address || "").toLowerCase()));
  let off = all.filter((a) => shared.has(a));
  try { const kept = localStorage.getItem("subsAccountsOff"); if (kept) off = JSON.parse(kept); } catch { /* none */ }
  const box = $("subs-accounts");
  box.replaceChildren(el("span", "subs-label", "Accounts:"), ...all.map((a) => {
    const label = el("label");
    const tick = el("input", "subs-account");
    tick.type = "checkbox";
    tick.value = a;
    tick.checked = !off.includes(a);
    tick.addEventListener("change", () => {
      const now = [...document.querySelectorAll(".subs-account")].filter((b) => !b.checked).map((b) => b.value);
      try { localStorage.setItem("subsAccountsOff", JSON.stringify(now)); } catch { /* not kept */ }
      renderSubscriptions();
    });
    label.append(tick, ` ${a}${shared.has(a) ? " (shared)" : ""}`);
    return label;
  }));
  box.hidden = all.length < 2;
}

function renderSubscriptions() {
  const find = $("subs-find").value.trim().toLowerCase();
  const kinds = new Set([...document.querySelectorAll(".subs-kind:checked")].map((c) => c.value));
  const left = $("subs-left").checked;
  const few = $("subs-few").checked;
  const ruled = $("subs-ruled").checked;
  // sorted by the column chosen
  const by = subs.sort || { key: "year", down: true };
  const value = (s) => ({ name: subsTitle(s).toLowerCase(), kind: s.kind, month: subsCounts(s)[1], year: subsCounts(s)[0], last: s.last })[by.key];
  const rows = subs.list.filter((s) => kinds.has(s.kind)
    && !s.blocked
    && (ruled || !s.ruled)
    && subsCounts(s)[0] > 0
    && (few || subsCounts(s)[0] >= 3)
    && (left || !s.unsubscribed)
    && (!find || `${s.name} ${s.address} ${s.list_id ?? ""}`.toLowerCase().includes(find)));
  rows.sort((a, b) => { const x = value(a), y = value(b); return (x < y ? -1 : x > y ? 1 : 0) * (by.down ? -1 : 1) || subsCounts(b)[0] - subsCounts(a)[0]; });
  const total = rows.reduce((n, s) => n + subsCounts(s)[0], 0);
  $("subs-count").textContent = `${number.format(rows.length)} senders, ${number.format(total)} messages in 12 months`;
  // (the table: sender, kind, how often, then what can be done)
  const table = el("table", "subs-table");
  const head = el("tr");
  for (const [key, h] of [["name", "Sender"], ["kind", "Kind"], ["month", "30 days"], ["year", "12 months"], ["last", "Last"], [null, "What you can do"]]) {
    const th = el("th", key ? "sortable" : "", `${h}${key && by.key === key ? (by.down ? " ▼" : " ▲") : ""}`);
    if (key) {
      th.tabIndex = 0;
      th.title = "Sort by this column (again: the other way)";
      th.setAttribute("aria-sort", by.key === key ? (by.down ? "descending" : "ascending") : "none");
      const pick = () => { subs.sort = { key, down: by.key === key ? !by.down : ["month", "year", "last"].includes(key) }; renderSubscriptions(); };
      th.addEventListener("click", pick);
      th.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); pick(); } });
    }
    head.append(th);
  }
  table.append(head);
  for (const s of rows.slice(0, 1000)) {
    const tr = el("tr", s.unsubscribed ? "subs-left" : "");
    const who = el("td", "subs-who");
    // a list by its own name and how many write to it; anything else by its sender
    const isList = s.kind === "Mailing list" && s.list_name;
    who.append(el("div", "subs-name", subsTitle(s)), el("div", "p-note", (isList
      ? [s.list_address || `list ${listIdOf(s.list_id)}`, s.people ? `${number.format(s.people)} ${s.people === 1 ? "person writes" : "people write"} to it` : "", s.mailbox ? `to ${s.mailbox}` : ""]
      : [s.address, s.list_id ? `List-Id ${listIdOf(s.list_id)}` : "", s.mailbox ? `to ${s.mailbox}` : ""]).filter(Boolean).join(" · ")));
    const last = dateText(s.last * 1000);
    const [year, month] = subsCounts(s);
    tr.append(who, subsKindCell(s), el("td", "num", number.format(month)), el("td", "num", number.format(year)), el("td", "", last));
    const act = el("td", "subs-act");
    if (s.ruled) act.append(el("div", "p-note", `Sorted by your rule “${s.ruled}”`));
    if (s.unsubscribed) {
      act.append(el("div", "p-note", `Left on ${dateText(s.unsubscribed * 1000)}${s.since_unsubscribed ? `; ${number.format(s.since_unsubscribed)} since` : ""}`));
    }
    const show = el("button", "", "Show");
    show.title = "Show its mail";
    show.addEventListener("click", () => { $("subs-box").close(); if ($("prefs").open) $("prefs").close(); const chosen = subsChosenAccounts(); const only = chosen.length ? ` (${chosen.map((a) => `account:${a}`).join(" OR ")})` : ""; searchMail((s.list_address ? `recipient:${s.list_address}` : s.list_id ? `list-id:"${listIdOf(s.list_id)}"` : `from:${s.address}`) + only); });
    act.append(show);
    if (s.way) {
      const how = { "one-click": "Eleonora unsubscribes for you (one click)", page: "Opens its unsubscribe page in your browser", email: `Writes an unsubscribe message to ${s.way.address}` }[s.way.how];
      const go = el("button", s.unsubscribed ? "" : "primary", s.unsubscribed ? "Again" : "Unsubscribe");
      go.title = how;
      go.addEventListener("click", () => unsubscribeFrom(s, go));
      act.append(go);
    } else {
      act.append(el("span", "p-note", "no unsubscribe link"));
    }
    if (s.kind === "Mailing list" ? s.list_address || s.list_id : true) {
      const sort = el("button", "", "Auto-Sort");
      sort.title = "Its own folder inside the top folder for its kind (the gear sets them), by a rule of yours, and its mail moved there now";
      sort.addEventListener("click", () => autoSortRow(s, sort));
      act.append(sort);
    }
    const block = el("button", "danger", "Block");
    block.title = "Its mail goes to Spam from now on, and its last year's mail moves there now";
    block.addEventListener("click", () => blockSubscription(s, block));
    act.append(block);
    tr.append(act);
    table.append(tr);
  }
  $("subs-list").replaceChildren(rows.length ? table : el("p", "p-note", subs.busy ? "Still looking: they appear here as soon as they're counted." : "None."));
  if (rows.length > 1000) $("subs-list").append(el("p", "p-note", `The first 1,000 of ${number.format(rows.length)} are listed: find a sender to narrow it.`));
}

/** What a row is called: a mailing list by its name, else its sender. */
function subsTitle(s) { return s.kind === "Mailing list" && s.list_name ? s.list_name : s.name || s.address; }
/** A List-Id's own id, without its name ("eudora-dev.hades.listmoms.net"). */
function listIdOf(listId) { const m = /<([^>]*)>/.exec(listId || ""); return (m ? m[1] : listId || "").trim(); }

/** Auto-Sort: any row into a folder of its own
 *  inside the top folder for its kind (Lists, Notifications, Bulk/Marketing; the gear sets them),
 *  named after the list (the part before the @, or its List-Id's first part) or the sender, as
 *  you like; a rule of yours files its new mail there, and its mail is moved there now. */
async function autoSortRow(s, button) {
  const tops = await invoke("auto_sort_folders").catch(() => ({ list: "Lists", notifications: "Notifications", marketing: "Bulk/Marketing", custom: [] }));
  const own = (tops.custom || []).find((c) => c.name === s.kind);
  const kind = s.kind === "Mailing list" ? "list" : s.kind === "Marketing" ? "marketing" : s.kind === "Notifications" ? "notifications" : own ? `cat:${own.name}` : "notifications";
  const top = kind === "list" ? tops.list : kind === "marketing" ? tops.marketing : own ? own.folder : tops.notifications;
  // a list's mail is found by its address or List-Id, whatever its category
  const isList = !!(s.list_address || s.list_id) && (kind === "list" || own);
  const list = isList ? s.list_address || listIdOf(s.list_id) : null;
  const plain = (s.name || "").replace(/^["']|["']$/g, "").replace(/ via .*$/i, "").trim();
  const suggested = isList
    ? (s.list_address ? s.list_address.split("@")[0] : listIdOf(s.list_id).split(".")[0]) || subsTitle(s)
    : plain && !plain.includes("@") ? plain : s.key.replace(/^.*@/, "").split(".")[0];
  const what = isList ? `mail written to ${list}` : `mail from ${s.key.includes("@") ? s.key : `anyone at ${s.key}`}`;
  const chosen = subsChosenAccounts();
  const name = await askText(`Auto-Sort ${subsTitle(s)}`, `Its folder inside ${top} (${what} goes there from now on, and its mail${chosen.length ? ` in ${chosen.join(", ")}` : ""} moves there now):`, suggested, "Auto-Sort");
  if (name == null || !name.trim()) return;
  button.disabled = true;
  try {
    subs.busyStarted = 0;
    subsBusy(`Auto-Sort: moving ${subsTitle(s)}'s mail into ${top}/${name.trim()}…`);
    const [folder, moved, made] = await (isList
      ? invoke("list_auto_sort", { list, name: name.trim(), accounts: chosen, kind })
      : invoke("sender_auto_sort", { key: s.key, name: name.trim(), kind, accounts: chosen })).finally(subsIdle);
    s.kind_choice = kind;
    s.ruled = folder;
    status(`${subsTitle(s)}: ${number.format(moved)} message${moved === 1 ? "" : "s"} moved into ${folder}; new mail goes there by your rule (${made ? "made" : "changed"} in Mail Filter Rules).`);
    renderSubscriptions();
  } catch (err) {
    showError("Auto-Sort", err);
  } finally {
    button.disabled = false;
  }
}

/** The gear: the top folder Auto-Sort files each kind into. */
async function autoSortFoldersBox() {
  const tops = await invoke("auto_sort_folders").catch(() => ({ list: "Lists", notifications: "Notifications", marketing: "Bulk/Marketing" }));
  $("asf-list").value = tops.list;
  $("asf-notifications").value = tops.notifications;
  $("asf-marketing").value = tops.marketing;
  $("asf-own").replaceChildren();
  for (const c of tops.custom || []) addCategoryRow(c.name, c.folder);
  $("asf-box").showModal();
}
/** One category of yours in the gear's window: its name, its top folder, Remove. */
function addCategoryRow(name = "", folder = "") {
  const row = el("div", "asf-own-row");
  const n = el("input", "asf-own-name");
  n.type = "text";
  n.value = name;
  n.placeholder = "Newsletters";
  n.setAttribute("aria-label", "Category name");
  const f = el("input", "asf-own-folder");
  f.type = "text";
  f.value = folder;
  f.placeholder = "its top folder (empty: the same as its name)";
  f.setAttribute("aria-label", "Its top folder");
  const remove = el("button", "", "Remove");
  remove.type = "button";
  remove.addEventListener("click", () => row.remove());
  row.append(n, f, remove);
  $("asf-own").append(row);
  n.focus();
}
$("asf-add").addEventListener("click", () => addCategoryRow());
$("subs-folders-gear").addEventListener("click", autoSortFoldersBox);
$("asf-cancel").addEventListener("click", () => $("asf-box").close());
$("asf-save").addEventListener("click", async () => {
  try {
    const custom = [...document.querySelectorAll(".asf-own-row")].map((r) => ({ name: r.querySelector(".asf-own-name").value, folder: r.querySelector(".asf-own-folder").value })).filter((c) => c.name.trim());
    const kept = await invoke("auto_sort_folders_set", { folders: { list: $("asf-list").value, notifications: $("asf-notifications").value, marketing: $("asf-marketing").value, custom } });
    $("asf-box").close();
    subs.tops = kept;
    subsCategoryTicks();
    renderSubscriptions();
    const own = kept.custom.map((c) => `${c.name} into ${c.folder}`);
    status(`Auto-Sort files mailing lists into ${kept.list}, notifications into ${kept.notifications}, marketing into ${kept.marketing}${own.length ? `, ${own.join(", ")}` : ""}.`);
  } catch (err) { showError("Saving the folders", err); }
});

/** Block: the sender to Spam from now on, and its last year's mail moved there. */
async function blockSubscription(s, button) {
  const who = subsTitle(s);
  const what = s.list_address ? `Every message written to ${s.list_address} goes to Spam from now on, whoever writes it (by a rule of yours you can change),`
    : s.list_id ? `Every message of the list ${listIdOf(s.list_id)} goes to Spam from now on, whoever writes it,` : `Its mail goes to Spam from now on (from ${s.address}, and the same mailing from other addresses),`;
  const chosen = subsChosenAccounts();
  const where = chosen.length ? ` In ${chosen.join(", ")} only.` : "";
  const ok = await askYesNo(`Block ${who}?`, `${what} and its ${number.format(subsCounts(s)[0])} messages from the last 12 months move to Spam now.${where} Nothing is sent to the sender.

Not Spam on any of its messages undoes it.`, "Block");
  if (!ok) return;
  button.disabled = true;
  try {
    subs.busyStarted = 0;
    subsBusy(`Blocking ${who}: moving its mail to Spam…`);
    const [, moved] = await invoke("subscription_block", { key: s.key, address: s.address, newest: s.newest, accounts: subsChosenAccounts(), listAddress: s.list_address ?? null }).finally(subsIdle);
    s.blocked = true;
    status(`Blocked ${who}: ${number.format(moved)} message${moved === 1 ? "" : "s"} moved to Spam.`);
    renderSubscriptions();
  } catch (err) {
    showError("Blocking", err);
  } finally {
    button.disabled = false;
  }
}

async function unsubscribeFrom(s, button) {
  const how = { "one-click": "Eleonora will tell the sender's server to stop (one click, as the sender offers).", page: "Eleonora opens the sender's unsubscribe page in your browser: finish there.", email: `Eleonora opens a message to ${s.way.address} asking to leave: press Send.` }[s.way.how];
  const ok = await askYesNo(`Unsubscribe from ${subsTitle(s)}?`, `${how}\n\n${number.format(s.year)} messages in the last 12 months, ${number.format(s.month)} in the last 30 days.`, "Unsubscribe");
  if (!ok) return;
  button.disabled = true;
  try {
    const r = await invoke("unsubscribe", { key: s.key, newest: s.newest });
    if (r.done === "unsubscribed") {
      status(r.status < 400 ? `Unsubscribed from ${subsTitle(s)}.` : `${subsTitle(s)} answered ${r.status}: it may not have worked; try its page (Show, then the link in a message).`);
    } else if (r.done === "open-page") {
      await invoke("open_link", { url: r.url });
      status(`Opened ${subsTitle(s)}'s unsubscribe page in your browser.`);
    } else if (r.done === "write-to") {
      await invoke("open_compose", { mode: "new", to: r.address, subject: r.subject });
    }
    s.unsubscribed = Math.floor(Date.now() / 1000);
    s.since_unsubscribed = 0;
    renderSubscriptions();
  } catch (err) {
    showError("Unsubscribing", err);
  } finally {
    button.disabled = false;
  }
}
$("subs-find").addEventListener("input", renderSubscriptions);
for (const c of document.querySelectorAll(".subs-kind")) c.addEventListener("change", renderSubscriptions);
$("subs-left").addEventListener("change", renderSubscriptions);
$("subs-few").addEventListener("change", renderSubscriptions);
$("subs-ruled").addEventListener("change", renderSubscriptions);
$("subs-close").addEventListener("click", () => $("subs-box").close());
$("list-subs").addEventListener("click", openSubscriptions);

const ACTIONS = {
  "send-later": () => activeComposer()?.contentWindow.composeAction?.("send-later"),
  // (the Pandora look's Edit ▸ Format…: for the message being written inside this window)
  "insert-line": () => activeComposer()?.contentWindow.composeAction?.("insert-line"),
  "insert-signature": () => activeComposer()?.contentWindow.composeAction?.("insert-signature"),
  "insert-date": () => activeComposer()?.contentWindow.composeAction?.("insert-date"),
  "case-upper": () => activeComposer()?.contentWindow.composeAction?.("case-upper"),
  "case-lower": () => activeComposer()?.contentWindow.composeAction?.("case-lower"),
  "case-word": () => activeComposer()?.contentWindow.composeAction?.("case-word"),
  "case-invert": () => activeComposer()?.contentWindow.composeAction?.("case-invert"),
  "decode-qp": () => activeComposer()?.contentWindow.composeAction?.("decode-qp"),
  "decode-base64": () => activeComposer()?.contentWindow.composeAction?.("decode-base64"),
  "emoticon-smile": () => activeComposer()?.contentWindow.composeAction?.("emoticon-smile"),
  "emoticon-wink": () => activeComposer()?.contentWindow.composeAction?.("emoticon-wink"),
  "emoticon-frown": () => activeComposer()?.contentWindow.composeAction?.("emoticon-frown"),
  "emoticon-grin": () => activeComposer()?.contentWindow.composeAction?.("emoticon-grin"),
  "emoticon-tongue": () => activeComposer()?.contentWindow.composeAction?.("emoticon-tongue"),
  "emoticon-surprised": () => activeComposer()?.contentWindow.composeAction?.("emoticon-surprised"),
  "emoticon-neutral": () => activeComposer()?.contentWindow.composeAction?.("emoticon-neutral"),
  "emoticon-cry": () => activeComposer()?.contentWindow.composeAction?.("emoticon-cry"),
  "emoji-angry": () => activeComposer()?.contentWindow.composeAction?.("emoji-angry"),
  "emoji-blush": () => activeComposer()?.contentWindow.composeAction?.("emoji-blush"),
  "emoji-confused": () => activeComposer()?.contentWindow.composeAction?.("emoji-confused"),
  "emoji-cry": () => activeComposer()?.contentWindow.composeAction?.("emoji-cry"),
  "emoji-expressionless": () => activeComposer()?.contentWindow.composeAction?.("emoji-expressionless"),
  "emoji-flushed": () => activeComposer()?.contentWindow.composeAction?.("emoji-flushed"),
  "emoji-frowning": () => activeComposer()?.contentWindow.composeAction?.("emoji-frowning"),
  "emoji-grimacing": () => activeComposer()?.contentWindow.composeAction?.("emoji-grimacing"),
  "emoji-grin": () => activeComposer()?.contentWindow.composeAction?.("emoji-grin"),
  "emoji-heart_eyes": () => activeComposer()?.contentWindow.composeAction?.("emoji-heart_eyes"),
  "emoji-innocent": () => activeComposer()?.contentWindow.composeAction?.("emoji-innocent"),
  "emoji-joy": () => activeComposer()?.contentWindow.composeAction?.("emoji-joy"),
  "emoji-kiss": () => activeComposer()?.contentWindow.composeAction?.("emoji-kiss"),
  "emoji-laughing": () => activeComposer()?.contentWindow.composeAction?.("emoji-laughing"),
  "emoji-neutral": () => activeComposer()?.contentWindow.composeAction?.("emoji-neutral"),
  "emoji-open_mouth": () => activeComposer()?.contentWindow.composeAction?.("emoji-open_mouth"),
  "emoji-pensive": () => activeComposer()?.contentWindow.composeAction?.("emoji-pensive"),
  "emoji-rage": () => activeComposer()?.contentWindow.composeAction?.("emoji-rage"),
  "emoji-relieved": () => activeComposer()?.contentWindow.composeAction?.("emoji-relieved"),
  "emoji-sleeping": () => activeComposer()?.contentWindow.composeAction?.("emoji-sleeping"),
  "emoji-sleepy": () => activeComposer()?.contentWindow.composeAction?.("emoji-sleepy"),
  "emoji-smile": () => activeComposer()?.contentWindow.composeAction?.("emoji-smile"),
  "emoji-sunglasses": () => activeComposer()?.contentWindow.composeAction?.("emoji-sunglasses"),
  "emoji-wink": () => activeComposer()?.contentWindow.composeAction?.("emoji-wink"),
  "emoji-thumbsup": () => activeComposer()?.contentWindow.composeAction?.("emoji-thumbsup"),
  "emoji-heart": () => activeComposer()?.contentWindow.composeAction?.("emoji-heart"),
  // (Find ▸ Previous: in the message being written, else the message shown)
  "find-previous": () => { const w = activeComposer(); if (w) w.contentWindow.composeAction?.("find-previous"); else messageFind.again(-1); },
  "format-plain": () => activeComposer()?.contentWindow.composeAction?.("format-plain"),
  "format-html": () => activeComposer()?.contentWindow.composeAction?.("format-html"),
  "format-switch": () => activeComposer()?.contentWindow.composeAction?.("format-switch"),
  "format-bold": () => activeComposer()?.contentWindow.composeAction?.("format-bold"),
  "format-italic": () => activeComposer()?.contentWindow.composeAction?.("format-italic"),
  "format-underline": () => activeComposer()?.contentWindow.composeAction?.("format-underline"),
  "format-strike": () => activeComposer()?.contentWindow.composeAction?.("format-strike"),
  "format-subscript": () => activeComposer()?.contentWindow.composeAction?.("format-subscript"),
  "format-superscript": () => activeComposer()?.contentWindow.composeAction?.("format-superscript"),
  "format-clear": () => activeComposer()?.contentWindow.composeAction?.("format-clear"),
  "list-bulleted": () => activeComposer()?.contentWindow.composeAction?.("list-bulleted"),
  "list-numbered": () => activeComposer()?.contentWindow.composeAction?.("list-numbered"),
  "align-left": () => activeComposer()?.contentWindow.composeAction?.("align-left"),
  "align-center": () => activeComposer()?.contentWindow.composeAction?.("align-center"),
  "align-right": () => activeComposer()?.contentWindow.composeAction?.("align-right"),
  "align-justify": () => activeComposer()?.contentWindow.composeAction?.("align-justify"),
  "indent-more": () => activeComposer()?.contentWindow.composeAction?.("indent-more"),
  "indent-less": () => activeComposer()?.contentWindow.composeAction?.("indent-less"),
  "quote-text": () => activeComposer()?.contentWindow.composeAction?.("quote-text"),
  "unquote-text": () => activeComposer()?.contentWindow.composeAction?.("unquote-text"),
  "insert-link": () => activeComposer()?.contentWindow.composeAction?.("insert-link"),
  "text-color-none": () => activeComposer()?.contentWindow.composeAction?.("text-color-none"),
  "text-color-black": () => activeComposer()?.contentWindow.composeAction?.("text-color-black"),
  "text-color-maroon": () => activeComposer()?.contentWindow.composeAction?.("text-color-maroon"),
  "text-color-plum": () => activeComposer()?.contentWindow.composeAction?.("text-color-plum"),
  "text-color-green": () => activeComposer()?.contentWindow.composeAction?.("text-color-green"),
  "text-color-olive": () => activeComposer()?.contentWindow.composeAction?.("text-color-olive"),
  "text-color-purple": () => activeComposer()?.contentWindow.composeAction?.("text-color-purple"),
  "text-color-teal": () => activeComposer()?.contentWindow.composeAction?.("text-color-teal"),
  "text-color-gray": () => activeComposer()?.contentWindow.composeAction?.("text-color-gray"),
  "text-color-silver": () => activeComposer()?.contentWindow.composeAction?.("text-color-silver"),
  "text-color-red": () => activeComposer()?.contentWindow.composeAction?.("text-color-red"),
  "text-color-lime": () => activeComposer()?.contentWindow.composeAction?.("text-color-lime"),
  "text-color-yellow": () => activeComposer()?.contentWindow.composeAction?.("text-color-yellow"),
  "text-color-blue": () => activeComposer()?.contentWindow.composeAction?.("text-color-blue"),
  "text-color-fuchsia": () => activeComposer()?.contentWindow.composeAction?.("text-color-fuchsia"),
  "text-color-aqua": () => activeComposer()?.contentWindow.composeAction?.("text-color-aqua"),
  "text-color-white": () => activeComposer()?.contentWindow.composeAction?.("text-color-white"),
  "text-color-moccasin": () => activeComposer()?.contentWindow.composeAction?.("text-color-moccasin"),
  "text-color-lemonchiffon": () => activeComposer()?.contentWindow.composeAction?.("text-color-lemonchiffon"),
  "text-color-lavender": () => activeComposer()?.contentWindow.composeAction?.("text-color-lavender"),
  "text-color-navy": () => activeComposer()?.contentWindow.composeAction?.("text-color-navy"),
  "text-color-skyblue": () => activeComposer()?.contentWindow.composeAction?.("text-color-skyblue"),
  "text-color-turquoise": () => activeComposer()?.contentWindow.composeAction?.("text-color-turquoise"),
  "text-color-khaki": () => activeComposer()?.contentWindow.composeAction?.("text-color-khaki"),
  "text-color-gold": () => activeComposer()?.contentWindow.composeAction?.("text-color-gold"),
  "text-color-firebrick": () => activeComposer()?.contentWindow.composeAction?.("text-color-firebrick"),
  "text-color-brown": () => activeComposer()?.contentWindow.composeAction?.("text-color-brown"),
  "text-color-orange": () => activeComposer()?.contentWindow.composeAction?.("text-color-orange"),
  "text-color-tomato": () => activeComposer()?.contentWindow.composeAction?.("text-color-tomato"),
  "status-unread": () => changeStatus("unread"),
  "status-read": () => changeStatus("read"),
  "status-replied": () => changeStatus("replied"),
  "status-forwarded": () => changeStatus("forwarded"),
  "status-redirected": () => changeStatus("redirected"),
  // (Pandora's; only its look's menus and rules offer them)
  "status-not-replied": () => changeStatus("not replied"),
  "status-not-forwarded": () => changeStatus("not forwarded"),
  "status-not-redirected": () => changeStatus("not redirected"),
  "status-clear": () => changeStatus("clear all"),
  // (Pandora's View ▸ Workspace: Classic = messages in windows of their own, Tabbed = window tabs)
  "workspace-classic": () => setWindowTabs(false),
  "workspace-tabbed": () => setWindowTabs(true),
  // (Pandora's View ▸ Style: Tablet = roomier rows and larger buttons)
  "style-desktop": () => { window.setTabletStyle?.(false); status(tx("Desktop style.")); },
  "style-tablet": () => { window.setTabletStyle?.(true); status(tx("Tablet style: roomier rows and larger buttons.")); },
  "mailbox-sent": () => openRole("sent"),
  // (Pandora's Message ▸ Security: the message being written signed / encrypted, S/MIME)
  "security-sign": () => activeComposer()?.contentWindow.composeAction?.("security-sign"),
  "security-encrypt": () => activeComposer()?.contentWindow.composeAction?.("security-encrypt"),
  "priority-1": () => changePriority(1),
  "priority-2": () => changePriority(2),
  "priority-3": () => changePriority(3),
  "priority-4": () => changePriority(4),
  "priority-5": () => changePriority(5),
  "priority-0": () => changePriority(0),
  "priority-raise": () => changePriority(0, -1),
  "priority-lower": () => changePriority(0, 1),
  "change-label": openLabelPicker,
  "label-menu": () => labelMenuFrom(document.activeElement?.closest?.('[data-act="label-menu"]') || (READER ? $("m-subject") : lastLabelAnchor)),
  "flag-todo": flagAsTodo,
  "add-trip": addToTrips,
  "empty-trash": openEmptyTrash,
  "find-text": () => findText(false),
  "find-again": () => findText(true),
  "check-spelling": checkSpellingAction,
  print: printMessage,
  "print-preview": printPreview,
  // (Pandora's Settings menu: arrange the toolbar; the panes back to their first sizes)
  "toolbar-arrange": () => arrangeToolbar(true),
  "reset-panes": () => {
    Object.assign(sizes, { folders: 260, list: 0.42, listBeside: 0.4 });
    store.set("sizes", sizes);
    applySizes();
    status(tx("The panes are back to their usual sizes."));
  },
  "read-aloud": readAloud,
  "stop-reading": () => { stopSpeaking(); status("Stopped reading."); },
  signatures: settingsAt("signatures", openSignatures),
  plugins: settingsAt("plugins", openPlugins),
  "mailbox-in": () => openRole("in"),
  "mailbox-junk": () => openRole("junk"),
  "mailbox-trash": () => openRole("trash"),
  previous: () => stepMessage(-1),
  next: () => stepMessage(1),
  // (Pandora's Previous / Next Unread: the nearest unread message in the open list)
  "previous-unread": () => stepUnread(-1),
  "next-unread": () => stepUnread(1),
  // (File ▸ Exit's own way: messages being written are asked about first)
  exit: () => askToQuit(),
  "show-headers": toggleHeaders,
  "open-file": openFile,
  import: () => openImport(),
  "import-classic": () => openClassicSettings(),
  "import-backup": () => openBackupImport(),
  optimize: openOptimize,
  "forget-sign-ins": forgetSignIns,
  "work-offline": toggleOffline,
  activity: openActivity,
  new: () => compose("new"),
  reply: () => compose("reply"),
  "reply-all": () => compose("replyAll"),
  forward: () => compose("forward"),
  redirect: () => compose("redirect"),
  "send-again": () => compose("again"),
  "edit-subject": editSubject,
  transfer,
  "copy-to": copyTo,
  "new-mailbox": () => newMailbox(false),
  "rename-mailbox": () => openMailboxDo("rename"),
  "delete-mailbox": () => openMailboxDo("delete"),
  "remove-account": () => openMailboxDo("remove"),
  "transfer-new": () => newMailbox(true),
  delete: deleteSelected,
  shred: shredSelected,
  "edit-message": () => editMessage(),
  "mail-on-server": () => mailOnServer(),
  "make-address-book-entry": () => makeAddressBookEntries(),
  stationery: () => openStationery(),
  remind: () => remindAbout(),
  reminders: () => showReminders(),
  "find-attachments": () => findAttachments(),
  "to-trash": deleteSelected,
  filters: settingsAt("rules", () => openFilters()),
  "make-filter": makeFilter,
  "high-priority-sender": toggleHighPrioritySender,
  "high-priority-domain": () => {
    const domain = rowMenu.querySelector('[data-act="high-priority-domain"]')?.dataset.domain;
    if (domain) setHighPriority(`@${domain}`, !state.highPriority.has(`@${domain}`));
  },
  "filter-messages": filterMessages,
  "sort-selected": sortSelected,
  "sort-why": sortWhy,
  "views-why": viewsWhy,
  "save-files": saveMessagesAsFiles,
  subscriptions: openSubscriptions,
  "address-book": openAddressBook,
  "spam-rules": settingsAt("spam", () => openSpamRules()),
  "mark-spam": () => markSpam(true),
  "mark-not-spam": () => markSpam(false),
  undo: undoHere,
  redo: redoHere,
  "select-all": selectAll,
  source: viewSource,
  drafts: showDrafts,
  "all-mail": () => openView("all"),
  "open-mailbox": openMailbox,
  // (classic's Find Messages is its search window: the advanced search; Modern goes to the box)
  find: () => {
    if (document.body.classList.contains("classic")) { window.openAdvancedSearch?.(); return; }
    $("query").focus();
    $("query").select();
  },
  "advanced-search": () => window.openAdvancedSearch?.(),
  check: checkMail,
  backup: openBackup,
  "phone-send": openPhoneSend,
  stats: () => openStats(),
  outbox: openOut,
  "send-queued": sendQueued,
  "old-attachments": openOldAttachments,
  "export-classic": openExportClassic,
  restore: () => openRestore(),
  "hide-sent": toggleHideSent,
  columns: () => { const r = $("list-head").getBoundingClientRect(); showColumnMenu(r.left + 20, r.bottom, null); },
  "pause-old": () => setPause("old"),
  "pause-all": () => setPause("all"),
  resume: () => setPause("none"),
  options: openPrefs,
  personalities: settingsAt("accounts"),
  accounts: settingsAt("accounts"),
  manual: () => openManual(),
  "go-mail": () => showMail(),
  "go-calendar": () => openCalendar(),
  "go-people": () => openAddressBook(),
  "go-todo": () => openTodo(),
  "new-appointment": async () => { await openCalendar(); openNewAppointment(); },
  "settings-labels": settingsAt("labels"),
  "settings-mail": settingsAt("replies"),
  "add-account": () => openAccount(),
  mailboxes: toggleMailboxes,
  preview: togglePreview,
  about: () => openAbout(),
  "check-updates": () => checkUpdates(true),
  "manual-pdf": () => openManualPdf(),
};

/** Help ▸ The Manual as a PDF…:
 *  the copy on the website, made with each release (scripts/manual_pdf.py), opened in the browser,
 *  which offers to save it. */
const MANUAL_PDF_URL = "https://software.planet.net/eleonora-manual/Eleonora-Manual.pdf";
async function openManualPdf() {
  try {
    await invoke("open_link", { url: MANUAL_PDF_URL });
    status(tx("The manual as a PDF opens in your browser, from software.planet.net; save it there to read it offline."));
  } catch (err) { showError(tx("The Manual as a PDF"), err); }
}

// a toolbar button about the message goes to the message window open over the list (Classic
// Eudora opens messages that way), not to the list behind it: the click takes the keyboard from
// that window, so it's found by being on top
const ABOUT_THE_MESSAGE = new Set(["reply", "reply-all", "forward", "redirect", "send-again", "print"]);
for (const b of document.querySelectorAll(".actions [data-act]")) b.addEventListener("click", () => {
  const act = b.dataset.act;
  const reading = ABOUT_THE_MESSAGE.has(act) ? topReader() : null;
  if (reading?.contentWindow?.readerAction) { reading.contentWindow.readerAction(act, swapQuoting, blankAgain); swapQuoting = blankAgain = false; return; }
  ACTIONS[act]?.();
});

// ------------------------------------------------------------------ the spam filter

const CATEGORY_NAMES = {
  blocked: "Blacklisted", rule: "Your rules", spam: "Spam", priority: "High priority", people: "People",
  list: "Mailing lists", bulk: "Marketing", notification: "Notifications", other: "Other",
};
const sorting = { proposals: [], keep: new Set(), open: null, rules: new Map() };

/** The selection as (message, folder) pairs; nothing selected = the whole list shown. */
async function chosenItems() {
  if (!state.list) { status("Open a mailbox or search first."); return []; }
  if (selectionCount() === 0) {
    if (state.list.kind === "search") return [...state.list.rows.values()].map((r) => ({ id: r.id, from: r.labels?.[0]?.[0] })).filter((i) => i.from != null);
    const all = await invoke("list_ids", listArgs(state.list));
    const own = state.list.kind === "folder" ? state.list.folders[0] : null;
    return all.map(([id, folder]) => ({ id, from: own ?? folder }));
  }
  return (await selectedItems()).filter((i) => i.from != null);
}

/** Sort with the Spam Filter: decides for the selection (or the list), shows where each
 *  would go and why; nothing moves until Move. */
async function sortSelected() {
  sortItems(await chosenItems());
}

/** Sort Existing Mail Again (Mail Filter Rules): the folders the spam
 *  filter files into (Lists, Bulk, Notifications and what's inside them), and the Inboxes when
 *  chosen, through the same review as Sort with the Spam Filter. */
async function resortExisting(only) {
  // from Mailing Lists and Subscriptions: only Lists and its folders
  const where = only || await ask({
    title: "Sort Existing Mail Again",
    text: "Put mail already sorted where the rules now say? Every move is shown first; nothing moves until you choose Move.",
    buttons: [{ label: "Cancel", value: null }, { label: "Sorted Folders and Inboxes", value: "inbox" }, { label: "Sorted Folders", value: "sorted" }, { label: "Lists Only", value: "lists", primary: true }],
  });
  if (!where) return;
  const top = (f) => shownPath(f.path).split("/")[0].toLowerCase();
  // (the list sort looks in Notifications too, where old lists were once filed as notices: only
  // a list's mail moves from there)
  const tops = where === "lists" ? ["lists", "notifications"] : ["lists", "bulk", "notifications"];
  const folders = (state.folders || []).filter((f) => tops.includes(top(f)) || (where === "inbox" && shownPath(f.path).toLowerCase() === "inbox"));
  if (!folders.length) { status(where === "lists" ? "Nothing has been sorted into Lists yet." : "Nothing has been sorted into Lists, Bulk, or Notifications yet."); return; }
  status(`Gathering the mail in ${number.format(folders.length)} folders…`);
  let items = [];
  try {
    for (const f of folders) {
      const ids = await invoke("list_ids", { folders: [f.id], hideSent: false, filtered: false, recent: null, view: null, accounts: null });
      for (const [id] of ids) items.push({ id, from: f.id });
    }
  } catch (err) { showError("Gathering the mail", err); return; }
  if (!items.length) { status("Lists is empty: nothing to sort."); return; }
  if (where === "lists") {
    // the list sort says what it does and names its folders, never "the spam filter" one tick per
    // mailbox: each account's Lists with the folders inside it, its Online Archive's apart
    const byFolder = new Map(folders.map((f) => [f.id, f]));
    const groups = new Map();
    for (const i of items) {
      const f = byFolder.get(i.from);
      const archive = /^online archive\//i.test(f.path);
      const key = `${f.account}\u0000${archive}`;
      if (!groups.has(key)) groups.set(key, { label: archive ? `${f.account}, its Online Archive` : f.account, items: [], notices: 0 });
      groups.get(key).items.push(i);
      if (top(f) === "notifications") groups.get(key).notices += 1;
    }
    const list = [...groups.values()].sort((a, b) => b.items.length - a.items.length);
    const box = el("div", "resort-lists");
    const ticks = list.map((g) => {
      const label = el("label", "p-row");
      const tick = el("input");
      tick.type = "checkbox";
      tick.checked = true;
      const inLists = g.items.length - g.notices;
      label.append(tick, ` ${g.label}: ${number.format(inLists)} in Lists${g.notices ? `, ${number.format(g.notices)} in Notifications` : ""}`);
      box.append(label);
      return tick;
    });
    const ok = await ask({
      title: "Sort Mail Already in Lists Again",
      text: `Look again at the mail in Lists and Notifications, in the mailboxes ticked below?\n\n` +
        `Each real mailing list (a discussion list people write to and reply on, named by its List-Id) gets a folder of its own inside Lists, named after the list, and a rule of your own in Mail Filter Rules ("Mailing list: <name>") that you can change later. A list one of your rules already handles gets no new rule. ` +
        `Mail that came through list software but isn't a discussion list, such as marketing and notifications, is proposed for Bulk/Marketing or Notifications themselves: no folders are made for it. From Notifications only a mailing list's mail moves (lists once filed there as notices, such as Eudora-Dev's); the rest stays where it is.\n\n` +
        `Nothing moves until you've seen every proposed move and chosen Move. You can stop it from the status bar.`,
      content: box,
      buttons: [{ label: "Cancel", value: null }, { label: "Look at Them", value: true, primary: true }],
    });
    if (!ok) return;
    items = list.filter((g, n) => ticks[n].checked).flatMap((g) => g.items);
    if (!items.length) { status("No mailbox was ticked: nothing sorted."); return; }
    status(`Deciding where ${number.format(items.length)} messages go takes ${aboutTime(items.length)}…`);
  }
  if ($("spam-rules").open) $("spam-rules").close();
  if ($("subs-box").open) $("subs-box").close();
  sortItems(items, where === "lists", where === "lists");
}

// how long deciding takes: about 330 messages a second on half the processor
function aboutTime(n) {
  const minutes = Math.max(1, Math.round(n / 330 / 60));
  return minutes >= 90 ? `about ${Math.round(minutes / 60)} hours` : minutes === 1 ? "about a minute" : `about ${minutes} minutes`;
}

async function sortItems(items, asked = false, lists = false) {
  if (!items.length) { status("Choose messages first."); return; }
  // a big run asks first, with how many, where and how long; about 330 messages a second on
  // half the processor
  if (items.length > 10_000 && !asked) {
    const folders = new Set(items.map((i) => i.from)).size;
    const took = aboutTime(items.length);
    const ok = await askYesNo(
      "Run the spam filter on all of these?",
      `Run the spam filter on ${number.format(items.length)} messages in ${number.format(folders)} mailbox${folders === 1 ? "" : "es"}? Deciding takes ${took}; nothing moves until you've looked at the result and chosen Move. You can stop it from the status bar.`,
      `Sort ${number.format(items.length)} messages`,
      "Don't",
    );
    if (!ok) return;
  }
  status(`Deciding where ${number.format(items.length)} messages go… (Stop is on the status bar)`);
  setTimeout(showBackgroundWork, 1000);
  try {
    const [preview, rules] = await Promise.all([invoke("sort_preview", { items: items.map((i) => [i.id, i.from]), lists }), invoke("spam_rules")]);
    sorting.rules = new Map(rules.map((r) => [r.key, r.name]));
    showSortBox(preview, false, lists);
    status("");
  } catch (err) {
    if (String(err).startsWith("Stopped")) status(String(err));
    else showError("Sorting", err);
  }
  showBackgroundWork();
}

function ruleLabel(key) {
  return sorting.rules.get(key) || key;
}

function showSortBox(preview, single = false, lists = false) {
  sorting.proposals = preview.proposals;
  sorting.keep = new Set(preview.proposals.filter((p) => p.destination).map((p) => p.id));
  sorting.open = single ? preview.proposals[0]?.id : null;
  const counts = Object.entries(preview.counts).sort((a, b) => b[1] - a[1]).map(([c, n]) => `${number.format(n)} ${CATEGORY_NAMES[c] || c}`);
  $("sort-title").textContent = single ? "Why the Spam Filter Decides This" : lists ? "Sort Mail Already in Lists Again" : "Sort with the Spam Filter";
  $("sort-summary").textContent = `${number.format(preview.looked_at)} messages: ${counts.join(", ")}.`;
  // the list sort says what it will make: each list's folder, new or there already
  document.querySelector("#sort-box .sort-lists-note")?.remove();
  sorting.lists = lists;
  sorting.group = null;
  if (lists) {
    // one row per folder the mail would go to, ticked as a whole: only the mailing lists ticked
    // at first
    const have = new Set((state.folders || []).map((f) => shownPath(f.path).toLowerCase()));
    const groups = new Map();
    for (const p of preview.proposals) {
      if (!p.destination) continue;
      if (!groups.has(p.destination)) {
        groups.set(p.destination, { folder: p.destination, list: p.destination === "Lists" || p.destination.startsWith("Lists/"), kind: CATEGORY_NAMES[p.decision.category] || p.decision.category, ids: [], senders: new Map(), isNew: !have.has(p.destination.toLowerCase()) });
      }
      const g = groups.get(p.destination);
      g.ids.push(p.id);
      g.senders.set(p.from, (g.senders.get(p.from) || 0) + 1);
    }
    sorting.groups = [...groups.values()];
    sorting.keep = new Set(sorting.groups.filter((g) => g.list).flatMap((g) => g.ids));
    sorting.listsOnly = true;
    sorting.groupSort = sorting.groupSort || { key: "n", down: true };
    const box = el("div", "sort-lists-note");
    box.append(el("p", "", "Only the mailing lists are ticked: untick any that isn't one, or tick other folders to move those too. Each mailing list's folder that's new is made inside Lists, with a rule of its own in Mail Filter Rules (unless one of your rules already handles that list). Click a column's heading to sort by it, and a row to see its messages below."));
    const only = el("label", "p-row");
    const onlyTick = el("input");
    onlyTick.type = "checkbox";
    onlyTick.checked = true;
    onlyTick.addEventListener("change", () => { sorting.listsOnly = onlyTick.checked; renderSortGroups(); });
    only.append(onlyTick, " Show mailing lists only");
    box.append(only, el("div", "sort-groups"));
    $("sort-summary").after(box);
    renderSortGroups();
  }
  options($("sort-show"), [["moving", "Messages that would move"], ["all", "All"], ...Object.keys(preview.counts).map((c) => [c, CATEGORY_NAMES[c] || c])], single ? "all" : "moving");
  for (const id of ["sort-check-all", "sort-check-none", "sort-go"]) $(id).hidden = single;
  renderSortList();
  if (!$("sort-box").open) $("sort-box").showModal();
}

/** The list sort's table: each folder the mail would go to, its kind, how many messages, the
 *  senders it's from most, and whether it's new; a tick for all of its messages. */
function renderSortGroups() {
  const box = document.querySelector("#sort-box .sort-groups");
  if (!box) return;
  const { key, down } = sorting.groupSort;
  const value = (g) => ({ folder: g.folder.toLowerCase(), kind: g.kind, n: g.ids.length, isNew: g.isNew ? 1 : 0 })[key];
  const rows = sorting.groups
    .filter((g) => !sorting.listsOnly || g.list)
    .sort((a, b) => { const x = value(a), y = value(b); return (x < y ? -1 : x > y ? 1 : 0) * (down ? -1 : 1) || b.ids.length - a.ids.length; });
  const table = el("table", "sort-group-table");
  const head = el("tr");
  head.append(el("th", "", ""));
  for (const [k, label] of [["folder", "Folder"], ["kind", "Kind"], ["n", "Messages"], ["isNew", "New folder"]]) {
    const th = el("th", "sortable", `${label}${key === k ? (down ? " ▼" : " ▲") : ""}`);
    th.tabIndex = 0;
    th.setAttribute("aria-sort", key === k ? (down ? "descending" : "ascending") : "none");
    const pick = () => { sorting.groupSort = { key: k, down: key === k ? !down : k === "n" || k === "isNew" }; renderSortGroups(); };
    th.addEventListener("click", pick);
    th.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); pick(); } });
    head.append(th);
  }
  head.append(el("th", "", "Mostly from"));
  table.append(head);
  for (const g of rows) {
    const tr = el("tr", sorting.group === g.folder ? "open" : "");
    const tick = el("input");
    tick.type = "checkbox";
    tick.checked = g.ids.every((id) => sorting.keep.has(id));
    tick.indeterminate = !tick.checked && g.ids.some((id) => sorting.keep.has(id));
    tick.setAttribute("aria-label", `Move the ${g.ids.length} messages to ${g.folder}`);
    tick.addEventListener("click", (e) => e.stopPropagation());
    tick.addEventListener("change", () => { for (const id of g.ids) tick.checked ? sorting.keep.add(id) : sorting.keep.delete(id); renderSortList(); });
    const td = el("td");
    td.append(tick);
    const senders = [...g.senders].sort((a, b) => b[1] - a[1]).slice(0, 2).map(([s]) => s).join("; ");
    tr.append(td, el("td", "", g.folder), el("td", "", g.kind), el("td", "num", number.format(g.ids.length)), el("td", "", g.isNew ? "new" : ""), el("td", "sort-senders", senders));
    tr.addEventListener("click", () => { sorting.group = sorting.group === g.folder ? null : g.folder; renderSortGroups(); renderSortList(); });
    table.append(tr);
  }
  if (!rows.length) {
    const tr = el("tr");
    const td = el("td", "", sorting.listsOnly ? "No mailing lists found here." : "Nothing would move.");
    td.colSpan = 6;
    tr.append(td);
    table.append(tr);
  }
  box.replaceChildren(table);
}

function renderSortList() {
  const show = $("sort-show").value;
  const rows = sorting.proposals.filter((p) => (!sorting.lists || !sorting.group || p.destination === sorting.group) && (show === "all" || (show === "moving" ? p.destination : p.decision.category === show)));
  // (the table's ticks follow the messages' own)
  if (sorting.lists) requestAnimationFrame(renderSortGroups);
  const shown = rows.slice(0, 2000);
  $("sort-list").replaceChildren(...shown.map((p) => {
    const row = el("div", `sort-row${sorting.open === p.id ? " open" : ""}`);
    const tick = el("input");
    tick.type = "checkbox";
    tick.checked = sorting.keep.has(p.id);
    tick.disabled = !p.destination;
    tick.addEventListener("change", () => { if (tick.checked) sorting.keep.add(p.id); else sorting.keep.delete(p.id); updateSortButton(); });
    const top = p.decision.symbols[0];
    const line = el("div", "sort-line");
    line.append(
      el("span", "sort-from", p.from),
      el("span", "sort-subject", p.subject || "(no subject)"),
      el("span", `sort-where cat-${p.decision.category}`, `${p.destination ? `→ ${p.destination}` : "stays"}${p.decision.priority ? " · high priority" : ""}`),
      el("span", "sort-why", top ? `${ruleLabel(top.rule)}: ${top.why}` : "no rule applies"),
    );
    line.addEventListener("click", () => { sorting.open = sorting.open === p.id ? null : p.id; renderSortList(); });
    row.append(tick, line);
    if (sorting.open === p.id) {
      const detail = el("div", "sort-detail");
      detail.append(el("div", "", `Spam score ${p.decision.spam_score.toFixed(1)} (5 or more = spam). Every rule it hit, first the one that decided:`));
      for (const s of p.decision.symbols) {
        const r = el("div", "sort-sym");
        const name = el("button", "sort-rule", ruleLabel(s.rule));
        name.title = "Open this rule: switch it off, or give it an exception";
        name.addEventListener("click", (e) => { e.stopPropagation(); openSpamRules(s.rule); });
        r.append(name, el("span", "sort-score", s.score ? (s.score > 0 ? `+${s.score}` : `${s.score}`) : ""), el("span", "", s.why));
        detail.append(r);
      }
      row.append(detail);
    }
    return row;
  }));
  if (rows.length > shown.length) $("sort-list").append(el("div", "p-note", `…and ${number.format(rows.length - shown.length)} more (all of them are moved when ticked).`));
  updateSortButton();
}

function updateSortButton() {
  $("sort-go").textContent = `Move ${number.format(sorting.keep.size)} ${sorting.keep.size === 1 ? "message" : "messages"}`;
  $("sort-go").disabled = sorting.keep.size === 0;
}

$("sort-show").addEventListener("change", renderSortList);
$("sort-check-all").addEventListener("click", () => { for (const p of sorting.proposals) if (p.destination) sorting.keep.add(p.id); renderSortList(); });
$("sort-check-none").addEventListener("click", () => { sorting.keep.clear(); renderSortList(); });
$("sort-cancel").addEventListener("click", () => $("sort-box").close());
$("sort-rules").addEventListener("click", () => openSpamRules());
$("sort-go").addEventListener("click", async () => {
  const chosen = sorting.proposals.filter((p) => sorting.keep.has(p.id)).map((p) => ({
    id: p.id, folder: p.folder, category: p.decision.category, priority: p.decision.priority,
    action: p.decision.action, sender_key: p.decision.sender_key, reasons: p.decision.symbols.map((s) => s.why),
  }));
  // the window closes at once and the moves run in the background
  $("sort-box").close();
  status(`Sorting ${number.format(chosen.length)} ${chosen.length === 1 ? "message" : "messages"} in the background…`);
  try {
    const moved = await invoke("sort_apply", { chosen });
    status(`Sorted: moved ${number.format(moved)} ${moved === 1 ? "message" : "messages"}. Edit ▸ Undo isn't available for sorting yet: use Transfer to put one back.`);
    await reloadList();
  } catch (err) {
    showError("Moving the sorted messages", err);
  }
});

/** Why? for the message shown (or the first selected): every rule it hits. */
async function sortWhy() {
  const id = state.messageId ?? (await selectedItems())[0]?.id;
  if (id == null) { status("Choose a message first."); return; }
  try {
    const [p, rules] = await Promise.all([invoke("sort_why", { id }), invoke("spam_rules")]);
    sorting.rules = new Map(rules.map((r) => [r.key, r.name]));
    showSortBox({ proposals: [p], counts: { [p.decision.category]: 1 }, looked_at: 1 }, true);
  } catch (err) {
    showError("Asking the spam filter", err);
  }
}

/** Spam / Not Spam: the sender goes on the blacklist (and mail like it) / the whitelist, and
 *  the messages move to Junk Email / back to the Inbox. */
async function markSpam(spam) {
  const items = (await selectedItems()).filter((i) => i.from != null);
  if (!items.length) { status("Choose a message first."); return; }
  if (!(await confirmMany(items.length, spam ? "Mark as spam" : "Mark as not spam"))) return;
  try {
    const [notes, moved] = await invoke("mark_spam", { items: items.map((i) => [i.id, i.from]), spam });
    status(`${spam ? "Spam" : "Not spam"}: ${notes.slice(0, 3).join("; ")}${notes.length > 3 ? ` and ${notes.length - 3} more` : ""}. ${number.format(moved)} moved.`);
    await reloadList();
  } catch (err) {
    showError(spam ? "Marking as spam" : "Marking as not spam", err);
  }
}

// the Mail Filter Rules window
const spamRules = { list: [], mailboxes: [], at: null, adding: null, like: null, timer: 0 };

async function openSpamRules(key = null) {
  try {
    spamRules.list = await invoke("spam_rules");
    spamRules.mailboxes = await invoke("spam_mailboxes");
  } catch (err) {
    showError("Reading the mail filter rules", err);
    return;
  }
  spamRules.at = key && spamRules.list.some((r) => r.key === key) ? key : spamRules.at ?? spamRules.list[0]?.key;
  spamRules.adding = null;
  renderSpamMailboxes();
  renderSpamLanguages();
  renderSpamState();
  renderSpamList();
  renderSpamEditor();
  if (!$("spam-rules").open) $("spam-rules").showModal();
}

/** The switch, the learning and the Spamhaus key (Mail Filter Rules' top). */
async function renderSpamState() {
  let s;
  try { s = await invoke("spam_filter_state"); } catch { return; }
  $("sr-arrival").checked = s.on_arrival;
  $("sr-learned").textContent = s.learned.length
    ? `Learned: ${s.learned.map(([who, spam, good]) => `${who} ${number.format(spam)} spam / ${number.format(good)} good${spam < 50 || good < 50 ? " (not enough yet)" : ""}`).join(" · ")}`
    : "Learning: nothing yet (Learn now).";
  $("sr-spamhaus-state").textContent = s.spamhaus ? "A key is kept on this computer: new mail is checked." : "No key: Spamhaus isn't asked.";
}

$("sr-resort").addEventListener("click", () => resortExisting());
$("sr-arrival").addEventListener("change", async () => {
  const on = $("sr-arrival").checked;
  if (on && !(await askYesNo("Sort arriving mail", "Sort mail arriving from now on with the spam filter, in the mailboxes ticked below? (Old mail isn't touched.)", "Sort it"))) { $("sr-arrival").checked = false; return; }
  try { await invoke("spam_filter_arrival_set", { on }); status(on ? "Arriving mail is now sorted by the spam filter." : "Arriving mail is no longer sorted by the spam filter."); } catch (err) { showError("The spam filter switch", err); }
  renderSpamState();
});
$("sr-learn").addEventListener("click", async () => {
  try { await invoke("spam_filter_learn"); } catch (err) { showError("Learning", err); return; }
  const timer = setInterval(async () => {
    const j = await invoke("job_state").catch(() => null);
    if (!j) return;
    $("sr-learn-line").textContent = j.running ? j.line : j.result;
    if (!j.running) { clearInterval(timer); renderSpamState(); }
  }, 700);
});
$("sr-spamhaus-save").addEventListener("click", async () => {
  try { await invoke("spamhaus_key_set", { key: $("sr-spamhaus").value }); $("sr-spamhaus").value = ""; renderSpamState(); } catch (err) { showError("The Spamhaus key", err); }
});

/** The languages the user reads: mail written in any other goes to Spam ▸ Other Languages. */
async function renderSpamLanguages() {
  let chosen, all;
  try { [chosen, all] = await invoke("spam_languages"); } catch { return; }
  spamRules.languages = { chosen, all };
  $("sr-languages").textContent = chosen.map((c) => all.find(([code]) => code === c)?.[1] || c).join(", ");
}

$("sr-languages-change").addEventListener("click", async () => {
  const { chosen = [], all = [] } = spamRules.languages || {};
  const grid = el("div", "sr-language-grid");
  for (const [code, name] of all) {
    const label = el("label");
    const box = el("input");
    box.type = "checkbox";
    box.value = code;
    box.checked = chosen.includes(code);
    label.append(box, el("span", "", ` ${name}`));
    grid.append(label);
  }
  const answer = await ask({
    title: "Languages you read",
    text: "Mail written in any other language goes to Spam ▸ Other Languages. Mail from people you write to is never sorted this way.\n\nThe words in the message decide, not where it comes from or how it's encoded: English written by anyone stays in your Inbox.",
    content: grid,
    buttons: [{ label: "Cancel", value: null }, { label: "Save", value: "save", primary: true }],
  });
  if (answer !== "save") return;
  const codes = [...grid.querySelectorAll("input:checked")].map((b) => b.value);
  if (!codes.length) { await tell("Languages you read", "Choose at least one language."); return; }
  try {
    await invoke("spam_languages_set", { codes });
    status("Your languages are saved: the spam filter uses them from now on.");
  } catch (err) {
    showError("Saving your languages", err);
  }
  renderSpamLanguages();
});

/** The mailboxes the spam filter works in. */
function renderSpamMailboxes() {
  $("sr-mailboxes").replaceChildren(...spamRules.mailboxes.map((m) => {
    const label = el("label", "sr-mailbox");
    const box = el("input");
    box.type = "checkbox";
    box.checked = m.on;
    box.addEventListener("change", async () => {
      m.on = box.checked;
      try {
        await invoke("spam_mailboxes_set", { addresses: spamRules.mailboxes.filter((x) => x.on).map((x) => x.address) });
        status(`The spam filter ${m.on ? "now sorts" : "no longer sorts"} arriving mail in ${m.shown}.`);
      } catch (err) {
        showError("Choosing the mailboxes", err);
      }
    });
    label.append(box, el("span", "", m.shown));
    label.title = `${m.address} · ${m.kind_name}`;
    return label;
  }));
}

const KIND_NAMES = { block: "blacklist", allow: "whitelist", like: "your rule", "built-in": "built in", language: "built in", phrases: "priority" };

function renderSpamList() {
  const find = $("sr-filter").value.trim().toLowerCase();
  $("sr-list").replaceChildren(...spamRules.list.filter((r) => !find || `${r.name} ${r.description}`.toLowerCase().includes(find)).map((r) => {
    const row = el("label", `f-item${r.key === spamRules.at ? " on" : ""}${r.settings.off ? " off" : ""}`);
    const on = el("input");
    on.type = "checkbox";
    on.checked = !r.settings.off;
    on.title = "Use this rule";
    on.addEventListener("change", () => { r.settings.off = !on.checked; saveSpamRule(r, true); renderSpamList(); renderSpamEditor(); });
    const n = r.settings.exceptions.length + r.settings.inclusions.length;
    const only = (r.settings.only_in || []).length;
    row.append(on, el("span", "", r.name), el("span", "sr-kind", `${KIND_NAMES[r.kind] || r.kind}${n ? ` · ${n} ±` : ""}${only ? ` · ${only} mailbox${only > 1 ? "es" : ""}` : ""}`));
    row.title = r.description;
    row.addEventListener("click", (e) => { if (e.target !== on) { spamRules.at = r.key; spamRules.adding = null; renderSpamList(); renderSpamEditor(); } });
    return row;
  }));
  $("sr-list").querySelector(".on")?.scrollIntoView({ block: "nearest" });
}

function renderSpamEditor() {
  const adding = spamRules.adding;
  for (const id of ["sr-on", "sr-add-exception", "sr-add-inclusion", "sr-remove", "sr-exceptions", "sr-inclusions", "sr-only-in"]) $(id).closest("label, button, div").hidden = !!adding;
  for (const h of $("sr-edit").querySelectorAll("h3:not(#sr-name)")) h.hidden = !!adding;
  $("sr-new").hidden = !adding;
  if (adding) { $("sr-edit").hidden = false; renderSpamAdding(); return; }
  const r = spamRules.list.find((x) => x.key === spamRules.at);
  $("sr-edit").hidden = !r;
  if (!r) return;
  $("sr-name").textContent = r.name;
  $("sr-desc").textContent = r.description;
  $("sr-on").checked = !r.settings.off;
  const again = () => renderSpamEditor();
  const changed = () => saveSpamRule(r);
  r.settings.only_in = r.settings.only_in || [];
  $("sr-only-in").replaceChildren(...spamRules.mailboxes.map((m) => {
    const label = el("label", "sr-mailbox");
    const box = el("input");
    box.type = "checkbox";
    box.checked = r.settings.only_in.includes(m.address);
    box.addEventListener("change", () => {
      r.settings.only_in = spamRules.mailboxes.filter((x) => x.address === m.address ? box.checked : r.settings.only_in.includes(x.address)).map((x) => x.address);
      saveSpamRule(r, true);
      renderSpamList();
    });
    label.append(box, el("span", "", m.shown));
    label.title = m.address;
    return label;
  }));
  $("sr-exceptions").replaceChildren(...testRows(r.settings.exceptions, again, false, changed));
  $("sr-inclusions").replaceChildren(...testRows(r.settings.inclusions, again, false, changed));
  $("sr-remove").hidden = !["block", "allow", "like"].includes(r.kind);
}

/** Saves a rule's switch, exceptions and inclusions (typing waits half a second). */
function saveSpamRule(r, now = false) {
  clearTimeout(spamRules.timer);
  const go = async () => {
    try {
      await invoke("spam_rule_set", { key: r.key, settings: r.settings });
    } catch (err) {
      showError("Saving the rule", err);
    }
  };
  if (now) go(); else spamRules.timer = setTimeout(go, 500);
}

$("sr-on").addEventListener("change", () => {
  const r = spamRules.list.find((x) => x.key === spamRules.at);
  if (!r) return;
  r.settings.off = !$("sr-on").checked;
  saveSpamRule(r, true);
  renderSpamList();
});
$("sr-filter").addEventListener("input", renderSpamList);
const newTest = () => ({ field: "From:", verb: "contains", value: "", unless: false });
$("sr-add-exception").addEventListener("click", () => { spamRules.list.find((x) => x.key === spamRules.at)?.settings.exceptions.push(newTest()); renderSpamEditor(); });
$("sr-add-inclusion").addEventListener("click", () => { spamRules.list.find((x) => x.key === spamRules.at)?.settings.inclusions.push(newTest()); renderSpamEditor(); });
$("sr-remove").addEventListener("click", async () => {
  const r = spamRules.list.find((x) => x.key === spamRules.at);
  if (!r || !(await askYesNo("Remove rule", `Remove “${r.name}”?`, "Remove it"))) return;
  try {
    await invoke("spam_rule_remove", { key: r.key });
    spamRules.at = null;
    await openSpamRules();
  } catch (err) {
    showError("Removing the rule", err);
  }
});
$("sr-close").addEventListener("click", () => $("spam-rules").close());

const SPAM_ACTIONS = [
  ["move:Ignored by rule", "Move to “Ignored by rule”"], ["spam", "Move to Junk Email"], ["trash", "Move to Trash"],
  ["move:Bulk", "Move to Bulk"], ["move:Lists", "Move to Lists"], ["pick", "Move to a mailbox I choose…"],
];

function actionFrom(value, folder) {
  if (value === "spam") return { do: "spam" };
  if (value === "trash") return { do: "trash" };
  if (value === "pick") return { do: "move", folder };
  return { do: "move", folder: value.slice(5) };
}

for (const [button, kind] of [["sr-add-block", "block"], ["sr-add-allow", "allow"]]) {
  $(button).addEventListener("click", () => {
    spamRules.adding = { kind };
    $("sr-new-pattern").value = "";
    renderSpamEditor();
    $("sr-new-pattern").focus();
  });
}
$("sr-add-like").addEventListener("click", async () => {
  const id = state.messageId ?? (await selectedItems())[0]?.id;
  if (id == null) { tell("No message selected", "Select a message in the list first: the rule is made from it."); return; }
  $("sr-like-preview").textContent = "Looking for messages like it in the last year…";
  spamRules.adding = { kind: "like" };
  renderSpamEditor();
  try {
    const [keys, what, count, sample] = await invoke("like_preview", { id });
    spamRules.adding.keys = keys;
    $("sr-like-preview").replaceChildren(
      el("div", "", `Looks at ${what}. It catches ${number.format(count)} messages from the last year; the newest:`),
      ...sample.map(([, date, from, subject]) => el("div", "sr-sample", `${dateText(date * 1000)} · ${from} · ${subject}`)),
    );
    $("sr-new-name").value = `Like “${sample[0]?.[3]?.slice(0, 40) || what}”`;
  } catch (err) {
    $("sr-like-preview").textContent = `Couldn't make a rule from it: ${err}`;
  }
});

function renderSpamAdding() {
  const kind = spamRules.adding.kind;
  $("sr-name").textContent = { block: "New blacklist entry", allow: "New whitelist entry", like: "New rule: messages like the selected one" }[kind];
  $("sr-desc").textContent = { block: "Mail from this address, or from anyone @domain, is handled as you choose.", allow: "Mail from this address, or anyone @domain, is never spam and stays in the Inbox.", like: "Catches the same mailing even when its From address changes (by mailing list, signer, domain or subject)." }[kind];
  $("sr-new-pattern").closest("label").hidden = kind === "like";
  $("sr-new-action-row").hidden = kind === "allow";
  $("sr-new-name-row").hidden = kind !== "like";
  $("sr-like-preview").hidden = kind !== "like";
  options($("sr-new-action"), SPAM_ACTIONS, kind === "like" ? "spam" : "move:Ignored by rule");
  // every mailbox, or one only (each mailbox keeps its own lists)
  options($("sr-new-mailbox"), [["", "Every mailbox"], ...(spamRules.mailboxes || []).map((m) => [m.address, m.shown])], "");
}

$("sr-new-save").addEventListener("click", async () => {
  const adding = spamRules.adding;
  if (!adding) return;
  let action = null;
  if (adding.kind !== "allow") {
    let folder = null;
    if ($("sr-new-action").value === "pick") {
      const f = await pickFolder("Move To");
      if (!f) return;
      folder = f.path;
    }
    action = actionFrom($("sr-new-action").value, folder);
  }
  try {
    if (adding.kind === "like") {
      if (!adding.keys) return;
      const id = await invoke("like_add", { name: $("sr-new-name").value || "Like this", keys: adding.keys, action, mailbox: $("sr-new-mailbox").value });
      spamRules.at = `like:${id}`;
    } else {
      const pattern = $("sr-new-pattern").value.trim();
      if (!pattern) { $("sr-new-pattern").focus(); return; }
      await invoke("spam_entry_add", { pattern, kind: adding.kind, action, note: "added by you", mailbox: $("sr-new-mailbox").value });
      spamRules.at = `${adding.kind}:${pattern.toLowerCase()}`;
    }
    spamRules.adding = null;
    await openSpamRules(spamRules.at);
  } catch (err) {
    tell("Not added", String(err));
  }
});

// the right-click menu on a message
const rowMenu = $("row-menu");
$("list").addEventListener("contextmenu", (e) => {
  const row = e.target.closest(".row");
  if (!row) return;
  e.preventDefault();
  if (!isSelected(Number(row.dataset.index))) select(Number(row.dataset.index), false);
  fillPluginMenu();
  const vipButton = rowMenu.querySelector('[data-act="high-priority-sender"]');
  if (vipButton) {
    const from = String(state.list?.rows.get(Number(row.dataset.index))?.from || "");
    const vip = highPriorityOf((from.match(/<([^>]+)>/)?.[1] || from).trim());
    vipButton.textContent = vip ? "Remove Sender from High Priority" : "Mark Sender as High Priority";
  }
  // the sender's whole company (never a shared provider such as Gmail, where it would be everyone)
  const domainButton = rowMenu.querySelector('[data-act="high-priority-domain"]');
  if (domainButton) {
    const from = String(state.list?.rows.get(Number(row.dataset.index))?.from || "");
    const domain = ((from.match(/<([^>]+)>/)?.[1] || from).trim().toLowerCase().split("@")[1] || "").trim();
    domainButton.hidden = !domain || SHARED_DOMAINS.has(domain);
    domainButton.dataset.domain = domain;
    if (domain) domainButton.textContent = state.highPriority.has(`@${domain}`)
      ? tx("Remove Everyone at {domain} from High Priority Senders", { domain })
      : tx("Mark Everyone at {domain} as High Priority", { domain });
  }
  rowMenu.hidden = false;
  const { innerWidth, innerHeight } = window;
  rowMenu.style.left = `${Math.min(e.clientX, innerWidth - rowMenu.offsetWidth - 8)}px`;
  rowMenu.style.top = `${Math.min(e.clientY, innerHeight - rowMenu.offsetHeight - 8)}px`;
});
let lastLabelAnchor = null;
rowMenu.addEventListener("click", (e) => {
  const b = e.target.closest("[data-act]");
  rowMenu.hidden = true;
  // (the right-click menu's label item opens the label menu where the right-click was)
  if (b?.dataset.act === "label-menu") { openLabelMenu(parseFloat(rowMenu.style.left) || 200, parseFloat(rowMenu.style.top) || 200); return; }
  if (b) ACTIONS[b.dataset.act]?.();
});
document.addEventListener("click", (e) => { if (!rowMenu.contains(e.target)) rowMenu.hidden = true; });
// Resting on Transfer To… or Copy To… for a second opens the mailbox chooser, as a submenu
// would.
{
  let wait = null;
  for (const act of ["transfer", "copy-to"]) {
    const b = rowMenu.querySelector(`[data-act="${act}"]`);
    if (!b) continue;
    b.addEventListener("mouseenter", () => {
      clearTimeout(wait);
      wait = setTimeout(() => {
        if (rowMenu.hidden || !b.matches(":hover")) return;
        rowMenu.hidden = true;
        ACTIONS[act]?.();
      }, 1000);
    });
    b.addEventListener("mouseleave", () => clearTimeout(wait));
  }
}

$("list").addEventListener("keydown", (e) => {
  if (e.key === "Delete" && e.shiftKey) { e.preventDefault(); shredSelected(); } else if (e.key === "Delete") { e.preventDefault(); deleteSelected(); }
  if (e.key === "Insert") { e.preventDefault(); flagAsTodo(); } // (Outlook's key for a flag)
});

// menu bar commands meant for this window (a message inside it gets its own: Send, Save
// Draft, Attach File, Close)
let lastMenu = { id: "", at: 0 };
window.__TAURI__.webviewWindow.getCurrentWebviewWindow().listen("menu", (e) => runMenu(e.payload));
/** Ctrl+1's command in this look (as each look's menu bar gives it). */
function ctrlOneCommand() {
  if (state.uiMode.classic) return "mailbox-in";
  const menus = state.uiMode.menus;
  if (menus === "mac-mail") return "mailbox-in";
  return ["outlook", "thunderbird", "gmail", "yahoo"].includes(menus) ? "go-mail" : "all-mail";
}
// Ctrl+1 taken by the page too; a message or a window being written passes it on, as Ctrl+F6. The
// menu bar's own, when it comes too, is the same command within half a second and counts once.
document.addEventListener("keydown", (e) => {
  if (READER || e.code !== "Digit1" && e.code !== "Numpad1" || !(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
  e.preventDefault();
  runMenu(ctrlOneCommand());
});
// Every other shortcut on the menu bar taken by the page too, for the same reason (menukeys.js).
// A message open inside the main window hands its keys to the main page, which sends them on to
// it (runMenu: activeReader).
window.watchMenuKeys?.((id) => (READER_FRAME ? window.parent.runMenu?.(id) : runMenu(id)));
function runMenu(payload) {
  const e = { payload };
  // the same command twice within half a second is one click
  const now = Date.now();
  if (e.payload === lastMenu.id && now - lastMenu.at < 500) return;
  lastMenu = { id: e.payload, at: now };
  const writing = activeComposer();
  if (writing && ["send", "send-later", "save", "attach", "close"].includes(e.payload)) {
    writing.contentWindow.composeAction?.(e.payload);
    return;
  }
  // a message window: one of its own takes its menu commands; one inside Eleonora gets them from
  // the main page (it hears the main window's too, and mustn't act on them twice)
  if (READER) { if (!READER_FRAME) window.readerAction(e.payload); return; }
  // Ctrl+1 (In, All Mail, Mail, Go to Inbox: each look's) with messages open over the list
  // brings back the list and preview as they were; again, it opens its mailbox
  if (["mailbox-in", "all-mail", "go-mail"].includes(e.payload) && !state.uiMode.ctrl1_opens_always && showMailbox()) return;
  const reading = activeReader() || (ABOUT_THE_MESSAGE.has(e.payload) ? topReader() : null);
  if (reading) { reading.contentWindow.readerAction?.(e.payload); return; }
  if (e.payload === "close") return; // (Close never closes the main window)
  if (labelCommand(e.payload)) return;
  // View ▸ Columns / Sort by / Group by (every look): "col:<key>", "sort:<key>", "group:<key>"
  const pick = /^(col|sort|group|online|text|charset):(.+)$/.exec(e.payload);
  if (pick) { listMenuPick(pick[1], pick[2]); return; }
  if (e.payload === "col-reset") { store.set(`columns:${state.skin}`, null); headerCache.clear(); applySkin(); sendListMenus(); return; }
  // the Pandora look's mailbox tree in the Mailbox and Transfer menus: "mbx-open:12,40" opens
  // that mailbox, "mbx-move:12,40" moves the messages chosen there
  const mbx = /^mbx-(open|move):([\d,]+)$/.exec(e.payload);
  if (mbx) {
    const ids = mbx[2].split(",").map(Number);
    if (mbx[1] === "move") moveSelected(ids.length === 1 ? ids[0] : ids);
    else openFolders(ids);
    return;
  }
  ACTIONS[e.payload]?.();
}

// ------------------------------------------------------------------ start

async function start() {
  invoke("setting", { key: "edit-subjects" }).then((v) => document.body.classList.toggle("edit-subjects", String(v || "").replace(/"/g, "") === "on")).catch(() => {});
  fillIcons();
  nameThings();
  setupSplitters();
  setupContactSplitter();
  // every dialog closes from a × in its top-right corner (= Cancel / Close), and Esc
  for (const d of document.querySelectorAll("dialog")) {
    const x = el("button", "dlg-x", "✕");
    x.type = "button";
    x.title = "Close";
    x.setAttribute("aria-label", "Close");
    x.addEventListener("click", () => d.close());
    d.prepend(x);
  }
  document.body.classList.toggle("no-mailboxes", store.get("hideMailboxes", false) === true);
  syncMenuChecks();
  applySkin();
  applyCompactHeaders();
  // what was on screen last time, at once; the library catches up behind it
  const fromCache = !READER && showCached();
  mark("cached shown");
  try {
    if (!fromCache) status("Opening the library…");
    const info = await invoke("info");
    mark("info");
    state.libraryPath = info.path || "";
    if ($("p-libdir-path")) $("p-libdir-path").textContent = state.libraryPath || "(none)";
    if (info.replaced && !READER) {
      // a restored library took the old one's place: what was cached from the old one goes
      for (const key of [CACHE_KEY, "lastMessage", "lastView", "viewCache", "abCache"]) {
        try { localStorage.removeItem("eudora." + key); } catch { /* fine */ }
      }
      store.set("replacedNote", info.replaced);
      location.reload();
      return;
    }
    if (info.moved && !READER) tell("Library moved", info.moved);
    if (info.move_failed && !READER) tell("The library wasn't moved", `${info.move_failed}

Your library opens where it was, as it was.`);
    if (info.replace_failed) tell("The restored library wasn't put in place", `${info.replace_failed}

The library you had opens as it was.`);
    const replacedNote = !READER && store.get("replacedNote", null);
    if (replacedNote) {
      try { localStorage.removeItem("eudora.replacedNote"); } catch { /* fine */ }
      tell("Successfully restored", replacedNote);
    }
    if (info.problem) {
      $("message-empty").textContent = info.problem;
      status(info.problem);
      return;
    }
    if (READER) {
      // one message on its own: nothing of the main window's lists, counts or timers
      document.body.classList.add("reader-window");
      await loadPictureSettings();
      await loadLabels();
      await loadHighPriority();
      try { state.uiMode = await invoke("ui_mode_get"); } catch { /* defaults */ } // (read only: the menu bar is the main window's)
      toolbarForLook();
      // the look changed in the main window: this window's toolbar follows
      const followLook = (key) => {
        if (!key || key === state.skin) return;
        state.skin = key;
        applySkin();
        toolbarForLook();
        if (current) showMessage(current.id);
      };
      window.__TAURI__.event.listen("skin", (e) => followLook(e.payload));
      // (a message open inside the main window: told directly, its frame doesn't get the event)
      window.readerFollowLook = followLook;
      await showMessage(READER);
      document.title = current?.subject || "Message";
      // (a message in a window of its own: Ctrl+F4 closes that window)
      if (!READER_FRAME) document.addEventListener("keydown", (e) => { if (e.key === "F4" && e.ctrlKey && !e.altKey) { e.preventDefault(); closeThisReader(); } });
      if (READER_FRAME) {
        document.addEventListener("keydown", (e) => {
          if (e.key === "Escape" && $("m-find").hidden && !document.querySelector("dialog[open]")) window.parent.closeReader?.(READER_FRAME);
          // (Ctrl+F4: this message closes, as a window's own in classic Eudora)
          if (e.key === "F4" && e.ctrlKey && !e.altKey) { e.preventDefault(); closeThisReader(); return; }
          // (Ctrl+F6, Ctrl+Tab: the main window's next window tab)
          if ((e.key === "F6" || e.key === "Tab" || e.code === "Digit1" || e.code === "Numpad1") && e.ctrlKey && !e.altKey) { e.preventDefault(); window.parent.document.dispatchEvent(new KeyboardEvent("keydown", { key: e.key, code: e.code, ctrlKey: true, shiftKey: e.shiftKey })); }
        });
      }
      return;
    }
    if (!fromCache) status("Reading the folders…");
    state.folders = await invoke("folders");
    startFoldersRead = true;
    mark("folders");
    // the window and the mail first; exact counts once that's on screen
    await loadAccounts(true);
    try { state.sharedActive = JSON.parse((await invoke("setting", { key: "shared-active" })) || "[]"); } catch { state.sharedActive = []; }
    loadSharedNoAccess();
    loadCheckManual().then(() => { if (state.checkManual.length) renderSidebar(); });
    // the list of shared mailboxes the user can open: looked at again daily, two minutes after
    // start when it's due, then hourly to see whether it's due
    setTimeout(sharedDailyCheck, 120_000);
    setInterval(sharedDailyCheck, 3_600_000);
    mark("accounts");
    await loadPictureSettings();
    await loadLabels();
    loadHighPriority().then(() => { if (current) renderFromTools(current); });
    await loadRecentPrefs();
    recentTotal();
    // its window moves with the clock: recounted every 5 minutes, and redrawn when it's open
    setInterval(() => { if (!document.hidden) recentTotal(); }, 300_000);
    mark("pictures, labels");
    loadPlugins();
    loadMode();
    invoke("offline", { on: null }).then(showOffline).catch(() => {});
    $("offline-badge").addEventListener("click", toggleOffline);
    renderSidebar();
    if (await pullChoices()) applyChoices();
    mark("sidebar, choices");
    // once: All Mail - Filtered became the default
    if (!store.get("filteredDefault", false)) {
      store.set("filteredDefault", true);
      if (store.get("lastView", "all") === "all") store.set("lastView", "filtered");
    }
    const last = store.get("lastView", "filtered");
    revealView(last);
    // (the mailbox open when Eleonora closed)
    const key = state.views.has(last) ? last : startFallback();
    // shown from the cache: brought up to date in place (rows redrawn as they come, the selection
    // kept); else opened
    if (fromCache && state.list?.key === key) await catchUpList(state.list);
    else await openView(key);
    // (still the one to reopen, should Eleonora close before it's found)
    if (key !== last) store.set("lastView", last);
    mark("list");
    // the sidebar's contacts (the address books come in with the download, hourly)
    loadCardCounts();
    setInterval(loadCardCounts, 10 * 60 * 1000);
    // which mailboxes search leaves out (the magnifying glasses in the tree)
    loadSearchScope();
    loadPinned();
    // accounts added since the window last asked (on the command line, say): changes on the
    // server or kept here (the first time, those already here count as asked)
    if (state.accounts.accounts.length) askLocalOnlyForNew();
    else invoke("local_only_unasked").catch(() => {});
    // the first run: no accounts yet (any kind will do)
    if (!state.accounts.accounts.length) showWelcome();
    else checkSignIns();
    // the exact totals in the background, quietly
    loadAccounts().then(renderSidebar).catch((err) => console.warn("counting", err)).finally(() => { reopenLast(last, key); recountLazily(false); });
    setInterval(refresh, REFRESH_EVERY);
    setInterval(syncShownFlags, 3000);
    setInterval(async () => { if (await pullChoices()) applyChoices(); }, 60_000);
    showDownload();
    invoke("get_pause").then((m) => { pauseMode = m; showPause(); }).catch(() => {});
    // the people for address completion, from the mail (in the background; again every 6 hours)
    const people = () => invoke("rebuild_contacts").then((n) => console.info(`completion: ${n} people`)).catch((e) => console.warn("completion", e));
    setTimeout(people, 5000);
    setInterval(people, 6 * 3600 * 1000);
  } catch (err) {
    showError("Opening the library", err);
  }
}

start();

// classic's shortcut options (Settings ▸ Advanced ▸ Classic Eudora features): the menu bar is rebuilt with them
for (const id of ["p-ctrl-r-all", "p-ctrl-j-junk", "p-ctrl1-always"]) {
  $(id).addEventListener("change", () => {
    state.uiMode = { ...state.uiMode, ctrl_r_all: $("p-ctrl-r-all").checked, ctrl_j_junk: $("p-ctrl-j-junk").checked, ctrl1_opens_always: $("p-ctrl1-always").checked };
    applyMode();
  });
}

// the tray menu's Minimize to Tray: kept (this computer), and given back at start
// a sorted list sorted again in the background (its old order was shown meanwhile): its rows
// read again in the new order, in place (sorted_page in lib.rs)
window.__TAURI__.event.listen("list-sorted", () => {
  const list = state.list;
  if (!READER && list && list.kind !== "search" && listSort().custom && !document.body.classList.contains("calendar-mode")) catchUpList(list).catch(() => {});
});
window.__TAURI__.event.listen("tray-minimize", (e) => store.set("minimizeToTray", !!e.payload));
if (!READER) invoke("tray_set", { minimize: !!store.get("minimizeToTray", false) }).catch(() => {});

/** Offers Classic mode once when classic Eudora turns up: mail imported from a classic Eudora folder, or classic Eudora on this computer. */
async function offerClassic() {
  if (skin().classic || store.get("classicOffered", false)) return;
  let found;
  try { found = await invoke("classic_eudora_found"); } catch { return; }
  if (!found) return;
  store.set("classicOffered", true);
  const classic = await ask({
    title: "Classic Eudora found",
    text: `Eleonora found ${found}.\n\nClassic mode looks and works like the Eudora you know: its menus, shortcuts and icons. Modern mode is Eleonora updated for today.`,
    detail: "You can switch any time in the look list or Settings ▸ Appearance.",
    buttons: [
      { label: "No: use Modern Eleonora mode", value: false },
      { label: "Yes: use Classic Eudora mode", value: true, primary: true },
    ],
  });
  if (classic) setSkin("eudora-classic");
}
if (!READER) setTimeout(offerClassic, 4000);

// ---- Arranging the toolbar. Each look keeps its own order ("toolbar:<look>", synced with the
// other choices); "|" is a gap. A button a later version adds goes at the end.

/** The toolbar showing now: Classic Eudora's own, or the one every other look shares. */
function toolbarBar() {
  return skin().classic ? $("classic-actions") : document.querySelector("#toolbar .actions:not(.classic-actions)");
}

/** The order a look starts with: Eleonora's in classic Eudora's (Delete first, then Check Mail,
 *  then the writing buttons), Classic Eudora's 7.1's own, the others as they're laid out. */
function factoryToolbar() {
  if (skin().classic) return classicToolbarSet().map((b) => (b === "|" ? "|" : b[0]));
  applyToolbarOrder.html ??= [...document.querySelectorAll("#toolbar .actions:not(.classic-actions) [data-act]")].map((b) => b.dataset.act);
  if (state.skin === "eudora") {
    return ["delete", "|", "check", "|", "new", "reply", "reply-all", "forward", "send-again", "|", "transfer", "label-menu", "flag-todo", "mark-spam", "|", "address-book", "go-calendar"];
  }
  return applyToolbarOrder.html;
}

function toolbarGap(classic) {
  const gap = el("span", classic ? "classic-gap" : "toolbar-gap");
  gap.setAttribute("aria-hidden", "true");
  return gap;
}

/** Puts the toolbar's buttons in the look's order (the user's, else the look's own). */
function applyToolbarOrder() {
  const bar = toolbarBar();
  if (!bar) return;
  const factory = factoryToolbar();
  const order = store.get(`toolbar:${state.skin}`, null) || factory;
  const buttons = new Map([...bar.querySelectorAll("[data-act]")].map((b) => [b.dataset.act, b]));
  const classic = !!skin().classic;
  const items = [];
  for (const act of order) {
    if (act === "|") items.push(toolbarGap(classic));
    else if (buttons.has(act)) { items.push(buttons.get(act)); buttons.delete(act); }
  }
  items.push(...buttons.values()); // (added since the order was saved)
  bar.replaceChildren(...items);
  requestAnimationFrame(fitToolbar);
}

function saveToolbarOrder() {
  const bar = toolbarBar();
  if (bar) store.set(`toolbar:${state.skin}`, [...bar.children].map((c) => c.dataset.act || "|"));
}

/** Arranging on / off: while on, the buttons don't act, they move. */
function arrangeToolbar(on) {
  document.body.classList.toggle("toolbar-arranging", on);
  const button = $("toolbar-arrange");
  button?.setAttribute("aria-pressed", String(on));
  if (button) button.title = on ? "Done arranging: the buttons work again (Esc)" : "Arrange the toolbar: drag the buttons where you want them";
  $("toolbar-reset").hidden = !on;
  for (const item of toolbarBar()?.children || []) {
    if (on) item.setAttribute("aria-roledescription", "movable button");
    else item.removeAttribute("aria-roledescription");
  }
  announce(on ? "Arranging the toolbar: drag a button to a new place, or press Ctrl+Left or Ctrl+Right on it. The buttons don't act until you're done; Esc or the Arrange button again ends it."
    : "Done arranging the toolbar.");
  requestAnimationFrame(fitToolbar);
}

{
  const toolbar = $("toolbar");
  const arranging = () => document.body.classList.contains("toolbar-arranging");
  const inBar = (target) => {
    const bar = toolbarBar();
    const item = target.closest?.(".tool, .classic-gap, .toolbar-gap");
    return bar && item && item.parentElement === bar ? item : null;
  };
  $("toolbar-arrange")?.addEventListener("click", () => arrangeToolbar(!arranging()));
  $("toolbar-reset")?.addEventListener("click", async () => {
    const look = $("skin").selectedOptions[0]?.textContent || "this look";
    if (!(await askYesNo("Reset the toolbar?", `Put the ${look} look's toolbar buttons back in their original order?`, "Reset", "Keep My Order"))) return;
    store.set(`toolbar:${state.skin}`, null);
    applyToolbarOrder();
    announce("The toolbar is back in its original order.");
  });
  // (while arranging, a click on a button doesn't reach it: caught on the way down)
  toolbar.addEventListener("click", (e) => {
    if (arranging() && inBar(e.target)) { e.preventDefault(); e.stopPropagation(); }
  }, true);
  // dragging: the button moves into the nearest place between the others as the pointer goes
  let drag = null;
  toolbar.addEventListener("pointerdown", (e) => {
    if (!arranging() || e.button !== 0) return;
    const item = inBar(e.target);
    if (!item) return;
    e.preventDefault();
    drag = { item, x: e.clientX, moved: false };
    item.setPointerCapture(e.pointerId);
  });
  toolbar.addEventListener("pointermove", (e) => {
    if (!drag) return;
    if (!drag.moved && Math.abs(e.clientX - drag.x) < 4) return;
    drag.moved = true;
    drag.item.classList.add("toolbar-dragging");
    const bar = drag.item.parentElement;
    const others = [...bar.children].filter((c) => c !== drag.item);
    const before = others.find((c) => { const r = c.getBoundingClientRect(); return e.clientX < r.left + r.width / 2; }) || null;
    if (drag.item.nextElementSibling !== before) bar.insertBefore(drag.item, before);
  });
  const drop = () => {
    if (!drag) return;
    drag.item.classList.remove("toolbar-dragging");
    if (drag.moved) saveToolbarOrder();
    drag = null;
  };
  toolbar.addEventListener("pointerup", drop);
  toolbar.addEventListener("pointercancel", drop);
  // the keyboard: Ctrl+Left / Ctrl+Right moves the focused button a place; Esc ends arranging
  toolbar.addEventListener("keydown", (e) => {
    if (!arranging()) return;
    if (e.key === "Escape") { e.preventDefault(); arrangeToolbar(false); $("toolbar-arrange")?.focus(); return; }
    const item = inBar(e.target);
    if (!item) return;
    // (Enter or Space on a button does nothing while arranging, as a click doesn't)
    if (e.key === "Enter" || e.key === " ") { e.preventDefault(); return; }
    if (!e.ctrlKey || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
    e.preventDefault();
    const bar = item.parentElement;
    if (e.key === "ArrowLeft" && item.previousElementSibling) bar.insertBefore(item, item.previousElementSibling);
    else if (e.key === "ArrowRight" && item.nextElementSibling) bar.insertBefore(item.nextElementSibling, item);
    item.focus();
    saveToolbarOrder();
    const buttons = [...bar.querySelectorAll("[data-act]")];
    announce(`${item.title.split(/[(:]/)[0].trim()}: place ${buttons.indexOf(item) + 1} of ${buttons.length}`);
  });
}

/** The toolbar's button labels fold away (the icons stay, with their tooltips) when the buttons
 *  don't fit, so nothing at its end, such as the look menu, is ever cut off. */
function fitToolbar() {
  const bar = $("toolbar");
  if (!bar) return;
  document.body.classList.remove("toolbar-tight");
  // (the command buttons scroll inside their own row: too wide = that row overflows)
  const over = (e) => e && e.offsetParent !== null && e.scrollWidth > e.clientWidth + 1;
  if (over(bar) || [...bar.querySelectorAll(":scope > .actions")].some(over)) document.body.classList.add("toolbar-tight");
}
{
  new ResizeObserver(() => requestAnimationFrame(fitToolbar)).observe($("toolbar"));
  window.addEventListener("load", fitToolbar);
  // the mouse wheel scrolls a command row that doesn't fit sideways
  for (const row of document.querySelectorAll("#toolbar > .actions")) {
    row.addEventListener("wheel", (e) => {
      if (row.scrollWidth <= row.clientWidth + 1 || Math.abs(e.deltaX) > Math.abs(e.deltaY)) return;
      row.scrollLeft += e.deltaY;
      e.preventDefault();
    }, { passive: false });
  }
}

// Closing the main window asks first. Message windows close at once; File ▸ Exit (Ctrl+Q) quits
// without asking.
if (!READER) {
  const mainWindow = window.__TAURI__.webviewWindow.getCurrentWebviewWindow();
  const events = window.__TAURI__.event;
  /** Messages being written with changes not saved as drafts: those inside this window, and with `everywhere`, those in windows of their own
   *  (they answer "drafts-check" within a moment). */
  const unsavedDrafts = async (everywhere) => {
    const inside = [...composers.values()].filter((c) => { try { return !!c.frame.contentWindow?.composeDirty?.(); } catch { return false; } });
    const own = new Set();
    if (everywhere) {
      const stop = await events.listen("drafts-dirty", (e) => { if (e.payload?.dirty) own.add(e.payload.label); });
      await events.emit("drafts-check").catch(() => {});
      await new Promise((r) => setTimeout(r, 600));
      stop();
    }
    return { inside, own: [...own] };
  };
  /** Saves them as drafts (each window of its own says when it's done; 10 s at most). */
  const saveDrafts = async ({ inside, own }) => {
    for (const c of inside) { try { await c.frame.contentWindow?.composeAction?.("save"); } catch { /* (said there) */ } }
    if (!own.length) return;
    const left = new Set(own);
    let done;
    const all = new Promise((r) => { done = r; });
    const stop = await events.listen("drafts-saved", (e) => { left.delete(e.payload?.label); if (!left.size) done(); });
    await events.emit("drafts-save").catch(() => {});
    await Promise.race([all, new Promise((r) => setTimeout(r, 10000))]);
    stop();
  };
  /** Asks about unsaved messages; false = keep Eleonora open. */
  const draftsAllowClosing = async (everywhere) => {
    const found = await unsavedDrafts(everywhere);
    const n = found.inside.length + found.own.length;
    if (!n) return null;
    const answer = await ask({
      title: n === 1 ? "A message you're writing isn't saved" : `${n} messages you're writing aren't saved`,
      text: n === 1 ? "It has changes that aren't saved as a draft. Save it before Eleonora closes?" : "They have changes that aren't saved as drafts. Save them before Eleonora closes?",
      buttons: [{ label: "Keep Eleonora Open", value: null }, { label: "Close Without Saving", value: "lose" }, { label: n === 1 ? "Save Draft and Close" : "Save Drafts and Close", value: "save", primary: true }],
    });
    if (answer === null) return false;
    if (answer === "save") { status("Saving drafts…"); await saveDrafts(found); }
    return true;
  };
  /** Saves every message being written, without asking, and notes them to open again at the
   *  next start: Eleonora is about to close for an upgrade. */
  window.keepDraftsForRestart = async () => {
    const ids = [];
    for (const c of composers.values()) {
      try { const id = await c.frame.contentWindow?.composeKeep?.(); if (id != null) ids.push(id); } catch { /* (said there) */ }
    }
    let own = [];
    try { own = (await window.__TAURI__.webviewWindow.getAllWebviewWindows()).filter((w) => w.label.startsWith("compose-")).map((w) => w.label); } catch { /* (none) */ }
    if (own.length) {
      const left = new Set(own);
      let done;
      const all = new Promise((r) => { done = r; });
      const stop = await events.listen("drafts-kept", (e) => {
        if (e.payload?.id != null) ids.push(e.payload.id);
        left.delete(e.payload?.label);
        if (!left.size) done();
      });
      await events.emit("drafts-keep").catch(() => {});
      await Promise.race([all, new Promise((r) => setTimeout(r, 10000))]);
      stop();
    }
    await invoke("drafts_reopen_set", { ids: [...new Set(ids)] }).catch((err) => console.warn("keeping drafts", err));
    return ids.length;
  };
  events.listen("keep-drafts-now", async () => {
    const n = await window.keepDraftsForRestart();
    if (n) status(`Eleonora is closing for an upgrade: ${n === 1 ? "the message you're writing is" : `the ${n} messages you're writing are`} saved as drafts and open again when it starts.`);
  });
  // drafts open when Eleonora last closed for an upgrade: open again where they were
  setTimeout(async () => {
    let ids = [];
    try { ids = await invoke("drafts_reopen_take"); } catch { return; }
    for (const id of ids) { try { await openComposer("draft", id); } catch (err) { showError("Opening a draft again", err); } }
    if (ids.length) status(`${ids.length === 1 ? "The message you were writing is" : `The ${ids.length} messages you were writing are`} open again, as Eleonora closed for an upgrade.`);
  }, 1500);
  let closing = false;
  mainWindow.onCloseRequested(async (e) => {
    e.preventDefault();
    if (closing) return;
    closing = true;
    // (messages being written inside this window close with it; ones in windows of their own stay)
    const drafts = await draftsAllowClosing(false);
    if (drafts === false) { closing = false; return; }
    const answer = drafts ? "close" : await ask({
      title: "Close Eleonora?",
      text: "This closes Eleonora itself. To close a message, use the × on the message (or Ctrl+W).",
      buttons: [{ label: "Close Eleonora", value: "close" }, { label: "Keep it open", value: null, primary: true }],
    });
    closing = false;
    if (answer === "close") await mainWindow.destroy();
  });
  // File ▸ Exit (Ctrl+Q): every window goes, so every message being written is asked about first
  events.listen("quit-asked", () => askToQuit());
}

// files dropped on the main window outside a message being written: ignored (without this the
// page would open the file in place of Eleonora; message windows attach them: compose.js)
document.addEventListener("dragover", (e) => { if ([...(e.dataTransfer?.types || [])].includes("Files")) { e.preventDefault(); e.dataTransfer.dropEffect = "none"; } });
document.addEventListener("drop", (e) => { if (e.dataTransfer?.files?.length) e.preventDefault(); });

// Settings ▸ Writing ▸ Replies and quoting (setting reply-quoting: "modern" or "classic")
for (const r of document.querySelectorAll('input[name="p-quoting"]')) {
  r.addEventListener("change", () => {
    if (!r.checked) return;
    invoke("set_setting", { key: "reply-quoting", value: r.value })
      .then(() => status(r.value === "classic" ? "Replies now quote classic Eudora's way: “>” lines, written below." : "Replies now quote the original below, written above it."))
      .catch((err) => showError("Saving how replies quote", err));
  });
}

// a "More…" link to the manual (data-help = the page's id)
document.addEventListener("click", (e) => {
  const link = e.target.closest?.("[data-help]");
  if (!link) return;
  e.preventDefault();
  invoke("open_help", { topic: link.dataset.help }).catch((err) => showError("Opening the manual", err));
});

// Settings ▸ Data Files ▸ Keep original messages exactly (setting keep-exchange-exports; this
// computer only): off = maintenance removes Microsoft's copies of Online Archive items
$("p-keep-originals").addEventListener("change", async (e) => {
  const box = e.target;
  if (!box.checked) {
    const sure = await askYesNo(
      "Stop keeping original copies?",
      "Eleonora will remove Microsoft's own copy of each Online Archive item from this computer, at the next maintenance (it starts now) and for new archive mail. Your messages, their attachments, and the archive on Microsoft's server stay as they are, and other computers keep their copies. Backups made from now on won't have them.",
      "Remove them",
      "Keep them",
    );
    if (!sure) { box.checked = true; return; }
  }
  try {
    await invoke("set_setting", { key: "keep-exchange-exports", value: box.checked ? "on" : "off" });
    if (!box.checked) {
      await invoke("maintenance_now");
      status("Removing the original copies: maintenance starts within seconds; the status bar shows each step.");
    } else {
      status("Original copies are kept again for new Online Archive mail.");
    }
  } catch (err) { box.checked = !box.checked; showError("Saving Keep original messages", err); }
});

// Settings ▸ Data Files ▸ Compress messages (setting compress-messages; this computer only).
// Applies to mail stored from the download's next pass on; mail already stored stays as it is.
$("p-compress").addEventListener("change", async (e) => {
  const box = e.target;
  try {
    await invoke("set_setting", { key: "compress-messages", value: box.checked ? "on" : "off" });
    status(box.checked
      ? "New messages will be compressed again."
      : "New messages will be stored uncompressed from now on.");
  } catch (err) { box.checked = !box.checked; showError("Saving Compress messages", err); return; }
  // and the mail already stored?
  const again = await ask({
    title: box.checked ? "Compress the stored messages too?" : "Rewrite the stored messages uncompressed too?",
    text: box.checked
      ? "New mail is compressed from now on. The messages already stored can be compressed again as well, to take about half the room."
      : "New mail is stored uncompressed from now on. The messages already stored can be rewritten uncompressed as well; they then take about as much room again.",
    buttons: [{ label: "Only New Mail", value: false }, { label: "Rewrite Them Too…", value: true, primary: true }],
  });
  if (again) openRecompress();
});

// Settings ▸ Data Files ▸ Rewrite Stored Messages…: the mail already stored rewritten compressed
// or uncompressed, as Compress messages says (recompress.rs; a job like Optimize, with Stop)
async function openRecompress() {
  const box = $("recompress-box");
  $("rc-progress").hidden = true;
  $("rc-go").disabled = true;
  $("rc-what").textContent = "Measuring the message files (a minute on a big library)…";
  box.showModal();
  const running = await invoke("job_state").catch(() => null);
  if (running?.running && running.kind === "recompress") { followJob("rc"); return; }
  let p;
  try { p = await invoke("recompress_plan"); } catch (err) { $("rc-what").textContent = `Couldn't measure them: ${err}`; return; }
  const gb = (b) => `${(b / 1e9).toLocaleString(undefined, { maximumFractionDigits: 1 })} GB`;
  const way = p.compress ? "compressed" : "uncompressed";
  if (!p.records) {
    $("rc-what").textContent = `Every stored message is already ${way}, as Compress messages says. Nothing to do.`;
    return;
  }
  const free = p.free == null ? "" : ` The disk has ${gb(p.free)} free.`;
  $("rc-what").textContent = `${number.format(p.records)} stored messages aren't ${way} yet, in ${number.format(p.packs)} message files that take ${gb(p.bytes_now)}. Rewritten ${way}, those files will take about ${gb(p.bytes_after)}.${free}`
    + (p.fits ? "" : ` That isn't enough room (2 GB is kept free): free some space first, or rewrite only part now (it stops before a file that wouldn't fit, and Rewrite Them carries on later).`);
  $("rc-go").disabled = false;
}
$("p-recompress").addEventListener("click", () => openRecompress());
$("rc-cancel").addEventListener("click", () => $("recompress-box").close());
$("rc-stop").addEventListener("click", () => invoke("job_cancel"));
$("rc-go").addEventListener("click", async () => {
  try {
    await invoke("recompress_messages");
    followJob("rc");
  } catch (err) { showError("Rewriting the stored messages", err); }
});

// Settings ▸ Data Files ▸ Move the Library…: checked first (room, an empty folder, no sync
// folder), then the same drive is renamed as Eleonora starts again, another drive copied and
// checked here first; once the job says so, Eleonora starts again on it.
let libMoveReady = "";
async function openLibraryMove(dest) {
  const box = $("libmove-box");
  $("lm-progress").hidden = true;
  $("lm-go").disabled = true;
  $("lm-what").textContent = "";
  libMoveReady = "";
  if (dest) $("lm-dest").value = dest;
  box.showModal();
  const running = await invoke("job_state").catch(() => null);
  if (running?.running && running.kind === "move") { followLibraryMove(); return; }
  if ($("lm-dest").value.trim()) checkLibraryMove();
}
async function checkLibraryMove() {
  const dest = $("lm-dest").value.trim();
  $("lm-go").disabled = true;
  libMoveReady = "";
  if (!dest) { $("lm-what").textContent = "Choose a folder: a new one, or an empty one."; return; }
  const done = working($("lm-what"), "Looking at the folder and measuring the library…");
  let c;
  try { c = await invoke("library_move_check", { dest }); } catch (err) { done(); $("lm-what").textContent = String(err); return; }
  done();
  const free = c.free == null ? "" : ` ${gbText(c.free)} free there.`;
  $("lm-what").textContent = `The library has ${number.format(c.files)} files (${gbText(c.bytes)}).${free} `
    + (c.same_drive
      ? `${c.to} is on the same drive, so nothing is copied: Eleonora starts again and moves the folder as it starts (a few seconds).`
      : `${c.to} is on another drive, so the library is copied there first (downloading paused; on a big library this takes a while), then checked. Eleonora then starts again there and deletes the old folder.`);
  libMoveReady = dest;
  $("lm-go").disabled = false;
}
function followLibraryMove() {
  followJob("lm", async (j) => {
    if (j.failed) return;
    $("lm-line").textContent = `${j.result}

Starting Eleonora again…`;
    setTimeout(() => invoke("restart_eleonora").catch((err) => showError("Starting Eleonora again", err)), 2500);
  });
}
$("p-libdir-move").addEventListener("click", () => openLibraryMove());
$("lm-browse").addEventListener("click", async () => {
  let chosen;
  try { chosen = await invoke("pick_paths", { what: "folder", title: "Move the library into this folder (new or empty)", kind: null }); } catch (err) { showError("Choosing a folder", err); return; }
  if (chosen?.length) { $("lm-dest").value = chosen[0]; checkLibraryMove(); }
});
$("lm-check").addEventListener("click", () => checkLibraryMove());
$("lm-dest").addEventListener("input", () => { $("lm-go").disabled = true; libMoveReady = ""; });
$("lm-cancel").addEventListener("click", () => $("libmove-box").close());
$("lm-stop").addEventListener("click", () => invoke("job_cancel"));
$("lm-go").addEventListener("click", async () => {
  const dest = libMoveReady;
  if (!dest) return;
  const sure = await askYesNo("Move the library?", `Eleonora's library moves to ${dest}, and Eleonora starts again there. Your library stays where it is until the move is done and checked.`, "Move It");
  if (!sure) return;
  try {
    await invoke("library_move_start", { dest });
    followLibraryMove();
  } catch (err) { showError("Moving the library", err); }
});
// (a program moving the library through the API: the window asks, as for anything this large)
window.__TAURI__.event.listen("library-move", (e) => openLibraryMove(e.payload)).catch(() => {});

// Settings ▸ Data Files ▸ Mail kept on this computer: the download period (download-period),
// chosen with a slider or typed; nothing changes until Keep Only This Period… is confirmed. Older
// mail then leaves this computer only once its server confirms it still has it (trim.rs,
// keep_check.rs); a longer period brings older mail back from the servers.
const keepState = { current: null, chosen: false, token: 0, timer: 0 };

/** Says what a slow step is doing, with the seconds so far, until `done` is called. */
function working(el, text) {
  const started = Date.now();
  const show = () => {
    const s = Math.round((Date.now() - started) / 1000);
    el.textContent = s >= 2 ? `${text} (${s} s)` : text;
  };
  show();
  const tick = setInterval(show, 1000);
  return () => clearInterval(tick);
}

function bigSize(bytes) {
  return bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1)} GB` : `${Math.max(1, Math.round(bytes / 1e6))} MB`;
}

function keepPeriodText(days) {
  if (days == null) return "everything";
  const step = KEEP_STEPS.find(([d]) => d === days);
  if (step) return `the last ${step[1]}`;
  if (days % 365 === 0) return `the last ${days / 365} years`;
  if (days % 7 === 0 && days < 365) return `the last ${days / 7} weeks`;
  return `the last ${number.format(days)} days`;
}

/** The period the slider and the boxes say (days; null = everything). */
function keepDays() {
  const n = Number($("p-keep-n").value);
  if (Number($("p-keep-range").value) === KEEP_STEPS.length - 1 && !(n > 0)) return null;
  if (!(n > 0)) return null;
  return Math.max(1, Math.round(n * Number($("p-keep-unit").value)));
}

/** Puts a period into the slider and the boxes. */
function setKeepControls(days) {
  const at = days == null ? KEEP_STEPS.length - 1 : KEEP_STEPS.reduce((best, [d], i) => (d != null && Math.abs(d - days) < Math.abs((KEEP_STEPS[best][0] ?? 1e9) - days) ? i : best), 0);
  $("p-keep-range").value = String(at);
  if (days == null) {
    $("p-keep-n").value = "";
  } else if (days % 365 === 0 || [365, 730, 1096, 1826, 3652, 7305].includes(days)) {
    $("p-keep-n").value = String(Math.round(days / 365.25)); $("p-keep-unit").value = "365.25";
  } else if ([30, 61, 91, 183].includes(days)) {
    $("p-keep-n").value = String(Math.round(days / 30.4375)); $("p-keep-unit").value = "30.4375";
  } else {
    $("p-keep-n").value = String(days); $("p-keep-unit").value = "1";
  }
  $("p-keep-label").textContent = days == null ? "Everything" : keepPeriodText(days).replace(/^the last /, "");
}

async function showKeep() {
  keepState.counts = null; // (counted afresh each time the page opens)
  const done = working($("p-keep-now"), "Calculating the space your mail takes on this computer…");
  try {
    const p = await invoke("download_period_get").finally(done);
    keepState.current = p.mb ? null : p.days ?? null;
    keepState.chosen = !!p.chosen;
    $("p-keep-now").innerHTML = p.mb
      ? `Now: this computer keeps up to <b>${bigSize(p.mb * 1e6)}</b> of mail (set on a phone).`
      : `Now: this computer keeps <b>${escapeHtml(keepPeriodText(keepState.current))}</b>. The library takes ${bigSize((p.used_mb || 0) * 1e6)}.`;
    setKeepControls(keepState.current);
    previewKeep();
  } catch (err) {
    $("p-keep-now").textContent = `The period kept here couldn't be read (${err}).`;
  }
}

/** What keeping the last `days` would mean, from the counts by day (trim.rs KeepCounts::preview). */
function keepFromCounts(days) {
  const c = keepState.counts;
  const edge = Date.now() / 1000 - days * 86400 - 86400;
  const p = { days, before: edge, older: 0, older_bytes: 0, removable: 0, removable_bytes: 0, flagged_or_waiting: 0, only_here: 0 };
  for (const [day, kinds] of c.days) {
    if ((day + 1) * 86400 > edge) continue;
    for (const [n, bytes] of kinds) { p.older += n; p.older_bytes += bytes; }
    p.removable += kinds[0][0]; p.removable_bytes += kinds[0][1];
    p.flagged_or_waiting += kinds[1][0];
    p.only_here += kinds[2][0];
  }
  return p;
}

function previewKeep() {
  clearTimeout(keepState.timer);
  const days = keepDays();
  const token = ++keepState.token;
  if (days == null) {
    $("p-keep-preview").textContent = "All your mail stays on this computer, and Eleonora downloads all of it.";
    return;
  }
  if (!keepState.counts) {
    if (!keepState.counting) {
      const done = working($("p-keep-preview"), "Counting your mail by date and measuring the space it takes, to show what each period would remove…");
      keepState.counting = invoke("keep_counts").then((c) => { done(); keepState.counts = c; keepState.counting = null; previewKeep(); })
        .catch((err) => { done(); keepState.counting = null; $("p-keep-preview").textContent = `Your mail couldn't be counted (${err}).`; });
    }
    return;
  }
  keepState.timer = setTimeout(() => {
    try {
      const k = keepFromCounts(days);
      if (token !== keepState.token) return;
      keepState.preview = k;
      const since = dateText(k.before * 1000, { year: "numeric", month: "long", day: "numeric" });
      if (!k.older) {
        $("p-keep-preview").textContent = `Nothing here is older than ${since}: nothing would be removed.`;
        return;
      }
      const kept = [];
      if (k.only_here) kept.push(`<b>${number.format(k.only_here)}</b> exist only on this computer (POP3, imported files, classic Eudora) and always stay`);
      if (k.flagged_or_waiting) kept.push(`${number.format(k.flagged_or_waiting)} are flagged or have a change waiting for their server and stay`);
      $("p-keep-preview").innerHTML =
        `Mail older than <b>${escapeHtml(since)}</b>: ${number.format(k.older)} messages (${bigSize(k.older_bytes)}). ` +
        `<b>${number.format(k.removable)}</b> of them (${bigSize(k.removable_bytes)}) would leave this computer, each only after its server confirms it still has it.` +
        (kept.length ? ` ${kept.join("; ")}.` : "");
    } catch (err) {
      if (token === keepState.token) $("p-keep-preview").textContent = `What it would remove couldn't be worked out (${err}).`;
    }
  }, 30);
}

$("p-keep-range").addEventListener("input", () => {
  setKeepControls(KEEP_STEPS[Number($("p-keep-range").value)][0]);
  previewKeep();
});
for (const id of ["p-keep-n", "p-keep-unit"]) {
  $(id).addEventListener("input", () => {
    const days = keepDays();
    const at = days == null ? KEEP_STEPS.length - 1 : KEEP_STEPS.reduce((best, [d], i) => (d != null && Math.abs(d - days) < Math.abs((KEEP_STEPS[best][0] ?? 1e9) - days) ? i : best), 0);
    $("p-keep-range").value = String(at);
    $("p-keep-label").textContent = days == null ? "Everything" : keepPeriodText(days).replace(/^the last /, "");
    previewKeep();
  });
}

async function setKeep(days, said) {
  try {
    await invoke("download_period_set", { days, mb: null });
    status(said);
    showKeep();
  } catch (err) { showError("Saving the mail kept on this computer", err); }
}

$("p-keep-all").addEventListener("click", () => {
  setKeepControls(null);
  setKeep(null, "This computer keeps all your mail again: older mail comes back from the servers over the next checks.");
});

$("p-keep-apply").addEventListener("click", async () => {
  const days = keepDays();
  if (days == null) { $("p-keep-all").click(); return; }
  const now = keepState.current;
  // keeping more than now removes nothing: older mail just comes back from the servers
  if (now != null && days >= now) {
    setKeep(days, `This computer now keeps ${keepPeriodText(days)}: the older mail within it comes back from the servers over the next checks.`);
    return;
  }
  let k;
  const button = $("p-keep-apply");
  button.disabled = true;
  const done = working(button, "Checking what would be removed…");
  try { k = { days, ...(await invoke("keep_preview", { days })) }; } catch (err) { showError("Working out what would be removed", err); return; }
  finally { done(); button.disabled = false; button.textContent = "Keep Only This Period…"; }
  const since = dateText(k.before * 1000, { year: "numeric", month: "long", day: "numeric" });
  const sure = await askYesNo(
    `Keep only ${keepPeriodText(days)} on this computer?`,
    `Up to ${number.format(k.removable)} messages older than ${since} (${bigSize(k.removable_bytes)}) will be removed from THIS COMPUTER ONLY. ` +
      "They stay on your mail servers (Microsoft 365, Gmail, IMAP): Eleonora asks each message's server first, and keeps any message its server can't confirm it still has. " +
      `${number.format(k.only_here)} messages that exist only on this computer (POP3 mail, imported files, classic Eudora mailboxes) are never removed. ` +
      "From now on, mail older than the period is removed as it ages, with the same check, and Eleonora downloads only that period. Choose a longer period at any time to bring older mail back.",
    "Remove Older Mail From This Computer",
    "Cancel",
  );
  if (!sure) return;
  // a great deal at once: typed, so it's never a slip of the mouse
  if (k.removable > 10000) {
    const typed = await askText(
      "Type REMOVE to go ahead",
      `${number.format(k.removable)} messages will leave this computer (they stay on their servers). Type REMOVE:`,
      "",
      "Go Ahead",
    );
    if ((typed || "").trim().toUpperCase() !== "REMOVE") { status("Nothing was removed."); return; }
  }
  setKeep(days, `This computer now keeps ${keepPeriodText(days)}. Older mail leaves it within minutes, once each message's server confirms it still has it; the status bar shows each step.`);
});

// Settings ▸ Accounts ▸ Checking for mail: how often Gmail is checked while nobody uses Eleonora here
// (graph_sync::gmail_resting; this computer only)
$("p-gmail-idle").addEventListener("change", async (e) => {
  try {
    await invoke("set_setting", { key: "gmail-idle-minutes", value: e.target.value });
    status(e.target.value === "0" ? "Gmail is checked as usual, whether or not Eleonora is being used here." : `While nobody uses Eleonora here, Gmail is checked every ${e.target.selectedOptions[0].textContent}.`);
  } catch (err) { showError("Saving how often Gmail is checked", err); }
});

// ---- the new-mail sound (classic Eudora: Options ▸ Getting Attention ▸ "Play a sound", on by
// default). Kept per computer.

/** The sound each look plays: Eleonora's own in the Eleonora looks; the system's new-mail sound where
 *  the program it copies plays the system's (Outlook, Thunderbird); sounds of Eleonora's own making
 *  for the web-mail looks (scripts/make_sounds.py). */
const LOOK_SOUNDS = { "mac-mail": "system", "eudora-classic": "eudora", pandora: "system", eudora: "eudora", thunderbird: "system", "lookout-classic": "system", "lookout-new": "system", gmail: "chime", yahoo: "marimba" };
const soundPlayer = { audio: null, url: null, last: 0 };

async function playNewMailSound(force = false) {
  let choice = store.get("newMailSound", "look");
  if (choice === "look") choice = LOOK_SOUNDS[state.skin] || "eudora";
  if (choice === "none") return;
  // (several checks in a row: one sound)
  if (!force && Date.now() - soundPlayer.last < 20_000) return;
  soundPlayer.last = Date.now();
  try {
    if (choice === "system") {
      if (await invoke("play_system_sound")) return;
      choice = "ding"; // (none to ask for here: a bell of Eleonora's own)
    }
    let src = `sounds/${choice}.wav`;
    if (choice === "file") {
      const path = store.get("newMailSoundFile", "");
      if (!path) return;
      const bytes = await invoke("sound_file", { path });
      if (soundPlayer.url) URL.revokeObjectURL(soundPlayer.url);
      soundPlayer.url = URL.createObjectURL(new Blob([new Uint8Array(bytes)]));
      src = soundPlayer.url;
    }
    soundPlayer.audio?.pause();
    soundPlayer.audio = new Audio(src);
    await soundPlayer.audio.play();
  } catch (err) {
    if (force) showError("Playing the sound", err);
  }
}
window.playNewMailSound = playNewMailSound;

function showSoundChoice() {
  $("p-sound").value = store.get("newMailSound", "look");
  const file = store.get("newMailSoundFile", "");
  $("p-sound-file").textContent = $("p-sound").value === "file" && file ? file : "";
}
$("p-sound").addEventListener("change", async () => {
  let choice = $("p-sound").value;
  if (choice === "file") {
    let chosen;
    try { chosen = await invoke("pick_paths", { what: "file", title: "A sound for new mail", kind: "sound" }); } catch (err) { showError("Choosing a sound", err); }
    if (chosen?.length) store.set("newMailSoundFile", chosen[0]);
    else if (!store.get("newMailSoundFile", "")) choice = store.get("newMailSound", "look");
  }
  store.set("newMailSound", choice);
  showSoundChoice();
  if (choice !== "none") playNewMailSound(true);
});
$("p-sound-try").addEventListener("click", () => playNewMailSound(true));
showSoundChoice();

// ---- speech. "library" = Eleonora's speech library (core speech.rs, the same on every computer);
// "system" = the window's own speech (speechSynthesis), over the system's voices. Kept per computer.

const speech = {
  engine: () => store.get("speechEngine", "library"),
  voice: (engine) => store.get(`speechVoice:${engine}`, ""),
  speed: () => Number(store.get("speechSpeed", 1)) || 1,
  reading: false,
};

/** The system's own voices (they arrive a moment after the page opens on some systems). */
function systemVoices() {
  const s = window.speechSynthesis;
  if (!s) return Promise.resolve([]);
  const now = s.getVoices();
  if (now.length) return Promise.resolve(now);
  return new Promise((resolve) => {
    const done = () => resolve(s.getVoices());
    s.addEventListener("voiceschanged", done, { once: true });
    setTimeout(done, 1500);
  });
}

/** The natural voices (Kokoro, the eudora-voice program downloaded on request): their speech
 *  comes a sentence at a time as "voice" events and is played in order. */
const natural = { id: 0, queue: [], playing: null, done: false, url: null, parts: 0, played: 0 };

/** A natural voice that made no sound says why, once per speech. */
function naturalProblem(text) {
  status(`The natural voice: ${text}`);
  invoke("voice_note", { text }).catch(() => {});
}

function naturalNext() {
  if (natural.playing) return;
  const wav = natural.queue.shift();
  if (!wav) {
    if (natural.done) speech.reading = false;
    return;
  }
  const bytes = Uint8Array.from(atob(wav), (c) => c.charCodeAt(0));
  if (natural.url) URL.revokeObjectURL(natural.url);
  natural.url = URL.createObjectURL(new Blob([bytes], { type: "audio/wav" }));
  const audio = new Audio(natural.url);
  natural.playing = audio;
  const next = () => { if (natural.playing === audio) { natural.playing = null; naturalNext(); } };
  audio.addEventListener("ended", () => { natural.played++; next(); });
  audio.addEventListener("error", () => { naturalProblem(`its sound couldn't be played (${audio.error?.code ?? "?"}: ${audio.error?.message || "no reason given"}).`); next(); });
  audio.play().catch((err) => { naturalProblem(`the window wasn't allowed to play its sound (${err?.name}: ${err?.message}).`); next(); });
}

window.__TAURI__.event.listen("voice", (e) => {
  const v = e.payload || {};
  if (v.id !== natural.id) return; // (speech stopped or replaced)
  // (Windows: Eleonora plays the sound itself and says so piece by piece; elsewhere the window plays it)
  if (v.native && v.part !== undefined) natural.parts++;
  if (v.played !== undefined) natural.played++;
  if (v.wav) { natural.parts++; natural.queue.push(v.wav); naturalNext(); }
  if (v.error) showError("The natural voice", v.error);
  if (v.done) {
    natural.done = true;
    if (!natural.parts && !v.error) naturalProblem("it made no sound for that text.");
    if (!natural.playing && !natural.queue.length) speech.reading = false;
  }
});

function stopNatural() {
  natural.id = 0;
  natural.queue = [];
  natural.done = true;
  natural.playing?.pause();
  natural.playing = null;
  invoke("voice_stop").catch(() => {});
}

/** Says `text` with the speech chosen; `interrupt` stops what's being said first. */
async function speak(text, interrupt = true) {
  text = String(text || "").trim();
  if (!text) return;
  let engine = speech.engine();
  if (engine === "natural") {
    if (interrupt) stopNatural();
    natural.id = Date.now();
    natural.done = false;
    natural.parts = natural.played = 0;
    // (nothing heard back in 20 seconds: say so; the model loads in about a second)
    const asked = natural.id;
    setTimeout(() => { if (natural.id === asked && !natural.parts && !natural.done) naturalProblem("no answer from its program in 20 seconds (the log is voice.log in Eleonora's voices folder)."); }, 20_000);
    speech.reading = true;
    try {
      await invoke("voice_say", { id: natural.id, text, voice: speech.voice("natural") || null, speed: speech.speed() });
      return;
    } catch (err) {
      speech.reading = false;
      status(`${err} Eleonora's speech library speaks instead.`);
      engine = "library";
    }
  }
  if (engine === "system" && window.speechSynthesis) {
    const s = window.speechSynthesis;
    if (interrupt) s.cancel();
    const u = new SpeechSynthesisUtterance(text);
    const id = speech.voice("system");
    const v = id && (await systemVoices()).find((x) => x.voiceURI === id);
    if (v) { u.voice = v; u.lang = v.lang; }
    u.rate = speech.speed();
    u.onend = () => { speech.reading = s.speaking; };
    speech.reading = true;
    s.speak(u);
    return;
  }
  if (engine === "system") status("This system's speech isn't available in Eleonora's window here: Eleonora's speech library is used.");
  try {
    await invoke("speech_say", { text, voice: speech.voice("library") || null, speed: speech.speed(), volume: null, interrupt });
    speech.reading = true;
  } catch (err) { showError("Speaking", err); }
}
window.speak = speak;

function stopSpeaking() {
  window.speechSynthesis?.cancel();
  invoke("speech_stop").catch(() => {});
  stopNatural();
  speech.reading = false;
}

/** Read Aloud: the message shown, from its sender and subject to its end (pressed again while
 *  reading, it stops). Classic Eudora only spoke rule alerts; this reads the whole message. */
function readAloud() {
  if (speech.reading) { stopSpeaking(); status("Stopped reading."); return; }
  const m = current;
  if (!m) { status("Open a message first: Read Aloud reads the message shown."); return; }
  let body = m.text || "";
  if (!body.trim() && m.html) body = new DOMParser().parseFromString(m.html, "text/html").body?.innerText || "";
  const when = m.date ? fullFormat.format(new Date(m.date * 1000)) : "";
  const text = [`From ${people(m.from) || "no one named"}.`, `Subject: ${m.subject || "no subject"}.`, when && `Sent ${when}.`, m.attachments?.length ? `${m.attachments.length} ${m.attachments.length === 1 ? "attachment" : "attachments"}.` : "", body].filter(Boolean).join("\n");
  status(`Reading aloud: ${m.subject || "(no subject)"} (Ctrl+Alt+Space again stops).`);
  speak(text);
}

const mb = (n) => `${number.format(Math.round(n / 1048576))} MB`;

/** Settings ▸ Accessibility and sound ▸ Read aloud and voices: the engine, its voices, the speed, Try it; the natural voices'
 *  download. */
async function showSpeechChoice(listNatural = true) {
  const engine = speech.engine();
  $("p-speech-engine").value = engine;
  $("p-speech-speed").value = String(speech.speed());
  const sel = $("p-speech-voice");
  const note = $("p-speech-note");
  const status_ = await invoke("voices_status", { askServer: false }).catch(() => ({ installed: false }));
  $("p-voices-get").hidden = status_.installed;
  $("p-voices-remove").hidden = !status_.installed;
  $("p-voices-size").textContent = status_.installed ? `Natural voices are downloaded (${mb(status_.size)}).` : "Natural voices aren't downloaded.";
  let voices = [];
  note.textContent = "";
  try {
    if (engine === "natural") {
      if (status_.installed && listNatural) {
        note.textContent = "Loading the natural voices…";
        voices = (await invoke("voice_voices")).map((v) => ({ id: v.id, name: v.name }));
      } else {
        note.textContent = "Download the natural voices first (below): until then, Eleonora's speech library speaks.";
      }
    } else if (engine === "system") {
      voices = (await systemVoices()).map((v) => ({ id: v.voiceURI, name: v.name, language: v.lang }));
    } else {
      voices = await invoke("speech_voices");
    }
  } catch (err) { note.textContent = String(err); }
  const usual = el("option", "", engine === "natural" ? "Heart (US, female)" : "The system's usual voice");
  usual.value = "";
  sel.replaceChildren(usual, ...voices.filter((v) => !(engine === "natural" && v.id === "af_heart")).map((v) => { const o = el("option", "", `${v.name}${v.language ? ` (${v.language})` : ""}`); o.value = v.id; return o; }));
  sel.value = speech.voice(engine);
  if (sel.value !== speech.voice(engine)) sel.value = "";
  if (engine === "system" && !window.speechSynthesis) note.textContent = "This system's speech isn't available here: Eleonora's speech library is used.";
  else if (voices.length) note.textContent = `${voices.length} ${voices.length === 1 ? "voice" : "voices"}.`;
}
/** The engine before Natural Voices was chosen while they weren't downloaded: the one to go back
 *  to if their download is declined, stopped, or fails. */
let speechBefore = null;
$("p-speech-engine").addEventListener("change", async () => {
  stopSpeaking();
  const chosen = $("p-speech-engine").value;
  const was = speech.engine();
  if (chosen === "natural") {
    const s = await invoke("voices_status", { askServer: false }).catch(() => ({ installed: false }));
    if (!s.installed) {
      if (!(await getNaturalVoices())) {
        // declined (or not on the server): the engine it was
        $("p-speech-engine").value = was === "natural" ? "library" : was;
        store.set("speechEngine", $("p-speech-engine").value);
        showSpeechChoice();
        return;
      }
      speechBefore = was === "natural" ? "library" : was;
    }
  }
  store.set("speechEngine", chosen);
  showSpeechChoice();
});
$("p-speech-voice").addEventListener("change", () => store.set(`speechVoice:${speech.engine()}`, $("p-speech-voice").value));
$("p-speech-speed").addEventListener("change", () => store.set("speechSpeed", Number($("p-speech-speed").value) || 1));
$("p-speech-try").addEventListener("click", () => speak("You have new mail from Eleonora. This is how messages are read aloud."));

// the natural voices' download: asked first with its size, counted in MB, stoppable. Returns
// whether it started (false: declined, or not on the server).
async function getNaturalVoices() {
  const s = await invoke("voices_status", { askServer: true }).catch((err) => ({ unavailable: String(err) }));
  if (s.unavailable) { tell("Natural voices", s.unavailable); return false; }
  if (!(await askYesNo(
    "Download the natural voices?",
    `They're ${mb(s.download)}: a speech program of Eleonora's own and the Kokoro voice model. They run on this computer only: nothing you read is sent anywhere. Eleonora itself stays as it is; Remove takes them away again.`,
    "Download",
  ))) return false;
  $("p-voices-get").hidden = true;
  $("p-voices-stop").hidden = false;
  try { await invoke("voices_download"); } catch (err) { showError("Downloading the natural voices", err); return false; }
  return true;
}
$("p-voices-get").addEventListener("click", async () => {
  if (await getNaturalVoices()) {
    speechBefore = speech.engine() === "natural" ? "library" : speech.engine();
    store.set("speechEngine", "natural");
    $("p-speech-engine").value = "natural";
    showSpeechChoice(false);
  }
});
$("p-voices-stop").addEventListener("click", () => invoke("voices_download_stop"));
window.__TAURI__.event.listen("voices-progress", (e) => {
  const p = e.payload || {};
  if (p.total) {
    const text = `${p.refresh ? "Updating" : "Downloading"} the natural voices: ${mb(p.done)} of ${mb(p.total)} (${Math.floor((p.done / p.total) * 100)}%)`;
    $("p-voices-size").textContent = text;
    status(text);
    return;
  }
  $("p-voices-stop").hidden = true;
  if (p.finished && p.refresh) {
    status("The natural voices were updated.");
  } else if (p.finished) {
    status("The natural voices are downloaded.");
    store.set("speechEngine", "natural");
    speechBefore = null;
  } else if (!p.refresh && (p.canceled || p.error) && speechBefore) {
    // the download didn't finish: back to the engine before, until the voices are here
    store.set("speechEngine", speechBefore);
    speechBefore = null;
  }
  if (p.finished) {
    // (said above)
  } else if (p.refresh && (p.canceled || p.error)) {
    // (an update in the background that didn't finish: tried again next start, said quietly)
    status(`The natural voices' update didn't finish${p.error ? `: ${p.error}` : ""}. Eleonora tries again next time it starts.`);
  } else if (p.canceled) {
    status("The natural voices' download stopped: what came in is kept, and it continues next time.");
  } else if (p.error) {
    showError("Downloading the natural voices", p.error);
  }
  showSpeechChoice();
});
$("p-voices-remove").addEventListener("click", async () => {
  if (!(await askYesNo("Remove the natural voices?", "They're deleted from this computer; you can download them again any time. Until then Eleonora's speech library speaks.", "Remove"))) return;
  stopSpeaking();
  try {
    await invoke("voices_remove");
    if (speech.engine() === "natural") store.set("speechEngine", "library");
    status("The natural voices were removed.");
  } catch (err) { showError("Removing the natural voices", err); }
  showSpeechChoice();
});
showSpeechChoice(false);
// downloaded natural voices kept up to date: a minute after Eleonora starts, quietly
if (!READER) setTimeout(() => invoke("voices_refresh").catch(() => {}), 60_000);

// Settings ▸ Appearance ▸ Message list: its hours on most days and on Mondays (the weekend's mail)
for (const id of ["p-recent-hours", "p-recent-monday"]) {
  $(id).addEventListener("change", async () => {
    const hours = Math.min(720, Math.max(1, Math.round(Number($("p-recent-hours").value) || 48)));
    const monday = Math.min(720, Math.max(1, Math.round(Number($("p-recent-monday").value) || 72)));
    $("p-recent-hours").value = String(hours);
    $("p-recent-monday").value = String(monday);
    state.recentPrefs = { hours, monday };
    try { await invoke("set_setting", { key: "recent-mail", value: JSON.stringify(state.recentPrefs) }); } catch (err) { showError("Saving Other Recent Mail's hours", err); }
    recentTotal();
    renderSidebar();
    if (state.list?.kind === "recent") openView("recent");
  });
}
