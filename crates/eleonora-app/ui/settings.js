// Settings: every setting is one group (an h3 and what follows it, `data-group`), and each look
// arranges the same groups its own way, with a search over all of them that knows related words
// (authentication finds password, SSL finds TLS).
//
// A group is the same element wherever a layout puts it, so a setting behaves the same in every
// layout; a group no layout names still shows, on an "Everything else" page, so nothing is ever
// out of reach. (Loaded after app.js: it uses $, el, icon, store, state, skin, invoke.)

/** Groups never offered (not finished). */
const SETTINGS_HIDDEN = new Set(["web"]);

/** Words a group answers to beyond its own text (what people call it elsewhere). */
const GROUP_WORDS = {
  accounts: "personalities personality add account imap pop pop3 smtp server outgoing incoming microsoft outlook.com hotmail gmail google yahoo icloud aol carddav caldav webdav sign in again remove account changes on the server local only check every interval",
  shared: "delegate shared mailbox others' mailboxes microsoft 365",
  download: "check mail checking every minutes background download online archive gmail idle throttled",
  language: "language languages translation translate english spanish español french français german deutsch portuguese português dutch nederlands norwegian norsk japanese 日本語 locale region date format time 24-hour 12-hour clock",
  look: "theme skin style appearance classic modern eleonora thunderbird outlook lookout gmail yahoo dark light mode window tabs mdi task bar maximized",
  "classic-keys": "keyboard shortcuts ctrl+r reply to all ctrl+j junk classic eudora",
  organize: "folders labels sidebar mailboxes tree gmail-style",
  views: "views synthetic views receipts invoices travel legal red alert verification codes gallery cat photos grandkids community association alerts saved search smart folder virtual folder ai",
  "mailboxes-mode": "mailboxes one set every account personalities local this computer classic eudora in out junk trash join folders together one computer server copy keep remove",
  recent: "recent mail hours weekend monday sorted out of the inbox",
  columns: "columns headings fields who date size message list",
  pictures: "images remote content web pictures privacy tracking trusted senders",
  replies: "reply quoting quote > above below classic",
  subjects: "edit subject rename message",
  "writing-help": "word completion autocomplete words emoji emoticons smileys colon blank lines empty lines line breaks paragraphs paste pasting spacing CRLF",
  "before-send": "forgotten attachment warning check spam look before sending send anyway",
  "compose-font": "font typeface size color colour text default new messages writing compose html arial calibri times",
  spelling: "spell check spellcheck spell-checking turn off disable red wavy line underline squiggle dictionary language proofing misspelled autocorrect auto-correct autocorrection fix as you type typo typos always change ignore always custom words",
  completion: "autocomplete auto-complete addresses suggestions nicknames recipients people",
  signatures: "signature sig footer from address",
  rules: "filters filter rules incoming outgoing transfer automatic sort",
  spam: "junk spam phishing fraud blocked blacklist whitelist safe senders languages bulk notifications",
  subscriptions: "mailing lists list folders lists unsubscribe newsletters subscriptions marketing List-Id sort again",
  labels: "categories colors tags",
  calendar: "week starts business hours day",
  meetings: "zoom teams google meet online meeting location places google maps key",
  todo: "tasks to do twos flag microsoft to do",
  "text-size": "font zoom bigger larger smaller text size buttons toolbar rows accessibility low vision",
  speech: "read aloud voice voices speak tts narrator natural kokoro bosswatch accessibility blind",
  sound: "sound new mail notification alert chime ding bell",
  "keep-period": "storage disk space keep recent mail only trim slider period",
  "attachment-files": "attachments attach folder embedded files pictures recycle bin tidyattach",
  originals: "original copies exchange export archive legal compress compression uncompressed zstd disk space recovery",
  backup: "back up backup restore new computer move",
  "library-folder": "library folder data folder location move relocate appdata drive disk where stored path",
  "import-export": "import export classic eudora mbox mbx eml old attachments",
  "classic-copy": "classic eudora copy mirror go back",
  optimize: "optimize compact space deleted mail",
  maintenance: "maintenance nightly upkeep optimize schedule",
  memory: "memory ram speed performance fast slow cache",
  sync: "synchronize sync other computers recovery phrase devices",
  api: "api programs scripts automation permissions log",
  "ai-models": "ai artificial intelligence model models llm chatgpt openai gpt claude anthropic grok xai meta llama gemini mistral groq openrouter ollama lm studio local draft with ai write reply key",
  "ai-agents": "ai agent agents mcp model context protocol connector claude chatgpt tools automation replies to review",
  plugins: "plugins add-ons add-ins extensions",
  signins: "passwords sign-ins forget credentials saved",
  smime: "s/mime smime certificate certificates sign signature digital signature encrypt encryption pfx p12 pem key private key",
  updates: "update upgrade new version",
};

