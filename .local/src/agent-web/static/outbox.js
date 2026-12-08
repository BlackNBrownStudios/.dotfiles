"use strict";
// The outbox view, Daily's `#daily/outbox` (focus.js shows it in the note's place): the outbox as
// a doc you type into, and what intake did with its lines today. GET /api/outbox is hub_core::outbox (the hub TUI's reader); PUT /api/outbox
// {base, text} is `notes outbox put --base`, a compare-and-swap on the items' hash. The triager
// sweeps 30s after the last save and takes the lines it files out of the doc, so the page and the
// sweep both write it: every write names the hash it started from, and a 409 hands back the
// current doc, which is merged line by line (mergeLines) before saving again.
//
// The line under the cursor is held back (outgoing) until Enter, Send or leaving the box, so a
// sweep never files half a sentence. Reads and writes run one at a time through `sync`. Under the
// box, a link to Flow's inbox (`#flow/inbox`, triage.js), where every waiting line is triaged.

// The idle wait before a save: a UI debounce, not a poll. Each save restarts the sweep's 30s.
const OUTBOX_SAVE_IDLE_MS = 1500;

// `flush` is a Send: the next save takes every line, the one under the cursor too.
const obx = { view: null, base: "", baseText: "", err: null, savedAt: null, held: false, wantRead: true, timer: null, built: false, flush: false, tagsDrawn: false };

const norm = (s) => {
  const ls = String(s || "").split("\n").map((l) => l.replace(/\s+$/, ""));
  while (ls.length && !ls[0]) ls.shift();
  while (ls.length && !ls[ls.length - 1]) ls.pop();
  return ls;
};

// The lines of a not matched one for one in b, in a's order.
function minus(a, b) {
  const left = new Map();
  for (const l of b) left.set(l, (left.get(l) || 0) + 1);
  return a.filter((l) => {
    const n = left.get(l) || 0;
    if (n) left.set(l, n - 1);
    return !n;
  });
}

// mine, less what the other writer took since base, plus what it added; at[i] is where mine's
// line i went (-1 if it was taken). A line typed since base is never in base, so it is never taken.
function mergeLines(base, theirs, mine) {
  const taken = new Map();
  for (const l of minus(base, theirs)) taken.set(l, (taken.get(l) || 0) + 1);
  const lines = [], at = [];
  for (const l of mine) {
    const n = taken.get(l) || 0;
    if (n) { taken.set(l, n - 1); at.push(-1); } else { at.push(lines.length); lines.push(l); }
  }
  for (const l of minus(minus(theirs, base), mine)) lines.push(l);
  return { lines, at };
}

// What a save sends: the box, less the line the cursor is on while it is new and the box has
// focus (held back until Enter or blur). `cursor` is -1 when the box is not focused.
function outgoing(text, cursor, baseLines) {
  const ls = String(text).split("\n");
  if (cursor < 0) return { text: ls.join("\n"), held: false };
  const row = String(text).slice(0, cursor).split("\n").length - 1;
  const l = ls[row].trim();
  if (!l || baseLines.includes(ls[row].replace(/\s+$/, ""))) return { text: ls.join("\n"), held: false };
  ls.splice(row, 1);
  return { text: ls.join("\n"), held: true };
}

const box = () => $("o-doc");
const focused = () => document.activeElement === box();

// Take a doc the server sent: merge it into the box, keeping the cursor on the same line.
function adopt(doc) {
  const b = box();
  const mine = b.value;
  const pos = focused() ? b.selectionStart : -1;
  const m = mergeLines(obx.baseText.split("\n"), doc.text.split("\n"), mine.split("\n"));
  const value = m.lines.join("\n");
  if (value !== mine) {
    b.value = value;
    if (pos >= 0) {
      const before = mine.slice(0, pos).split("\n");
      const row = before.length - 1, col = before[row].length;
      let to = m.at[row];
      if (to < 0) to = Math.max(0, Math.min(row, m.lines.length - 1));
      const at = m.lines.slice(0, to).reduce((n, l) => n + l.length + 1, 0) + Math.min(col, (m.lines[to] || "").length);
      b.setSelectionRange(at, at);
    }
  }
  obx.base = doc.hash;
  obx.baseText = doc.text;
  if (obx.view) obx.view.doc = doc;
}

// The first read: what was typed while it was in flight stays, after the doc read, and is saved as new lines.
function firstRead(text) {
  const b = box(), typed = b.value;
  if (!typed.trim()) { b.value = text; return; }
  const pos = focused() ? b.selectionStart : -1, lead = text ? text.replace(/\n*$/, "\n") : "";
  b.value = lead + typed;
  if (pos >= 0) b.setSelectionRange(lead.length + pos, lead.length + pos);
}

async function putOutbox(base, text) {
  try { return await mutate({ route: "/api/outbox", method: "PUT", params: { base, text }, base: true, throws: true }); }
  catch (e) { throw new Error(`${e.message} Your text is still here; it saves again on the next change.`); }
}

