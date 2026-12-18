// Pasting a list of addresses into a recipient field (To, Cc, Bcc, an appointment's People):
// a list with one address a line (copied from a spreadsheet, a text file, or another message)
// becomes separate recipients, joined by commas (semicolons in the Outlook looks), instead of the
// single-line field running them together. A field takes part when it has `data-addresses`.
// Text without line breaks or tabs pastes as it always did.
(() => {
  /** The separator between recipients: the page's own when it has one (the Outlook looks use "; "). */
  const separator = () => (typeof window.addressSeparator === "function" ? window.addressSeparator() : ", ");

  /** The entries of a pasted list: each line (and each spreadsheet cell) trimmed, its trailing
   *  comma or semicolon dropped, empty lines left out. */
  function entries(text) {
    return text
      .split(/[\r\n\t]+/)
      .map((s) => s.trim().replace(/[,;]+$/, "").trim())
      .filter(Boolean);
  }

  document.addEventListener(
    "paste",
    (e) => {
      const field = e.target;
      if (!(field instanceof HTMLInputElement) || !("addresses" in field.dataset)) return;
      const clip = e.clipboardData;
      if (!clip || (clip.files && clip.files.length)) return;
      const text = clip.getData("text/plain") || "";
      if (!/[\r\n\t]/.test(text.trim())) return;
      const list = entries(text);
      if (!list.length) return;
      e.preventDefault();
      e.stopPropagation();
      const sep = separator();
      const start = field.selectionStart ?? field.value.length;
      const end = field.selectionEnd ?? start;
      const before = field.value.slice(0, start);
      const after = field.value.slice(end);
      // (a separator before the list when it follows an address, and after it, so typing or
      // pasting the next one simply goes on)
      const lead = before.trim() && !/[,;]\s*$/.test(before) ? sep : before && !/\s$/.test(before) ? " " : "";
      const tail = after.trim() ? (/^\s*[,;]/.test(after) ? "" : sep) : sep;
      const insert = `${lead}${list.join(sep)}${tail}`;
      field.focus();
      // (insertText keeps Undo working; where it isn't allowed, the value is set directly)
      let done = false;
      try { done = document.execCommand("insertText", false, insert); } catch { done = false; }
      if (!done) {
        field.setRangeText(insert, start, end, "end");
        field.dispatchEvent(new Event("input", { bubbles: true }));
      }
    },
    true,
  );
})();
