// The message window: a new message, a reply (to all), a forward or a saved draft. From is any
// of the user's addresses (their own, each shared mailbox); Send goes through that account.
"use strict";

// Inside the main window (an <iframe>: Eleonora's inner windows, Gmail's docked boxes, the new
// Outlook's reading pane, Yahoo's tab) it uses the main window's connection and is closed by
// it; on its own it's a window of its own.
const embedded = window.parent !== window;
const TAURI = window.__TAURI__ || window.parent.__TAURI__;
const invoke = TAURI.core.invoke;
const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);
const mode = params.get("mode") || "new";
const sourceId = params.get("id") ? Number(params.get("id")) : null;
// forwarding several messages at once: their ids
const sourceIds = (params.get("ids") || "").split(",").filter(Boolean).map(Number);
const frameId = params.get("frame");

const state = {
  draftId: mode === "draft" ? sourceId : null,
  inReplyTo: null,
  references: [],
  forwarded: [],   // { message, part, name, size, include }
  files: [],       // { name, mime, data (base64) }
  dirty: false,
  sending: false,
};

function el(tag, className, text) {
  const e = document.createElement(tag);
  if (className) e.className = className;
  if (text !== undefined) e.textContent = text;
  return e;
}

function icon(name) {
  const span = el("span", "icon");
  span.style.setProperty("--icon", `url("icons/${window.ICON_SET || "free"}/${name}.svg")`);
  return span;
}

function fillIcons() {
  for (const e of document.querySelectorAll("[data-icon]")) {
    e.classList.add("icon");
    e.setAttribute("aria-hidden", "true");
    e.style.setProperty("--icon", `url("icons/${window.ICON_SET || "free"}/${e.dataset.icon}.svg")`);
  }
}

function say(text, problem = false) {
  $("c-status").textContent = text;
  $("c-status").classList.toggle("problem", problem);
}

function sizeText(bytes) {
  if (bytes < 1024) return `${bytes} bytes`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

// the look chosen in the main window (same storage), and again whenever it's changed there
let skin = "eudora";
function applySkin(key) {
  try { skin = key || JSON.parse(localStorage.getItem("eudora.skin") || '"eudora"'); } catch { skin = "eudora"; }
  // (Classic Eudora is the Eleonora look in Classic mode)
  document.body.className = skin === "eudora-classic" ? "skin-eudora classic compose" : skin === "pandora" ? "skin-eudora skin-pandora classic compose" : `skin-${skin} compose`;
}
applySkin();
window.applySkin = applySkin; // (the main window calls it for the messages inside it)
window.addEventListener("storage", (e) => { if (e.key === "eudora.skin") applySkin(); });
if (!embedded) TAURI.event.listen("skin", (e) => applySkin(e.payload));
// how putting this draft in Drafts on the server went (Save Draft; `put_draft_copy`)
TAURI.event.listen("draft-copy", (e) => {
  if (e.payload?.draft !== state.draftId) return;
  say(`Draft saved at ${state.savedAt || "this time"}; ${e.payload.text}.`, !e.payload.ok);
});

/** Between recipients: Outlook-style looks use semicolons, the others commas. */
function separator() {
  return skin.startsWith("lookout") ? "; " : ", ";
}
// (also what address-paste.js joins a pasted list of addresses with)
window.addressSeparator = separator;

// ------------------------------------------------------------------ address completion

const suggest = { box: null, field: null, items: [], at: 0, timer: null, asked: "" };

function suggestBox() {
  if (!suggest.box) {
    suggest.box = el("div", "c-suggest");
    suggest.box.hidden = true;
    document.body.append(suggest.box);
    suggest.box.addEventListener("mousedown", (e) => {
      const row = e.target.closest(".c-sug");
      if (!row) return;
      e.preventDefault();
      if (e.target.closest(".c-sug-remove")) forget(Number(row.dataset.i));
      else accept(Number(row.dataset.i));
    });
  }
  return suggest.box;
}

/** What's being typed in an address field: the part after the last comma or semicolon. */
function typing(field) {
  const v = field.value;
  const cut = Math.max(v.lastIndexOf(","), v.lastIndexOf(";"));
  return v.slice(cut + 1).trim();
}

function hideSuggestions() {
  if (suggest.box) suggest.box.hidden = true;
  suggest.items = [];
  for (const id of ["c-to", "c-cc", "c-bcc"]) {
    $(id).setAttribute("aria-expanded", "false");
    $(id).removeAttribute("aria-activedescendant");
  }
}

function showSuggestions(field, items) {
  const box = suggestBox();
  suggest.field = field;
  suggest.items = items;
  suggest.at = 0;
  if (!items.length) { box.hidden = true; return; }
  // (a combobox for screen readers: the field owns the list, the suggestion with the keyboard
  // is its active one, and how many there are is said)
  box.id = "c-suggestions";
  box.setAttribute("role", "listbox");
  box.setAttribute("aria-label", "Suggested addresses");
  box.replaceChildren(...items.map((s, i) => {
    const row = el("div", `c-sug${i === 0 ? " on" : ""}`);
    row.dataset.i = i;
    row.id = `c-sug-${i}`;
    row.setAttribute("role", "option");
    row.setAttribute("aria-selected", String(i === 0));
    row.setAttribute("aria-label", s.name && s.name !== s.address ? `${s.name}, ${s.address}` : s.address);
    row.append(el("span", "c-sug-name", s.name || s.address), el("span", "c-sug-address", s.name ? s.address : ""));
    // × takes it out of the suggestions for good (a typo, an old address); Shift+Delete too
    const x = el("span", "c-sug-remove", "×");
    x.title = `Don't suggest ${s.address} again (Shift+Delete)`;
    x.setAttribute("aria-hidden", "true");
    row.append(x);
    return row;
  }));
  field.setAttribute("aria-expanded", "true");
  field.setAttribute("aria-activedescendant", "c-sug-0");
  say(`${items.length} ${items.length === 1 ? "suggestion" : "suggestions"}: ↑ ↓ to choose, Enter to take one.`);
  const r = field.getBoundingClientRect();
  box.style.left = `${r.left}px`;
  box.style.top = `${r.bottom + 2}px`;
  box.style.width = `${Math.max(r.width * 0.7, 320)}px`;
  box.hidden = false;
}

/** Takes a suggestion out for good: never suggested or added again until allowed back in
 *  Settings ▸ Writing ▸ Address completion ▸ Edit the List. */
async function forget(i) {
  const s = suggest.items[i];
  const field = suggest.field;
  if (!s || !field) return;
  try {
    await invoke("completion_ban", { address: s.address });
  } catch (err) { say(`Couldn't take it out: ${err}`); return; }
  const rest = suggest.items.filter((_, k) => k !== i);
  say(`${s.address} won't be suggested again.`);
  showSuggestions(field, rest);
}

/** Addresses typed bare get the full name known for them. */
/** One person for an address field: "Name <address>", the name in quotes when it has a comma or
 *  another character that would split it (Outlook's "Whitford, Dana"). */
function addressEntry(name, address) {
  const n = String(name || "").trim();
  if (!n || !address || n.toLowerCase() === String(address).toLowerCase()) return address || n;
  return /[,;<>"@()[\]:]/.test(n) ? `"${n.replace(/"/g, "'")}" <${address}>` : `${n} <${address}>`;
}

async function nameBare(field) {
  const entries = field.value.split(/[,;]/).map((e) => e.trim()).filter(Boolean);
  const bare = entries.filter((e) => /^[^\s<>"]+@[^\s<>"]+$/.test(e));
  if (!bare.length) return;
  let named;
  // (never holds up Send: names that don't come within 2 seconds are left as typed)
  try { named = await Promise.race([invoke("full_names", { addresses: bare }), new Promise((ok) => setTimeout(() => ok([]), 2000))]); } catch { return; }
  if (!named.length) return;
  const byAddress = new Map(named.map(([a, n]) => [a.toLowerCase(), n]));
  let changed = false;
  const parts = field.value.split(/([,;])/).map((part) => {
    const t = part.trim();
    const name = byAddress.get(t.toLowerCase());
    if (!name || t.includes("<")) return part;
    changed = true;
    const lead = part.match(/^\s*/)[0];
    return `${lead}${addressEntry(name, t)}`;
  });
  if (changed) {
    field.value = parts.join("");
    state.dirty = true;
  }
}

function accept(i) {
  const s = suggest.items[i];
  const field = suggest.field;
  if (!s || !field) return;
  const v = field.value;
  const cut = Math.max(v.lastIndexOf(","), v.lastIndexOf(";"));
  const before = cut >= 0 ? `${v.slice(0, cut + 1).trimEnd()} ` : "";
  const entry = addressEntry(s.name, s.address);
  field.value = `${before}${entry}${separator()}`;
  state.dirty = true;
  hideSuggestions();
  field.focus();
}

for (const id of ["c-to", "c-cc", "c-bcc"]) {
  const field = $(id);
  field.setAttribute("role", "combobox");
  field.setAttribute("aria-autocomplete", "list");
  field.setAttribute("aria-controls", "c-suggestions");
  field.setAttribute("aria-expanded", "false");
  field.addEventListener("input", () => {
    clearTimeout(suggest.timer);
    const typed = typing(field);
    if (typed.length < 2 || typed.includes(">")) { hideSuggestions(); return; }
    suggest.timer = setTimeout(async () => {
      suggest.asked = typed;
      try {
        const items = await invoke("complete_address", { typed });
        if (suggest.asked === typed && typing(field) === typed) showSuggestions(field, items);
        // too few from your mail and Address Book: the organization's directory too, added
        // when it answers
        if (items.length < 8 && typed.trim().length >= 3) {
          const more = await invoke("complete_directory", { typed }).catch(() => []);
          const add = more.filter((m) => !items.some((i) => i.address.toLowerCase() === m.address.toLowerCase()));
          if (add.length && suggest.asked === typed && typing(field) === typed) showSuggestions(field, [...items, ...add].slice(0, 10));
        }
      } catch { hideSuggestions(); }
    }, 120);
  });
  field.addEventListener("keydown", (e) => {
    if (suggest.box?.hidden !== false || suggest.field !== field) return;
    const rows = [...suggest.box.children];
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      suggest.at = Math.max(0, Math.min(rows.length - 1, suggest.at + (e.key === "ArrowDown" ? 1 : -1)));
      rows.forEach((r, i) => { r.classList.toggle("on", i === suggest.at); r.setAttribute("aria-selected", String(i === suggest.at)); });
      field.setAttribute("aria-activedescendant", `c-sug-${suggest.at}`);
    } else if (e.key === "Enter" || e.key === "Tab") {
      e.preventDefault();
      accept(suggest.at);
    } else if (e.key === "Escape") {
      e.stopPropagation();
      hideSuggestions();
    } else if (e.key === "Delete" && e.shiftKey) {
      e.preventDefault();
      forget(suggest.at);
    }
  });
  field.addEventListener("blur", () => { setTimeout(hideSuggestions, 150); nameBare(field); });
}

function setTitle(subject) {
  const what = { reply: "Reply", replyAll: "Reply to All", forward: "Forward", draft: "Draft" }[mode] || "New Message";
  const title = `${subject ? subject : what} – Eleonora`;
  document.title = title;
  if (embedded) window.parent.composeTitle?.(frameId, subject || what);
  else TAURI.window.getCurrentWindow().setTitle(title).catch(() => {});
}

/** Closes this message: its inner window / box / pane in the main window, or its own window. */
let closingAsked = false;
function closeWindow() {
  if (embedded) window.parent.closeCompose?.(frameId);
  else {
    // (asked already: the window goes without asking again)
    closingAsked = true;
    TAURI.window.getCurrentWindow().destroy();
  }
}

/** Whether this message has changes not saved as a draft (closing Eleonora asks about them). */
window.composeDirty = () => {
  const onlyAutosaved = state.autosaved && !state.keptByUser && mode !== "draft";
  return (state.dirty || onlyAutosaved) && !state.sending;
};

/** Keeps this message for Eleonora's next start (Eleonora closing to install an upgrade): saved as a draft here if anything isn't saved yet, without asking. Its draft's id,
 *  or null when there's nothing to keep (a message never typed in, or one being sent). */
window.composeKeep = async () => {
  if (state.sending) return null;
  for (let n = 0; state.autosaving && n < 50; n++) await new Promise((r) => setTimeout(r, 100));
  if (state.dirty) {
    state.draftId = await invoke("save_draft", { id: state.draftId, draft: draft(), ai: aiInfo() });
    state.serverCopy = null;
    state.dirty = false;
    state.autosaved = true;
  }
  return state.draftId ?? null;
};

// A message in a window of its own: the window's × asks as Close does, and closing Eleonora
// asks it what it holds and to save it.
if (!embedded) {
  const me = TAURI.window.getCurrentWindow();
  me.onCloseRequested(async (e) => {
    if (closingAsked) return;
    e.preventDefault();
    await close();
  });
  TAURI.event.listen("drafts-check", () => {
    TAURI.event.emitTo("main", "drafts-dirty", { label: me.label, dirty: window.composeDirty() }).catch(() => {});
  });
  TAURI.event.listen("drafts-save", async () => {
    if (window.composeDirty()) { try { await save(); } catch { /* (said in the window) */ } }
    state.dirty = false;
    TAURI.event.emitTo("main", "drafts-saved", { label: me.label }).catch(() => {});
  });
  TAURI.event.listen("drafts-keep", async () => {
    let id = null;
    try { id = await window.composeKeep(); } catch (err) { say(`The draft wasn't saved: ${err}`, true); }
    TAURI.event.emitTo("main", "drafts-kept", { label: me.label, id }).catch(() => {});
  });
}

/** An attachment's name that opens it with the system's program on a click or Enter. */
function openable(label, name, open) {
  label.className = "chip-open";
  label.tabIndex = 0;
  label.setAttribute("role", "button");
  label.title = tx("Open {name}", { name });
  const go = async () => {
    say(tx("Opening {name}…", { name }));
    try { await open(); say(tx("Opened {name}.", { name })); } catch (err) { say(String(err), true); }
  };
  label.addEventListener("click", go);
  label.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); go(); } });
  return label;
}

function renderFiles() {
  const box = $("c-files");
  const chips = [];
  state.forwarded.forEach((f) => {
    const chip = el("span", `chip${f.include ? "" : " off"}`);
    chip.title = f.include ? "Forwarded with the message (click × to leave it out)" : "Left out (click + to include it again)";
    const toggle = el("button", "", f.include ? "×" : "+");
    toggle.addEventListener("click", () => { f.include = !f.include; state.dirty = true; renderFiles(); });
    chip.append(icon("paperclip"), openable(el("span", "", `${f.name} (${sizeText(f.size)})`), f.name, () => invoke("attachment_open", { id: f.message, part: f.part })), toggle);
    chips.push(chip);
  });
  state.files.forEach((f, i) => {
    const chip = el("span", "chip");
    const remove = el("button", "", "×");
    remove.title = "Remove";
    remove.addEventListener("click", () => { state.files.splice(i, 1); state.dirty = true; renderFiles(); });
    chip.append(icon("paperclip"), openable(el("span", "", `${f.name} (${sizeText(Math.floor(f.data.length * 3 / 4))})`), f.name, () => invoke("compose_file_open", { name: f.name, data: f.data })), remove);
    chips.push(chip);
  });
  box.replaceChildren(...chips);
}