// One read or write at a time: a reply from an older state merged after a newer one would bring
// back lines the sweep took. Asked again while one runs, it runs once more after, so a burst of
// changes is one trailing save (no timer). The doc is read fresh each time and never kept in this
// browser (no queryTab, no `keep`): a box drawn from a kept copy would show lines the sweep has
// since taken as the reader's own, and the next save would put them back. Its hash is the base a
// save names, and query.js owns neither that order nor the merge, so this loop is the doc's one
// path for reads and writes (tabs-app.test.mjs checks no copy is kept).
let syncing = null, syncAgain = false;
function sync() {
  if (syncing) { syncAgain = true; return syncing; }
  syncing = (async () => {
    try { do { syncAgain = false; await syncOnce(); } while (syncAgain); } finally { syncing = null; }
  })();
  return syncing;
}
async function syncOnce() {
  // Send asks for this one save only; a failed read must not leave it on for the next autosave.
  const flush = obx.flush;
  obx.flush = false;
  try {
    if (obx.wantRead || !obx.view) {
      obx.wantRead = false;
      const v = await query("/api/outbox", { stale: 0 });
      if (!obx.view) { obx.view = v; obx.baseText = v.doc.text; obx.base = v.doc.hash; firstRead(v.doc.text); }
      else { obx.view = v; adopt(v.doc); }
      renderHandled();
    }
    // A 409 is the sweep landing between our read and write: merge and go again, at most twice.
    // The cursor is read each try, since a merge moves it.
    let stale = false;
    for (let tries = 0; tries < 3; tries++) {
      const out = outgoing(box().value, focused() && !flush ? box().selectionStart : -1, norm(obx.baseText));
      obx.held = out.held;
      // Send with nothing new still says when the outbox last had everything.
      if (norm(out.text).join("\n") === norm(obx.baseText).join("\n")) { if (flush) obx.savedAt = Date.now(); stale = false; break; }
      const r = await putOutbox(obx.base, out.text);
      adopt(r.doc);
      stale = r.stale;
      if (!stale) { obx.savedAt = Date.now(); break; }
    }
    obx.err = stale ? "The outbox kept changing while saving. Your text is still here; it saves again on the next change." : null;
  } catch (e) { obx.err = e.message; }
  renderStatus();
}

function soon() {
  clearTimeout(obx.timer);
  obx.timer = setTimeout(sync, OUTBOX_SAVE_IDLE_MS);
}

function statusText() {
  if (obx.err) return errPanel(obx.err, { tag: "span" });
  const v = obx.view;
  if (!v) return `<span class="muted">Reading the outbox...</span>`;
  const parts = [`${v.doc.waiting} waiting`];
  if (obx.savedAt) parts.push(`sent ${clock(obx.savedAt)}`);
  if (obx.held) parts.push("the line you are on sends on Enter or Send");
  parts.push("the sweep files lines 30s after you stop typing");
  return `<span class="muted">${esc(parts.join("; "))}.</span>`;
}

function handledHtml(v) {
  const head = secHead("", "Handled today", v.handled.length || null);
  if (!v.handled.length) return head + `<div class="muted">Nothing handled yet today.</div>`;
  return head + tblRec(v.handled.map((s) => {
    const warn = s.action === "left" || s.action === "refused";
    const id = s.id ? " " + s.id : "";
    const to = s.to ? ` in <a class="wl" href="${hrefTo("project", s.to)}">${esc(s.to)}</a>` : "";
    const why = s.why ? ` <span class="muted">(why: ${esc(s.why)})</span>` : "";
    return { cells: [`<span class="muted">${esc(String(s.ts).slice(11, 16))}</span>`, `${esc(s.action)}${esc(id)}${to}: ${esc(s.text)}${why}`], cls: warn ? "warn" : "" };
  }), "o-steps");
}

// The intake tags, notes-cli's one table (`notes outbox tags`), folded under the box. Drawn once
// a read brings them, so an open fold stays open across reads.
function tagsHtml(tags) {
  if (!tags || !tags.length) return "";
  return fold("o-tags", "Tags", tblRec(tags.map((t) => [`<code>${esc(t.tag)}</code>`, `<span class="muted">${esc(t.does)}</span>`])), { sum: ' class="muted"' });
}
function renderTags() {
  // A doc with no tags (a notes older than the table) leaves the fold for a later read.
  if (obx.tagsDrawn || !obx.view || !(obx.view.doc.tags || []).length) return;
  obx.tagsDrawn = true;
  $("o-tags").innerHTML = tagsHtml(obx.view.doc.tags);
}

function renderStatus() { $("o-said").innerHTML = statusText(); }
function renderHandled() { if (obx.view) $("o-handled").innerHTML = handledHtml(obx.view); renderTags(); renderStatus(); OUTBOX.changed(); }

// Send: save now, the line under the cursor included (Ctrl+Enter in the box does the same).
function send() {
  clearTimeout(obx.timer);
  obx.flush = true;
  sync();
}

// Drawn once: a redraw would drop the cursor and the selection out of the box. The box is the
// page, so it stays inline (ui.md rule 7): the head carries its one action, Send, and the save's
// state is the line under the head.
function build() {
  if (obx.built) return;
  obx.built = true;
  $("outbox").innerHTML =
    pageHead("outbox", "Outbox", null, `<button type="button" class="btn primary" id="o-send">Send</button>`) +
    `<div class="cline muted" id="o-said"></div>` +
    `<textarea id="o-doc" spellcheck="true" placeholder="One ask per line, tags anywhere on it."></textarea>` +
    `<div class="cline muted">Every waiting line, with its triage: <a class="wl" href="${hrefTo("section", "flow/inbox")}">Flow, inbox</a></div>` +
    `<div id="o-tags"></div><div id="o-handled"></div>`;
  const b = box();
  b.addEventListener("input", soon);
  b.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); send(); } else if (e.key === "Enter") soon();
  });
  b.addEventListener("blur", () => { clearTimeout(obx.timer); sync(); });
  $("o-send").addEventListener("click", send);
}

// Not a tab of its own: Daily calls these, and sets `changed` to redraw its nav's waiting count.
const OUTBOX = {
  changed() {},
  show() { build(); obx.wantRead = true; sync(); },
  onEvent(ev) {
    if (ev.kind !== "outbox" && ev.kind !== "resync") return;
    obx.wantRead = true;
    if (st.tab === "daily" && st.arg === "outbox") sync();
  },
};
