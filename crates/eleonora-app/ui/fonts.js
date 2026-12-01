// Fonts, sizes, and colors for writing HTML mail: the message window's buttons and Settings ▸
// Font for new messages share them.
//
// Fonts aren't sent with a message: the reader's computer shows the font when it has it, else
// the next one in the list. So only fonts nearly every Windows, Mac, phone, and webmail has are
// offered, each with the ones that stand in for it, ending in a generic family.
"use strict";

/** [name shown, CSS font-family]; "" = the reader's own mail program's font. */
window.MAIL_FONTS = [
  ["Default (the reader's own)", ""],
  ["Arial", "Arial, Helvetica, sans-serif"],
  ["Calibri", "Calibri, Carlito, Arial, sans-serif"],
  ["Verdana", "Verdana, Geneva, sans-serif"],
  ["Tahoma", "Tahoma, Verdana, sans-serif"],
  ["Trebuchet MS", "'Trebuchet MS', Helvetica, sans-serif"],
  ["Georgia", "Georgia, 'Times New Roman', serif"],
  ["Times New Roman", "'Times New Roman', Times, serif"],
  ["Garamond", "Garamond, Georgia, serif"],
  ["Courier New", "'Courier New', Courier, monospace"],
];

/** Sizes in points, as Outlook and Word offer them. */
window.MAIL_SIZES = [8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 28, 36, 48];

/** The colors offered first ("" = automatic: the reader's own text color). */
window.MAIL_COLORS = [
  ["Automatic", ""], ["Black", "#000000"], ["Dark gray", "#555555"], ["Gray", "#888888"],
  ["Red", "#d0021b"], ["Dark red", "#8b0000"], ["Orange", "#e67e00"], ["Brown", "#8b5a2b"],
  ["Green", "#2e8b2e"], ["Dark green", "#006400"], ["Blue", "#1f5fae"], ["Navy", "#000080"],
  ["Purple", "#6a1b9a"], ["Teal", "#008080"],
];

/** The CSS a message starts with for these defaults ({family, size, color}; empty = none). */
window.mailFontCss = (d) => {
  const css = [];
  if (d?.family) css.push(`font-family: ${d.family}`);
  // (a size from before points, 1 to 7, is left out: the reader's own size)
  if (Number(d?.size) > 7) css.push(`font-size: ${Number(d.size)}pt`);
  if (d?.color) css.push(`color: ${d.color}`);
  return css.join("; ");
};

/** Fills a <select> with the fonts (each shown in itself) or the sizes. */
window.fillFontSelect = (select, kind) => {
  select.replaceChildren();
  if (kind === "font") {
    for (const [name, family] of MAIL_FONTS) {
      const o = new Option(name, family);
      if (family) o.style.fontFamily = family;
      select.append(o);
    }
  } else {
    select.append(new Option("Default (the reader's own)", ""));
    for (const pt of MAIL_SIZES) select.append(new Option(`${pt} points`, String(pt)));
  }
};