/** Words that mean the same in a search (each list is one meaning). */
const SEARCH_SYNONYMS = [
  ["password", "passwords", "authentication", "authenticate", "auth", "login", "log in", "logon", "sign in", "sign-in", "credentials", "app password"],
  ["tls", "ssl", "starttls", "encryption", "encrypted", "secure", "security", "certificate"],
  ["spelling", "spell", "spellcheck", "spell check", "dictionary", "proofing", "typo"],
  ["theme", "dark", "light", "appearance", "look", "skin", "style", "colors", "mode"],
  ["font", "fonts", "text size", "zoom", "bigger", "larger", "smaller", "size"],
  ["junk", "spam", "phishing", "fraud", "scam", "blocked"],
  ["rules", "rule", "filters", "filter", "sorting", "automatic"],
  ["signature", "signatures", "sig"],
  ["sound", "sounds", "notification", "notifications", "alert", "alerts", "chime", "ding"],
  ["speech", "voice", "voices", "read aloud", "speak", "tts", "narrator"],
  ["backup", "back up", "restore", "export", "import", "migrate", "transfer"],
  ["storage", "disk", "space", "data files", "library", "keep"],
  ["sync", "synchronize", "synchronise", "devices", "other computers"],
  ["update", "updates", "upgrade", "version"],
  ["memory", "ram", "speed", "performance", "fast", "slow", "cache"],
  ["maintenance", "optimize", "compact", "clean up", "cleanup"],
  ["pictures", "images", "photos", "remote content", "tracking"],
  ["accented", "accents", "garbled", "mojibake", "utf-8", "utf8", "character set", "charset", "encoding", "windows-1252"],
  ["account", "accounts", "personality", "personalities", "imap", "pop", "pop3", "smtp", "server", "servers", "mailbox"],
  ["reply", "replies", "quoting", "quote", "quoted"],
  ["calendar", "meeting", "meetings", "appointment", "appointments", "events", "zoom", "teams"],
  ["todo", "to do", "tasks", "task", "twos"],
  ["completion", "autocomplete", "auto-complete", "suggestions", "nicknames", "address book"],
  ["plugins", "plugin", "api", "scripts", "extensions", "add-ons", "add-ins", "programs"],
  ["ai", "artificial intelligence", "model", "models", "llm", "chatgpt", "gpt", "claude", "grok", "gemini", "llama", "agent", "agents", "mcp"],
  ["classic", "eudora", "legacy", "old"],
  ["labels", "label", "categories", "category", "tags", "colors"],
  ["columns", "column", "message list", "headings"],
  ["download", "downloading", "check mail", "checking", "interval", "every minutes"],
  ["attachments", "attachment", "attach", "files", "embedded"],
];

// the categories' icons (names in icons.txt)
const I = { accounts: "users", look: "palette", read: "envelope-open", write: "pen-to-square", organize: "tag", calendar: "calendar-days", access: "keyboard", data: "box-archive", sync: "arrows-rotate", privacy: "circle-check", advanced: "gear", classic: "inbox", other: "ellipsis" };

const page = (key, name, groups, about) => ({ key, name, groups, about });
const cat = (key, name, icon, pages, about) => ({ key, name, icon, pages, about });

/** Eleonora's own arrangement: clean, from scratch. */
const LAYOUT_ELEONORA = [
  cat("accounts", "Accounts", I.accounts, [
    page("accounts", "Mail accounts", ["accounts"], "Add, change, or remove accounts; contacts and calendar servers"),
    page("shared", "Shared mailboxes", ["shared"]),
    page("download", "Checking for mail", ["download"]),
  ], "Your mail accounts and how mail comes in"),
  cat("appearance", "Appearance", I.look, [
    page("look", "Look and theme", ["look", "language"]),
    page("message-list", "Message list", ["organize", "columns", "recent"]),
  ], "How Eleonora looks"),
  cat("reading", "Reading", I.read, [
    page("pictures", "Pictures from the web", ["pictures", "classic-text"]),
  ], "Reading mail safely"),
  cat("writing", "Writing", I.write, [
    page("replies", "Replies and quoting", ["replies", "classic-keys"]),
    page("signatures", "Signatures", ["signatures"]),
    page("compose-font", "Font for new messages", ["compose-font"]),
    page("spelling", "Spelling", ["spelling"]),
    page("completion", "Address completion", ["completion"]),
    page("subjects", "Subjects", ["subjects"]),
    page("writing-help", "Word completion and emoji", ["writing-help"]),
    page("before-send", "Before sending", ["before-send"]),
  ], "Writing and sending mail"),
  cat("organizing", "Organizing", I.organize, [
    page("labels", "Labels", ["labels"]),
    page("mailboxes", "Mailboxes", ["mailboxes-mode"], "One set of mailboxes for every account, kept on this computer"),
    page("views", "Views", ["views"], "Receipts, travel, your own: mail gathered wherever it's filed"),
    page("rules", "Rules", ["rules"]),
    page("spam", "Spam filter", ["spam"]),
    page("subscriptions", "Mailing lists and subscriptions", ["subscriptions"]),
  ], "Sorting and filing mail"),
  cat("calendar", "Calendar and To Do", I.calendar, [
    page("calendar", "Calendar", ["calendar"]),
    page("meetings", "Meetings and places", ["meetings"]),
    page("todo", "To Do", ["todo"]),
  ]),
  cat("access", "Accessibility and sound", I.access, [
    page("text-size", "Text size and buttons", ["text-size"]),
    page("speech", "Read aloud and voices", ["speech"]),
    page("sound", "New mail sound", ["sound"]),
  ]),
  cat("data", "Data Files", I.data, [
    page("keep-period", "Mail kept on this computer", ["keep-period"]),
    page("attachment-files", "Attachments as files", ["attachment-files"]),
    page("backup", "Back up and restore", ["backup"]),
    page("import-export", "Import and export", ["import-export", "classic-copy"]),
    page("originals", "Original copies", ["originals"]),
    page("optimize", "Space from deleted mail", ["optimize"]),
  ], "Where your mail is kept on this computer, and copies of it"),
  cat("sync", "Sync", I.sync, [
    page("sync", "Sync between your computers", ["sync"]),
  ]),
  cat("ai", "AI models and agents", I.write, [
    page("ai", "AI models and agents", ["ai-models", "ai-agents"], "Models that write drafts for you, and AI agents that work with your mail"),
  ], "Bring your own model; nothing is sent without you"),
  cat("privacy", "Privacy and security", I.privacy, [
    page("api", "Programs and plugins", ["api", "plugins"]),
    page("signins", "Saved passwords and sign-ins", ["signins"]),
    page("smime", "Certificates", ["smime"]),
  ]),
  cat("advanced", "Advanced", I.advanced, [
    page("memory", "Speed and maintenance", ["memory", "maintenance"]),
    page("updates", "Updates", ["updates"]),
    page("diagnostics", "Diagnostics", ["diagnostics"]),
  ]),
];