function draft() {
  const from = $("c-from").selectedOptions[0];
  const priority = Number($("c-priority").value);
  return {
    from: from?.value || "",
    from_name: from?.dataset.name || "",
    to: $("c-to").value,
    cc: $("c-cc").value,
    bcc: $("c-bcc").value,
    subject: $("c-subject").value,
    html: withFont(withStylesBack($("c-body").innerHTML)),
    // (the spaces a Tab put in are no-break ones on screen: plain ones in the text sent)
    // (an HTML message's plain-text copy too: plainText reads blank lines as shown, innerText doesn't)
    text: plainText($("c-body")).replace(/ /g, " "),
    plain: !!state.plain,
    in_reply_to: state.inReplyTo,
    references: state.references,
    attachments: state.files,
    forwarded: state.forwarded.filter((f) => f.include).map(({ message, part, name, size }) => ({ message, part, name, size })),
    priority: priority === 3 ? null : priority,
    sender: null,
    origin: state.origin || null,
    redirect_of: state.redirectOf || null,
    // (a draft opened from the server's Drafts: its place there, until the first save records it)
    server_copy: state.serverCopy || null,
    separately: $("c-separately").checked,
    sign: $("c-sign").checked,
    encrypt: $("c-encrypt").checked,
  };
}

/** Plain text or HTML (formatted). A plain-text message is sent as text only; the formatting
 *  buttons rest meanwhile. */
function setPlain(on) {
  state.plain = on;
  for (const b of $("c-format").querySelectorAll("[data-format]")) {
    const mine = (b.dataset.format === "plain") === on;
    b.setAttribute("aria-checked", String(mine));
    b.tabIndex = mine ? 0 : -1;
  }
  document.body.classList.toggle("plain-text", on);
  for (const b of document.querySelectorAll("#c-bar [data-cmd], #c-link, #c-highlight, #c-font, #c-size, #c-color")) b.disabled = on;
}

/** The text as sent in plain text: quoted parts (blockquotes) as "> " lines, as Eleonora quotes. */
function plainText(root) {
  // innerText needs the text laid out: a copy, off screen, as wide as the original
  const copy = root.cloneNode(true);
  copy.removeAttribute("id");
  copy.style.cssText = `position:absolute;left:-100000px;top:0;width:${root.clientWidth}px`;
  document.body.append(copy);
  try {
    linesAsShown(copy);
    for (const quote of [...copy.querySelectorAll("blockquote")].reverse()) {
      const lines = quote.innerText.replace(/\n+$/, "").split("\n").map((l) => (l.startsWith(">") ? `>${l}` : `> ${l}`));
      const block = document.createElement("div");
      block.style.whiteSpace = "pre-wrap";
      block.textContent = lines.join("\n");
      quote.replaceWith(block);
    }
    for (const img of copy.querySelectorAll("img")) img.replaceWith(img.alt ? `[${img.alt}]` : "");
    // a link keeps its address: "the words <https://…>" (the words alone when they are the address)
    for (const a of copy.querySelectorAll("a[href]")) {
      const href = a.getAttribute("href");
      const words = a.textContent.trim();
      if (/^(https?|mailto):/i.test(href) && words && words !== href && words !== href.replace(/^mailto:/i, "")) a.append(` <${href.replace(/^mailto:/i, "")}>`);
    }
    return copy.innerText.replace(/\u200b/g, "");
  } finally {
    copy.remove();
  }
}

/** Line breaks as the screen shows them, for innerText. The web view counts an empty line
 *  (`<div><br></div>`, what a blank line pasted or typed becomes) as two line breaks, and a <br>
 *  ending a line's block as one more, so every blank line between paragraphs came out as two in
 *  the plain text. An empty line's <br> becomes an invisible character (taken out after), and a
 *  <br> that only ends a block with words in it goes. */
function linesAsShown(root) {
  const BLOCKS = new Set("ADDRESS ARTICLE ASIDE BLOCKQUOTE DD DIV DL DT FIGURE FOOTER H1 H2 H3 H4 H5 H6 HEADER HR LI MAIN NAV OL P PRE SECTION TABLE TBODY TD TH TR UL".split(" "));
  const isBlock = (n) => n?.nodeType === 1 && BLOCKS.has(n.tagName);
  const blank = (n) => n?.nodeType === 3 && !n.textContent.replace(/[\s\u00a0]/g, "");
  for (const br of [...root.querySelectorAll("br")]) {
    if (!br.parentElement || br.parentElement.closest("pre")) continue;
    let next = br.nextSibling;
    while (blank(next)) next = next.nextSibling;
    if (next && !isBlock(next)) continue; // a line break between words: kept
    let before = br.previousSibling;
    while (blank(before)) before = before.previousSibling;
    // nothing before it on its line: an empty line; else it only ends the line
    if (!before || isBlock(before) || before.nodeName === "BR") br.replaceWith("\u200b");
    else br.remove();
  }
}

/** Puts text into the body as plain lines (no formatting left). */
function bodyAsText(text) {
  const body = $("c-body");
  body.replaceChildren();
  for (const line of text.split("\n")) {
    const div = document.createElement("div");
    div.textContent = line;
    if (!line) div.append(document.createElement("br"));
    body.append(div);
  }
}

/** What switching to plain text would lose: "bold, italic, or underlined text", "2 pictures"…
 *  (empty: nothing but words and line breaks, so nothing is lost). Quoted parts become "> "
 *  lines and links keep their addresses, so neither counts as lost. */
function formattingIn(root) {
  const lost = [];
  const has = (selector) => root.querySelector(selector);
  if (has("b, strong, i, em, u, s, strike, sub, sup, mark")) lost.push("bold, italic, or underlined text");
  if (has("font, [style*='color'], [style*='font'], [style*='background'], [color], [face], [size], h1, h2, h3, h4, h5, h6, big, small")) lost.push("fonts, sizes, and colors");
  if (has("ul, ol")) lost.push("bulleted and numbered lists (the items stay as lines)");
  if (has("table")) lost.push("tables (their words stay)");
  if (has("a[href]")) lost.push("clickable links (each address is kept in the text)");
  const pictures = root.querySelectorAll("img").length;
  if (pictures) lost.push(`${pictures === 1 ? "a picture" : `${pictures} pictures`} in the text (attach ${pictures === 1 ? "it" : "them"} to send ${pictures === 1 ? "it" : "them"})`);
  if (has("[style*='align'], [align], center, hr")) lost.push("alignment and lines");
  return lost;
}

/** HTML or plain text. Back to HTML loses nothing (formatting already gone doesn't
 *  come back); to plain text asks first whenever something would be lost. */
async function chooseFormat(plain) {
  if (plain === !!state.plain) return;
  if (!plain) {
    setPlain(false);
    state.dirty = true;
    say("HTML: you can format the message again.");
    return;
  }
  const lost = formattingIn($("c-body"));
  if (lost.length && !(await askYesNo("Switch to plain text", `Plain text is words only. Switching loses all of this message's formatting:\n\n• ${lost.join("\n• ")}\n\nIt doesn't come back if you switch to HTML again.`, "Switch to plain text", "Keep HTML"))) return;
  bodyAsText(plainText($("c-body")));
  setPlain(true);
  state.dirty = true;
  say("Plain text: the message goes as words only.");
}

