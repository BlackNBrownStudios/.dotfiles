"use strict";
// web-kit's renderers (README.md): the small set of markup every kblab site draws the same way,
// so a site calls these and never hand-builds a record list, an error block or a fold. A plain
// script with no build and no dependency; it defines one global, `kbUi`, and ui.css styles what
// it draws. Every argument named html is already escaped; every text argument is escaped here.
const kbUi = (() => {
  const ESC = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ESC[c]);

  // A section head: its title and its count, nothing else. A problem the section holds is a line
  // under the head while it holds, and level (warn, bad) hues the title, so a shut fold still says
  // so; detail is a fold.
  const secHead = (id, title, n, level, tag = "h2") =>
    `<${tag} class="sec${level === "warn" || level === "bad" ? ` ${level}` : ""}"${id ? ` id="sec-${esc(id)}"` : ""}>${esc(title)}` +
    `${n == null || n === "" ? "" : ` <span class="n">${esc(n)}</span>`}</${tag}>`;

  // A fold: the one <details> every page draws. cls is its class; summary and inner are html.
  // k keys it for a page that keeps folds' state (data-k), id anchors it, open is its state, attrs
  // any further attributes (html), sum the summary's (` class="muted fold"`).
  const fold = (cls, summary, inner, o = {}) =>
    `<details${cls ? ` class="${cls}"` : ""}${o.k ? ` data-k="${esc(o.k)}"` : ""}${o.id ? ` id="${esc(o.id)}"` : ""}${o.attrs || ""}${o.open ? " open" : ""}>` +
    `<summary${o.sum || ""}>${summary}</summary>${inner}</details>`;

  // An error block: msg (text) in the error hue. card sizes it as a kb-card (components.css),
  // tag "span" draws it inline, id keeps an empty one as a live region, cls adds classes
  // ("warn" draws it amber: it needs a look, nothing failed). An
  // empty msg draws the empty block.
  const errPanel = (msg, o = {}) => {
    const tag = o.tag || "div";
    return `<${tag} class="${[o.cls, o.card && "kb-card", "err"].filter(Boolean).join(" ")}"${o.id ? ` id="${esc(o.id)}"` : ""}>${esc(msg || "")}</${tag}>`;
  };

  // A table cell's text at most two lines (ui.md rule 9), the whole of it (full, text) on hover.
  const clamp2 = (html, full) => `<div class="c2" title="${esc(full)}">${html}</div>`;
  // A table cell's text on one line, its second line on hover and in the selected row, the whole on hover.
  const clamp1 = (html, full) => `<div class="c12" title="${esc(full)}">${html}</div>`;
  // A record cell (ui.md rule 9): its name (html; `full` its text) on line one over a muted second
  // line (html; `subFull` its text), each one line cut with an ellipsis and whole on hover, so every
  // row is the same two lines high.
  const rec2 = (html, full, sub, subFull) =>
    `<div class="c1" title="${esc(full)}">${html}</div><div class="c1 muted" title="${esc(subFull)}">${sub || "&nbsp;"}</div>`;

  // A record list as a table: each row is its cells (html), the first the lead, or {cells, cls}
  // for a row that carries a class. Cells are drawn as sent (wrap one in clamp2 or rec2 to cut it),
  // and one renderer means no page hand-builds a <ul> of sentences. `head`, when given, is the
  // column names (text, escaped) over the rows, for a list whose cells do not name themselves.
  const tblRec = (rows, cls = "", head = null) =>
    `<table class="rec${cls ? ` ${cls}` : ""}">${head ? `<tr>${head.map((h) => `<th>${esc(h)}</th>`).join("")}</tr>` : ""}${rows.map((r) => {
      const cells = Array.isArray(r) ? r : r.cells;
      return `<tr${r.cls ? ` class="${r.cls}"` : ""}>${cells.map((c) => `<td>${c}</td>`).join("")}</tr>`;
    }).join("")}</table>`;

  // A page head (ui.md rule 7): the view's title and count on the left, its one primary action
  // (html, a button) on the right. The title is a secHead.
  const pageHead = (id, title, n, action, level) =>
    `<div class="kb-phead">${secHead(id, title, n, level)}${action ? `<div class="kb-pact">${action}</div>` : ""}</div>`;

  // The button that opens a dialog (kind "primary" or ""), for a page head's action.
  const dialogButton = (id, label, kind = "primary") =>
    `<button type="button" class="btn${kind ? ` ${kind}` : ""}" data-dlgopen="${esc(id)}">${esc(label)}</button>`;

  // A dialog (ui.md rule 7): the one place a create or edit form opens, never inline above a page's
  // tiles. A native <dialog> shown with showModal, so focus stays in it and Esc closes it. A form,
  // so Enter (the phone's Go) submits: the page listens for `submit` on #<id>-form, and draws its
  // fields (html) into #<id>-body. ui.css lays it out as a centred panel, and a bottom sheet at
  // phone width, from the same markup. o.submit is the primary button's label. The submit carries
  // data-pending="<id>": a site's write layer (agent-web's mutate, pending: id) marks it busy while
  // the dialog's write runs, and frees it when the write answers, open or closed.
  const dialog = (id, title, body, o = {}) =>
    `<dialog class="kb-dlg" id="${esc(id)}" aria-labelledby="${esc(id)}-t">` +
    `<form id="${esc(id)}-form" class="kb-dlg-form" novalidate>` +
    `<div class="kb-dlg-h"><h2 id="${esc(id)}-t">${esc(title)}</h2>` +
    `<button type="button" class="kb-dlg-x" data-dlgclose aria-label="Close">&times;</button></div>` +
    `<div class="kb-dlg-b" id="${esc(id)}-body">${body}</div>` +
    `<div class="kb-dlg-foot">${errPanel("", { id: `${id}-msg` })}` +
    `<button type="button" class="btn" data-dlgclose>Cancel</button>` +
    `<button type="submit" class="btn primary" id="${esc(id)}-go" data-pending="${esc(id)}">${esc(o.submit || "Save")}</button></div>` +
    `</form></dialog>`;

  // A sheet: a dialog of controls that act as they change (a table's filters), so no form and no
  // submit, only Done; its close button takes focus. Its body is .kb-dlg-sb, not .kb-dlg-b, whose field
  // rules would follow the controls if the page lays them out in place while it is shut (agent-web's
  // filter bar on a desk). o.cls adds the page's own class to the <dialog>.
  const sheet = (id, title, body, o = {}) =>
    `<dialog class="kb-dlg${o.cls ? ` ${esc(o.cls)}` : ""}" id="${esc(id)}" aria-labelledby="${esc(id)}-t">` +
    `<div class="kb-dlg-h"><h2 id="${esc(id)}-t">${esc(title)}</h2>` +
    `<button type="button" class="kb-dlg-x" data-dlgclose aria-label="Close" autofocus>&times;</button></div>` +
    `<div class="kb-dlg-sb">${body}</div>` +
    `<div class="kb-dlg-foot"><button type="button" class="btn primary" data-dlgclose>Done</button></div></dialog>`;

  // Mount a dialog once, at the end of <body>, outside every tab's repainted element, so a re-read
  // under it never wipes what is being typed. Returns the element.
  const dialogMount = (id, title, body, o) => {
    if (!document.getElementById(id)) document.body.insertAdjacentHTML("beforeend", dialog(id, title, body, o));
    return document.getElementById(id);
  };

  // Open it with its autofocus field focused (else its first field) and a fresh message line.
  const dialogOpen = (id) => {
    const d = document.getElementById(id);
    if (!d) return;
    dialogSay(id, "");
    if (!d.open) d.showModal();
    const f = d.querySelector("[autofocus]") || d.querySelector(".kb-dlg-b input, .kb-dlg-b textarea, .kb-dlg-b select");
    if (f) f.focus();
  };
  // Close it with a fresh message line; a write still running keeps its submit busy until it answers.
  const dialogClose = (id) => { const d = document.getElementById(id); dialogSay(id, ""); if (d && d.open) d.close(); };

  // Say msg (text) on the dialog's message line.
  const dialogSay = (id, msg) => {
    const m = document.getElementById(`${id}-msg`);
    if (m) m.textContent = msg || "";
  };

  // One listener for every page: a data-dlgopen button opens its dialog, a data-dlgclose one or a
  // click on the backdrop (the <dialog> itself, outside its form) closes the one it is in. A click
  // closes from the backdrop only when the press began there too: a drag that selects a field's
  // text and lets go outside the panel lands its click on the <dialog>, and must not close it.
  if (typeof document !== "undefined" && typeof document.addEventListener === "function") {
    let downOn = null;
    document.addEventListener("pointerdown", (e) => { downOn = e.target; });
    document.addEventListener("click", (e) => {
      const t = e.target;
      const open = t.closest && t.closest("[data-dlgopen]");
      if (open) { dialogOpen(open.dataset.dlgopen); return; }
      const d = t.closest && t.closest("dialog.kb-dlg");
      if (d && ((t === d && downOn === d) || t.closest("[data-dlgclose]"))) dialogClose(d.id);
    });
  }

  return { esc, secHead, pageHead, fold, errPanel, clamp2, clamp1, rec2, tblRec, dialog, sheet, dialogButton, dialogMount, dialogOpen, dialogClose, dialogSay };
})();