/** Classic Eudora 7.1's Tools ▸ Options, in its own order and names (docs/CLASSIC-UI.md), each
 *  of Eleonora's settings where classic kept it, the new ones where classic would have put them;
 *  first, every classic Eudora behavior in one page. */
const LAYOUT_CLASSIC = [
  cat("classic", "Classic Eudora", I.classic, [page("classic-features", "Classic Eudora", ["look", "classic-keys", "mailboxes-mode", "replies", "attachment-files", "pictures", "classic-text", "subjects", "sound", "classic-copy"], "Every classic Eudora behavior Eleonora brings back, in one place")]),
  cat("getting-started", "Getting Started", I.accounts, [page("getting-started", "Getting Started", ["accounts"])]),
  cat("checking", "Checking Mail", I.sync, [page("checking", "Checking Mail", ["download"])]),
  cat("incoming", "Incoming Mail", I.read, [page("incoming", "Incoming Mail", ["keep-period", "shared"])]),
  cat("composing", "Composing Mail", I.write, [page("composing", "Composing Mail", ["signatures", "compose-font", "subjects", "writing-help", "before-send"])]),
  cat("replying", "Replying", I.write, [page("replying", "Replying", ["replies", "classic-keys"])]),
  cat("attachments", "Attachments", I.data, [page("attachments", "Attachments", ["attachment-files"])]),
  cat("fonts", "Fonts", I.access, [page("fonts", "Fonts", ["text-size", "compose-font"])]),
  cat("display", "Display", I.look, [page("display", "Display", ["look", "language", "organize", "recent"])]),
  cat("viewing", "Viewing Mail", I.read, [page("viewing", "Viewing Mail", ["pictures", "classic-text"])]),
  cat("mailboxes", "Mailboxes", I.organize, [page("mailboxes", "Mailboxes", ["mailboxes-mode", "columns"])]),
  cat("views", "Views", I.organize, [page("views", "Views", ["views"])]),
  cat("spell", "Spell Checking", I.write, [page("spell", "Spell Checking", ["spelling"])]),
  cat("auto", "Auto-completion", I.write, [page("auto", "Auto-completion", ["completion"])]),
  cat("labels", "Labels", I.organize, [page("labels", "Labels", ["labels"])]),
  cat("attention", "Getting Attention", I.access, [page("attention", "Getting Attention", ["sound"])]),
  cat("background", "Background Tasks", I.advanced, [page("background", "Background Tasks", ["memory", "maintenance"])]),
  cat("filters", "Filters", I.organize, [page("filters", "Filters", ["rules"])]),
  cat("junk", "Junk Mail", I.organize, [page("junk", "Junk Mail", ["spam"])]),
  cat("lists", "Mailing Lists", I.organize, [page("lists", "Mailing Lists and Subscriptions", ["subscriptions"])]),
  cat("bosswatch", "BossWatch", I.access, [page("bosswatch", "BossWatch", ["speech"])]),
  cat("new", "New in Eleonora", I.other, [
    page("calendar", "Calendar", ["calendar", "meetings"]),
    page("todo", "To Do", ["todo"]),
    page("sync", "Sync", ["sync"]),
    page("data", "Data Files", ["library-folder", "backup", "import-export", "classic-copy", "originals", "optimize"]),
    page("api", "Programs and plugins", ["api", "plugins", "signins"]),
    page("ai", "AI models and agents", ["ai-models", "ai-agents"]),
    page("updates", "Updates", ["updates"]),
  ], "What classic Eudora didn't have"),
];

