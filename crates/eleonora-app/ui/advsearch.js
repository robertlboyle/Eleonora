// Advanced Search (classic Eudora's Find Messages window).
//
// Classic 7.1 (SearchView.cpp, IDR_SEARCH_WND): up to five criteria rows of [category] [compare]
// [value], More / Fewer, Match All / Match Any, a Mailboxes tab of what to search, the results in
// a list. Here: any number of rows, + / − on each, More / Fewer, Match all / any, the accounts to
// search, and the search text the rows make, shown (so people learn it) and editable. Search puts
// it in the search box: the results are the usual search results.
//
// Every row becomes words the search already understands (aqs.rs, search_marks.rs, header search),
// so nothing here searches by itself. Accessibility: every control is named by its row ("Condition
// 2: field"), adding or removing a row is announced, and focus goes where the work continues.
//
// Groups: Add Group puts a box of conditions among the rows, with its own Match all / any and
// "Leave out messages that match this group"; it becomes ( … ) in the search, NOT ( … ) when left
// out. One level deep: a group holds conditions, not groups.

(() => {
  "use strict";

  /** The fields, in classic's spirit (its Anywhere, Headers, Body, Attachment Name(s), Status,
   *  Priority, Label, Date, Size, Personality, Mailbox Name, To, From, Subject, CC, BCC, Any
   *  Recipient) with today's additions. `kind` decides the tests and the value's control. */
  const FIELDS = [
    { key: "anywhere", label: "Anywhere", kind: "text", q: "" },
    { key: "from", label: "From", kind: "address", q: "from" },
    { key: "to", label: "To", kind: "address", q: "to" },
    { key: "cc", label: "Cc", kind: "address", q: "cc" },
    { key: "bcc", label: "Bcc", kind: "address", q: "bcc" },
    { key: "recipients", label: "Any recipient (To, Cc, Bcc)", kind: "address", q: "recipient" },
    { key: "subject", label: "Subject", kind: "text", q: "subject" },
    { key: "body", label: "Body (the message's text)", kind: "text", q: "body" },
    { key: "attachment", label: "Attachment name", kind: "text", q: "attachment" },
    { key: "filetype", label: "Attachment type", kind: "filetype" },
    { key: "hasattachment", label: "Has attachments", kind: "yesno" },
    { key: "date", label: "Date (received or sent)", kind: "date" },
    { key: "size", label: "Size", kind: "size" },
    { key: "folder", label: "Mailbox (folder)", kind: "folder" },
    { key: "account", label: "Account", kind: "account" },
    { key: "label", label: "Label", kind: "label" },
    { key: "status", label: "Status", kind: "status" },
    { key: "priority", label: "Priority", kind: "priority" },
    { key: "header", label: "Header named…", kind: "header" },
  ];

  /** The tests each kind offers (classic's words). */
  const VERBS = {
    text: [["contains", "contains"], ["not", "doesn't contain"], ["is", "is exactly"], ["isnt", "isn't exactly"], ["starts", "starts with"]],
    address: [["contains", "contains"], ["not", "doesn't contain"], ["is", "is"], ["isnt", "isn't"], ["starts", "starts with"], ["ends", "ends with (a domain)"]],
    header: [["contains", "contains"], ["not", "doesn't contain"], ["present", "is present"], ["absent", "isn't present"]],
    yesno: [["is", "is"]],
    filetype: [["is", "is"], ["isnt", "isn't"]],
    date: [["on", "is on"], ["noton", "isn't on"], ["after", "is after"], ["before", "is before"], ["between", "is between"], ["within", "is within"]],
    size: [["greater", "is greater than"], ["less", "is less than"], ["between", "is between"]],
    folder: [["is", "is"], ["isnt", "isn't"]],
    account: [["is", "is"], ["isnt", "isn't"]],
    label: [["is", "is"], ["isnt", "isn't"]],
    status: [["is", "is"], ["isnt", "isn't"]],
    priority: [["is", "is"], ["isnt", "isn't"]],
  };

  /** Attachment types (search_words filetype:, aqs.rs FILE_KINDS); "other" = an extension typed. */
  const FILE_TYPES = [["document", "Any document (PDF, Word, text…)"], ["pdf", "PDF"], ["doc,docx,docm", "Word"], ["spreadsheet", "Spreadsheet (Excel, CSV…)"], ["presentation", "Presentation (PowerPoint…)"], ["image", "Picture"], ["archive", "Archive (zip…)"], ["audio", "Audio"], ["video", "Video"], ["calendar", "Calendar invitation (.ics)"], ["contact", "Contact card (.vcf)"], ["email", "Email message (.eml, .msg)"], ["program", "Program or script"], ["other", "Other: type its extension…"]];
  const PERIODS = [["today", "today"], ["yesterday", "yesterday"], ["this week", "this week"], ["last week", "last week"], ["this month", "this month"], ["last month", "last month"], ["this year", "this year"], ["last year", "last year"]];
  const STATUSES = [["unread", "Unread"], ["read", "Read"], ["replied", "Replied"], ["forwarded", "Forwarded"], ["redirected", "Redirected"], ["flagged", "Flagged (To Do)"]];
  const PRIORITIES = [["highest", "Highest"], ["high", "High"], ["normal", "Normal"], ["low", "Low"], ["lowest", "Lowest"], ["none", "None set"]];
  /** Every message (a group of a "doesn't" test beside OR needs something to take it from). */
  const EVERY = "received:>=1970-01-01";

  const blank = () => ({ field: "anywhere", verb: "contains", value: "", value2: "", unit: "KB", name: "" });
  let saved = null;
  try { saved = JSON.parse(localStorage.getItem("eudora.advSearch") || "null"); } catch { saved = null; }
  const model = {
    rows: Array.isArray(saved?.rows) && saved.rows.length ? saved.rows : [blank()],
    any: !!saved?.any,
    accounts: Array.isArray(saved?.accounts) ? saved.accounts : [],
    edited: false,
  };
  const keep = () => {
    try { localStorage.setItem("eudora.advSearch", JSON.stringify({ rows: model.rows, any: model.any, accounts: model.accounts })); } catch { /* (a private window) */ }
  };

  const box = () => document.getElementById("adv-search");
  const fieldOf = (key) => FIELDS.find((f) => f.key === key) || FIELDS[0];
  const make = (tag, cls, text) => {
    const e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text !== undefined) e.textContent = text;
    return e;
  };
  const say = (text) => (typeof announce === "function" ? announce(text) : undefined);
  const selectOf = (pairs, value, name) => {
    const s = make("select");
    for (const [v, t] of pairs) {
      const o = make("option", "", t);
      o.value = v;
      s.append(o);
    }
    s.value = pairs.some(([v]) => v === value) ? value : pairs[0]?.[0] ?? "";
    s.setAttribute("aria-label", name);
    return s;
  };

  // ---------------------------------------------------------------- the words each row makes

  /** A value as one search word: quoted when it has spaces or signs the search reads. */
  const word = (v) => (/^[\p{L}\p{N}@._'-]+$/u.test(v) ? v : `"${v.replace(/"/g, "")}"`);
  const phrase = (v) => `"${v.replace(/"/g, "")}"`;

  /** The search words for one row (null: it says nothing yet), and whether they're a "doesn't". */
  function rowTerm(r) {
    const f = fieldOf(r.field);
    const v = String(r.value ?? "").trim();
    const p = f.q ? `${f.q}:` : "";
    switch (f.kind) {
      case "text":
      case "address": {
        if (!v) return null;
        switch (r.verb) {
          case "not": return { t: `-${p}${word(v)}`, neg: true };
          case "is": return { t: `${p}${phrase(v)}` };
          case "isnt": return { t: `-${p}${phrase(v)}`, neg: true };
          case "starts": {
            const plain = v.replace(/[^\p{L}\p{N}\s]/gu, " ").trim();
            if (!plain) return null;
            // one word: word*; several: a phrase whose last word is a start
            return { t: /\s/.test(plain) ? `${p}"${plain}"*` : `${p}${plain}*` };
          }
          case "ends": return { t: `${p}${phrase(v.replace(/^@/, ""))}` };
          default: return { t: `${p}${word(v)}` };
        }
      }
      case "header": {
        const name = String(r.name ?? "").trim().replace(/:$/, "");
        if (!/^[A-Za-z][A-Za-z0-9_-]*$/.test(name)) return null;
        if (r.verb === "present") return { t: `${name}:*` };
        if (r.verb === "absent") return { t: `-${name}:*`, neg: true, mark: true };
        if (!v) return null;
        return r.verb === "not" ? { t: `-${name}:${word(v)}`, neg: true, mark: true } : { t: `${name}:${word(v)}` };
      }
      case "yesno":
        return { t: `hasattachment:${v === "no" ? "no" : "yes"}` };
      case "filetype": {
        const kind = v === "other" ? String(r.value2 ?? "").trim().replace(/^\./, "") : v || "document";
        if (!/^[\p{L}\p{N},]+$/u.test(kind)) return null;
        return r.verb === "isnt" ? { t: `-filetype:${kind}`, neg: true } : { t: `filetype:${kind}` };
      }
      case "date": {
        if (r.verb === "within") return { t: `received:${/\s/.test(v || "today") ? phrase(v) : v || "today"}` };
        if (!v) return null;
        if (r.verb === "between") {
          const w = String(r.value2 ?? "").trim();
          if (!w) return null;
          const [a, b] = v <= w ? [v, w] : [w, v];
          return { t: `received:${a}..${b}` };
        }
        const t = { on: v, noton: v, after: `>${v}`, before: `<${v}` }[r.verb] ?? v;
        return r.verb === "noton" ? { t: `-received:${t}`, neg: true } : { t: `received:${t}` };
      }
      case "size": {
        const n = Number(v);
        if (!v || !(n >= 0)) return null;
        const u = r.unit === "MB" ? "MB" : "KB";
        if (r.verb === "between") {
          const m = Number(String(r.value2 ?? "").trim());
          if (!(m >= 0) || String(r.value2 ?? "").trim() === "") return null;
          return { t: `size:${Math.min(n, m)}${u}..${Math.max(n, m)}${u}` };
        }
        return { t: `size:${r.verb === "less" ? "<" : ">"}${n}${u}` };
      }
      case "folder":
        if (!v) return null;
        return r.verb === "isnt" ? { t: `-folder:${word(v)}`, neg: true } : { t: `folder:${word(v)}` };
      case "account":
        if (!v) return null;
        return r.verb === "isnt" ? { t: `-account:${word(v)}`, neg: true, mark: true } : { t: `account:${word(v)}` };
      case "label": {
        if (!v) return null;
        const t = `label:${word(v)}`;
        return r.verb === "isnt" ? { t: `-${t}`, neg: true, mark: true } : { t };
      }
      case "status":
        return r.verb === "isnt" ? { t: `-is:${v || "unread"}`, neg: true, mark: true } : { t: `is:${v || "unread"}` };
      case "priority":
        return r.verb === "isnt" ? { t: `-priority:${v || "high"}`, neg: true, mark: true } : { t: `priority:${v || "high"}` };
      default:
        return null;
    }
  }

  /** A row's words, or a group's: its conditions in parentheses, NOT before them when left out. */
  function termOf(r) {
    if (!r.group) return rowTerm(r);
    const inner = joinTerms(r.rows || [], !!r.any);
    if (!inner) return null;
    return r.not ? { t: `NOT ( ${inner} )`, neg: true } : { t: `( ${inner} )` };
  }

  /** Rows joined. Match all: side by side (every one must hold). Match any: joined by OR; a
   *  "doesn't" row (or a left-out group) then gets a group of its own ("every message
   *  except…"), as the search reads `a OR -b` as "a, and not b". */
  function joinTerms(rows, any) {
    const terms = rows.map(termOf).filter(Boolean);
    if (any && terms.length > 1) return terms.map((x) => (x.neg && !x.mark ? `( ${EVERY} ${x.t} )` : x.t)).join(" OR ");
    return terms.map((x) => x.t).join(" ");
  }

  /** The whole search the rows make; the accounts chosen are required beside it. */
  function buildQuery() {
    const terms = model.rows.map(termOf).filter(Boolean);
    let main = joinTerms(model.rows, model.any);
    const accounts = model.accounts.filter(Boolean).map((a) => `account:${word(a)}`);
    const scope = accounts.length > 1 ? `( ${accounts.join(" OR ")} )` : accounts[0] || "";
    if (scope && model.any && terms.length > 1) main = `( ${main} )`;
    return [main, scope].filter(Boolean).join(" ");
  }

  // ---------------------------------------------------------------- the window

  /** The value control(s) for a row, by its field. */
  function valueControls(r, n, onChange) {
    const f = fieldOf(r.field);
    const name = (what) => `${n}: ${what}`; // (n: "Condition 2" or "Group 1, Condition 2")
    const text = (prop, what, type = "text", placeholder = "") => {
      const i = make("input");
      i.type = type;
      i.value = r[prop] ?? "";
      i.placeholder = placeholder;
      i.spellcheck = false;
      i.autocomplete = "off";
      i.setAttribute("aria-label", name(what));
      i.addEventListener("input", () => { r[prop] = i.value; onChange(); });
      return i;
    };
    const pick = (pairs, what, fallback) => {
      if (!pairs.some(([v]) => v === r.value)) r.value = fallback ?? pairs[0]?.[0] ?? "";
      const s = selectOf(pairs, r.value, name(what));
      s.addEventListener("change", () => { r.value = s.value; onChange(); });
      return s;
    };
    switch (f.kind) {
      case "text":
        return [text("value", "words", "text", r.field === "attachment" ? "a file name, like invoice.pdf" : "words or a phrase")];
      case "address":
        return [text("value", "name or address", "text", r.verb === "ends" ? "example.com" : "a name or an address")];
      case "header": {
        const nameBox = text("name", "header's name", "text", "List-Id");
        nameBox.setAttribute("list", "adv-headers");
        const out = [nameBox];
        if (r.verb === "contains" || r.verb === "not") out.push(text("value", "header's words", "text", "words in it"));
        return out;
      }
      case "yesno":
        return [pick([["yes", "Yes"], ["no", "No"]], "has attachments", "yes")];
      case "filetype": {
        const kinds = pick(FILE_TYPES, "attachment type", "document");
        kinds.addEventListener("change", () => { focusNext = { row: r, what: "value" }; render(); });
        return r.value === "other" ? [kinds, text("value2", "extension", "text", "dwg")] : [kinds];
      }
      case "date":
        if (r.verb === "within") return [pick(PERIODS, "period", "this week")];
        if (r.verb === "between") {
          const and = make("span", "as-and", "and");
          and.setAttribute("aria-hidden", "true");
          return [text("value", "from date", "date"), and, text("value2", "to date", "date")];
        }
        return [text("value", "date", "date")];
      case "size": {
        const unit = selectOf([["KB", "KB"], ["MB", "MB"]], r.unit || "KB", name("unit"));
        unit.addEventListener("change", () => { r.unit = unit.value; onChange(); });
        const first = text("value", r.verb === "between" ? "smallest size" : "size", "number");
        first.min = "0";
        if (r.verb !== "between") return [first, unit];
        const second = text("value2", "largest size", "number");
        second.min = "0";
        const and = make("span", "as-and", "and");
        and.setAttribute("aria-hidden", "true");
        return [first, and, second, unit];
      }
      case "folder": {
        const i = text("value", "mailbox's name", "text", "Inbox, or a path like Bulk/Marketing");
        i.setAttribute("list", "adv-folders");
        return [i];
      }
      case "account": {
        const accounts = (state.accounts?.accounts || []).map((a) => [a.address || a.name, a.label ? `${a.label} (${a.address || a.name})` : a.address || a.name]);
        return [accounts.length ? pick(accounts, "account") : text("value", "account's address")];
      }
      case "label": {
        const labels = (state.labelDefs || []).map((l) => [l.name, l.name]);
        return [pick([["any", "Any label"], ...labels, ["none", "No label"]], "label", labels[0]?.[0] ?? "any")];
      }
      case "status":
        return [pick(STATUSES, "status", "unread")];
      case "priority":
        return [pick(PRIORITIES, "priority", "high")];
      default:
        return [];
    }
  }

  function describe(r) {
    const f = fieldOf(r.field);
    const verb = (VERBS[f.kind].find(([v]) => v === r.verb) || VERBS[f.kind][0])[1];
    return `${f.label} ${verb}`;
  }

  /** Where the keyboard goes after the next drawing: a row (or group) object and what in it. */
  let focusNext = null;
  const drawn = new WeakMap();

  /** Draws every row and group; `focusRow` / `focusWhat` = where the keyboard goes after (a
   *  top-level index, for the callers before groups). */
  function render(focusRow, focusWhat = "field") {
    if (focusRow !== undefined && !focusNext) focusNext = { row: model.rows[Math.min(focusRow, model.rows.length - 1)], what: focusWhat };
    const list = document.getElementById("as-rows");
    list.replaceChildren(...drawList(model.rows, model.any, ""));
    document.getElementById("as-fewer").disabled = model.rows.length === 1;
    if (focusNext) {
      const el = drawn.get(focusNext.row);
      const what = focusNext.what;
      focusNext = null;
      const target = what === "verb" ? el?.querySelector(".as-verb") : what === "value" ? el?.querySelector(".as-values input, .as-values select") : what === "group" ? el?.querySelector(".as-group-match") : el?.querySelector(".as-field");
      target?.focus();
    }
  }

  /** One list of rows (the window's, or a group's: `where` = "Group 2, " for its names). */
  function drawList(rows, any, where) {
    const out = [];
    const total = rows.length;
    rows.forEach((r, i) => {
      const n = i + 1;
      if (r.group) {
        out.push(drawGroup(r, rows, i, any));
        return;
      }
      const f = fieldOf(r.field);
      if (!VERBS[f.kind].some(([v]) => v === r.verb)) r.verb = VERBS[f.kind][0][0];
      const row = make("div", "as-row");
      drawn.set(r, row);
      row.setAttribute("role", "group");
      row.setAttribute("aria-label", `${where}Condition ${n} of ${total}`);
      const join = make("span", "as-join", i === 0 ? "" : any ? "or" : "and");
      join.setAttribute("aria-hidden", "true");
      const field = selectOf(FIELDS.map((x) => [x.key, x.label]), r.field, `${where}Condition ${n}: field`);
      field.className = "as-field";
      field.addEventListener("change", () => {
        r.field = field.value;
        r.value = "";
        r.value2 = "";
        r.verb = VERBS[fieldOf(r.field).kind][0][0];
        focusNext = { row: r, what: "field" };
        render();
        changed();
      });
      const verb = selectOf(VERBS[f.kind], r.verb, `${where}Condition ${n}: test`);
      verb.className = "as-verb";
      verb.addEventListener("change", () => {
        const before = r.verb;
        r.verb = verb.value;
        // (between / within and the header's tests change the value's controls)
        if ([before, r.verb].some((v) => ["between", "within", "present", "absent"].includes(v))) { focusNext = { row: r, what: "verb" }; render(); }
        changed();
      });
      const values = make("span", "as-values");
      values.append(...valueControls(r, `${where}Condition ${n}`, changed));
      const add = make("button", "as-add", "+");
      add.type = "button";
      add.setAttribute("aria-label", `${where}Add a condition after condition ${n}`);
      add.title = "Add a condition after this one";
      add.addEventListener("click", () => addRow(i + 1, rows));
      const remove = make("button", "as-remove", "−");
      remove.type = "button";
      remove.setAttribute("aria-label", `${where}Remove condition ${n}`);
      remove.title = "Remove this condition";
      remove.disabled = total === 1;
      remove.addEventListener("click", () => removeRow(i, rows));
      row.append(join, field, verb, values, add, remove);
      out.push(row);
    });
    return out;
  }

  /** A group: its own Match all / any, Leave out, its conditions, Remove Group. */
  function drawGroup(g, rows, i, any) {
    const n = rows.filter((x, k) => x.group && k <= i).length;
    const name = `Group ${n}`;
    const box = make("div", "as-group");
    drawn.set(g, box);
    box.setAttribute("role", "group");
    box.setAttribute("aria-label", `${name}${g.not ? ", left out" : ""}`);
    const head = make("div", "as-group-head");
    const join = make("span", "as-join", i === 0 ? "" : any ? "or" : "and");
    join.setAttribute("aria-hidden", "true");
    const match = selectOf([["all", "matching all of these"], ["any", "matching any of these"]], g.any ? "any" : "all", `${name}: match`);
    match.className = "as-group-match";
    match.addEventListener("change", () => { g.any = match.value === "any"; focusNext = { row: g, what: "group" }; render(); changed(); });
    const lead = make("span", "as-group-lead", "Messages");
    const notLabel = make("label", "as-group-not");
    const not = make("input");
    not.type = "checkbox";
    not.checked = !!g.not;
    not.addEventListener("change", () => {
      g.not = not.checked;
      box.classList.toggle("left-out", g.not);
      box.setAttribute("aria-label", `${name}${g.not ? ", left out" : ""}`);
      changed();
      say(g.not ? `${name}: messages matching it are left out.` : `${name}: messages must match it.`);
    });
    notLabel.append(not, " Leave out messages that match this group (NOT)");
    const removeGroup = make("button", "as-remove-group", "Remove Group");
    removeGroup.type = "button";
    removeGroup.setAttribute("aria-label", `Remove ${name}`);
    removeGroup.addEventListener("click", () => {
      if (rows.length === 1) { rows.splice(0, 1, blank()); } else { rows.splice(i, 1); }
      focusNext = { row: rows[Math.max(0, i - 1)], what: "field" };
      render();
      changed();
      say(`${name} removed.`);
    });
    head.append(join, lead, match, notLabel, removeGroup);
    const inner = make("div", "as-group-rows");
    if (!Array.isArray(g.rows) || !g.rows.length) g.rows = [blank()];
    inner.append(...drawList(g.rows, !!g.any, `${name}, `));
    box.classList.toggle("left-out", !!g.not);
    box.append(head, inner);
    return box;
  }

  function addRow(at, rows = model.rows) {
    const last = rows[at - 1];
    // (a new row starts like the one before it: several "From contains" rows are common)
    const r = blank();
    if (last && !last.group) { r.field = last.field; r.verb = last.verb; }
    rows.splice(at, 0, r);
    focusNext = { row: r, what: "value" };
    render();
    changed();
    say(`Condition ${at + 1} added: ${describe(r)}. ${rows.length} conditions${rows === model.rows ? "" : " in this group"}.`);
  }

  function removeRow(i, rows = model.rows) {
    if (rows.length === 1) return;
    const [r] = rows.splice(i, 1);
    focusNext = { row: rows[Math.max(0, i - 1)], what: "field" };
    render();
    changed();
    say(`Condition ${i + 1} removed${r.group ? "" : ` (${describe(r)})`}. ${rows.length} left.`);
  }

  /** Add Group: a box of conditions of its own (with two rows to start with). */
  function addGroup() {
    const g = { group: true, any: false, not: false, rows: [blank(), blank()] };
    model.rows.push(g);
    focusNext = { row: g.rows[0], what: "field" };
    render();
    changed();
    say(`Group added, with two conditions. Choose whether its messages match all or any of them, and whether to leave them out.`);
  }

  /** The rows changed: the search text follows them, unless typed over. */
  function changed() {
    keep();
    if (model.edited) return;
    const q = buildQuery();
    document.getElementById("as-query").value = q;
    // (the and / or between top-level rows follow Match all / any)
    [...document.getElementById("as-rows").children].forEach((row, i) => {
      const j = row.querySelector(":scope > .as-join, :scope > .as-group-head > .as-join");
      if (j) j.textContent = i === 0 ? "" : model.any ? "or" : "and";
    });
    document.getElementById("as-go").disabled = !q;
  }

  function renderAccounts() {
    const list = document.getElementById("as-accounts");
    list.replaceChildren();
    const accounts = state.accounts?.accounts || [];
    for (const a of accounts) {
      const key = a.address || a.name;
      const label = make("label", "as-account");
      const c = make("input");
      c.type = "checkbox";
      c.checked = model.accounts.includes(key);
      c.addEventListener("change", () => {
        model.accounts = c.checked ? [...new Set([...model.accounts, key])] : model.accounts.filter((x) => x !== key);
        document.getElementById("as-scope-some").checked = model.accounts.length > 0;
        document.getElementById("as-scope-all").checked = model.accounts.length === 0;
        changed();
      });
      label.append(c, ` ${a.label ? `${a.label} (${key})` : key}`);
      if (a.kind === "graph-shared") label.title = "A shared mailbox";
      list.append(label);
    }
    const some = model.accounts.length > 0;
    document.getElementById("as-scope-all").checked = !some;
    document.getElementById("as-scope-some").checked = some;
    list.hidden = !some;
  }

  function fillLists() {
    const folders = document.getElementById("adv-folders");
    const names = new Set();
    for (const f of state.folders || []) {
      const shown = typeof shownPath === "function" ? shownPath(f.path) : f.path;
      names.add(shown);
      if (names.size > 3000) break;
    }
    folders.replaceChildren(...[...names].sort((a, b) => a.localeCompare(b)).map((n) => { const o = make("option"); o.value = n; return o; }));
    const headers = document.getElementById("adv-headers");
    headers.replaceChildren(...["List-Id", "Reply-To", "Return-Path", "Message-ID", "Importance", "X-Priority", "X-Mailer", "User-Agent", "Delivered-To", "Precedence", "Organization", "Authentication-Results", "In-Reply-To"].map((n) => { const o = make("option"); o.value = n; return o; }));
  }

  function open() {
    const d = box();
    if (!d) return;
    const classic = document.body.classList.contains("classic");
    document.getElementById("as-title").textContent = classic ? "Find Messages" : "Advanced Search";
    fillLists();
    document.getElementById(model.any ? "as-any" : "as-all").checked = true;
    renderAccounts();
    model.edited = false;
    document.getElementById("as-edited").hidden = true;
    render();
    changed();
    if (!d.open) d.showModal();
    d.querySelector(".as-row .as-values input, .as-row .as-values select, .as-row .as-field")?.focus();
  }

  function run() {
    const q = document.getElementById("as-query").value.trim();
    if (!q) return;
    window.setSearchTarget?.("mail");
    $("query").value = q;
    box().close();
    runSearch();
    say(`Searching: ${q}`);
  }

  function wire() {
    const d = box();
    if (!d || d.dataset.wired) return;
    d.dataset.wired = "1";
    for (const id of ["as-all", "as-any"]) {
      document.getElementById(id).addEventListener("change", () => {
        model.any = document.getElementById("as-any").checked;
        changed();
      });
    }
    document.getElementById("as-scope-all").addEventListener("change", () => {
      model.accounts = [];
      renderAccounts();
      changed();
    });
    document.getElementById("as-scope-some").addEventListener("change", () => {
      const list = document.getElementById("as-accounts");
      list.hidden = false;
      list.querySelector("input")?.focus();
    });
    document.getElementById("as-more").addEventListener("click", () => addRow(model.rows.length));
    document.getElementById("as-fewer").addEventListener("click", () => removeRow(model.rows.length - 1));
    document.getElementById("as-group").addEventListener("click", addGroup);
    document.getElementById("as-clear").addEventListener("click", () => {
      model.rows = [blank()];
      model.accounts = [];
      model.edited = false;
      document.getElementById("as-edited").hidden = true;
      renderAccounts();
      render(0, "field");
      changed();
      say("Cleared: one empty condition.");
    });
    const query = document.getElementById("as-query");
    query.addEventListener("input", () => {
      model.edited = query.value.trim() !== buildQuery();
      document.getElementById("as-edited").hidden = !model.edited;
      document.getElementById("as-go").disabled = !query.value.trim();
    });
    query.addEventListener("keydown", (e) => {
      if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); run(); }
    });
    document.getElementById("as-rebuild").addEventListener("click", () => {
      model.edited = false;
      document.getElementById("as-edited").hidden = true;
      changed();
      query.focus();
    });
    document.getElementById("as-go").addEventListener("click", run);
    document.getElementById("as-close").addEventListener("click", () => d.close());
    document.getElementById("as-help").addEventListener("click", () => invoke("open_help", { topic: "advanced-search" }).catch(() => {}));
    // Enter in a row's box searches (as classic's default Search button)
    document.getElementById("as-rows").addEventListener("keydown", (e) => {
      if (e.key === "Enter" && e.target.tagName === "INPUT") { e.preventDefault(); run(); }
    });
    // (the dialog's own form: nothing is submitted)
    d.addEventListener("submit", (e) => e.preventDefault());
  }

  window.openAdvancedSearch = () => { wire(); open(); };
  /** For tests and the manual: the words a set of rows makes. */
  window.advancedSearchQuery = (rows, any = false, accounts = []) => {
    const was = { rows: model.rows, any: model.any, accounts: model.accounts };
    Object.assign(model, { rows, any, accounts });
    try { return buildQuery(); } finally { Object.assign(model, was); }
  };

  document.getElementById("adv-search-btn")?.addEventListener("click", () => window.openAdvancedSearch());
})();
