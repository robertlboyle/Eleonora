// Eleonora's own questions and notices, in place of the browser's confirm / alert / prompt. Used
// by the main window and message windows.

/**
 * Asks a question. `buttons`: [{ label, value, primary? }], the first primary one answers Enter;
 * Esc or the × answers `null`. Returns the chosen button's value. `content`: an element shown above the buttons.
 */
let askCount = 0;
function ask({ title, text, buttons, detail, content }) {
  return new Promise((resolve) => {
    const dialog = document.createElement("dialog");
    dialog.className = "ask";
    // (named by its title and described by its text, so a screen reader reads both as it opens)
    const key = `ask-${++askCount}`;
    const h = document.createElement("h2");
    h.id = `${key}-title`;
    h.textContent = title;
    dialog.append(h);
    dialog.setAttribute("aria-labelledby", h.id);
    const said = document.createElement("div");
    said.id = `${key}-text`;
    dialog.append(said);
    dialog.setAttribute("aria-describedby", said.id);
    for (const para of String(text || "").split("\n\n").filter((p) => p.trim())) {
      const p = document.createElement("p");
      p.textContent = para;
      said.append(p);
    }
    if (detail) {
      const p = document.createElement("p");
      p.className = "ask-detail";
      p.textContent = detail;
      said.append(p);
    }
    if (content) dialog.append(content); // (an element of the caller's: ticks, a list…)
    const row = document.createElement("div");
    row.className = "p-buttons";
    let answer = null;
    for (const b of buttons) {
      const button = document.createElement("button");
      button.type = "button";
      button.textContent = b.label;
      if (b.primary) button.className = "primary";
      button.addEventListener("click", () => { answer = b.value; dialog.close(); });
      row.append(button);
    }
    dialog.append(row);
    const x = document.createElement("button");
    x.className = "dlg-x";
    x.type = "button";
    x.title = "Close";
    x.setAttribute("aria-label", "Close");
    x.textContent = "✕";
    x.addEventListener("click", () => dialog.close());
    dialog.prepend(x);
    dialog.addEventListener("close", () => { dialog.remove(); resolve(answer); });
    document.body.append(dialog);
    dialog.showModal();
    (row.querySelector(".primary") || row.querySelector("button"))?.focus();
  });
}

/** A yes / no question; the buttons say what each does. Returns true for `yes`. */
async function askYesNo(title, text, yes, no = "Cancel") {
  return (await ask({ title, text, buttons: [{ label: no, value: false }, { label: yes, value: true, primary: true }] })) === true;
}

/** A question for something that can't easily be undone: its button stays off until `word`
 *  (any case) is typed in the box. True when confirmed. */
async function askTyped(title, text, word, yes, no = "Cancel") {
  const field = document.createElement("label");
  field.className = "ask-field";
  field.textContent = `Type ${word} to confirm:`;
  const input = document.createElement("input");
  input.type = "text";
  input.spellcheck = false;
  input.autocomplete = "off";
  field.append(input);
  const answer = ask({ title, text, content: field, buttons: [{ label: no, value: false }, { label: yes, value: true, primary: true }] });
  const dialog = [...document.querySelectorAll("dialog.ask")].pop();
  const button = dialog?.querySelector(".p-buttons .primary");
  const ok = () => input.value.trim().toLowerCase() === word.toLowerCase();
  if (button) button.disabled = true;
  input.addEventListener("input", () => { if (button) button.disabled = !ok(); });
  input.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      if (ok()) button?.click();
    }
  });
  input.focus();
  return (await answer) === true && ok();
}

/** A notice with one button (the same notice already showing isn't shown twice). */
function tell(title, text, ok = "OK") {
  const same = [...document.querySelectorAll("dialog.ask[open] h2")].some((h) => h.textContent === title || h.textContent === tx(title));
  if (same) return Promise.resolve(true);
  return ask({ title, text, buttons: [{ label: ok, value: true, primary: true }] });
}

/** Asks for a line of text (null when canceled). */
function askText(title, label, value = "", ok = "OK", type = "text") {
  return new Promise((resolve) => {
    const dialog = document.createElement("dialog");
    dialog.className = "ask";
    const h = document.createElement("h2");
    h.textContent = title;
    const l = document.createElement("label");
    l.className = "ask-field";
    l.textContent = label;
    const input = document.createElement("input");
    input.type = type;
    input.value = value;
    input.spellcheck = false;
    l.append(input);
    const row = document.createElement("div");
    row.className = "p-buttons";
    const cancel = document.createElement("button");
    cancel.type = "button";
    cancel.textContent = "Cancel";
    const okButton = document.createElement("button");
    okButton.type = "button";
    okButton.className = "primary";
    okButton.textContent = ok;
    row.append(cancel, okButton);
    let answer = null;
    const done = () => { answer = input.value; dialog.close(); };
    okButton.addEventListener("click", done);
    cancel.addEventListener("click", () => dialog.close());
    input.addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); done(); } });
    dialog.append(h, l, row);
    dialog.addEventListener("close", () => { dialog.remove(); resolve(answer); });
    document.body.append(dialog);
    dialog.showModal();
    input.focus();
    input.select();
  });
}