/** Outlook's File ▸ Options (and Account Settings), for the Lookout looks. */
const LAYOUT_OUTLOOK = [
  cat("account-settings", "Account Settings", I.accounts, [page("account-settings", "Account Settings", ["accounts", "shared", "download"])]),
  cat("general", "General", I.advanced, [page("general", "General", ["language", "look", "organize", "recent"])]),
  cat("mail", "Mail", I.write, [
    page("compose", "Compose messages", ["signatures", "compose-font", "spelling", "completion", "subjects", "writing-help", "before-send"]),
    page("replies", "Replies and forwards", ["replies"]),
    page("arrival", "Message arrival", ["sound"]),
    page("rules", "Rules and Alerts", ["rules"]),
    page("mailboxes", "Folders", ["mailboxes-mode"]),
    page("views", "Search Folders", ["views"]),
    page("junk", "Junk Email Options", ["spam"]),
    page("lists", "Mailing Lists and Subscriptions", ["subscriptions"]),
    page("categories", "Categories", ["labels"]),
  ]),
  cat("calendar", "Calendar", I.calendar, [page("calendar", "Calendar", ["calendar", "meetings"])]),
  cat("tasks", "Tasks", I.calendar, [page("tasks", "Tasks", ["todo"])]),
  cat("access", "Accessibility", I.access, [page("access", "Accessibility", ["text-size", "speech"])]),
  cat("advanced", "Advanced", I.advanced, [
    page("data", "Data Files", ["keep-period", "attachment-files", "library-folder", "backup", "import-export", "classic-copy", "originals", "optimize"]),
    page("sync", "Sync", ["sync"]),
    page("speed", "Speed and maintenance", ["memory", "maintenance"]),
    page("updates", "Updates", ["updates"]),
    page("diagnostics", "Diagnostics", ["diagnostics"]),
    page("view", "Message list columns", ["columns"]),
  ]),
  cat("trust", "Trust Center", I.privacy, [page("trust", "Trust Center", ["pictures", "api", "plugins", "signins", "smime"])]),
  cat("ai", "AI", I.write, [page("ai", "AI models and agents", ["ai-models", "ai-agents"])]),
];

/** Thunderbird's Settings, for the Thunderbird look. */
const LAYOUT_THUNDERBIRD = [
  cat("general", "General", I.advanced, [page("general", "General", ["language", "look", "text-size", "sound", "speech", "organize", "recent", "columns", "memory", "maintenance", "updates"])]),
  cat("composition", "Composition", I.write, [page("composition", "Composition", ["replies", "signatures", "compose-font", "spelling", "completion", "subjects", "writing-help", "before-send"])]),
  cat("privacy", "Privacy & Security", I.privacy, [page("privacy", "Privacy & Security", ["pictures", "spam", "api", "plugins", "signins", "smime"])]),
  cat("lists", "Mailing Lists", I.organize, [page("lists", "Mailing Lists and Subscriptions", ["subscriptions"])]),
  cat("ai", "AI", I.write, [page("ai", "AI models and agents", ["ai-models", "ai-agents"])]),
  cat("filters", "Message Filters", I.organize, [page("filters", "Message Filters", ["rules", "labels", "mailboxes-mode", "views"])]),
  cat("sync", "Sync", I.sync, [page("sync", "Sync", ["sync"])]),
  cat("calendar", "Calendar", I.calendar, [page("calendar", "Calendar", ["calendar", "meetings", "todo"])]),
  cat("accounts", "Account Settings", I.accounts, [page("accounts", "Account Settings", ["accounts", "shared", "download"])]),
  cat("storage", "Disk Space", I.data, [page("storage", "Disk Space", ["keep-period", "attachment-files", "library-folder", "backup", "import-export", "classic-copy", "originals", "optimize"])]),
];

/** Gmail's settings tabs, for the Gmail look. */
const LAYOUT_GMAIL = [
  cat("general", "General", I.advanced, [page("general", "General", ["pictures", "classic-text", "replies", "signatures", "compose-font", "spelling", "completion", "subjects", "writing-help", "before-send", "sound", "text-size", "speech"])]),
  cat("labels", "Labels", I.organize, [page("labels", "Labels", ["labels", "organize", "mailboxes-mode", "views"])]),
  cat("inbox", "Inbox", I.read, [page("inbox", "Inbox", ["recent", "columns"])]),
  cat("accounts", "Accounts and Import", I.accounts, [page("accounts", "Accounts and Import", ["accounts", "shared", "import-export", "classic-copy"])]),
  cat("filters", "Filters and Blocked Addresses", I.organize, [page("filters", "Filters and Blocked Addresses", ["rules", "spam"])]),
  cat("lists", "Mailing Lists", I.organize, [page("lists", "Mailing Lists and Subscriptions", ["subscriptions"])]),
  cat("pop", "Forwarding and POP/IMAP", I.sync, [page("pop", "Forwarding and POP/IMAP", ["download", "sync"])]),
  cat("addons", "Add-ons", I.privacy, [page("addons", "Add-ons", ["plugins", "api", "ai-models", "ai-agents"])]),
  cat("calendar", "Calendar and Tasks", I.calendar, [page("calendar", "Calendar and Tasks", ["calendar", "meetings", "todo"])]),
  cat("offline", "Offline", I.data, [page("offline", "Offline", ["keep-period", "attachment-files", "originals", "library-folder", "backup", "optimize"])]),
  cat("themes", "Themes", I.look, [page("themes", "Themes", ["look", "language"])]),
  cat("advanced", "Advanced", I.advanced, [page("advanced", "Advanced", ["memory", "maintenance", "updates", "signins", "diagnostics"])]),
];