for (const b of $("c-format").querySelectorAll("[data-format]")) b.addEventListener("click", () => chooseFormat(b.dataset.format === "plain"));
// arrow keys move between the two, as in any group of radio buttons
$("c-format").addEventListener("keydown", (e) => {
  if (!["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(e.key)) return;
  e.preventDefault();
  chooseFormat(!state.plain).then(() => $("c-format").querySelector(`[data-format="${state.plain ? "plain" : "html"}"]`)?.focus());
});

/** Enter starts a new line, not a paragraph. A paragraph
 *  (<p>) has a blank line's space around it in every mail program and two line breaks in the
 *  plain-text copy, and the browser makes each Enter inside one another paragraph: replies used
 *  to start inside one. So lines are <div>s, and the paragraphs Eleonora's own text started with
 *  (the reply's first lines, a draft saved before this) become lines. The original's own
 *  paragraphs, inside the quote, stay as they are. */
function linesNotParagraphs(body) {
  for (const p of [...body.querySelectorAll(":scope > p")]) {
    const div = document.createElement("div");
    for (const a of p.attributes) div.setAttribute(a.name, a.value);
    div.append(...p.childNodes);
    if (!div.childNodes.length) div.append(document.createElement("br"));
    p.replaceWith(div);
  }
}
try { document.execCommand("defaultParagraphSeparator", false, "div"); } catch { /* (not every engine knows it) */ }

// ---- the original's own styles, kept out of the text being written
// A reply keeps the look of the message it quotes through that message's <style> elements, scoped
// to the quote (`compose::with_own_styles`: `@scope { … }`). The web view hangs for good when a
// selection holding <style> elements is deleted in an editable page (a newsletter's reply,
// selected with Shift+Page Down and deleted: nothing answered again until the program was ended),
// so they're taken out of the text when it's loaded, applied from beside it to the same part
// (marked with STYLE_MARK, the `@scope` given that mark as its root), and put back where they
// were only in the HTML saved and sent. A quote deleted takes its styles with it.
const STYLE_MARK = "data-eleonora-style";
let liftedStyles = [];   // { key ("body" = the text's top), css (as it was) }
function liftStyles(body) {
  let holder = $("c-own-styles");
  if (!holder) {
    holder = document.createElement("div");
    holder.id = "c-own-styles";
    holder.hidden = true;
    document.body.append(holder);
  }
  holder.replaceChildren();
  liftedStyles = [];
  let n = 0;
  for (const style of [...body.querySelectorAll("style")]) {
    const root = style.parentElement;
    const css = style.textContent;
    style.remove();
    if (!root) continue;
    let key = "body";
    if (root !== body) {
      key = root.getAttribute(STYLE_MARK) || `s${++n}`;
      root.setAttribute(STYLE_MARK, key);
    }
    liftedStyles.push({ key, css });
    const applied = document.createElement("style");
    applied.textContent = key === "body" ? css : css.replace(/^\s*@scope\s*\{/, `@scope ([${STYLE_MARK}="${key}"]) {`);
    holder.append(applied);
  }
}
/** The text's HTML with its styles back where they were (for saving and sending). */
function withStylesBack(html) {
  if (!liftedStyles.length && !html.includes(STYLE_MARK)) return html;
  const t = document.createElement("template");
  t.innerHTML = html;
  const root = t.content;
  for (const { key, css } of [...liftedStyles].reverse()) {
    const style = document.createElement("style");
    style.textContent = css;
    if (key === "body") { root.prepend(style); continue; }
    const at = root.querySelector(`[${STYLE_MARK}="${key}"]`);
    if (at) at.prepend(style);
  }
  for (const e of root.querySelectorAll(`[${STYLE_MARK}]`)) e.removeAttribute(STYLE_MARK);
  return t.innerHTML;
}

function load(d) {
  for (const o of $("c-from").options) o.selected = o.value.toLowerCase() === (d.from || "").toLowerCase();
  $("c-to").value = d.to || "";
  $("c-cc").value = d.cc || "";
  $("c-bcc").value = d.bcc || "";
  if (d.bcc) $("c-bcc-row").hidden = false;
  $("c-subject").value = d.subject || "";
  $("c-body").innerHTML = withoutFont(d.html || "");
  liftStyles($("c-body"));
  linesNotParagraphs($("c-body"));
  state.inReplyTo = d.in_reply_to || null;
  state.references = d.references || [];
  state.files = d.attachments || [];
  $("c-separately").checked = !!d.separately;
  $("c-sign").checked = !!d.sign;
  $("c-encrypt").checked = !!d.encrypt;
  state.origin = d.origin || state.origin || null;
  state.redirectOf = d.redirect_of || null;
  if (state.redirectOf) say(`Redirecting: it goes as "${state.redirectOf} (by way of you)", and replies go to them.`);
  state.forwarded = (d.forwarded || []).map((f) => ({ ...f, include: true }));
  $("c-priority").value = String(d.priority || 3);
  setPlain(!!d.plain);
  renderFiles();
  setTitle(d.subject);
}

async function start() {
  fillIcons();
  try {
    // both at once
    const [, { seed, identities, newer }] = await Promise.all([
      loadSignatures(),
      invoke("compose_seed", { mode: mode === "draft" ? "new" : mode === "againNew" ? "again" : mode, id: mode === "draft" ? null : sourceId, ids: sourceIds, quoting: params.get("quoting") || null }),
    ]);
    const from = $("c-from");
    for (const i of identities) {
      // (an alias says whose: it's sent through that account)
      const kind = i.alias_of ? tx("alias of {address}", { address: i.alias_of }) : i.kind;
      const o = el("option", "", `${i.name && i.name !== i.address ? `${i.name} <${i.address}>` : i.address} · ${kind}${i.can_send ? "" : " (can't send yet)"}`);
      o.value = i.address;
      o.dataset.name = i.name && i.name !== i.address ? i.name : "";
      o.disabled = !i.can_send;
      from.append(o);
    }
    // answer from the address it was sent to, when that's one we can send from
    const usable = identities.filter((i) => i.can_send);
    const pick = usable.find((i) => seed.to_me && i.address.toLowerCase() === seed.to_me.toLowerCase()) || usable.find((i) => i.kind === "Microsoft 365") || usable[0];
    if (pick) from.value = pick.address;
    if (mode === "draft") {
      const saved = (await invoke("drafts")).find((d) => d.id === sourceId);
      if (saved) load(saved.draft);
    } else {
      // replying or forwarding marks the original Replied / Forwarded once this is sent
      const kind = { reply: "reply", replyAll: "reply", forward: "forward", redirect: "redirect" }[mode];
      state.origin = kind && sourceId ? { message: sourceId, kind } : null;
      state.bottom = !!seed.bottom;
      // Send Again with Shift or Ctrl held: the same message for other people, no one on it yet
      // replying to a message that isn't the conversation's latest: said above the text
      if (mode === "reply" || mode === "replyAll") showNewer(newer || []);
      load(mode === "againNew" ? { ...seed, to: "", cc: "", bcc: "", from: pick?.address } : { ...seed, from: pick?.address });
      state.serverCopy = seed.server_copy || null;
      // the original of a reply or forward: at most one blank line between its paragraphs
      if (["reply", "replyAll", "forward"].includes(mode)) await tidyOriginal();
      // (for stationery's fill-ins: the message answered or passed on)
      if (["reply", "replyAll", "forward", "redirect"].includes(mode)) {
        state.originalSubject = (seed.subject || "").replace(/^((re|fwd?|aw|sv|antw):\s*)+/i, "");
        state.originalSender = (seed.to || "").split(/[,;]/)[0].replace(/<[^>]*>/, "").replace(/"/g, "").trim();
      }
      // a redirect passes the message on as it is: no signature
      // (a draft being continued has its signature already)
      if (mode !== "redirect" && mode !== "continue") useSignature(signatureFor(pick?.address));
      if (mode !== "redirect" && mode !== "continue") smimeDefaults();
    }
    // a mailto: link clicked in a message: its address (and subject, when it has one)
    if (params.get("to")) $("c-to").value = params.get("to");
    if (params.get("cc")) $("c-cc").value = params.get("cc");
    if (params.get("bcc")) {
      $("c-bcc").value = params.get("bcc");
      $("c-bcc-row").hidden = false;
    }
    if (params.get("subject")) {
      $("c-subject").value = params.get("subject");
      setTitle(params.get("subject"));
    }
    // text to start with (an event forwarded from the calendar: its details), above the signature
    if (params.get("body")) {
      const block = document.createElement("div");
      for (const line of params.get("body").split("\n")) {
        const div = document.createElement("div");
        div.textContent = line;
        if (!line) div.append(document.createElement("br"));
        block.append(div);
      }
      $("c-body").prepend(document.createElement("br"), block);
    }
    if (!usable.length) say("No account can send yet: sign in to Microsoft 365 (eleonora-cli graph login --archive).", true);
    (["new", "forward", "redirect", "againNew"].includes(mode) ? $("c-to") : $("c-body")).focus();
    // classic quoting: written below the original, so the cursor waits under it
    const here = state.bottom && $("c-body").querySelector(".eudora-reply-here");
    if (here) {
      placeCaretAtStart(here);
      here.scrollIntoView({ block: "nearest" });
    } else if (!["new", "forward", "redirect", "again", "againNew", "continue"].includes(mode)) placeCaretAtStart($("c-body"));
  } catch (err) {
    say(`Couldn't start the message: ${err}`, true);
  }
}

/** A reply to a message that isn't the latest of its conversation: a banner above the text
 *  naming the messages sent or received after it. Red when someone else wrote since (what they
 *  said may change the answer), orange when only your own messages followed. */
function showNewer(newer) {
  const box = $("c-newer");
  box.replaceChildren();
  if (!newer.length) {
    box.hidden = true;
    return;
  }
  const others = newer.filter((m) => !m.mine);
  box.classList.toggle("c-newer-own", !others.length);
  const newest = newer[newer.length - 1];
  const head = el("div", "c-newer-head");
  head.append(el("span", "c-newer-mark", "⚠"));
  const words = el("strong", "", newer.length === 1
    ? tx("This isn't the latest message in this conversation: 1 more came after it.")
    : tx("This isn't the latest message in this conversation: {n} more came after it.", { n: newer.length }));
  head.append(words);
  const close = el("button", "c-newer-close", "✕");
  close.type = "button";
  close.title = tx("Hide this notice");
  close.setAttribute("aria-label", tx("Hide this notice"));
  close.addEventListener("click", () => { box.hidden = true; $("c-body").focus(); });
  head.append(close);
  box.append(head);
  const list = el("ul", "c-newer-list");
  // (the newest five; the rest counted)
  const shown = newer.slice(-5);
  if (newer.length > shown.length) list.append(el("li", "c-newer-more", tx("…and {n} earlier", { n: newer.length - shown.length })));
  for (const m of shown) {
    const who = m.mine ? tx("You") : (m.from || "").replace(/<[^>]*>/, "").replace(/"/g, "").trim() || m.from;
    const li = el("li", "");
    const link = el("button", "c-newer-item", `${whenText(m.date * 1000)} · ${who}${m.mine ? ` (${tx("sent")})` : ""}: ${m.subject || tx("(no subject)")}`);
    link.type = "button";
    link.title = tx("Open this message in a window of its own");
    link.addEventListener("click", () => invoke("open_reader", { id: m.id, title: m.subject || "Message" }).catch((err) => say(String(err), true)));
    li.append(link);
    list.append(li);
  }
  box.append(list);
  const buttons = el("div", "c-newer-buttons");
  const show = el("button", "", tx("Show the Newest"));
  show.type = "button";
  show.addEventListener("click", () => invoke("open_reader", { id: newest.id, title: newest.subject || "Message" }).catch((err) => say(String(err), true)));
  const instead = el("button", "", tx("Reply to the Newest Instead"));
  instead.type = "button";
  instead.title = tx("Start a reply to the newest message of the conversation and close this one");
  instead.addEventListener("click", async () => {
    try {
      if (embedded && window.parent.openComposer) window.parent.openComposer(mode, newest.id, null, null);
      else await invoke("open_compose", { mode, id: newest.id });
      await close();
    } catch (err) {
      say(String(err), true);
    }
  });
  buttons.append(show, instead);
  box.append(buttons);
  box.hidden = false;
  // (said to a screen reader as well: role="alert")
}

/** The quoted original of a reply (its quote blocks) or a forward (what follows its header):
 *  runs of blank lines made one, when that's on. The lines Eleonora adds for typing stay. */
async function tidyOriginal() {
  // (the setting may still be on its way: read it here first)
  try { helper.on = { ...helper.on, ...(JSON.parse((await invoke("setting", { key: "writing-help" })) || "{}") || {}) }; } catch { /* (as it was) */ }
  if (helper.on.blank_lines === false) return;
  const body = $("c-body");
  const quotes = [...body.querySelectorAll(":scope > blockquote, :scope > div > blockquote")];
  for (const q of quotes) tidyTree(q);
  if (mode === "forward" && !quotes.length) {
    const head = [...body.children].find((c) => c.textContent.includes("---------- Forwarded message ----------"));
    if (!head) return;
    const box = document.createElement("div");
    for (let n = head.nextSibling; n; n = n.nextSibling) box.append(n.cloneNode(true));
    if (!tidyTree(box)) return;
    while (head.nextSibling) head.nextSibling.remove();
    head.after(...box.childNodes);
  }
}

function placeCaretAtStart(node) {
  const range = document.createRange();
  range.setStart(node, 0);
  range.collapse(true);
  const sel = getSelection();
  sel.removeAllRanges();
  sel.addRange(range);
}

async function send() {
  if (state.sending) return;
  // bare addresses get their full names first (quick: one look in the library each)
  await Promise.all(["c-to", "c-cc", "c-bcc"].map((id) => nameBare($(id)).catch(() => {})));
  const d = draft();
  if (!d.to.trim() && !d.cc.trim() && !d.bcc.trim()) { say("Who is it to? (To, Cc or Bcc)", true); $("c-to").focus(); return; }
  if (!d.subject.trim() && !(await askYesNo("No subject", "Send it without a subject?", "Send without a subject", "Add a subject"))) { $("c-subject").focus(); return; }
  if (!(await bossWatch(d))) return;
  if (!(await checksBeforeSend(d))) return;
  state.sending = true;
  $("c-send").disabled = true;
  say(`Sending from ${d.from}…`);
  try {
    // into the Out mailbox, going now in the background: the window closes at once (how it went
    // shows in the main window's status bar; one that can't go yet waits in Out and is retried)
    // (the autosaved draft is removed once the message is in Out)
    await invoke("send_message", { draft: d, draftId: state.draftId ?? null, ai: aiInfo() });
    state.dirty = false;
    if (embedded) window.parent.mainStatus?.(`Sending from ${d.from}…`);
    closeWindow();
  } catch (err) {
    say(`Not sent: ${err}`, true);
    $("c-send").disabled = false;
    state.sending = false;
    // (said in a window of its own too, never only in the status line)
    tell("The message wasn't sent", `${err}\n\nCorrect it, then Send again.`);
  }
}

/** Pandora's checks before a message goes (Settings ▸ Before sending): a missing attachment,
 *  or a spam look. Each is said with why; Send Anyway goes on, the other button goes back.
 *  Returns whether to send. (A check that can't run never stops a send.) */
async function checksBeforeSend(d) {
  let warnings = [];
  try { warnings = await invoke("send_check", { draft: d }); } catch { return true; }
  for (const w of warnings) {
    const attach = w.kind === "attachment";
    const answer = await ask({
      title: tx(w.title),
      text: w.reasons.join("\n\n"),
      detail: attach ? null : tx("Spam filters read mail this way too, so it may land in the people's Junk folders. (Settings ▸ Before sending turns this check off.)"),
      buttons: attach
        ? [{ label: tx("Attach a File…"), value: "attach", primary: true }, { label: tx("Send Anyway"), value: "send" }, { label: tx("Go Back"), value: null }]
        : [{ label: tx("Go Back"), value: null, primary: true }, { label: tx("Send Anyway"), value: "send" }],
    });
    if (answer === "attach") { attach_(); return false; }
    if (answer !== "send") { $("c-body").focus(); return false; }
  }
  return true;
}

/** Send Later: the message waits in the Out mailbox until then (Eleonora or its download sends it). */
function localInput(date) {
  const pad = (n) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function showLater() {
  const box = $("c-later-box");
  box.hidden = !box.hidden;
  if (!box.hidden && !$("c-later-at").value) $("c-later-at").value = localInput(new Date(Date.now() + 3600_000));
}

async function queueLater() {
  if (state.sending) return;
  const d = draft();
  if (!d.to.trim() && !d.cc.trim() && !d.bcc.trim()) { say("Who is it to? (To, Cc or Bcc)", true); $("c-to").focus(); return; }
  const when = new Date($("c-later-at").value);
  if (isNaN(when)) { say("Choose when it goes.", true); return; }
  if (when.getTime() < Date.now() - 60_000) { say("That time has passed: choose a later one, or Send.", true); return; }
  if (!d.subject.trim() && !(await askYesNo("No subject", "Queue it without a subject?", "Queue without a subject", "Add a subject"))) { $("c-subject").focus(); return; }
  if (!(await checksBeforeSend(d))) return;
  state.sending = true;
  try {
    await invoke("queue_message", { draft: d, sendAt: Math.floor(when.getTime() / 1000), draftId: state.draftId ?? null, ai: aiInfo() });
    if (state.draftId != null) await invoke("delete_draft", { id: state.draftId }).catch(() => {});
    else if (state.serverCopy) await invoke("draft_copy_remove", { copy: state.serverCopy }).catch(() => {});
    state.dirty = false;
    const at = whenText(when, { weekday: "short", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
    say(`Queued for ${at} (Mailbox ▸ Out).`);
    if (embedded) window.parent.mainStatus?.(`Queued for ${at}: it waits in the Out mailbox.`);
    setTimeout(closeWindow, 600);
  } catch (err) {
    say(`Not queued: ${err}`, true);
    state.sending = false;
  }
}

async function save() {
  try {
    // (Save Draft also keeps it in Drafts on the account's server; autosave keeps it here only)
    state.draftId = await invoke("save_draft", { id: state.draftId, draft: draft(), server: true, ai: aiInfo() });
    state.serverCopy = null; // (recorded with the draft now)
    state.dirty = false;
    state.keptByUser = true;
    state.savedAt = dateFormat({ hour: "numeric", minute: "2-digit" }).format(Date.now());
    say(`Draft saved at ${state.savedAt}; putting it in Drafts on the server…`);
  } catch (err) {
    say(`The draft wasn't saved: ${err}`, true);
  }
}

/** Attach: a quick list of the files used most recently on this computer, and Browse… for any
 *  other. A click
 *  attaches one and closes the list; Ctrl or Shift + click attaches and keeps it open. */
const attachMenu = $("c-attach-menu");
const attachWhen = dateFormat({ month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
let recentList = null; // (read when the window opens, again at each Attach)
function attachSize(n) {
  return n < 1024 ? `${n} bytes` : n < 1048576 ? `${Math.round(n / 1024)} KB` : `${(n / 1048576).toFixed(1)} MB`;
}
async function readRecent() {
  try { recentList = await invoke("recent_files", { limit: 20 }); } catch { recentList = recentList || []; }
  return recentList;
}
function closeAttachMenu(focusButton = false) {
  if (attachMenu.hidden) return;
  attachMenu.hidden = true;
  if (focusButton) $("c-attach").focus();
}
function browseFiles() {
  closeAttachMenu();
  $("c-file").click();
}
function drawAttachMenu(list) {
  const items = [el("div", "attach-head", list === null ? "Recent files: reading…" : list.length ? "Recent files" : "No recent files found on this computer")];
  for (const f of list || []) {
    const b = el("button", "attach-item");
    b.type = "button";
    b.setAttribute("role", "menuitem");
    b.title = f.path;
    b.append(el("span", "attach-name", f.name), el("span", "attach-where", `${f.folder} · ${attachSize(f.size)}${f.used ? ` · ${attachWhen.format(new Date(f.used * 1000))}` : ""}`));
    b.setAttribute("aria-label", `${f.name}, in ${f.folder}, ${attachSize(f.size)}`);
    b.addEventListener("click", async (e) => {
      const keep = e.ctrlKey || e.metaKey || e.shiftKey;
      if (!keep) closeAttachMenu(true);
      else b.disabled = true;
      say(`Attaching ${f.name}…`);
      try {
        const file = await invoke("attach_recent", { path: f.path });
        state.files.push(file);
        state.dirty = true;
        renderFiles();
        say(`${f.name} attached.`);
      } catch (err) { say(String(err), true); b.disabled = false; }
    });
    items.push(b);
  }
  const browse = el("button", "attach-browse", "Browse…");
  browse.type = "button";
  browse.setAttribute("role", "menuitem");
  browse.addEventListener("click", browseFiles);
  items.push(el("hr"), browse);
  attachMenu.replaceChildren(...items);
}
async function attach() {
  if (!attachMenu.hidden) { closeAttachMenu(true); return; }
  drawAttachMenu(recentList);
  attachMenu.hidden = false;
  const r = $("c-attach").getBoundingClientRect();
  const place = () => {
    attachMenu.style.left = `${Math.max(4, Math.min(r.left, innerWidth - attachMenu.offsetWidth - 8))}px`;
    attachMenu.style.top = `${Math.max(4, Math.min(r.bottom + 2, innerHeight - attachMenu.offsetHeight - 8))}px`;
  };
  place();
  attachMenu.querySelector("button")?.focus();
  // (the list as it is now: a file used a moment ago is in it)
  const fresh = await readRecent();
  if (attachMenu.hidden) return;
  const focused = attachMenu.contains(document.activeElement) ? [...attachMenu.querySelectorAll("button")].indexOf(document.activeElement) : -1;
  drawAttachMenu(fresh);
  place();
  (attachMenu.querySelectorAll("button")[Math.max(0, focused)] || attachMenu.querySelector("button"))?.focus();
}
attachMenu.addEventListener("keydown", (e) => {
  const items = [...attachMenu.querySelectorAll("button:not(:disabled)")];
  const i = items.indexOf(document.activeElement);
  if (e.key === "ArrowDown") { e.preventDefault(); items[(i + 1) % items.length]?.focus(); }
  else if (e.key === "ArrowUp") { e.preventDefault(); items[(i - 1 + items.length) % items.length]?.focus(); }
  else if (e.key === "Home") { e.preventDefault(); items[0]?.focus(); }
  else if (e.key === "End") { e.preventDefault(); items[items.length - 1]?.focus(); }
  else if (e.key === "Escape" || e.key === "Tab") { e.preventDefault(); e.stopPropagation(); closeAttachMenu(true); }
});
document.addEventListener("mousedown", (e) => { if (!attachMenu.contains(e.target) && !e.target.closest?.("#c-attach")) attachMenu.hidden = true; });
window.addEventListener("blur", () => { attachMenu.hidden = true; });
setTimeout(readRecent, 1500);

/** Files attached: chosen with Attach File, dropped on the window, or pasted. */
async function attachFiles(files) {
  let n = 0;
  for (const file of files) {
    const data = await new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result).split(",")[1] || "");
      reader.onerror = () => reject(reader.error);
      reader.readAsDataURL(file);
    });
    // (a picture pasted from the clipboard has no name of its own)
    const name = file.name && file.name !== "image.png" ? file.name : `Pasted picture ${new Date().toLocaleString("en-US").replace(/[/:,]/g, "-")}.${(file.type.split("/")[1] || "png").replace("jpeg", "jpg")}`;
    state.files.push({ name, mime: file.type || "application/octet-stream", data });
    n++;
  }
  if (!n) return;
  state.dirty = true;
  renderFiles();
  say(`${n === 1 ? "1 file" : `${n} files`} attached.`);
}

$("c-file").addEventListener("change", async () => {
  await attachFiles($("c-file").files);
  $("c-file").value = "";
});

// drag files from Explorer / Finder, or an attachment from a message being read, onto the window
const ELEONORA_PART = "application/x-eleonora-attachment";
/** An attachment dragged from a message in Eleonora: { message, part, name, size }. */
function draggedPart(dt) {
  try {
    const raw = dt.getData(ELEONORA_PART) || dt.getData("text/plain");
    const v = raw.startsWith("eudora-attachment:") ? JSON.parse(raw.slice(18)) : raw.startsWith("{") ? JSON.parse(raw) : null;
    return v && v.message && v.part ? v : null;
  } catch { return null; }
}
document.addEventListener("dragover", (e) => {
  const dt = e.dataTransfer;
  if (!dt || ![...dt.types].some((t) => t === "Files" || t === ELEONORA_PART || t === "text/plain")) return;
  e.preventDefault();
  dt.dropEffect = "copy";
  document.body.classList.add("dropping");
});
document.addEventListener("dragleave", (e) => { if (!e.relatedTarget) document.body.classList.remove("dropping"); });
document.addEventListener("drop", async (e) => {
  document.body.classList.remove("dropping");
  const dt = e.dataTransfer;
  if (!dt) return;
  if (dt.files?.length) {
    e.preventDefault();
    await attachFiles(dt.files);
    return;
  }
  const part = draggedPart(dt);
  if (part) {
    e.preventDefault();
    if (!state.forwarded.some((f) => f.message === part.message && f.part === part.part)) {
      state.forwarded.push({ message: part.message, part: part.part, name: part.name, size: part.size || 0, include: true });
      state.dirty = true;
      renderFiles();
      say(`Attached: ${part.name}`);
    }
  }
});

// ---- At most one blank line between paragraphs in what's pasted and in the original of a reply
// or forward (Settings ▸ Writing ▸ Word completion and emoji, on at first: `writing-help`
// blank_lines). Only what comes in from elsewhere is tidied: blank lines typed here stay.

/** Text with runs of blank lines made one blank line (Windows' CR LF read as LF). */
function tidyText(t) {
  return t.replace(/\r\n?/g, "\n").replace(/\n[ \t\u00a0]*(?:\n[ \t\u00a0]*){2,}/g, "\n\n");
}

/** A block that shows as an empty line (a paragraph or div with nothing but spaces or a <br>). */
function blankBlock(n) {
  if (n.nodeType !== 1 || !/^(P|DIV)$/.test(n.tagName)) return false;
  if (n.querySelector("img, table, hr, video, svg, input, iframe, object")) return false;
  return !n.textContent.replace(/[\s\u00a0\u200b]/g, "") && n.querySelectorAll("br").length <= 1;
}

/** Inside `root`, every run of empty lines becomes one: blank paragraphs / divs after another,
 *  <br> after two in a row, and blank lines in preformatted text. Returns whether it changed. */
function tidyTree(root) {
  let changed = false;
  const walk = (el) => {
    let blanks = 0; // blank blocks in a row
    let brs = 0; // <br>s in a row (spaces between don't count)
    for (const n of [...el.childNodes]) {
      if (n.nodeType === 3 && !n.textContent.replace(/[\s\u00a0]/g, "")) {
        if (n.parentElement?.closest("pre")) {
          const t = tidyText(n.textContent);
          if (t !== n.textContent) { n.textContent = t; changed = true; }
        }
        continue;
      }
      if (n.nodeType === 8) continue;
      if (n.nodeType === 1 && n.tagName === "BR") {
        brs += 1;
        if (brs > 2) { n.remove(); changed = true; }
        continue;
      }
      brs = 0;
      if (blankBlock(n)) {
        blanks += 1;
        if (blanks > 1) { n.remove(); changed = true; }
        continue;
      }
      blanks = 0;
      if (n.nodeType === 3) {
        if (n.parentElement?.closest("pre, [style*='pre']")) {
          const t = tidyText(n.textContent);
          if (t !== n.textContent) { n.textContent = t; changed = true; }
        }
      } else if (n.nodeType === 1 && n.childNodes.length) walk(n);
    }
  };
  walk(root);
  return changed;
}

/** Pasted HTML with its blank lines tidied, or null when there was nothing to tidy. */
function tidyHtml(html) {
  const t = document.createElement("template");
  t.innerHTML = html;
  return tidyTree(t.content) ? t.innerHTML : null;
}

// paste: a picture pasted into the text goes into it; copied files, and pictures pasted anywhere
// else (the To line…), attach
document.addEventListener("paste", async (e) => {
  const clip = e.clipboardData;
  const inBody = e.target instanceof Node && $("c-body").contains(e.target);
  const files = [...(clip?.files || [])];
  const plain = plainNext;
  plainNext = false;
  if (!files.length) {
    // formatted text pasted into a plain-text message (or with Ctrl+Shift+V) comes in as its words only
    const tidy = helper.on.blank_lines !== false && inBody;
    if ((state.plain || plain) && inBody && clip?.types.includes("text/html")) {
      e.preventDefault();
      const words = clip.getData("text/plain");
      document.execCommand("insertText", false, tidy ? tidyText(words) : words);
      return;
    }
    if (!tidy || !clip) return;
    // (only when there's something to tidy; otherwise the web view pastes as it always does)
    if (clip.types.includes("text/html")) {
      const html = tidyHtml(clip.getData("text/html"));
      if (html != null) {
        e.preventDefault();
        document.execCommand("insertHTML", false, html);
      }
    } else if (clip.types.includes("text/plain")) {
      const words = clip.getData("text/plain");
      const tidied = tidyText(words);
      if (tidied !== words.replace(/\r\n?/g, "\n")) {
        e.preventDefault();
        document.execCommand("insertText", false, tidied);
      }
    }
    return;
  }
  e.preventDefault();
  const pictures = inBody ? files.filter((f) => f.type.startsWith("image/")) : [];
  const others = files.filter((f) => !pictures.includes(f));
  if (others.length) await attachFiles(others);
  if (!pictures.length) return;
  const urls = [];
  for (const file of pictures) {
    urls.push(await new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result));
      reader.onerror = () => reject(reader.error);
      reader.readAsDataURL(file);
    }));
  }
  await placePictures(urls, () => attachFiles(pictures));
});

/** Pictures (data: addresses) put into the message where the cursor is: Ctrl+V and the menus'
 *  Paste. A plain-text message asks first: switch to HTML, or attach them (`attach`). */
async function placePictures(urls, attach) {
  const pictures = urls;
  // where the picture goes (the question below takes the focus away)
  const sel = getSelection();
  const at = sel.rangeCount && $("c-body").contains(sel.getRangeAt(0).startContainer) ? sel.getRangeAt(0).cloneRange() : null;
  if (state.plain) {
    const one = pictures.length === 1;
    const answer = await ask({
      title: "Paste a picture into a plain-text message",
      text: `This message is plain text, which can't show ${one ? "a picture" : "pictures"} in it. Switch it to HTML (formatted) and paste ${one ? "the picture" : "them"} where you're typing, or attach ${one ? "it" : "them"} as ${one ? "a file" : "files"}?`,
      buttons: [{ label: one ? "Attach it as a file" : "Attach them as files", value: "attach" }, { label: "Switch to HTML and paste", value: "html", primary: true }],
    });
    if (answer === "attach") await attach();
    if (answer !== "html") return;
    setPlain(false);
  }
  $("c-body").focus();
  if (at) {
    sel.removeAllRanges();
    sel.addRange(at);
  }
  for (const url of pictures) {
    // (a data: URL has no quotes in it; the core sends it as a picture of its own, cid:)
    document.execCommand("insertHTML", false, `<img src="${url}" style="max-width:100%">`);
  }
  state.dirty = true;
  say(pictures.length === 1 ? "Picture pasted into the message." : `${pictures.length} pictures pasted into the message.`);
}

// ---- Draft with AI (docs/AI.md): the model chosen in Settings ▸ AI models and agents writes a
// start of the reply where the cursor is, from the message and the user's own earlier messages to
// this person; the user changes it before sending. What went to the model is in the log, and the
// message carries the AI mark (only for the user: nothing in what's sent says so).

/** The words a model wrote here, and whether the user changed them (for the AI mark). */
function aiInfo() {
  if (!state.ai) return null;
  const norm = (s) => s.replace(/\s+/g, " ").trim();
  return { model: state.ai.model, provider: state.ai.provider, log: state.ai.log, edited: !norm($("c-body").innerText).includes(state.ai.words) };
}
// (where the cursor was in the text, so the words go there when Write is pressed in the box)
let aiPlace = null;
document.addEventListener("selectionchange", () => {
  const s = getSelection();
  if (s.rangeCount && $("c-body").contains(s.anchorNode)) aiPlace = s.getRangeAt(0).cloneRange();
});
// (shown only when a model is set up: one on this computer, or one with its key)
if ((mode === "reply" || mode === "replyAll") && sourceId != null) {
  invoke("ai_providers").then((o) => {
    const p = o.providers?.[0];
    $("c-ai").hidden = !(p && (p.local || p.has_key));
  }).catch(() => {});
}
$("c-ai").addEventListener("click", () => {
  const box = $("c-ai-box");
  box.hidden = !box.hidden;
  if (!box.hidden) $("c-ai-say").focus();
});
$("c-ai-say").addEventListener("keydown", (e) => {
  if (e.key === "Enter") { e.preventDefault(); draftWithAi(); }
  if (e.key === "Escape") { $("c-ai-box").hidden = true; $("c-body").focus(); }
});
$("c-ai-go").addEventListener("click", () => draftWithAi());

async function draftWithAi() {
  if (state.aiBusy) return;
  state.aiBusy = true;
  $("c-ai-go").disabled = true;
  const started = Date.now();
  // (never a silent wait: the seconds count up while the model writes)
  const tick = () => say(`Writing a start of the reply… ${Math.round((Date.now() - started) / 1000)} s (a model can take a minute)`);
  tick();
  let timer = setInterval(tick, 1000);
  const ask = () => invoke("ai_draft_reply", { id: sourceId, instruction: $("c-ai-say").value.trim() || null });
  try {
    let w;
    try {
      w = await ask();
    } catch (err) {
      // a model on another company's computers: asked once what goes out (docs/AI.md)
      const m = /^consent:([^:]+): ([\s\S]*)$/.exec(String(err));
      if (!m) throw err;
      clearInterval(timer);
      const ok = await askYesNo("Send this to the AI model?", m[2], "Allow and Write", "Don't Send");
      if (!ok) { say("Nothing was sent to the model."); return; }
      await invoke("ai_consent_set", { id: m[1], allowed: true });
      timer = setInterval(tick, 1000);
      w = await ask();
    }
    $("c-body").focus();
    const sel = getSelection();
    if (aiPlace && $("c-body").contains(aiPlace.startContainer)) {
      sel.removeAllRanges();
      sel.addRange(aiPlace);
    } else {
      const start = document.createRange();
      start.setStart($("c-body"), 0);
      start.collapse(true);
      sel.removeAllRanges();
      sel.addRange(start);
    }
    // (as typing does: Undo takes it back)
    if (state.plain) {
      document.execCommand("insertText", false, `${w.text}\n\n`);
    } else {
      const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
      document.execCommand("insertHTML", false, w.text.split(/\n{2,}/).map((p) => `<p>${esc(p).replace(/\n/g, "<br>")}</p>`).join(""));
    }
    state.ai = { model: w.model, provider: w.provider, log: w.log, words: w.text.replace(/\s+/g, " ").trim() };
    state.dirty = true;
    $("c-ai-box").hidden = true;
    const words = w.text.split(/\s+/).filter(Boolean).length;
    say(`${words} words written by ${w.model || w.provider} (${w.provider}${w.local ? ", on this computer" : ""}). Read it and change what you like: words in [brackets] are for you to fill in. It's marked as written by AI, for you only.`);
  } catch (err) {
    say(`Draft with AI didn't write anything: ${err}`, true);
  } finally {
    clearInterval(timer);
    state.aiBusy = false;
    $("c-ai-go").disabled = false;
  }
}

/** Saves the message into Drafts every 20 s while it changes, silently. */
const AUTOSAVE_EVERY = 20_000;
setInterval(async () => {
  if (!state.dirty || state.sending || state.autosaving) return;
  state.autosaving = true;
  try {
    state.draftId = await invoke("save_draft", { id: state.draftId, draft: draft(), ai: aiInfo() });
    state.serverCopy = null; // (recorded with the draft now)
    state.dirty = false;
    state.autosaved = true;
  } catch (err) {
    console.warn("autosave", err); // (tried again in 20 s)
  } finally {
    state.autosaving = false;
  }
}, AUTOSAVE_EVERY);

async function close() {
  // a new message only autosave kept: asked about as unsaved, and "Don't save" removes that copy
  const onlyAutosaved = state.autosaved && !state.keptByUser && mode !== "draft";
  if ((state.dirty || onlyAutosaved) && !state.sending) {
    const choice = await ask({
      title: "Save this message?",
      text: "It hasn't been sent. Save it as a draft before closing?",
      buttons: [
        { label: "Keep writing", value: "keep" },
        { label: "Don't save", value: "discard" },
        { label: "Save draft", value: "save", primary: true },
      ],
    });
    if (choice === "keep" || choice === null) return;
    if (choice === "save") await save();
    // (a draft opened from the server's Drafts stays there: only this computer's copy goes)
    if (choice === "discard" && onlyAutosaved && state.draftId != null) await invoke("delete_draft", { id: state.draftId, keepServer: mode === "continue" }).catch(() => {});
  }
  closeWindow();
}

/** Pop out: the message moves to a window of its own (saved as a draft on the way). */
async function popOut() {
  await save();
  if (state.draftId == null) return;
  state.dirty = false;
  await invoke("open_compose", { mode: "draft", id: state.draftId });
  closeWindow();
}

// what the main window asks of a message inside it (its menu commands)
/** Edit ▸ Select All (Ctrl+A): everything in the field being typed in. */
function selectAll() {
  const f = document.activeElement;
  if (f && (f.tagName === "INPUT" || f.tagName === "TEXTAREA")) f.select();
  else document.execCommand("selectAll");
}

// ------------------------------------------------------------------ stationery

/** Stationery (Tools ▸ Stationery): chosen here, its subject (when there's none yet) and its
 *  text go in, the fill-ins put in from the message. */
let stationeryList = [];
(async () => {
  try { stationeryList = await invoke("stationery_get"); } catch { stationeryList = []; }
  const pick = $("c-stationery");
  pick.append(...stationeryList.map((s, i) => { const o = el("option", "", s.name); o.value = String(i); return o; }));
  pick.hidden = !stationeryList.length;
})();
function fillIns(text) {
  const first = ($("c-to").value.split(/[,;]/)[0] || "").trim();
  const toName = first.includes("<") ? first.slice(0, first.indexOf("<")).replace(/"/g, "").trim() : "";
  const from = $("c-from").selectedOptions[0];
  const now = new Date();
  const values = {
    "to-name": toName || first,
    "to-first": (toName.includes(",") ? toName.split(",")[1] : toName).trim().split(/\s+/)[0] || "",
    "my-name": from?.dataset.name || "",
    date: dateText(now),
    time: timeText(now),
    subject: state.originalSubject || $("c-subject").value.replace(/^(re|fwd?):\s*/i, ""),
    "original-sender": state.originalSender || "",
  };
  return text.replace(/\{(to-name|to-first|my-name|date|time|subject|original-sender)\}/g, (m, k) => values[k] ?? m);
}
$("c-stationery").addEventListener("change", () => {
  const s = stationeryList[Number($("c-stationery").value)];
  $("c-stationery").value = "";
  if (!s) return;
  if (s.subject && !$("c-subject").value.trim()) { $("c-subject").value = fillIns(s.subject); setTitle($("c-subject").value); }
  const block = document.createElement("div");
  block.className = "eudora-stationery";
  block.innerHTML = fillIns(s.html);
  const body = $("c-body");
  body.prepend(block);
  state.dirty = true;
  placeCaretAtStart(block);
  body.focus();
});

// ------------------------------------------------------------------ signatures

let signatures = { list: [], defaults: {}, fallback: "" };

async function loadSignatures() {
  try { signatures = await invoke("signatures"); } catch { /* none */ }
  $("c-signature").replaceChildren(el("option", "", "No signature"), ...signatures.list.map((s) => {
    const o = el("option", "", s.name);
    o.value = s.name;
    return o;
  }));
  $("c-signature").firstChild.value = "";
}

/** The From address's own signature (else the one for every address). */
function signatureFor(address) {
  const name = signatures.defaults[(address || "").toLowerCase()] ?? signatures.fallback;
  return signatures.list.find((s) => s.name === name) || null;
}

/** Puts signature `sig` in the message (null: none), replacing the one there. A new message
 *  ends with it; a reply or forward has it under where you write, above the original. A blank
 *  line always comes before it, to start typing on. */
function useSignature(sig) {
  const body = $("c-body");
  body.querySelector(".eudora-signature-space")?.remove();
  body.querySelector(".eudora-signature")?.remove();
  $("c-signature").value = sig ? sig.name : "";
  if (!sig) return;
  const box = document.createElement("div");
  box.className = "eudora-signature";
  box.innerHTML = sig.html;
  const space = document.createElement("div");
  space.className = "eudora-signature-space";
  space.append(document.createElement("br"));
  const first = body.firstElementChild;
  // (a reply written below the original, classic Eudora's way: the signature at the end too)
  if (mode === "new" || mode === "again" || mode === "againNew" || state.bottom || !first) {
    // nothing written yet: the blank line is all there is above the signature
    if (!body.textContent.trim() && !body.querySelector("img")) body.replaceChildren();
    body.append(space, box);
  } else if (first.textContent.trim() || first.querySelector("img")) first.after(space, box);
  // (a reply's or forward's first line is already the blank line to type on)
  else first.after(box);
}

$("c-signature").addEventListener("change", () => {
  useSignature(signatures.list.find((s) => s.name === $("c-signature").value) || null);
  state.dirty = true;
});
$("c-from").addEventListener("change", () => {
  // a signature still as it was put in follows the From address; one you edited stays
  const now = $("c-body").querySelector(".eudora-signature");
  const was = signatures.list.find((s) => s.name === $("c-signature").value);
  if (!now || (was && now.innerHTML === was.html)) useSignature(signatureFor($("c-from").value));
});

// ------------------------------------------------------------------ Find Text, Check Spelling

const finder = textFinder(() => [{ doc: document, root: $("c-body") }]);
const find = findBar({ bar: "c-find", input: "c-find-text", count: "c-find-count", prev: "c-find-prev", next: "c-find-next", close: "c-find-close" }, finder, () => $("c-body").focus());

const spelling = { items: [], at: -1, ignored: new Set() };

/** The text nodes of the message being written, except the original quoted below a reply. */
function spellNodes() {
  const nodes = [];
  const walker = document.createTreeWalker($("c-body"), NodeFilter.SHOW_TEXT, {
    acceptNode: (n) => (n.parentElement?.closest("blockquote, .eudora-signature") ? NodeFilter.FILTER_REJECT : NodeFilter.FILTER_ACCEPT),
  });
  for (let n = walker.nextNode(); n; n = walker.nextNode()) if (n.nodeValue.trim()) nodes.push(n);
  return nodes;
}

/** The spelling language chosen (setting `spell-language`, this computer only): an installed one,
 *  or "" = the computer's default. Fills the window's list the first time. */
async function spellLanguage() {
  const chosen = String((await invoke("setting", { key: "spell-language" }).catch(() => "")) || "").replace(/"/g, "");
  const list = $("c-spell-lang");
  if (!list.options.length) {
    try {
      const known = await invoke("spell_languages");
      const name = (c) => { try { return new Intl.DisplayNames([navigator.language || "en"], { type: "language" }).of(c.replace(/_/g, "-")) || c; } catch { return c; } };
      const others = known.installed.filter((c) => c !== known.default).sort((a, b) => name(a).localeCompare(name(b)));
      const def = el("option", "", `Default (${name(known.default)})`);
      def.value = "";
      list.replaceChildren(def, ...others.map((c) => { const o = el("option", "", name(c)); o.value = c; return o; }));
    } catch { list.closest("label").hidden = true; }
  }
  list.value = [...list.options].some((o) => o.value === chosen) ? chosen : "";
  return list.value;
}

/** Your Always change pairs (wrong word, lowercase → right word), and whether typing fixes them
 *  (setting `autocorrect`: "on" / "off"; unset = on, except in the Classic Eudora look). Read when the window opens and again whenever it gets the focus. */
const autoFix = { pairs: new Map(), setting: "" };
async function loadAutoFix() {
  try {
    const [lists, setting, underline] = await Promise.all([invoke("spell_words"), invoke("setting", { key: "autocorrect" }).catch(() => ""), invoke("setting", { key: "spell-underline" }).catch(() => "")]);
    autoFix.pairs = new Map((lists.changes || []).map(([from, to]) => [from.toLowerCase(), to]));
    autoFix.setting = String(setting || "").replace(/"/g, "");
    // (Settings ▸ Writing ▸ Spelling: the red wavy lines on or off)
    const on = String(underline || "").replace(/"/g, "") !== "off";
    for (const id of ["c-body", "c-subject", "c-ai-say"]) { const f = $(id); if (f) f.spellcheck = on; }
  } catch { /* (none) */ }
}
loadAutoFix();
window.addEventListener("focus", loadAutoFix);
const fixesAsYouType = () => autoFix.pairs.size > 0 && (autoFix.setting ? autoFix.setting === "on" : skin !== "eudora-classic" && skin !== "pandora");
/** What a word is always changed to, in the word's own capitals ("Teh" → "The"); null = none. */
function alwaysChange(word) {
  const to = autoFix.pairs.get(word.toLowerCase());
  if (!to) return null;
  if (word.length > 1 && word === word.toUpperCase() && word !== word.toLowerCase()) return to.toUpperCase();
  if (word[0] !== word[0].toLowerCase()) return to[0].toUpperCase() + to.slice(1);
  return to;
}
const WORDS = /[\p{L}\p{M}'’]+/gu;
/** Check Spelling's first step: every word on the Always change list changed, in the subject and
 *  the text; how many. */
function applyAlwaysChanges(nodes, subject) {
  if (!autoFix.pairs.size) return 0;
  let n = 0;
  const fix = (text) => text.replace(WORDS, (w) => { const to = alwaysChange(w); if (to && to !== w) { n += 1; return to; } return w; });
  const s = fix(subject.value);
  if (s !== subject.value) subject.value = s;
  for (const node of nodes) {
    const t = fix(node.nodeValue);
    if (t !== node.nodeValue) node.nodeValue = t;
  }
  if (n) state.dirty = true;
  return n;
}

// Fix as you type: a word on the Always change list is changed as the space or punctuation after
// it is typed (Ctrl+Z takes it back)
$("c-body").addEventListener("input", (e) => {
  if (e.inputType !== "insertText" || !e.data || !/^[\s.,;:!?)\]"”]$/u.test(e.data) || !fixesAsYouType()) return;
  const sel = getSelection();
  const node = sel?.anchorNode;
  if (!sel?.isCollapsed || node?.nodeType !== Node.TEXT_NODE) return;
  const at = sel.anchorOffset;
  const before = node.nodeValue.slice(0, at - 1);
  const word = before.match(/[\p{L}\p{M}'’]+$/u)?.[0];
  const to = word && alwaysChange(word);
  if (!to || to === word) return;
  const start = at - 1 - word.length;
  const r = document.createRange();
  r.setStart(node, start);
  r.setEnd(node, at - 1);
  sel.removeAllRanges();
  sel.addRange(r);
  document.execCommand("insertText", false, to);
  // the caret back after the space or mark just typed
  const after = getSelection();
  if (after?.anchorNode?.nodeType === Node.TEXT_NODE && after.anchorNode.nodeValue.length >= after.anchorOffset + 1) {
    after.collapse(after.anchorNode, after.anchorOffset + 1);
  }
});
$("c-subject").addEventListener("input", (e) => {
  if (e.inputType !== "insertText" || !e.data || !/^[\s.,;:!?)\]"”]$/u.test(e.data) || !fixesAsYouType()) return;
  const f = e.target;
  const at = f.selectionStart;
  if (at !== f.selectionEnd) return;
  const word = f.value.slice(0, at - 1).match(/[\p{L}\p{M}'’]+$/u)?.[0];
  const to = word && alwaysChange(word);
  if (!to || to === word) return;
  f.setRangeText(to, at - 1 - word.length, at - 1, "end");
  f.selectionStart = f.selectionEnd = at - word.length + to.length;
});

async function checkSpelling() {
  const nodes = spellNodes();
  const subject = $("c-subject");
  let found;
  await loadAutoFix();
  const changed = applyAlwaysChanges(nodes, subject);
  if (changed) say(`${changed === 1 ? "1 word" : `${changed} words`} changed by your Always change list.`);
  const language = await spellLanguage();
  try { found = await invoke("spell_check", { texts: [subject.value, ...nodes.map((n) => n.nodeValue)], language: language || null }); } catch (err) { say(`Spelling: ${err}`, true); return; }
  spelling.items = [];
  found.forEach((list, i) => {
    for (const m of list) spelling.items.push({ ...m, node: i === 0 ? null : nodes[i - 1] });
  });
  spelling.at = -1;
  if (!spelling.items.length) { if ($("c-spell-box").open) $("c-spell-box").close(); say(changed ? `${changed === 1 ? "1 word" : `${changed} words`} changed by your Always change list; no other spelling mistakes.` : "No spelling mistakes found."); return; }
  if (!$("c-spell-box").open) $("c-spell-box").showModal();
  nextMistake();
}

function nextMistake() {
  spelling.at += 1;
  while (spelling.at < spelling.items.length && spelling.ignored.has(spelling.items[spelling.at].word.toLowerCase())) spelling.at += 1;
  const m = spelling.items[spelling.at];
  if (!m) { $("c-spell-box").close(); say("Spelling checked."); return; }
  const text = m.node ? m.node.nodeValue : $("c-subject").value;
  $("c-spell-word").textContent = m.action === "delete" ? `“${m.word}” is repeated` : `Not in the dictionary: “${m.word}”`;
  $("c-spell-context").textContent = `…${text.slice(Math.max(0, m.start - 40), m.start)}[${m.word}]${text.slice(m.start + m.len, m.start + m.len + 40)}…`;
  $("c-spell-to").value = m.action === "delete" ? "" : m.suggestions[0] || m.word;
  $("c-spell-list").replaceChildren(...m.suggestions.map((s) => el("option", "", s)));
  $("c-spell-list").selectedIndex = m.suggestions.length ? 0 : -1;
  if (m.node) {
    const r = document.createRange();
    r.setStart(m.node, m.start);
    r.setEnd(m.node, m.start + m.len);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(r);
    m.node.parentElement?.scrollIntoView({ block: "center" });
  }
}

$("c-spell-list").addEventListener("change", () => { $("c-spell-to").value = $("c-spell-list").value; });
$("c-spell-list").addEventListener("dblclick", () => $("c-spell-change").click());
$("c-spell-change").addEventListener("click", () => {
  const m = spelling.items[spelling.at];
  if (!m) return;
  const to = $("c-spell-to").value;
  // a repeated word goes with the space before it
  const start = m.action === "delete" && !to ? Math.max(0, m.start - 1) : m.start;
  const len = m.len + (m.start - start);
  if (m.node) {
    m.node.nodeValue = m.node.nodeValue.slice(0, start) + to + m.node.nodeValue.slice(start + len);
  } else {
    const s = $("c-subject").value;
    $("c-subject").value = s.slice(0, start) + to + s.slice(start + len);
  }
  // later mistakes in the same text move with the change
  const shift = to.length - len;
  for (const later of spelling.items.slice(spelling.at + 1)) if (later.node === m.node && later.start > m.start) later.start += shift;
  state.dirty = true;
  nextMistake();
});
// Change Always: this change now, and from now on (in Check Spelling, and as you type when that's on)
$("c-spell-change-always").addEventListener("click", async () => {
  const m = spelling.items[spelling.at];
  const to = $("c-spell-to").value.trim();
  if (!m || m.action === "delete" || !to || to === m.word) { $("c-spell-change").click(); return; }
  try {
    await invoke("spell_change_add", { from: m.word, to });
    autoFix.pairs.set(m.word.toLowerCase(), to);
    say(`“${m.word}” is now always changed to “${to}” (Settings ▸ Writing ▸ Spelling ▸ Your Dictionary lists the changes).`);
  } catch (err) { say(`Keeping the change: ${err}`, true); }
  $("c-spell-change").click();
});
$("c-spell-ignore").addEventListener("click", nextMistake);
$("c-spell-ignore-all").addEventListener("click", () => {
  const m = spelling.items[spelling.at];
  if (m) spelling.ignored.add(m.word.toLowerCase());
  nextMistake();
});
$("c-spell-add").addEventListener("click", async () => {
  const m = spelling.items[spelling.at];
  if (!m) return;
  try { await invoke("spell_add", { word: m.word }); } catch (err) { say(`Adding the word: ${err}`, true); }
  spelling.ignored.add(m.word.toLowerCase());
  nextMistake();
});
$("c-spell-ignore-always").addEventListener("click", async () => {
  const m = spelling.items[spelling.at];
  if (!m) return;
  try { await invoke("spell_add", { word: m.word, ignore: true }); } catch (err) { say(`Ignoring the word: ${err}`, true); }
  spelling.ignored.add(m.word.toLowerCase());
  nextMistake();
});
$("c-spell-done").addEventListener("click", () => $("c-spell-box").close());
// another language: kept for next time (Settings ▸ Writing ▸ Spelling too), then the whole message checked again
$("c-spell-lang").addEventListener("change", async (e) => {
  try { await invoke("set_setting", { key: "spell-language", value: e.target.value }); } catch (err) { say(`Spelling language: ${err}`, true); }
  checkSpelling();
});
$("c-spell").addEventListener("click", checkSpelling);
// Dictate: the system's voice typing types where the cursor is, so the button keeps the cursor
// where it was (in a field or the text), else puts it in the text, then starts it
$("c-dictate").addEventListener("mousedown", (e) => e.preventDefault());
$("c-dictate").addEventListener("click", async () => {
  const at = document.activeElement;
  if (!at || !(at.isContentEditable || at.tagName === "INPUT" || at.tagName === "TEXTAREA")) $("c-body").focus();
  try { await invoke("dictate"); } catch (err) { say(String(err), true); }
});
document.addEventListener("keydown", (e) => {
  if (e.key === "F3" && e.shiftKey && !embedded) { e.preventDefault(); find.again(-1); } // (F3 and Ctrl+6 are the menu's)
});

window.composeAction = (id) => ({
  send,
  save,
  attach,
  close,
  "send-later": showLater,
  "pop-out": popOut,
  "select-all": selectAll,
  // (Ctrl+Z is the menu's too: it undoes the typing, pasting, or formatting where the cursor is;
  // the message window's own keys get there first, `textHistory` below)
  undo: () => textHistory.fromMenu(-1),
  redo: () => textHistory.fromMenu(1),
  "paste-plain": pastePlain,
  // (the Outlook, Gmail, and Yahoo looks' Ctrl+Shift+V is Move to Folder; a message being
  // written can't be moved, so there it pastes as plain text)
  transfer: pastePlain,
  "find-text": () => find.open(),
  "find-again": () => find.again(1),
  "find-previous": () => find.again(-1),
  "check-spelling": checkSpelling,
  // (the Pandora look's Edit ▸ Format, List, Align, Indent, Quote / Unquote: the message window's
  // own formatting, from the menu bar)
  "format-plain": () => chooseFormat(true),
  "format-html": () => chooseFormat(false),
  "format-switch": () => chooseFormat(!state.plain),
  "format-bold": () => formatText("bold"),
  "format-italic": () => formatText("italic"),
  "format-underline": () => formatText("underline"),
  "format-strike": () => formatText("strikeThrough"),
  "format-subscript": () => formatText("subscript"),
  "format-superscript": () => formatText("superscript"),
  "format-clear": () => { formatText("removeFormat"); formatText("unlink"); },
  "list-bulleted": () => formatText("insertUnorderedList"),
  "list-numbered": () => formatText("insertOrderedList"),
  "align-left": () => formatText("justifyLeft"),
  "align-center": () => formatText("justifyCenter"),
  "align-right": () => formatText("justifyRight"),
  "align-justify": () => formatText("justifyFull"),
  "indent-more": () => formatText("indent"),
  "indent-less": () => formatText("outdent"),
  "quote-text": () => formatText("formatBlock", "blockquote"),
  "unquote-text": () => formatText("outdent"),
  "insert-link": () => $("c-link").click(),
  "security-sign": () => { $("c-sign").checked = !$("c-sign").checked; state.dirty = true; say($("c-sign").checked ? "It will be signed." : "It won't be signed."); },
  "security-encrypt": () => { $("c-encrypt").checked = !$("c-encrypt").checked; state.dirty = true; say($("c-encrypt").checked ? "It will be encrypted." : "It won't be encrypted."); },
  "insert-line": () => formatText("insertHorizontalRule"),
  "insert-signature": () => useSignature(signatureFor($("c-from").value)),
  "insert-date": () => insertHere(`${dateText(new Date())} ${timeText(new Date())}`),
  "case-upper": () => changeCase((t) => t.toLocaleUpperCase()),
  "case-lower": () => changeCase((t) => t.toLocaleLowerCase()),
  "case-word": () => changeCase((t) => t.toLocaleLowerCase().replace(/(^|[\s\-("“'])(\p{L})/gu, (m, a, b) => a + b.toLocaleUpperCase())),
  "decode-qp": () => changeCase(decodeQuotedPrintable),
  "decode-base64": () => changeCase(decodeBase64),
  "case-invert": () => changeCase((t) => [...t].map((c) => (c === c.toLocaleUpperCase() ? c.toLocaleLowerCase() : c.toLocaleUpperCase())).join("")),
}[id] || (id.startsWith("text-color-") ? () => textColor(id.slice(11))
  : id.startsWith("emoji-") ? () => insertHere(EMOJI.find((e) => e[0] === id.slice(6))?.[1] || "")
  : id.startsWith("emoticon-") ? () => insertHere(EMOTICONS[id.slice(9)] || "")
  : () => {}))();

/** Pandora's Insert ▸ Emoticon: the classic text smileys. */
const EMOTICONS = { smile: ":-)", wink: ";-)", frown: ":-(", grin: ":-D", tongue: ":-P", surprised: ":-O", neutral: ":-|", cry: ":'-(" };

/** Text put in where the cursor is in the message being written (Insert ▸ …). */
function insertHere(text) {
  if (!text) return;
  if (!$("c-body").contains(document.activeElement) && document.activeElement !== $("c-body")) $("c-body").focus();
  document.execCommand("insertText", false, text);
  state.dirty = true;
}

/** Pandora's Edit ▸ Decode: chosen text that's quoted-printable or base64 (as mail sends it) made
 *  readable again, as UTF-8. */
function utf8(bytes) {
  return new TextDecoder("utf-8").decode(new Uint8Array(bytes));
}
function decodeQuotedPrintable(t) {
  const bytes = [];
  const flat = t.replace(/=\r?\n/g, "");
  for (let i = 0; i < flat.length; i++) {
    const hex = flat.slice(i + 1, i + 3);
    if (flat[i] === "=" && /^[0-9A-Fa-f]{2}$/.test(hex)) { bytes.push(parseInt(hex, 16)); i += 2; }
    else bytes.push(...new TextEncoder().encode(flat[i]));
  }
  return utf8(bytes);
}
function decodeBase64(t) {
  try { return utf8([...atob(t.replace(/\s+/g, ""))].map((c) => c.charCodeAt(0))); }
  catch { say("That isn't base64."); return t; }
}

/** Pandora's Edit ▸ Case: the text chosen, in UPPER, lower, Word, or iNVERTED case. */
function changeCase(how) {
  const text = String(window.getSelection() || "");
  if (!text) { say("Choose the text to change first."); return; }
  insertHere(how(text));
}

/** Pandora's Text Color (Edit ▸ Format ▸ Text Color): a color by its name (the names are CSS's),
 *  None = the text's usual color. */
function textColor(name) {
  formatText("foreColor", name === "none" ? getComputedStyle($("c-body")).color : name);
}

/** A formatting command from the menu bar on the text being written (an HTML message only: plain
 *  text has no formatting, and says so). */
function formatText(cmd, value) {
  if (state.plain && cmd !== "formatBlock" && cmd !== "outdent") { say("Plain text has no formatting: switch it to HTML first (Format ▸ HTML)."); return; }
  if (!$("c-body").contains(document.activeElement) && document.activeElement !== $("c-body")) $("c-body").focus();
  document.execCommand(cmd, false, value);
  state.dirty = true;
}

$("c-popout").hidden = !embedded;
$("c-popout").addEventListener("click", popOut);
$("c-send").addEventListener("click", send);
$("c-later").addEventListener("click", showLater);
$("c-later-go").addEventListener("click", queueLater);
$("c-later-hour").addEventListener("click", () => { $("c-later-at").value = localInput(new Date(Date.now() + 3600_000)); });
$("c-later-morning").addEventListener("click", () => {
  const d = new Date();
  d.setDate(d.getDate() + 1);
  d.setHours(8, 0, 0, 0);
  $("c-later-at").value = localInput(d);
});
$("c-save").addEventListener("click", save);
$("c-attach").addEventListener("click", attach);
/** (the Attach button's own action, from the check before sending) */
function attach_() { $("c-attach").click(); }
$("c-separately").addEventListener("change", () => { state.dirty = true; });
$("c-sign").addEventListener("change", () => { state.dirty = true; });
$("c-encrypt").addEventListener("change", () => { state.dirty = true; });

// S/MIME: a new message starts signed and / or encrypted as Settings ▸ Privacy and security ▸
// Certificates says (both off until chosen)
async function smimeDefaults() {
  try {
    const d = JSON.parse((await invoke("setting", { key: "smime" })) || "{}") || {};
    $("c-sign").checked = !!d.sign;
    $("c-encrypt").checked = !!d.encrypt;
  } catch { /* none chosen */ }
}
$("c-link").addEventListener("click", async () => {
  // (the question takes the focus: the text chosen for the link is put back first)
  const sel = window.getSelection();
  const range = sel.rangeCount ? sel.getRangeAt(0).cloneRange() : null;
  const url = await askText("Add a link", "Link to (web address):", "https://", "Add link");
  if (!url) return;
  if (range) { sel.removeAllRanges(); sel.addRange(range); }
  document.execCommand("createLink", false, url);
});
for (const b of document.querySelectorAll("[data-cmd]")) {
  b.addEventListener("mousedown", (e) => e.preventDefault()); // keep the selection in the text
  b.addEventListener("click", () => document.execCommand(b.dataset.cmd));
}
for (const id of ["c-to", "c-cc", "c-bcc", "c-subject", "c-body"]) $(id).addEventListener("input", () => { state.dirty = true; });
$("c-subject").addEventListener("input", () => setTitle($("c-subject").value));

// menu commands meant for this window only (File ▸ Save Draft, Message ▸ Send Immediately /
// Attach File, Close); a message inside the main window gets them from it
if (!embedded) {
  TAURI.webviewWindow.getCurrentWebviewWindow().listen("menu", (e) => window.composeAction(e.payload));
}
// the menu bar's shortcuts taken by the page (menukeys.js: on Windows the web view kept them, so
// Ctrl+S, Ctrl+E, Ctrl+H… never came while writing); inside the main window, they go to it, which
// sends this message's own on to it (runMenu: activeComposer)
const COMPOSE_COMMANDS = new Set(["send", "save", "attach", "close", "send-later", "pop-out", "select-all", "undo", "redo", "paste-plain", "transfer", "find-text", "find-again", "find-previous", "check-spelling"]);
window.watchMenuKeys?.((id) => {
  if (embedded && !COMPOSE_COMMANDS.has(id)) {
    try { window.parent.runMenu?.(id); } catch { /* (no main window) */ }
  } else window.composeAction(id);
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && !e.defaultPrevented && !$("c-spell-box").open && suggest.box?.hidden !== false) close();
});

// ------------------------------------------------------------------ undo and redo

/** The message text's own undo history. The web view's own undo was lost whenever Eleonora changed the text
 *  itself (a signature, the quoted original, a pasted picture), and Ctrl+Z went through the menu
 *  bar, which could send it to another window's search box. So the text keeps its own steps: one
 *  for each word typed, one before every deletion of a selection, cut, paste, drop, or format
 *  change, and one after a pause; Ctrl+Z / Ctrl+Y / Ctrl+Shift+Z are handled here first, and the
 *  menu's Undo / Redo use the same steps. The To, Cc, Bcc, and Subject fields keep their own. */
const textHistory = (() => {
  const body = $("c-body");
  const back = [];
  const ahead = [];
  const LIMIT = 300;
  let last = 0; // when the last step was kept
  let lastKind = "";
  let keyAt = 0; // a key did it: the menu's copy of the same key is left alone
  let lastEditor = body;

  /** Where the caret is, as a count of characters into the text (and the selection's end). */
  function caret() {
    const sel = document.getSelection();
    if (!sel || !sel.rangeCount || !body.contains(sel.anchorNode)) return null;
    const r = sel.getRangeAt(0);
    const count = (node, offset) => {
      const range = document.createRange();
      range.setStart(body, 0);
      try { range.setEnd(node, offset); } catch { return 0; }
      return range.toString().length;
    };
    return { start: count(r.startContainer, r.startOffset), end: count(r.endContainer, r.endOffset) };
  }

  function placeCaret(at) {
    if (!at) { body.focus(); return; }
    const walker = document.createTreeWalker(body, NodeFilter.SHOW_TEXT);
    const find = (want) => {
      let seen = 0, node;
      while ((node = walker.nextNode())) {
        if (seen + node.length >= want) return [node, want - seen];
        seen += node.length;
      }
      return [body, body.childNodes.length];
    };
    const [sn, so] = find(at.start);
    walker.currentNode = body;
    const [en, eo] = find(at.end);
    const range = document.createRange();
    try { range.setStart(sn, so); range.setEnd(en, eo); } catch { return; }
    body.focus();
    const sel = document.getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
  }

  const snapshot = () => ({ html: body.innerHTML, at: caret() });

  /** Keeps the text as it is now as a step back (unless it's the same as the last one). */
  function keep() {
    const now = snapshot();
    if (back.length && back[back.length - 1].html === now.html) return;
    back.push(now);
    if (back.length > LIMIT) back.shift();
    ahead.length = 0;
    last = Date.now();
  }

  function restore(step) {
    restoring = true;
    body.innerHTML = step.html;
    placeCaret(step.at);
    state.dirty = true;
    body.dispatchEvent(new Event("input", { bubbles: true }));
  }

  function undo() {
    const now = snapshot();
    // the newest step may be the text as it is (kept just before a change that didn't come)
    while (back.length && back[back.length - 1].html === now.html) back.pop();
    const step = back.pop();
    if (!step) { say("Nothing to undo in the message text."); return; }
    ahead.push(now);
    restore(step);
    lastKind = "";
  }

  function redo() {
    const step = ahead.pop();
    if (!step) { say("Nothing to redo."); return; }
    back.push(snapshot());
    restore(step);
    lastKind = "";
  }

  // a step before each change worth its own: words, deletions of a selection, pastes, formats
  body.addEventListener("beforeinput", (e) => {
    const t = e.inputType || "";
    userEdit = true;
    if (t === "historyUndo" || t === "historyRedo") {
      userEdit = false;
      e.preventDefault();
      (t === "historyUndo" ? undo : redo)();
      return;
    }
    const sel = document.getSelection();
    const selected = sel && !sel.isCollapsed;
    const kind = t.startsWith("delete") ? "delete" : t.startsWith("format") ? "format" : t;
    const wordStart = t === "insertText" && /\s/.test(lastChar) && e.data && !/\s/.test(e.data[0]);
    if (selected || kind !== lastKind || wordStart || Date.now() - last > 1500 || /paste|drop|Cut|Replacement|Link|format/i.test(t)) keep();
    lastKind = kind;
    lastChar = t === "insertText" && e.data ? e.data.slice(-1) : t.startsWith("insert") ? " " : lastChar;
  });
  let lastChar = " ";
  // the text changed by Eleonora itself (Paste as Plain Text, a picture, a signature swapped):
  // the text before it is a step of its own (never the empty message before the window filled
  // it). `shadow` is the text as last seen, `userEdit` marks a change the person typed.
  let shadow = body.innerHTML;
  let userEdit = false;
  let restoring = false;
  const watch = new MutationObserver(() => {
    const now = body.innerHTML;
    if (!restoring && !userEdit && shadow !== now && shadow.trim() && (!back.length || back[back.length - 1].html !== shadow)) {
      back.push({ html: shadow, at: null });
      if (back.length > LIMIT) back.shift();
      ahead.length = 0;
      last = 0;
    }
    shadow = now;
    userEdit = false;
    restoring = false;
  });
  watch.observe(body, { childList: true, subtree: true, characterData: true });

  document.addEventListener("focusin", (e) => {
    const t = e.target;
    if (t === body || t.tagName === "INPUT" || t.tagName === "TEXTAREA") lastEditor = t;
  });

  /** Undo (-1) or Redo (1) where the cursor is, or was last: the text's own steps, a field's own. */
  function act(dir) {
    const at = body.contains(document.activeElement) || document.activeElement === body ? body : (["INPUT", "TEXTAREA"].includes(document.activeElement?.tagName) ? document.activeElement : lastEditor);
    if (at === body) { dir < 0 ? undo() : redo(); return; }
    at.focus();
    document.execCommand(dir < 0 ? "undo" : "redo");
  }

  // the keys, here first (whatever the menu bar does with them)
  document.addEventListener("keydown", (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    const k = e.key.toLowerCase();
    const dir = k === "z" ? (e.shiftKey ? 1 : -1) : k === "y" && !e.shiftKey ? 1 : 0;
    if (!dir) return;
    e.preventDefault();
    e.stopPropagation();
    keyAt = Date.now();
    act(dir);
  }, true);

  return {
    keep,
    /** The menu's Undo / Redo: the same, unless a key in this window just did it. */
    fromMenu(dir) {
      if (Date.now() - keyAt < 500) return;
      act(dir);
    },
  };
})();

start();

// Bold / Italic / Underline / Strikethrough / Highlight say whether they're on where the cursor
// is (screen readers hear "Bold, toggle button, pressed")
document.addEventListener("selectionchange", () => {
  for (const b of document.querySelectorAll("button[data-cmd][aria-pressed]")) {
    let on = false;
    try { on = document.queryCommandState(b.dataset.cmd); } catch { /* (none) */ }
    b.setAttribute("aria-pressed", String(on));
  }
  $("c-highlight").setAttribute("aria-pressed", String(highlighted()));
});

// ------------------------------------------------------------------ strikethrough, highlight,
// and the right-click menu

const HIGHLIGHT = "#ffef5e";

/** Whether the text where the cursor is has a highlight (a background color of its own). */
function highlighted() {
  const sel = getSelection();
  let node = sel.rangeCount ? sel.getRangeAt(0).startContainer : null;
  if (node?.nodeType === 3) node = node.parentElement;
  const body = $("c-body");
  while (node && node !== body && body.contains(node)) {
    if (node.tagName === "MARK") return true;
    const bg = node.style?.backgroundColor;
    if (bg && bg !== "transparent" && bg !== "initial" && bg !== "inherit" && !/rgba\(\s*0,\s*0,\s*0,\s*0\s*\)/.test(bg)) return true;
    node = node.parentElement;
  }
  return false;
}

/** Highlights the text chosen, or takes the highlight off when it has one. */
function toggleHighlight() {
  if (state.plain) return;
  document.execCommand("styleWithCSS", false, true);
  const off = highlighted();
  document.execCommand("hiliteColor", false, off ? "transparent" : HIGHLIGHT);
  document.execCommand("styleWithCSS", false, false);
  state.dirty = true;
  $("c-highlight").setAttribute("aria-pressed", String(!off));
}
$("c-highlight").addEventListener("mousedown", (e) => e.preventDefault()); // keep the selection in the text
$("c-highlight").addEventListener("click", toggleHighlight);

// ------------------------------------------------------------------ font, size, and color. The
// buttons change the text chosen (or what's typed next); the defaults (Settings ▸ Font for new
// messages, setting "compose-font") are what the whole message starts in, sent as one <div>
// around it, which a draft opened again takes off.
let fontDefaults = {};
const FONT_MARK = "data-eleonora-font";

function withFont(html) {
  html = html.replace(/\u200b/g, "");
  const css = mailFontCss(fontDefaults);
  return css && !state.plain ? `<div ${FONT_MARK}="" style="${css.replace(/"/g, "'")}">${html}</div>` : html;
}
function withoutFont(html) {
  const box = document.createElement("div");
  box.innerHTML = html;
  const only = box.children.length === 1 && box.firstElementChild;
  return only && only.hasAttribute(FONT_MARK) ? only.innerHTML : html;
}

/** The defaults shown in the text being written. */
function applyFontDefaults() {
  const body = $("c-body");
  body.style.fontFamily = fontDefaults.family || "";
  body.style.fontSize = Number(fontDefaults.size) > 7 ? `${fontDefaults.size}pt` : "";
  body.style.color = fontDefaults.color || "";
  showFontAtCaret();
}
async function loadFontDefaults() {
  try { fontDefaults = JSON.parse((await invoke("setting", { key: "compose-font" })) || "{}") || {}; } catch { fontDefaults = {}; }
  applyFontDefaults();
}

/** A command on the text chosen, as CSS (spans rather than <font>). The font, size, and color
 *  menus keep the selection in the text (a press on them never takes it), so this works on
 *  what's chosen, or on what's typed next. */
function styleText(command, value) {
  if (state.plain) return;
  $("c-body").focus();
  document.execCommand("styleWithCSS", false, true);
  document.execCommand(command, false, value);
  document.execCommand("styleWithCSS", false, false);
  state.dirty = true;
  showFontAtCaret();
}

/** A size in points on the text chosen (the browser's own command knows only sizes 1 to 7: the
 *  words are given size 7, which is then turned into points). Nothing chosen: what's typed next. */
function setFontSizePt(pt) {
  if (state.plain) return;
  const body = $("c-body");
  body.focus();
  const sel = getSelection();
  if (!sel.rangeCount || !body.contains(sel.anchorNode)) return;
  if (sel.isCollapsed) {
    // (a place to type into, at that size; the empty mark is taken out when sending)
    const span = document.createElement("span");
    span.style.fontSize = `${pt}pt`;
    span.textContent = "\u200b";
    const r = sel.getRangeAt(0);
    r.insertNode(span);
    r.setStart(span.firstChild, 1);
    r.collapse(true);
    sel.removeAllRanges();
    sel.addRange(r);
  } else {
    document.execCommand("styleWithCSS", false, true);
    document.execCommand("fontSize", false, "7");
    document.execCommand("styleWithCSS", false, false);
    for (const e of body.querySelectorAll('span[style*="xxx-large"], font[size="7"]')) {
      if (e.tagName === "FONT") { e.removeAttribute("size"); }
      e.style.fontSize = `${pt}pt`;
    }
  }
  state.dirty = true;
  showFontAtCaret();
}

/** The font and size where the cursor is, shown on the two menu buttons. */
function showFontAtCaret() {
  const sel = getSelection();
  const node = sel.rangeCount && $("c-body").contains(sel.anchorNode) ? sel.anchorNode : $("c-body");
  const at = node.nodeType === 1 ? node : node.parentElement;
  const cs = getComputedStyle(at);
  const first = (f) => f.split(",")[0].replace(/['"]/g, "").trim().toLowerCase();
  const font = MAIL_FONTS.find(([, family]) => family && first(family) === first(cs.fontFamily));
  const fontLabel = $("c-font").querySelector(".c-menu-label");
  fontLabel.textContent = font ? font[0] : "Default";
  fontLabel.style.fontFamily = font ? font[1] : "";
  const pt = Math.round(parseFloat(cs.fontSize) * 0.75 * 2) / 2;
  $("c-size").querySelector(".c-menu-label").textContent = String(pt);
}

/** A toolbar menu (font, size): a button that opens a list; a press never takes the selection
 *  from the text, so the choice applies to the words chosen. */
function toolbarMenu(button, items, pick) {
  const menu = document.createElement("div");
  menu.className = "c-menu-list";
  menu.setAttribute("role", "menu");
  menu.hidden = true;
  document.body.append(menu);
  const close = () => { menu.hidden = true; button.setAttribute("aria-expanded", "false"); };
  for (const it of items) {
    const b = document.createElement("button");
    b.type = "button";
    b.setAttribute("role", "menuitem");
    b.textContent = it.label;
    if (it.family) b.style.fontFamily = it.family;
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("click", () => { close(); pick(it.value); });
    menu.append(b);
  }
  button.addEventListener("mousedown", (e) => e.preventDefault());
  button.addEventListener("click", () => {
    if (!menu.hidden) { close(); return; }
    document.querySelectorAll(".c-menu-list").forEach((m) => { m.hidden = true; });
    menu.hidden = false;
    button.setAttribute("aria-expanded", "true");
    const r = button.getBoundingClientRect();
    menu.style.left = `${Math.max(4, Math.min(r.left, innerWidth - menu.offsetWidth - 8))}px`;
    menu.style.top = `${r.bottom + 2}px`;
    menu.style.maxHeight = `${Math.max(120, innerHeight - r.bottom - 12)}px`;
  });
  menu.addEventListener("keydown", (e) => {
    const all = [...menu.querySelectorAll("button")];
    const at = all.indexOf(document.activeElement);
    if (e.key === "Escape") { e.preventDefault(); close(); $("c-body").focus(); }
    else if (e.key === "ArrowDown") { e.preventDefault(); all[(at + 1) % all.length].focus(); }
    else if (e.key === "ArrowUp") { e.preventDefault(); all[(at - 1 + all.length) % all.length].focus(); }
  });
  button.addEventListener("keydown", (e) => {
    if (e.key === "ArrowDown" && !menu.hidden) { e.preventDefault(); menu.querySelector("button")?.focus(); }
  });
  document.addEventListener("mousedown", (e) => { if (!menu.hidden && !menu.contains(e.target) && !button.contains(e.target)) close(); });
}

toolbarMenu($("c-font"), MAIL_FONTS.map(([label, family]) => ({ label, family, value: family })),
  (family) => styleText("fontName", family || fontDefaults.family || "inherit"));
toolbarMenu($("c-size"), MAIL_SIZES.map((pt) => ({ label: String(pt), value: pt })), (pt) => setFontSizePt(pt));
loadFontDefaults();
window.__TAURI__?.event?.listen?.("compose-font", () => loadFontDefaults());
document.addEventListener("selectionchange", () => { if ($("c-body").contains(getSelection().anchorNode)) showFontAtCaret(); });

// the color menu: the usual colors, Automatic, and More Colors… (the system's color picker)
(() => {
  const menu = $("c-colors");
  const button = $("c-color");
  const close = () => { menu.hidden = true; button.setAttribute("aria-expanded", "false"); };
  // the words chosen when the menu opened: put back before each color (the color picker's own
  // window takes the focus, and the text it colors must stay the same)
  let saved = null;
  const remember = () => {
    const sel = getSelection();
    saved = sel.rangeCount && $("c-body").contains(sel.anchorNode) ? sel.getRangeAt(0).cloneRange() : null;
  };
  const color = (c) => {
    const body = $("c-body");
    body.focus();
    if (saved) { const sel = getSelection(); sel.removeAllRanges(); sel.addRange(saved.cloneRange()); }
    styleText("foreColor", c || fontDefaults.color || "inherit");
    // (the same words stay chosen for the next color)
    const sel = getSelection();
    if (sel.rangeCount && body.contains(sel.anchorNode)) saved = sel.getRangeAt(0).cloneRange();
    button.querySelector(".c-color-mark").style.borderBottomColor = c || "currentColor";
  };
  const pick = (c) => { close(); color(c); };
  for (const [name, color] of MAIL_COLORS) {
    const b = document.createElement("button");
    b.type = "button";
    b.className = color ? "c-swatch" : "c-swatch c-swatch-auto";
    b.setAttribute("role", "menuitem");
    b.title = name;
    b.setAttribute("aria-label", name);
    if (color) b.style.background = color; else b.textContent = "Automatic";
    b.addEventListener("mousedown", (e) => e.preventDefault());
    b.addEventListener("click", () => pick(color));
    menu.append(b);
  }
  const more = document.createElement("label");
  more.className = "c-swatch-more";
  more.textContent = "More Colors… ";
  const input = document.createElement("input");
  input.type = "color";
  input.setAttribute("aria-label", "More colors");
  // the color shows on the words while it's being chosen in the picker, not only once it closes
  input.addEventListener("input", () => color(input.value));
  input.addEventListener("change", () => pick(input.value));
  more.append(input);
  menu.append(more);
  button.addEventListener("mousedown", (e) => e.preventDefault());
  button.addEventListener("click", () => {
    menu.hidden = !menu.hidden;
    button.setAttribute("aria-expanded", String(!menu.hidden));
    if (menu.hidden) return;
    remember();
    const r = button.getBoundingClientRect();
    menu.style.left = `${Math.max(4, Math.min(r.left, innerWidth - menu.offsetWidth - 8))}px`;
    menu.style.top = `${r.bottom + 2}px`;
    menu.querySelector("button")?.focus();
  });
  menu.addEventListener("keydown", (e) => { if (e.key === "Escape") { e.preventDefault(); close(); $("c-body").focus(); } });
  document.addEventListener("mousedown", (e) => { if (!menu.hidden && !menu.contains(e.target) && !button.contains(e.target)) close(); });
})();

// the keys (Word's and Outlook's have none for these; Gmail's Ctrl+Shift+X is strikethrough)
// Tab while writing:
// in a list it indents the item, else it puts in spaces up to the next tab stop (every 4
// characters on the line), as classic Eudora's message window did, never leaving the text.
// Shift+Tab outdents a list item, and elsewhere still moves back out of the text, so the
// keyboard can always leave it (Ctrl+Tab / Ctrl+F6 go to the next window).
/** Word completion and emoji (Pandora's, and a name offers emoji (↑ ↓ and Enter or Tab
 *  pick one, Esc closes). Settings ▸ Writing ▸ Word completion and emoji turns each off
 *  (`writing-help`, read when the window opens). */
const helper = { words: [], on: { words: true, emoji: true, blank_lines: true }, box: null, items: [], pick: 0, kind: "", start: null };
(async () => {
  try { helper.on = { ...helper.on, ...(JSON.parse((await invoke("setting", { key: "writing-help" })) || "{}") || {}) }; } catch { /* (both on) */ }
  if (helper.on.words) helper.words = await invoke("writing_words").catch(() => []);
})();
function helperClose() {
  helper.box?.remove();
  helper.box = null;
  helper.items = [];
  helper.kind = "";
}
/** The text before the caret in its text node, and that node. */
function beforeCaret() {
  const sel = window.getSelection();
  if (!sel?.rangeCount || !sel.isCollapsed) return null;
  const node = sel.anchorNode;
  if (node?.nodeType !== 3 || !$("c-body").contains(node)) return null;
  return { node, offset: sel.anchorOffset, text: node.data.slice(0, sel.anchorOffset) };
}
function helperShow(kind, items, startOffset, node) {
  helperClose();
  if (!items.length) return;
  helper.kind = kind;
  helper.items = items;
  helper.pick = 0;
  helper.start = { node, offset: startOffset };
  const box = document.createElement("div");
  box.className = "c-helper";
  box.setAttribute("role", "listbox");
  box.setAttribute("aria-label", kind === "emoji" ? tx("Emoji") : tx("Word completion"));
  items.forEach((it, i) => {
    const o = document.createElement("div");
    o.className = "c-helper-item" + (i === 0 ? " on" : "");
    o.setAttribute("role", "option");
    o.textContent = kind === "emoji" ? `${it[1]}  :${it[0]}:` : `${it}  (Tab)`;
    o.addEventListener("mousedown", (e) => { e.preventDefault(); helper.pick = i; helperTake(); });
    box.append(o);
  });
  const sel = window.getSelection();
  const r = sel.getRangeAt(0).getBoundingClientRect();
  box.style.left = `${Math.max(4, r.left)}px`;
  box.style.top = `${r.bottom + 4}px`;
  document.body.append(box);
  helper.box = box;
}
function helperTake() {
  const it = helper.items[helper.pick];
  const sel = window.getSelection();
  if (!it || !sel?.rangeCount) { helperClose(); return; }
  const here = beforeCaret();
  if (!here || here.node !== helper.start.node) { helperClose(); return; }
  const r = document.createRange();
  r.setStart(here.node, helper.start.offset);
  r.setEnd(here.node, here.offset);
  sel.removeAllRanges();
  sel.addRange(r);
  document.execCommand("insertText", false, helper.kind === "emoji" ? it[1] : it);
  state.dirty = true;
  helperClose();
}
$("c-body").addEventListener("input", () => {
  const here = beforeCaret();
  if (!here) { helperClose(); return; }
  const emoji = helper.on.emoji && here.text.match(/(?:^|\s):([a-z0-9_+-]{2,})$/i);
  if (emoji) { helperShow("emoji", emojiFor(emoji[1]), here.offset - emoji[1].length - 1, here.node); return; }
  const word = helper.on.words && helper.words.length && here.text.match(/(?:^|[^\p{L}'-])([\p{L}][\p{L}'-]{2,})$/u);
  if (word) {
    const typed = word[1].toLowerCase();
    const found = helper.words.find((w) => w.length > typed.length + 1 && w.toLowerCase().startsWith(typed));
    if (found) {
      // (keeps the capital the word was started with)
      const shown = word[1][0] === word[1][0].toUpperCase() ? found[0].toUpperCase() + found.slice(1) : found;
      helperShow("word", [shown], here.offset - word[1].length, here.node);
      return;
    }
  }
  helperClose();
});
$("c-body").addEventListener("keydown", (e) => {
  if (!helper.box) return;
  if (e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); helperClose(); return; }
  if (e.key === "Tab" && !e.shiftKey && !e.ctrlKey && !e.altKey) { e.preventDefault(); e.stopImmediatePropagation(); helperTake(); return; }
  if (helper.kind === "emoji" && e.key === "Enter") { e.preventDefault(); e.stopImmediatePropagation(); helperTake(); return; }
  if (helper.kind === "emoji" && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
    e.preventDefault();
    e.stopImmediatePropagation();
    helper.pick = (helper.pick + (e.key === "ArrowDown" ? 1 : -1) + helper.items.length) % helper.items.length;
    helper.box.querySelectorAll(".c-helper-item").forEach((o, i) => o.classList.toggle("on", i === helper.pick));
    return;
  }
}, { capture: true });
$("c-body").addEventListener("blur", () => setTimeout(helperClose, 150));

const TAB_STOP = 4;
$("c-body").addEventListener("keydown", (e) => {
  if (e.key !== "Tab" || e.ctrlKey || e.metaKey || e.altKey) return;
  const sel = window.getSelection();
  const at = sel?.anchorNode;
  const inList = !state.plain && at && (at.nodeType === 1 ? at : at.parentElement)?.closest?.("li");
  if (e.shiftKey) {
    if (inList) { e.preventDefault(); document.execCommand("outdent"); state.dirty = true; }
    return;
  }
  e.preventDefault();
  if (inList) { document.execCommand("indent"); state.dirty = true; return; }
  // the column the caret is at on its line, for the next tab stop
  let column = 0;
  if (sel && sel.rangeCount) {
    const r = sel.getRangeAt(0).cloneRange();
    const block = (at?.nodeType === 1 ? at : at?.parentElement)?.closest?.("div, p, li, blockquote, td") || $("c-body");
    r.setStart(block, 0);
    const before = r.toString();
    column = before.length - (before.lastIndexOf("\n") + 1);
  }
  const spaces = TAB_STOP - (column % TAB_STOP);
  // (no-break spaces where they'd otherwise fold into one)
  document.execCommand("insertText", false, " ".repeat(spaces));
  state.dirty = true;
});

$("c-body").addEventListener("keydown", (e) => {
  if (!(e.ctrlKey || e.metaKey) || !e.shiftKey || e.altKey || state.plain) return;
  const key = e.key.toLowerCase();
  if (key === "x") { e.preventDefault(); document.execCommand("strikeThrough"); state.dirty = true; }
  else if (key === "h") { e.preventDefault(); toggleHighlight(); }
});

/** The right-click menu in the text: cut, copy, paste, and every formatting the toolbar has.
 *  From the keyboard: Shift+F10 or the Menu key. Plain text: the formatting rests. */
const textMenu = $("c-menu");
function closeTextMenu() {
  if (textMenu.hidden) return;
  textMenu.hidden = true;
  $("c-body").focus();
}
function menuItem(label, key, act, enabled = true, pressed = null) {
  const b = el("button", "", label);
  b.type = "button";
  b.setAttribute("role", pressed === null ? "menuitem" : "menuitemcheckbox");
  if (pressed !== null) { b.setAttribute("aria-checked", String(pressed)); b.textContent = `${pressed ? "✓ " : ""}${label}`; }
  if (key) b.append(el("span", "c-menu-key", key));
  b.disabled = !enabled;
  b.addEventListener("mousedown", (e) => e.preventDefault()); // keep the selection
  b.addEventListener("click", async () => { textMenu.hidden = true; $("c-body").focus(); await act(); state.dirty = true; });
  return b;
}
/** Paste as Plain Text: the clipboard's words only, in the formatting where the cursor is. */
async function pastePlain() {
  // Eleonora reads the clipboard itself: the web view refuses the page from a menu, so the
  // web's own reading is only the fallback
  try {
    const clip = await invoke("clipboard_read");
    if (clip?.text != null) { document.execCommand("insertText", false, pastedText(clip.text)); return; }
  } catch { /* (another system: the web's own below) */ }
  try { document.execCommand("insertText", false, pastedText(await navigator.clipboard.readText())); return; } catch { /* (not allowed) */ }
  say("Paste as plain text with Ctrl+Shift+V: Eleonora wasn't allowed to read the clipboard from the menu.", true);
}
// Ctrl+Shift+V in the text: the next paste comes in as its words only (where the menu bar
// doesn't take the key; where it does, it arrives as "transfer" below)
let plainNext = false;
document.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === "v") {
    plainNext = true;
    setTimeout(() => { plainNext = false; }, 1000);
  }
}, true);

/** Pasted words, their blank lines tidied when that's on. */
const pastedText = (t) => (helper.on.blank_lines !== false ? tidyText(t) : t);
const pastedHtml = (h) => (helper.on.blank_lines !== false ? tidyHtml(h) ?? h : h);

/** A data: address's file for attaching ({name, mime, data}), as a pasted picture is named. */
function pictureFile(url, i) {
  const mime = url.slice(5, url.indexOf(";")) || "image/png";
  const when = new Date().toLocaleString("en-US").replace(/[/:,]/g, "-");
  return { name: `Pasted picture ${when}${i ? ` (${i + 1})` : ""}.${(mime.split("/")[1] || "png").replace("jpeg", "jpg")}`, mime, data: url.split(",")[1] || "" };
}
/** Copied HTML that is only pictures (a picture copied from a web page): no words in it. */
function onlyPictures(html) {
  const t = document.createElement("template");
  t.innerHTML = html;
  return !t.content.textContent.trim() && !!t.content.querySelector("img");
}

// Paste from a menu (the right-click menu, Edit ▸ Paste): Eleonora reads the clipboard itself, as
// Ctrl+V would paste it: copied files attach (pictures go into the text), a picture goes into the
// text, else the formatted text, else the words
async function pasteFromMenu() {
  const inBody = $("c-body").contains(document.activeElement) || $("c-body") === document.activeElement;
  try {
    const files = await invoke("clipboard_files_read");
    if (files.length) {
      const pictures = inBody ? files.filter((f) => f.mime.startsWith("image/")) : [];
      const others = files.filter((f) => !pictures.includes(f));
      if (others.length) {
        state.files.push(...others);
        state.dirty = true;
        renderFiles();
        say(`${others.length === 1 ? "1 file" : `${others.length} files`} attached.`);
      }
      if (pictures.length) {
        await placePictures(pictures.map((f) => `data:${f.mime};base64,${f.data}`), () => {
          state.files.push(...pictures);
          state.dirty = true;
          renderFiles();
        });
      }
      return;
    }
  } catch (err) {
    if (String(err).includes("couldn't be read")) { say(String(err), true); return; }
    /* (another system: the rest below) */
  }
  try {
    const clip = await invoke("clipboard_read");
    if (clip?.picture && (!clip.html || onlyPictures(clip.html))) {
      if (inBody) await placePictures([clip.picture], () => { state.files.push(pictureFile(clip.picture, 0)); state.dirty = true; renderFiles(); });
      else { state.files.push(pictureFile(clip.picture, 0)); state.dirty = true; renderFiles(); say("Picture attached."); }
      return;
    }
    if (clip?.html && !state.plain) { document.execCommand("insertHTML", false, pastedHtml(clip.html)); return; }
    if (clip?.text != null) { document.execCommand("insertText", false, pastedText(clip.text)); return; }
  } catch { /* (another system: the web's own below) */ }
  try {
    const items = await navigator.clipboard.read();
    for (const item of items) {
      if (item.types.includes("text/html") && !state.plain) {
        const html = await (await item.getType("text/html")).text();
        document.execCommand("insertHTML", false, pastedHtml(html));
        return;
      }
      if (item.types.includes("text/plain")) {
        document.execCommand("insertText", false, pastedText(await (await item.getType("text/plain")).text()));
        return;
      }
    }
  } catch {
    try { document.execCommand("insertText", false, await navigator.clipboard.readText()); return; } catch { /* (not allowed) */ }
  }
  say("Paste with Ctrl+V: Eleonora wasn't allowed to read the clipboard from the menu.", true);
}
/** The word under the pointer in the message text: its text node and where it starts and ends,
 *  or null (not on a word). Letters, marks, digits, and apostrophes inside a word count. */
function wordAt(x, y) {
  let node, offset;
  if (document.caretPositionFromPoint) {
    const p = document.caretPositionFromPoint(x, y);
    if (p) { node = p.offsetNode; offset = p.offset; }
  } else if (document.caretRangeFromPoint) {
    const r = document.caretRangeFromPoint(x, y);
    if (r) { node = r.startContainer; offset = r.startOffset; }
  }
  if (!node || node.nodeType !== Node.TEXT_NODE || !$("c-body").contains(node)) return null;
  const text = node.nodeValue;
  const inWord = (c) => /[\p{L}\p{M}\p{N}'’]/u.test(c);
  let start = offset;
  let end = offset;
  while (start > 0 && inWord(text[start - 1])) start -= 1;
  while (end < text.length && inWord(text[end])) end += 1;
  // (apostrophes at either end belong to quotes, not the word)
  while (start < end && /['’]/.test(text[start])) start += 1;
  while (end > start && /['’]/.test(text[end - 1])) end -= 1;
  if (end <= start || !/\p{L}/u.test(text.slice(start, end))) return null;
  return { node, start, end, word: text.slice(start, end) };
}

/** A right-click on a misspelled word (the red wavy line) offers the spell checker's suggestions
 *  first,
 *  then the usual menu; a suggestion replaces the word, and Undo takes it back. */
async function spellingAt(e) {
  const at = wordAt(e.clientX, e.clientY);
  if (!at || spelling.ignored.has(at.word.toLowerCase())) return null;
  let found;
  try {
    const language = await spellLanguage();
    [found] = await invoke("spell_check", { texts: [at.word], language: language || null });
  } catch { return null; }
  const m = found?.find((f) => f.word === at.word) || found?.[0];
  if (!m) return null;
  const replace = (to) => () => {
    // (the word may have moved if the text changed meanwhile: only replaced while it's still there)
    if (at.node.nodeValue.slice(at.start, at.end) !== at.word) { say("The word changed before the suggestion was chosen.", true); return; }
    const r = document.createRange();
    r.setStart(at.node, at.start);
    r.setEnd(at.node, at.end);
    const sel = getSelection();
    sel.removeAllRanges();
    sel.addRange(r);
    document.execCommand("insertText", false, to);
  };
  const items = m.suggestions.slice(0, 7).map((w) => {
    const b = menuItem(w, "", replace(w));
    b.classList.add("c-menu-suggestion");
    return b;
  });
  if (!items.length) items.push(menuItem("No spelling suggestions", "", () => {}, false));
  items.push(
    menuItem(`Ignore “${at.word}”`, "", () => { spelling.ignored.add(at.word.toLowerCase()); say(`“${at.word}” is ignored in this message.`); }),
    menuItem("Add to Dictionary", "", async () => {
      try { await invoke("spell_add", { word: at.word }); spelling.ignored.add(at.word.toLowerCase()); say(`“${at.word}” added to the dictionary.`); }
      catch (err) { say(`Adding the word: ${err}`, true); }
    }),
    el("hr"),
  );
  return items;
}

$("c-body").addEventListener("contextmenu", async (e) => {
  e.preventDefault();
  const suggestions = await spellingAt(e);
  const sel = getSelection();
  const chosen = sel.rangeCount && !sel.isCollapsed;
  const rich = !state.plain;
  const on = (cmd) => { try { return document.queryCommandState(cmd); } catch { return false; } };
  textMenu.replaceChildren(
    menuItem("Cut", "Ctrl+X", () => document.execCommand("cut"), chosen),
    menuItem("Copy", "Ctrl+C", () => document.execCommand("copy"), chosen),
    menuItem("Paste", "Ctrl+V", pasteFromMenu),
    menuItem("Paste as Plain Text", "Ctrl+Shift+V", pastePlain),
    el("hr"),
    menuItem("Bold", "Ctrl+B", () => document.execCommand("bold"), rich, on("bold")),
    menuItem("Italic", "Ctrl+I", () => document.execCommand("italic"), rich, on("italic")),
    menuItem("Underline", "Ctrl+U", () => document.execCommand("underline"), rich, on("underline")),
    menuItem("Strikethrough", "Ctrl+Shift+X", () => document.execCommand("strikeThrough"), rich, on("strikeThrough")),
    menuItem("Highlight", "Ctrl+Shift+H", toggleHighlight, rich, highlighted()),
    el("hr"),
    menuItem("Bulleted List", "", () => document.execCommand("insertUnorderedList"), rich, on("insertUnorderedList")),
    menuItem("Numbered List", "", () => document.execCommand("insertOrderedList"), rich, on("insertOrderedList")),
    menuItem("Make Hyperlink…", "", () => $("c-link").click(), rich && chosen),
    menuItem("Remove Formatting", "", () => { document.execCommand("removeFormat"); document.execCommand("unlink"); }, rich && chosen),
    el("hr"),
    menuItem("Select All", "Ctrl+A", () => document.execCommand("selectAll")),
    menuItem("Check Spelling", "Ctrl+6", () => $("c-spell").click()),
  );
  if (state.plain) textMenu.append(el("hr"), menuItem("Switch to HTML to format…", "", () => chooseFormat(false)));
  if (suggestions) textMenu.prepend(...suggestions);
  textMenu.hidden = false;
  const { innerWidth, innerHeight } = window;
  textMenu.style.left = `${Math.max(4, Math.min(e.clientX, innerWidth - textMenu.offsetWidth - 8))}px`;
  textMenu.style.top = `${Math.max(4, Math.min(e.clientY, innerHeight - textMenu.offsetHeight - 8))}px`;
  textMenu.querySelector("button:not(:disabled)")?.focus();
});
// arrows move in the menu, Esc closes it, a click elsewhere closes it
textMenu.addEventListener("keydown", (e) => {
  const items = [...textMenu.querySelectorAll("button:not(:disabled)")];
  const i = items.indexOf(document.activeElement);
  if (e.key === "ArrowDown") { e.preventDefault(); items[(i + 1) % items.length]?.focus(); }
  else if (e.key === "ArrowUp") { e.preventDefault(); items[(i - 1 + items.length) % items.length]?.focus(); }
  else if (e.key === "Home") { e.preventDefault(); items[0]?.focus(); }
  else if (e.key === "End") { e.preventDefault(); items[items.length - 1]?.focus(); }
  else if (e.key === "Escape" || e.key === "Tab") { e.preventDefault(); e.stopPropagation(); closeTextMenu(); }
});
document.addEventListener("mousedown", (e) => { if (!textMenu.contains(e.target)) textMenu.hidden = true; });
window.addEventListener("blur", () => { textMenu.hidden = true; });

/** Classic Eudora's BossWatch "Speak addresses" (compmsgd.cpp): before a Reply to All, or a
 *  message to more than a few people, who it goes to is said aloud and asked once more, so a
 *  reply meant for one doesn't reach everyone (Settings ▸ Accessibility and sound ▸ Read aloud and voices; this computer only).
 *  True = send. */
async function bossWatch(d) {
  let when = "off";
  let many = 5;
  try {
    when = JSON.parse(localStorage.getItem("eudora.speakRecipients") || '"off"');
    many = Number(JSON.parse(localStorage.getItem("eudora.speakRecipientsOver") || "5")) || 5;
  } catch { /* (off) */ }
  if (when === "off") return true;
  const people = [d.to, d.cc, d.bcc].join(",").split(/[,;]/).map((s) => s.trim()).filter(Boolean);
  const hit = when === "always" || (when === "replyAll" && mode === "replyAll") || (when === "many" && people.length > many) || (when === "replyAllOrMany" && (mode === "replyAll" || people.length > many));
  if (!hit) return true;
  // their names, else their addresses ("Ann Smith <ann@x.com>" → "Ann Smith")
  const names = people.map((p) => p.replace(/<[^>]*>/, "").replace(/"/g, "").trim() || p.replace(/[<>]/g, ""));
  const text = `This goes to ${names.length} ${names.length === 1 ? "person" : "people"}: ${names.join(", ")}.`;
  // said by the main window, with the speech chosen there
  window.__TAURI__?.event?.emit("speak-request", text).catch?.(() => {});
  return askYesNo(`Send to ${names.length} ${names.length === 1 ? "person" : "people"}?`, text, "Send", "Don't send");
}

// Ctrl+F6 / Ctrl+Tab: written inside the main window, the main window's next window tab (its
// window tabs: Settings ▸ Look); this frame would otherwise keep the keys
// Ctrl+F4 closes this message (asking first when it has changes), inside the main window or in
// a window of its own
document.addEventListener("keydown", (e) => {
  if (e.key === "F4" && e.ctrlKey && !e.altKey) {
    e.preventDefault();
    e.stopPropagation();
    window.composeAction?.("close");
  }
}, true);
if (frameId) {
  document.addEventListener("keydown", (e) => {
    // (Ctrl+1 too: back to the list and preview)
    if (!((e.key === "F6" || e.key === "Tab" || e.code === "Digit1" || e.code === "Numpad1") && e.ctrlKey && !e.altKey)) return;
    try {
      e.preventDefault();
      window.parent.document.dispatchEvent(new KeyboardEvent("keydown", { key: e.key, code: e.code, ctrlKey: true, shiftKey: e.shiftKey }));
    } catch { /* (a window of its own) */ }
  }, true);
}