/** Yahoo Mail's settings, for the Yahoo look. */
const LAYOUT_YAHOO = [
  cat("viewing", "Viewing email", I.read, [page("viewing", "Viewing email", ["pictures", "classic-text", "organize", "recent", "columns"])]),
  cat("writing", "Writing email", I.write, [page("writing", "Writing email", ["replies", "signatures", "compose-font", "spelling", "completion", "subjects", "writing-help", "before-send"])]),
  cat("mailboxes", "Mailboxes", I.accounts, [page("mailboxes", "Mailboxes", ["accounts", "shared", "download"])]),
  cat("filters", "Filters", I.organize, [page("filters", "Filters", ["rules", "labels", "mailboxes-mode", "views"])]),
  cat("security", "Security and privacy", I.privacy, [page("security", "Security and privacy", ["spam", "api", "plugins", "signins", "smime"])]),
  cat("lists", "Mailing Lists", I.organize, [page("lists", "Mailing Lists and Subscriptions", ["subscriptions"])]),
  cat("ai", "AI", I.write, [page("ai", "AI models and agents", ["ai-models", "ai-agents"])]),
  cat("customize", "Customize", I.look, [page("customize", "Customize", ["look", "text-size", "sound", "speech"])]),
  cat("calendar", "Calendar", I.calendar, [page("calendar", "Calendar", ["calendar", "meetings", "todo"])]),
  cat("more", "More settings", I.advanced, [page("more", "More settings", ["keep-period", "attachment-files", "library-folder", "backup", "import-export", "classic-copy", "originals", "optimize", "sync", "memory", "maintenance", "updates"])]),
];

/** Mail's Settings on the Mac (General, Accounts, Junk Mail, Fonts & Colors, Viewing, Composing,
 *  Signatures, Rules, Extensions, Privacy), for the Mac Mail look. */
const LAYOUT_MACMAIL = [
  cat("general", "General", I.advanced, [page("general", "General", ["language", "download", "sound", "look", "organize", "recent", "keep-period", "attachment-files", "updates"])]),
  cat("accounts", "Accounts", I.accounts, [page("accounts", "Accounts", ["accounts", "shared"])]),
  cat("junk", "Junk Mail", I.organize, [page("junk", "Junk Mail", ["spam"])]),
  cat("lists", "Mailing Lists", I.organize, [page("lists", "Mailing Lists and Subscriptions", ["subscriptions"])]),
  cat("fonts", "Fonts & Colors", I.look, [page("fonts", "Fonts & Colors", ["text-size", "compose-font", "labels"])]),
  cat("viewing", "Viewing", I.read, [page("viewing", "Viewing", ["columns", "pictures", "classic-text"])]),
  cat("composing", "Composing", I.write, [page("composing", "Composing", ["replies", "compose-font", "spelling", "completion", "subjects", "writing-help", "before-send"])]),
  cat("signatures", "Signatures", I.write, [page("signatures", "Signatures", ["signatures"])]),
  cat("rules", "Rules", I.organize, [page("rules", "Rules", ["rules", "mailboxes-mode"])]),
  cat("views", "Smart Mailboxes", I.organize, [page("views", "Smart Mailboxes", ["views"])]),
  cat("extensions", "Extensions", I.privacy, [page("extensions", "Extensions", ["plugins", "api", "ai-models", "ai-agents"])]),
  cat("privacy", "Privacy", I.privacy, [page("privacy", "Privacy", ["signins", "smime"])]),
  cat("calendar", "Calendar and Reminders", I.calendar, [page("calendar", "Calendar and Reminders", ["calendar", "meetings", "todo"])]),
  cat("more", "More", I.data, [page("more", "More", ["speech", "sync", "library-folder", "backup", "import-export", "classic-copy", "originals", "optimize", "memory", "maintenance"])]),
];

const LAYOUTS = {
  eleonora: ["Eleonora", LAYOUT_ELEONORA],
  classic: ["Classic Eudora", LAYOUT_CLASSIC],
  outlook: ["Outlook", LAYOUT_OUTLOOK],
  thunderbird: ["Thunderbird", LAYOUT_THUNDERBIRD],
  gmail: ["Gmail", LAYOUT_GMAIL],
  yahoo: ["Yahoo", LAYOUT_YAHOO],
  macmail: ["Mail on the Mac", LAYOUT_MACMAIL],
};
/** The look's own arrangement of Settings. */
function lookLayout() {
  const k = state.skin || "eudora";
  if (k === "eudora-classic" || k === "pandora") return "classic";
  if (k.startsWith("lookout")) return "outlook";
  if (k === "thunderbird" || k === "gmail" || k === "yahoo") return k;
  if (k === "mac-mail") return "macmail";
  return "eleonora";
}
/** The arrangement in use: the look's, unless the switch at the top chose Eleonora's. */
function currentLayout() {
  const own = lookLayout();
  return own !== "eleonora" && store.get(`settingsLayout:${own}`, "own") === "eleonora" ? "eleonora" : own;
}

// ------------------------------------------------------------------ the groups

/** Every group by its key: the h3 with `data-group` and what follows it, until the next one. */
const GROUPS = new Map();
(function buildGroups() {
  for (const src of [...document.querySelectorAll("#p-pool > .p-src")]) {
    let current = null;
    for (const node of [...src.childNodes]) {
      if (node.nodeType === 1 && node.tagName === "H3" && node.dataset.group) {
        current = el("section", "p-group");
        current.dataset.group = node.dataset.group;
        current.setAttribute("aria-label", node.textContent);
        GROUPS.set(node.dataset.group, current);
        $("p-pool").append(current);
      }
      if (current) current.append(node);
    }
    src.remove();
  }
})();

/** A layout's categories with every offered group placed: one left out goes on "Everything else". */
function layoutTree(key) {
  const tree = LAYOUTS[key][1].map((c) => ({ ...c, pages: c.pages.map((p) => ({ ...p, groups: p.groups.filter((g) => GROUPS.has(g) && !SETTINGS_HIDDEN.has(g)) })) }));
  const placed = new Set(tree.flatMap((c) => c.pages.flatMap((p) => p.groups)));
  const rest = [...GROUPS.keys()].filter((g) => !placed.has(g) && !SETTINGS_HIDDEN.has(g));
  if (rest.length) tree.push(cat("everything-else", "Everything else", I.other, [page("everything-else", "Everything else", rest)]));
  return tree;
}

// ------------------------------------------------------------------ the window

const settingsView = { layout: null, cat: null, page: null };

/** Old page names (menus, commands, other windows) and group keys, to the page showing them. */
const SETTINGS_OLD = { general: "look", mail: "signatures", library: "backup", speed: "memory", programs: "plugins", web: "accounts" };

function findPage(tree, want) {
  const group = SETTINGS_OLD[want] || want;
  for (const c of tree) {
    for (const p of c.pages) if (p.key === want) return [c, p];
  }
  for (const c of tree) {
    for (const p of c.pages) if (p.groups[0] === group) return [c, p];
  }
  for (const c of tree) {
    for (const p of c.pages) if (p.groups.includes(group)) return [c, p];
  }
  return null;
}

function renderSettingsNav(tree) {
  const nav = $("p-nav");
  nav.replaceChildren();
  for (const c of tree) {
    const open = settingsView.cat === c.key;
    const b = el("button", "p-cat");
    b.type = "button";
    b.dataset.cat = c.key;
    b.title = c.about || c.pages.map((p) => p.name).join(", ");
    b.append(icon(c.icon), el("span", "", c.name));
    b.classList.toggle("on", open && c.pages.length === 1);
    b.setAttribute("aria-expanded", String(open));
    if (open && c.pages.length === 1) b.setAttribute("aria-current", "page");
    b.addEventListener("click", () => showSettingsPage(c.pages[0].key, c.key));
    nav.append(b);
    if (open && c.pages.length > 1) {
      const list = el("div", "p-subs");
      for (const p of c.pages) {
        const s = el("button", "p-sub", p.name);
        s.type = "button";
        s.title = p.about || "";
        const on = settingsView.page === p.key;
        s.classList.toggle("on", on);
        if (on) s.setAttribute("aria-current", "page");
        s.addEventListener("click", () => showSettingsPage(p.key, c.key));
        list.append(s);
      }
      nav.append(list);
    }
  }
}

// ------------------------------------------------------------------ editors inside their pages

/** The editors with windows of their own, shown right on their Settings page: the editor's window is moved into the page's card and
 *  opened there, not over it. Its own Save / Close save and show it again; leaving the page puts
 *  it back, so the menus' commands still open it as a window of its own. */
const EMBEDS = {
  signatures: ["sig-box", () => openSignatures()],
  rules: ["filters", () => openFilters()],
  spam: ["spam-rules", () => openSpamRules()],
  subscriptions: ["subs-box", () => openSubscriptions()],
};
const embedded = new Map(); // dialog id → [the dialog, where it was]
function embedEditor(group) {
  const [id, open] = EMBEDS[group] || [];
  const box = id && $(id);
  if (!box || embedded.has(id)) return;
  if (box.open) box.close(); // (open as a window of its own: it moves into the page instead)
  const home = el("div", "p-embed");
  embedded.set(id, [box, box.parentNode, box.nextSibling]);
  GROUPS.get(group).append(home);
  GROUPS.get(group).classList.add("p-has-editor");
  home.append(box);
  box.classList.add("p-embedded");
  box.show();
  open();
}
function unembedEditors() {
  for (const [id, [box, parent, next]] of embedded) {
    embedded.delete(id);
    box.classList.remove("p-embedded");
    if (box.open) box.close();
    const home = box.parentNode;
    parent.insertBefore(box, next);
    home?.closest(".p-group")?.classList.remove("p-has-editor");
    home?.remove();
  }
}
// an embedded editor's own Save, Cancel, or Close: it stays on the page, shown afresh
for (const [group, [id, open]] of Object.entries(EMBEDS)) {
  $(id)?.addEventListener("close", () => {
    if (!embedded.has(id)) return;
    $(id).show();
    open();
  });
  void group;
}

/** Puts every group back in the pool before a page or results take the ones they show. */
function poolGroups() {
  unembedEditors();
  for (const g of GROUPS.values()) {
    g.classList.remove("p-found");
    for (const hit of g.querySelectorAll(".p-hit")) hit.classList.remove("p-hit");
    $("p-pool").append(g);
  }
}

/** Shows a page (by its key, an old page's name, or a group's key) in the arrangement in use. */
function showSettingsPage(want, inCat) {
  const key = currentLayout();
  const tree = layoutTree(key);
  let found = inCat ? (() => { const c = tree.find((x) => x.key === inCat); const p = c?.pages.find((x) => x.key === want); return p ? [c, p] : null; })() : null;
  found ||= findPage(tree, want || "") || findPage(tree, store.get(`settingsPage:${key}`, "")) || [tree[0], tree[0].pages[0]];
  const [c, p] = found;
  settingsView.layout = key;
  settingsView.cat = c.key;
  settingsView.page = p.key;
  store.set(`settingsPage:${key}`, p.key);
  if ($("p-search").value) $("p-search").value = "";
  poolGroups();
  const pages = $("p-pages");
  const head = el("div", "p-page-head");
  head.append(el("div", "p-crumb", c.pages.length > 1 ? c.name : ""), el("h2", "p-page-title", p.name));
  if (p.about || (c.pages.length === 1 && c.about)) head.append(el("p", "p-note", p.about || c.about));
  pages.replaceChildren(head, ...p.groups.map((g) => GROUPS.get(g)));
  // (a page holding one group: its own heading would only repeat the page's name)
  for (const g of p.groups) GROUPS.get(g).classList.toggle("p-solo", p.groups.length === 1);
  for (const g of p.groups) if (EMBEDS[g]) embedEditor(g);
  pages.setAttribute("aria-label", `${c.name}: ${p.name}`);
  pages.scrollTop = 0;
  // asked for by a group that shares its page with others (the sidebar's Shared Mailboxes ▸
  // Settings…): scrolled to it once the window is open, its heading taking the keyboard
  const group = SETTINGS_OLD[want] || want;
  if (group && p.groups.includes(group) && p.groups[0] !== group) {
    setTimeout(() => {
      const g = GROUPS.get(group);
      g?.scrollIntoView({ block: "start" });
      const h = g?.querySelector("h3");
      if (h) { h.tabIndex = -1; h.focus({ preventScroll: true }); }
    }, 0);
  }
  renderSettingsNav(tree);
  refreshSettingsSummaries();
}

// the switch between the look's own arrangement and Eleonora's
function showLayoutSwitch() {
  const own = lookLayout();
  $("p-layout-row").hidden = own === "eleonora";
  if (own === "eleonora") return;
  $("p-layout-name").textContent = "Arranged like:";
  $("p-layout").replaceChildren(el("option", "", LAYOUTS[own][0]), el("option", "", "Eleonora (clean and logical)"));
  $("p-layout").options[0].value = "own";
  $("p-layout").options[1].value = "eleonora";
  $("p-layout").value = currentLayout() === "eleonora" ? "eleonora" : "own";
}
$("p-layout").addEventListener("change", () => {
  store.set(`settingsLayout:${lookLayout()}`, $("p-layout").value);
  showSettingsPage(settingsView.page);
});

// ------------------------------------------------------------------ search

const norm = (t) => t.toLowerCase().replace(/[’']/g, "'").replace(/\s+/g, " ");
/** A typed word with every word that means the same (a word counts when it starts one of them,
 *  or one of them starts it: "auth" finds "authentication", "passwords" finds "password"). */
function expand(word) {
  const out = new Set([word]);
  for (const list of SEARCH_SYNONYMS) {
    if (list.some((w) => w.startsWith(word) || (word.length >= 4 && word.startsWith(w)))) for (const w of list) out.add(w);
  }
  return [...out];
}
function groupText(key) {
  const g = GROUPS.get(key);
  const options = [...g.querySelectorAll("option")].map((o) => o.textContent).join(" ");
  return norm(`${g.textContent} ${options} ${GROUP_WORDS[key] || ""}`);
}

function searchSettings(query) {
  const words = norm(query).trim().split(" ").filter(Boolean);
  if (!words.length) { showSettingsPage(settingsView.page, settingsView.cat); return; }
  const tree = layoutTree(currentLayout());
  const where = new Map();
  for (const c of tree) for (const p of c.pages) for (const g of p.groups) if (!where.has(g)) where.set(g, [c, p]);
  const sets = words.map(expand);
  const hits = [...where.keys()].filter((g) => {
    const text = groupText(g);
    return sets.every((alts) => alts.some((a) => text.includes(a)));
  });
  poolGroups();
  const pages = $("p-pages");
  const head = el("div", "p-page-head");
  head.append(el("h2", "p-page-title", hits.length ? `Settings for “${query.trim()}”` : `No settings for “${query.trim()}”`));
  if (!hits.length) head.append(el("p", "p-note", "Try another word (password, spelling, dark, attachments, sync…), or clear the search to browse."));
  const parts = [head];
  for (const g of hits) {
    const [c, p] = where.get(g);
    const crumb = el("button", "p-result-crumb", `${c.name}${c.pages.length > 1 ? ` ▸ ${p.name}` : ""}`);
    crumb.type = "button";
    crumb.title = "Open this page";
    crumb.addEventListener("click", () => showSettingsPage(p.key, c.key));
    const group = GROUPS.get(g);
    group.classList.add("p-found");
    group.classList.remove("p-solo");
    // the rows that matched, marked
    const all = sets.flat();
    for (const row of group.querySelectorAll("h3, h4, label, .p-note, .p-find, p")) {
      const t = norm(row.textContent);
      if (all.some((a) => t.includes(a))) row.classList.add("p-hit");
    }
    parts.push(crumb, group);
  }
  pages.replaceChildren(...parts);
  pages.setAttribute("aria-label", "Search results");
  pages.scrollTop = 0;
  if (typeof announce === "function") announce(hits.length ? `${hits.length} ${hits.length === 1 ? "setting" : "settings"} found.` : "No settings found.");
}
let settingsSearchTimer = null;
$("p-search").addEventListener("input", () => {
  clearTimeout(settingsSearchTimer);
  settingsSearchTimer = setTimeout(() => searchSettings($("p-search").value), 120);
});
$("p-search").addEventListener("keydown", (e) => {
  if (e.key === "Escape" && $("p-search").value) { e.preventDefault(); e.stopPropagation(); $("p-search").value = ""; searchSettings(""); }
  else if (e.key === "Enter") {
    e.preventDefault();
    // Enter: the first match's own page
    $("p-pages").querySelector(".p-result-crumb")?.click();
  }
});

// ------------------------------------------------------------------ the pages' summaries

/** One line on the Signatures, Rules, and Spam filter pages saying what's there now. */
async function refreshSettingsSummaries() {
  const shown = (id) => $(id) && $("p-pages").contains($(id));
  if (shown("p-sum-signatures")) {
    try {
      const s = await invoke("signatures");
      const names = (s.list || s.signatures || []).map((x) => x.name).filter(Boolean);
      $("p-sum-signatures").textContent = names.length ? `${names.length} ${names.length === 1 ? "signature" : "signatures"}: ${names.join(", ")}.` : "No signatures yet.";
    } catch { $("p-sum-signatures").textContent = ""; }
  }
  if (shown("p-sum-rules")) {
    try {
      const rules = await invoke("rules_get");
      const list = Array.isArray(rules) ? rules : rules.rules || [];
      const on = list.filter((r) => r.on !== false && r.enabled !== false).length;
      $("p-sum-rules").textContent = list.length ? `${list.length} ${list.length === 1 ? "rule" : "rules"}, ${on} switched on.` : "No rules yet.";
    } catch { $("p-sum-rules").textContent = ""; }
  }
}

// ------------------------------------------------------------------ opening

/** Settings opens on the page asked for (else the last one), in the look's arrangement. */
function prepareSettings(want) {
  showLayoutSwitch();
  showSettingsPage(typeof want === "string" ? want : null);
}
// Settings closed: an editor shown in a page goes back to being a window of its own (Make
// Filter…, Tools ▸ Signatures, and the like open it that way again)
$("prefs").addEventListener("close", () => poolGroups());

// ------------------------------------------------------------------ language

/** Settings ▸ Language ( (the computer's display language when there's a file for it, else
 *  English). Menus change at once; the rest of the window when Eleonora starts again. */
async function fillLanguages() {
  const pick = $("p-language");
  if (!pick) return;
  let l;
  try { l = await invoke("languages_list"); } catch { return; }
  const named = (x) => (x.name === x.english_name ? x.name : `${x.name} (${x.english_name})`);
  const sys = l.languages.find((x) => x.code === l.active && !l.chosen) || null;
  pick.replaceChildren(new Option(`${tx("As the computer's language")}${!l.chosen ? ` (${(sys || l.languages[0]).name})` : ""}`, ""), ...l.languages.map((x) => new Option(named(x), x.code)));
  pick.value = l.chosen && l.languages.some((x) => x.code === l.chosen) ? l.chosen : "";
  // (a restart finishes a change away from the language Eleonora started in, other than from English)
  // (every open page changes at once: "l10n-changed", l10n.js)
  $("p-language-restart").hidden = true;
  $("p-clock").value = l.clock || "";
  $("p-date-format").value = l.date_format || "";
  $("p-date-auto").textContent = `${tx("As this computer")} (${patternText(new Date(2026, 10, 30), l.system_date)})`;
  $("p-clock-auto").textContent = `${tx("As this computer")} (${l.system_hour12 ? tx("12-hour") : tx("24-hour")})`;
}
$("p-date-format")?.addEventListener("change", async (e) => {
  try {
    // (this window at once; the others when they open again)
    L10N.style = await invoke("date_format_set", { pattern: e.target.value });
    l10nFormats.clear();
    status(tx("Dates are shown in the new format; other open windows change when they open again."));
  } catch (err) { status(String(err)); }
  fillLanguages();
});
$("p-clock")?.addEventListener("change", async (e) => {
  try {
    // (this window at once; the others when they open again)
    L10N.style = await invoke("clock_set", { clock: e.target.value });
    l10nFormats.clear();
    status(tx("Times are shown with the new clock; other open windows change when they open again."));
  } catch (err) { status(String(err)); }
  fillLanguages();
});
$("p-language")?.addEventListener("change", async (e) => {
  try {
    const was = L10N.code;
    const now = await invoke("language_set", { code: e.target.value });
    // (this window at once; text shown before stays translated until the restart, so going back to
    // English, or to another language, is finished by starting again)
    l10nApply(await invoke("l10n_data"));
    if (now !== was) status(tx("Eleonora is in the new language, in every open window."));
  } catch (err) { status(String(err)); }
  fillLanguages();
});
$("p-language-restart-btn")?.addEventListener("click", () => invoke("restart_eleonora").catch((e) => status(String(e))));
fillLanguages();
