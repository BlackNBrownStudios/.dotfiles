"use strict";
// The Daily tab: a nav (dayNav), then today's daily note, its `## Focus` lanes as cards, from
// /api/focus (hub-core `focus`, the same reader as the hub's Daily tab).
// `#daily/<target>` opens another note in the same view: a day (`daily:2026-11-04`) or a
// `[[wikilink]]` target (`status/inbox`), which the notes CLI resolves and keeps inside the notes.
// `#daily/outbox` is the outbox editor (outbox.js) in its place, not the note. Links in a note are
// plain `href="#..."`, so the browser's Back returns from one. Rendered draws the note; Raw is its
// markdown, to copy. Project tasks are the Projects tab's; this view is the note alone.
// Edit swaps the note for its markdown in a textarea; Save is one PUT /api/focus with the hash
// the page read (`notes put --base`), so a note that changed since (nvim, a sweep, a sync) is
// never overwritten: a 409 shows it as it is now beside yours, and you choose. The edit is kept
// in localStorage until saved or discarded, so a phone that drops the tab loses nothing.
// On a day note each task row is live: its box ticks or unticks it, `-` removes it (with Undo),
// and each named lane but Done has a `+` line that adds a task tagged with the lane. Each is the
// one line changed in the note as read, saved like Edit's Save (`notes put --base`), so a note
// that changed since is shown as it is now and nothing is written over it.
// The day's Briefing comes with the day (hub-core View.brief) and is drawn as one fold after
// the lanes. Each lane and section carries its lines in the note (`line`, `lines`), which is
// where a row action writes.
// The notes verbs that are not one line of this note are hub-core action table rows (GET
// /api/action, `on: daily` and `on: focus`), run by POST /api/action/{name}: the capture bar on a
// day note files a line to the captures inbox, the backlog, a new zettel or a new meeting log, and
// an open Focus row's `...` opens its actions (start, move, to outbox). A row action names the row
// by its whole line as the page read it (`--exact`), so a row changed since matches nothing and
// nothing is written; the note is read again after every action.

// `links` are the nav's places from the last read (View.places: a day's own links, else
// today's), kept while the outbox is open or a read's places are null; null until a read. `undo` is the note as it was
// before the last row removed.
// The action table's notes rows are actbar.js's (AB.rows, abLoad), never a copy here.
// `menu` is the row whose actions are open ({ n: its line number, line: its text then }), `capTo` the capture bar's choice, `did` the last
// action's answer ({ text, href }).
const fcs = { data: null, err: null, raw: false, open: {}, copied: false, edit: null, saved: null, links: null, undo: null, menu: null, capTo: null, did: null };

const DRAFT = "focus-draft:";
function loadDraft(path) { try { return JSON.parse(localStorage.getItem(DRAFT + path) || "null"); } catch { return null; } }
function keepDraft(e) { try { localStorage.setItem(DRAFT + e.path, JSON.stringify({ base: e.base, text: e.text, at: Date.now() })); } catch { /* storage off: the edit lives in the page only */ } }
function dropDraft(path) { try { localStorage.removeItem(DRAFT + path); } catch { /* nothing kept */ } }

const focusTarget = () => st.arg || "daily";
const focusHref = (t) => hrefTo("note", t);
const focusPath = (t) => "/api/focus?t=" + encodeURIComponent(t);
// The note as it is now, whatever was read before (a write that found its row moved).
const readNote = (t) => queryFresh(focusPath(t));
const isDone = (name) => /^done$/i.test(name || "");

// Nothing watches ~/.notes (dashboards.md rule 9 is open on it), so the note reads on every show
// (stale 0), which a note link or a day button is too, and on Refresh; what this browser kept of
// the same note draws while it does. A page opened straight on the outbox reads one note, for the
// nav's places. A read that lands after the reader moved on is not what the page asks for now.
const focusQ = queryTab("daily", {
  reads: () => [focusPath(focusTarget())],
  shown: () => st.tab === "daily" && (!outboxOpen() || !fcs.links),
  stale: 0,
  got(p, path) {
    if (p.data !== undefined && p.path === path) fcs.data = p.data;
    fcs.err = p.errPath === path ? p.err : null;
  },
  draw: () => redraw(),
});
// The note read again now; resolves once it landed (an action waits for it before saying how it went).
const refreshFocus = () => focusQ.refresh();
// A re-read while editing must not touch what is being typed: only the line under it changes.
function redraw() {
  if (st.tab !== "daily") return;
  if (outboxOpen()) { dayNav(); return; }
  if (fcs.edit && fcs.edit.drawn) { editStatus(); dayNav(); } else renderFocus();
}

// A fold that is open the first time it is drawn (lanes but Done) stays as the reader leaves it.
function seed(k, open) { if (!(k in fcs.open)) fcs.open[k] = open; }

const outboxOpen = () => st.arg === "outbox";

// The one reply under Needs you, the control the briefing's line names (hub_core::briefing TAKE_ALL,
// action_table `batch-take`): each ask of today's batch answered with its pick; one with no pick stays for its card.
// Its bar (actbar.js) asks and answers beside it; fcs.take holds what was said when there was nothing to ask.
function takeAll() {
  const t = fcs.take || {};
  const said = t.err ? errPanel(t.err) : t.out ? `<div class="muted">${esc(t.out)}</div>` : "";
  return `<div class="opts"><button class="btn sm" data-f="take"${pendingAttrs("focus:take")}>Take all picks</button>${actSlot("focus:take")}</div>${said}`;
}

async function takePicks() {
  if (mutating("focus:take")) return;
  const t = fcs.take = {};
  abForget("focus:take");
  renderFocus();
  // The question names each ask and its pick: the briefing has room for only a few of them.
  let picks;
  try { picks = (await queryFresh("/api/home/picks")).map(shownFull); }
  catch (e) { t.err = `The picks could not be read, so nothing was answered: ${e.message}`; return renderFocus(); }
  if (fcs.take !== t) return;  // a second click while the list was read: that one asks
  if (!picks.length) { t.out = "No ask has a pick to take."; return renderFocus(); }
  actAsk("focus:take", "batch-take", {}, refreshFocus, { pending: "focus:take",
    ask: `Answer ${picks.length === 1 ? "this ask" : `these ${picks.length} asks`} with the pick shown? One posted since this morning's batch stays open.\n\n${picks.join("\n")}` });
}

// The day's briefing, read whole with the day, as an open fold; a day without one draws none.
function briefFold() {
  const b = fcs.data.brief;
  if (!b || !b.note.exists) return "";
  seed("brief", true);
  const body = b.sections.map((s) => ((t) => (t ? `<h3>${esc(t)}</h3>` : ""))(shownFull(s.title)) + md(s.markdown, { notes: true }) + (s.markdown.includes("Take all picks") ? takeAll() : "")).join("");
  return cfold("brief", `<b>Briefing</b> <a class="muted" href="${focusHref(b.note.target)}">open</a>`, `<div class="md">${body}</div>`, fcs.open);
}

// The day's refs as their count, one link to that day on Reports (hub_core::focus `reports`); a
// day with none, or whose reports could not be read, keeps its ## Refs as written.
function refsLine() {
  const r = fcs.data.reports;
  return r ? `<a class="dref" href="${esc(r.link)}"><b>${esc(r.label)}</b> <span class="muted">${esc(shownFull(r.text))}</span></a>` : "";
}

const liveRows = () => !!fcs.data && !!fcs.data.note.date && !fcs.edit;

// A lane's `+` line: Done takes no new rows, and the rollup is another note's.
function addRow(l) {
  if (!liveRows() || isDone(l.name)) return "";
  return `<form class="tadd" data-id="${esc(l.name)}"><button class="tplus" title="Add a task to ${esc(l.name)}" aria-label="Add a task to ${esc(l.name)}">+</button>` +
    `<input name="t" data-free placeholder="Add to ${esc(l.name)}" autocomplete="off" enterkeyhint="done"></form>`;
}

// One lane of the Focus block as a card: its name and count, its tasks; Done starts folded and an
// empty lane says so in one line. Urgent and High take the priority tints Queue uses.
function laneCard(l) {
  const done = isDone(l.name);
  const k = "lane:" + l.name;
  seed(k, !done);
  const n = done ? l.done : l.open;
  const tint = /^urgent$/i.test(l.name) ? " urgent" : /^high$/i.test(l.name) ? " high" : done ? " done" : "";
  const head = `<span class="dln">${esc(l.name)}</span><span class="dlc">${n}</span>`;
  if (!l.markdown) {
    const add = addRow(l);
    return `<div class="dlane empty${tint}"><div class="dlh">${head}<span class="muted">nothing here</span></div>${add ? `<div class="md">${add}</div>` : ""}</div>`;
  }
  // Every task in the Urgent lane carries #urgent; the lane says it once.
  const own = new RegExp(`(^|\\s)#${l.name.replace(/\W/g, "")}(?![\\w:/-])`, "gim");
  const text = l.markdown.replace(own, "$1");
  const at = liveRows() ? l.lines : null;
  const acts = rowActs() && actsOn("focus").length > 0;
  return fold(`dlane${tint}`, head, `<div class="md">${md(text, { notes: true, rows: at, acts })}${rowMenu(l)}${addRow(l)}</div>`,
    { k, open: fcs.open[k], sum: ' class="dlh"' });
}

// A link's short name for a button: its label when it has one, else the last part of its path
// that is a word (not a date, a number, an index or a _folder): `status/inbox` is Inbox.
function linkName(l) {
  const label = shownFull(l.label);
  if (label && label !== l.target) return label;
  const parts = l.target.split("/").reverse();
  const w = parts.find((p) => !/^(\d[\d-]*|index|moc|_.*)$/i.test(p)) || parts[0];
  return w.charAt(0).toUpperCase() + w.slice(1).replace(/[-_]/g, " ");
}

// The places the nav always has, Daily first; the read's places follow them.
const PLACES = [{ target: "daily", name: "Daily" }, { target: "outbox", name: "Outbox" }, { target: "status/inbox", name: "Inbox" }];

// The open note's parts the nav jumps to: each lane with something in it, the rollup and each
// titled section. A day's Links footer is not one: the nav lists those links already.
function noteParts() {
  const v = fcs.data;
  if (!v || !v.note.exists || fcs.raw || fcs.edit || outboxOpen()) return [];
  const f = v.focus, parts = [];
  if (f) {
    for (const l of f.lanes) if (l.markdown) parts.push({ k: "lane:" + l.name, name: l.name, n: isDone(l.name) ? l.done : l.open });
    if (v.note.date && v.brief && v.brief.note.exists) parts.push({ k: "brief", name: "Briefing", target: v.brief.note.target });
    if (f.rollup) parts.push({ k: "rollup", name: "Rollup" });
  }
  for (const s of v.sections) {
    const t = shownFull(s.title);
    if (t && !(v.note.date && t === "Links")) parts.push({ k: "sec:" + t, name: t });
  }
  return parts;
}

// Daily's one nav: a column beside the note on a wide screen, a strip that scrolls sideways on a
// phone (app.css). The places (Daily, Outbox with its waiting count, Inbox, then the read's
// places in their order, each once) and then the open note's parts. Only the view open now is
// marked; each place opens in this view, so Back returns.
function dayNav() {
  if (fcs.data && fcs.data.places) fcs.links = fcs.data.places;
  const t = focusTarget().split(/[|#]/)[0].trim();
  const cur = outboxOpen() ? "outbox" : /^daily(:|$)/.test(t) ? "daily" : t;
  const parts = noteParts();
  // A briefing drawn on the page is a part of it, not a second place beside it.
  const seen = new Set(parts.filter((p) => p.target).map((p) => p.target));
  const places = [...PLACES, ...(fcs.links || []).map((l) => ({ target: l.target, name: linkName(l), missing: !l.exists }))]
    .filter((p) => !seen.has(p.target) && seen.add(p.target));
  const n = (p) => (p.target === "outbox" && obx.view ? ` <span class="dlc">${obx.view.doc.waiting}</span>` : "");
  let html = places.map((p) => `<a class="dn${p.missing ? " missing" : ""}" href="${p.target === "daily" ? hrefTo("tab", "daily") : focusHref(p.target)}"` +
    ` title="${esc(p.target)}${p.missing ? " (no such note)" : ""}"${p.target === cur ? ` aria-current="page"` : ""}>${esc(p.name)}${n(p)}</a>`).join("");
  if (parts.length) {
    html += `<span class="dng">This note</span>` + parts.map((p) =>
      `<button class="dn part" data-jump="${esc(p.k)}">${esc(p.name)}${p.n != null ? ` <span class="dlc">${p.n}</span>` : ""}</button>`).join("");
  }
  $("d-nav").innerHTML = html;
}

// A note's markdown; only the inbox page's handled rows get live checkboxes.
// On a day note a titled section's task rows are live too.
const noteMd = (text, rows) => md(text, { notes: true, rows });

function sectionFold(s, open) {
  const t = shownFull(s.title), k = "sec:" + (t || "top");
  seed(k, open);
  const at = liveRows() && t ? s.lines : null;
  return cfold(k, `<b>${esc(t || "Top")}</b>`, `<div class="md">${noteMd(s.markdown, at)}</div>`, fcs.open);
}

// The page head: which note (a day reads as its date) and its open and done counts, with the day
// steps, Edit and Rendered/Raw as its actions. The nav is the way to today and back to it.
function focusHead(v) {
  const n = v.note, f = v.focus;
  const title = shownFull(n.title), day = n.date ? (title !== n.date && title ? title : n.date) : n.rel;
  const counts = f ? `${f.open} open, ${f.done} done` : null;
  const nav = [
    n.prev ? `<a class="btn sm" href="${focusHref("daily:" + n.prev)}" title="${esc(n.prev)}" aria-label="Day before">&lt;</a>` : "",
    n.next ? `<a class="btn sm" href="${focusHref("daily:" + n.next)}" title="${esc(n.next)}" aria-label="Day after">&gt;</a>` : "",
    `<button class="btn sm" data-f="refresh">Refresh</button>`,
    // The outbox's one editor is #daily/outbox (`notes put` refuses it).
    n.exists && !fcs.edit && n.rel !== "outbox" ? `<button class="btn sm" data-f="edit">${loadDraft(n.path) ? "Edit (draft)" : "Edit"}</button>` : "",
    fcs.saved && fcs.saved.path === n.path && !fcs.edit ? `<span class="muted">Saved ${esc(fcs.saved.at)}</span>` : "",
  ].join("");
  const seg = `<div class="seg"><button data-f="rendered"${fcs.raw ? "" : ` class="on"`}>Rendered</button><button data-f="raw"${fcs.raw ? ` class="on"` : ""}>Raw</button></div>`;
  return pageHead("", day, counts, nav + (fcs.edit ? "" : seg));
}

function focusBody(v) {
  const n = v.note;
  if (!n.exists) return `<div class="empty">${n.date ? `No note for ${esc(n.date)} yet.` : `No note at ${esc(n.rel)}.`}</div>`;
  if (fcs.raw) {
    return `<div class="opts"><button class="btn sm" data-f="copy">${fcs.copied ? "Copied" : "Copy"}</button>` +
      `<span class="muted">${esc(n.path)}</span></div><pre class="raw">${esc(n.markdown)}</pre>`;
  }
  let html = "";
  const f = v.focus;
  if (f) {
    html += f.lanes.map(laneCard).join("");
    if (n.date) html += briefFold();
    if (f.rollup) { seed("rollup", false); html += cfold("rollup", "<b>Rollup</b>", `<div class="md">${md(f.rollup, { notes: true })}</div>`, fcs.open); }
  }
  if (n.date) html += refsLine();
  // A daily note's other sections fold away under Focus; a note opened from a link is the
  // thing being read, so it is open, with its untitled top drawn as is. A day's Links footer
  // is the nav's places already.
  for (const s of v.sections) {
    if (n.date && shownFull(s.title) === "Links") continue;
    if (!f && !shownFull(s.title)) html += `<div class="md">${noteMd(s.markdown)}</div>`;
    else html += sectionFold(s, !f);
  }
  if (!html) html = `<div class="empty">This note is empty.</div>`;
  return html;
}

// The line under the textarea: what Save will do now.
function editLine() {
  const e = fcs.edit, now = fcs.data && fcs.data.note;
  if (mutating("focus:edit")) return "Saving...";
  if (!e.stale && now && now.path === e.path && now.hash !== e.base) return "This note changed elsewhere since you opened it; Save will show both.";
  return e.text === e.orig ? "No changes yet." : "Unsaved changes, kept on this device until you save.";
}
function editStatus() { const s = $("f-edit-st"); if (s && fcs.edit) s.textContent = editLine(); }

function editBody() {
  const e = fcs.edit;
  let html = `<div class="opts"><span class="muted">Editing ${esc(e.rel)}</span><button class="btn sm" data-f="cancel">Cancel</button></div>`;
  if (e.stale) {
    seed("edit:now", false);
    html += errPanel("This note changed after you opened it. Nothing was written.", { card: true }) +
      cfold("edit:now", "<b>The note as it is now</b>", `<pre class="raw">${esc(e.stale.markdown)}</pre>`, fcs.open) +
      `<div class="opts"><button class="btn sm primary" data-f="over"${pendingAttrs("focus:edit")}>Save mine over it</button>` +
      `<button class="btn sm" data-f="copymine">${e.copied ? "Copied" : "Copy mine"}</button><button class="btn sm" data-f="discard">Discard mine</button></div>`;
  }
  html += `<textarea id="f-edit" spellcheck="false" autocapitalize="off">${esc(e.text)}</textarea>`;
  html += `<div class="opts">${e.stale ? "" : `<button class="btn sm primary" data-f="save"${pendingAttrs("focus:edit")}>Save</button>`}<span id="f-edit-st" class="muted">${esc(editLine())}</span></div>`;
  if (e.err) html += errPanel(e.err);
  return html;
}

// Open the editor on the note drawn. A kept draft comes back; one made on an older read of the
// note opens straight on the changed view, the draft beside the note as it is now.
function startEdit() {
  const n = fcs.data.note, d = loadDraft(n.path);
  fcs.edit = { path: n.path, rel: n.rel, target: focusTarget(), orig: n.markdown, base: d ? d.base : n.hash, text: d ? d.text : n.markdown, stale: d && d.base !== n.hash ? n : null, err: null };
  fcs.saved = null;
  renderFocus();
}

function endEdit() { if (fcs.edit) dropDraft(fcs.edit.path); fcs.edit = null; renderFocus(); }
// Throwing typed text away asks first; nothing typed, nothing to ask.
function discardEdit() { const e = fcs.edit; if (e && e.text !== e.orig && !confirm("Throw away your edit of " + e.rel + "?")) return; endEdit(); }

// One write of a whole note over the hash it was read at; a 409 answers with it as it is now.
// `pending` is `focus:edit` from the editor, else `focus:note`: a row write while one is out is refused.
const putNote = (t, base, text, pending = "focus:note") => mutate({ route: "/api/focus", method: "PUT", params: { t, base, text }, pending, base: true, throws: true });

async function saveEdit(base) {
  const e = fcs.edit;
  if (!e || mutating("focus:edit")) return;
  e.err = null;
  // Pending before the draw, so the editor draws its Save busy and says it is saving.
  const put = putNote(e.target, base, e.text, "focus:edit");
  put.catch(() => {}); // told by the await below, even when the draw between throws
  renderFocus();
  try {
    const { doc: v, stale: conflict } = await put;
    if (!conflict) {
      dropDraft(e.path); fcs.edit = null; fcs.data = v;
      fcs.saved = { path: v.note.path, at: new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }) };
    } else { fcs.data = v; e.stale = v.note; }
  } catch (err) { e.err = err.message + " Your edit is still here and kept on this device."; }
  renderFocus();
}

// A row action: `change` turns the note's lines into the new lines, or null when the line it
// was drawn from is not what it was (the note moved under the page), and nothing is written.
// `removed` names a removed row for Undo; `base` is the hash to write over (the page's read).
// True when the change was written.
const TASK = /^(\s*[-*+]\s+\[)([ xX/])(\]\s)/;
// A write while the last one is saving is refused, and the page says so.
function refusedBusy() {
  if (!mutating("focus:note")) return false;
  fcs.err = "Still saving the last change; do that again in a moment.";
  renderFocus();
  return true;
}
async function rowEdit(change, removed, base) {
  const v = fcs.data;
  if (!v || !liveRows()) { renderFocus(); return false; }
  if (refusedBusy()) return false;
  // A day's own target, never the `daily` alias, which names another day after midnight.
  const t = v.note.date ? "daily:" + v.note.date : v.note.target;
  const before = v.note.markdown, lines = change(before.split("\n"));
  if (!lines) {
    try { fcs.data = await readNote(t); fcs.err = "That row is not where the page drew it; here is the note as it is now."; }
    catch (e) { fcs.err = `That row is not where the page drew it, and the note was not read again: ${e.message}`; }
    renderFocus();
    return false;
  }
  let ok = false;
  fcs.undo = null; fcs.did = null;
  try {
    const { doc: view, stale: conflict } = await putNote(t, base || v.note.hash, lines.join("\n"));
    fcs.data = view;
    fcs.err = conflict ? "The note changed somewhere else, so nothing was written; here it is as it is now." : null;
    if (!conflict && removed) fcs.undo = { path: view.note.path, what: removed, text: before, base: view.note.hash };
    ok = !conflict;
  } catch (err) { fcs.err = err.message; }
  renderFocus();
  return ok;
}

// A task's box: tick is [x], untick is [ ] (a doing row ticked is done).
function tickRow(box) {
  const n = Number(box.dataset.ln);
  return rowEdit((ls) => {
    const m = TASK.exec(ls[n] || "");
    if (!m) return null;
    ls[n] = ls[n].replace(TASK, `$1${box.checked ? "x" : " "}$3`);
    return ls;
  });
}

// `-` removes the row and the rows nested under it.
function removeRow(n) {
  const ls = fcs.data.note.markdown.split("\n");
  const m = TASK.exec(ls[n] || "");
  if (!m) return rowEdit(() => null);
  const ind = (l) => l.length - l.trimStart().length;
  // Its children run while lines are deeper than it; a blank line inside them does not end them.
  let end = n + 1;
  for (let j = n + 1; j < ls.length; j++) {
    if (!ls[j].trim()) continue;
    if (ind(ls[j]) <= ind(ls[n])) break;
    end = j + 1;
  }
  const what = ls[n].slice(m[0].length).replace(/\s#[\w:/-]+/g, "").trim().slice(0, 60);
  return rowEdit((l) => (l.splice(n, end - n), l), `"${what}"`);
}

// `+` adds `- [ ] <text>` at the end of the lane, tagged #urgent, #high, #normal or #low as the lane is
// (the tag is what the Focus sweep files a task by) unless the text names one itself.
function addTask(lane, text) {
  const l = fcs.data.focus && fcs.data.focus.lanes.find((x) => x.name === lane);
  if (!l || !text.trim()) return Promise.resolve(false);
  const tag = /^(urgent|high|normal|low)$/i.test(lane) && !/(^|\s)#(urgent|high|normal|low)\b/i.test(text) ? " #" + lane.toLowerCase() : "";
  const row = `- [ ] ${text.trim()}${tag}`;
  // Below the lane's last line, or its heading when it has none; a heading that is not one
  // means the page's lines are not this note's.
  return rowEdit((ls) => {
    const after = l.lines.length ? l.lines[l.lines.length - 1] : l.line;
    if (!/^#/.test(ls[l.line] || "") || !(after < ls.length)) return null;
    ls.splice(after + 1, 0, row + (ls[after].endsWith("\r") ? "\r" : ""));
    return ls;
  });
}

// The action table's notes rows, through actbar.js abLoad (read once a page). A failed read says so
// where the capture bar goes (captureBar), draws no `...`, and is tried again when the tab is next opened.
async function loadActs() {
  if (AB.rows) return;
  await abLoad();
  redraw();
}
// The focus verbs act on today's note, so only the page read as `daily` offers them.
const rowActs = () => liveRows() && focusTarget() === "daily";
const actsOn = (on) => (AB.rows || []).filter((a) => a.on === on);

// The capture bar: a line and where it goes, each choice a `daily` row.
function captureBar() {
  const acts = actsOn("daily");
  if (!liveRows()) return "";
  if (!acts.length) return abErr();
  const to = acts.some((a) => a.name === fcs.capTo) ? fcs.capTo : acts[0].name;
  const opts = acts.map((a) => `<option value="${esc(a.name)}"${a.name === to ? " selected" : ""}>${esc(a.label)}</option>`).join("");
  return `<form class="capbar" data-id="capture"><input name="t" data-free placeholder="Capture a line" aria-label="Capture a line" autocomplete="off" enterkeyhint="send">` +
    `<select name="a" aria-label="Where the line goes">${opts}</select><button class="btn sm">Capture</button></form>`;
}

// The open row's actions, under its lane: one form per `focus` row, a field per param but the
// row's line, which is the line as read.
function rowMenu(l) {
  const m = fcs.menu;
  if (!m || !rowActs() || !l.lines.includes(m.n)) return "";
  const forms = actsOn("focus").map((a) => {
    const typed = (m.vals || {})[a.name] || {};
    const fields = a.params.filter((p) => p.name !== "target").map((p) => p.kind === "flag"
      ? `<label class="muted"><input type="checkbox" name="${esc(p.name)}"${typed[p.name] ? " checked" : ""}> ${esc(p.name)}</label>`
      : `<input name="${esc(p.name)}" data-free value="${esc(typed[p.name] || "")}" placeholder="${esc(p.name)}" aria-label="${esc(p.name)}" autocomplete="off" size="8">`).join("");
    return `<form class="tactf" data-id="act:${esc(a.name)}" data-act-name="${esc(a.name)}" title="${esc(a.describe)}">${fields}<button class="btn sm">${esc(a.label)}</button></form>`;
  }).join("");
  return `<div class="tmenu" data-menu="${m.n}"><span class="muted">${esc(m.line.replace(TASK, "").trim())}</span>${forms}<button class="btn sm" data-f="menu-close">Close</button>${actSlot(rowAskKey(m))}</div>`;
}

// What an action printed, and when it is a note it made (a zettel or meeting path in the vault),
// its link.
function didLine(out) {
  const text = String(out || "").trim().split("\n").pop() || "done";
  // The vault is the read note's path less its `rel` and `.md`.
  const n = fcs.data && fcs.data.note, root = n && n.path.endsWith(n.rel + ".md") ? n.path.slice(0, -(n.rel.length + 3)) : null;
  const href = root && text.startsWith(root) && text.endsWith(".md") ? focusHref(text.slice(root.length, -3)) : null;
  return { text, href };
}

const ROW_GONE = /no open focus item matches/;
// Runs a notes row of the action table that asks nothing, with `params`. True when it ran.
async function runAction(name, params) {
  if (!abRow(name) || refusedBusy()) return false;
  let err = null;
  const res = await mutate({ action: name, params, pending: "focus:note", say: (m) => { err = m; } });
  if (!res && !err) return false;
  await ranAction(err, res);
  return !err;
}
// Reads the note again after a run, then says what it printed or why it was refused.
async function ranAction(err, res) {
  // A refusal keeps the menu and what was typed in it, so the reader fixes it and sends again,
  // unless it says the row is gone (notes-cli focus_move.rs): then there is nothing to fix.
  fcs.undo = null; if (!err || ROW_GONE.test(err)) fcs.menu = null;
  await refreshFocus();
  fcs.err = err; fcs.did = err ? null : didLine(res.output);
  redraw();
}
// A row's action that asks first, on the open menu's bar (actbar.js), with the form's fields as
// sent: a refusal keeps the question, unless the row is gone or its menu shut.
const rowAskKey = (m) => `focus:row:${m.line}`;
function rowAsk(m, a, params) {
  if (refusedBusy()) return;
  fcs.err = fcs.did = null;
  actAsk(rowAskKey(m), a.name, Object.fromEntries(a.params.map((p) => [p.name, params[p.name] ?? ""])), null, {
    ask: `${a.label}: ${a.describe}?`, pending: "focus:note", draw: redraw, done: (r) => ranAction(null, r),
    fail: (why) => { if (!ROW_GONE.test(why) && fcs.menu?.line === m.line) return false; ranAction(why); return true; },
  });
}
// A question about what the form no longer says, or from the last time its menu was open, is dropped.
function rowAskDrop() {
  if (!fcs.menu || mutating("focus:note")) return;
  const key = rowAskKey(fcs.menu);
  abForget(key); abPaint(key);
}

// Undo writes the note back as it was, over the hash the remove left; a change since writes nothing.
function undoRemove() {
  const u = fcs.undo;
  return u ? rowEdit(() => u.text.split("\n"), null, u.base) : Promise.resolve(false);
}

function renderFocus() {
  const el = $("d-note");
  const v = fcs.data;
  if (!v) { el.innerHTML = readPanel(fcs.err, "Reading the note..."); return; }
  let html = focusHead(v);
  if (fcs.err) html += errPanel(fcs.err, { card: true });
  if (fcs.undo && fcs.undo.path === v.note.path && !fcs.edit) html += `<div class="opts tundo"><span class="muted">Removed ${esc(fcs.undo.what)}</span><button class="btn sm" data-f="undo">Undo</button></div>`;
  if (fcs.did && !fcs.edit) html += `<div class="opts tundo"><span class="muted">${esc(fcs.did.text)}</span>${fcs.did.href ? `<a class="btn sm" href="${fcs.did.href}">Open</a>` : ""}</div>`;
  if (!fcs.edit) html += captureBar();
  // A line being typed into a lane's `+` line, the capture bar or a row action survives a redraw.
  keepTyping("form.tadd, form.capbar, form.tactf", () => paint(el, html + (fcs.edit ? editBody() : focusBody(v)), fcs.open));
  if (fcs.edit) fcs.edit.drawn = true;
  dayNav();
}

$("d-note").addEventListener("click", (e) => {
  const rm = e.target.closest("[data-rm]");
  if (rm) { e.preventDefault(); removeRow(Number(rm.dataset.rm)); return; }
  const act = e.target.closest("[data-act]");
  if (act) {
    e.preventDefault();
    const n = Number(act.dataset.act);
    // The row is named by its line as drawn now, so a change before the click is no match.
    fcs.menu = fcs.menu && fcs.menu.n === n ? null : { n, line: (fcs.data.note.markdown.split("\n")[n] || "").trimEnd() };
    rowAskDrop();
    renderFocus();
    return;
  }
  const b = e.target.closest("[data-f]");
  if (!b) return;
  const f = b.dataset.f;
  if (f === "refresh") refreshFocus();
  else if (f === "undo") undoRemove();
  else if (f === "take") takePicks();
  else if (f === "menu-close") { fcs.menu = null; renderFocus(); }
  else if (f === "rendered" || f === "raw") { fcs.raw = f === "raw"; fcs.copied = false; renderFocus(); }
  else if (f === "edit" && fcs.data) startEdit();
  else if (f === "cancel" || f === "discard") discardEdit();
  else if (f === "save" && fcs.edit) saveEdit(fcs.edit.base);
  else if (f === "over" && fcs.edit && fcs.edit.stale) saveEdit(fcs.edit.stale.hash);
  else if (f === "copymine" && fcs.edit) {
    const e = fcs.edit;
    navigator.clipboard.writeText(e.text).then(() => { e.copied = true; renderFocus(); }, (err) => { e.err = "copy: " + err.message; renderFocus(); });
  }
  else if (f === "copy" && fcs.data) {
    navigator.clipboard.writeText(fcs.data.note.markdown).then(() => { fcs.copied = true; renderFocus(); }, (err) => { fcs.err = "copy: " + err.message; renderFocus(); });
  }
});
$("d-note").addEventListener("change", (ev) => {
  const b = ev.target;
  if (b && b.dataset && b.dataset.ln) tickRow(b);
  else if (b && b.name === "a" && b.closest("form.capbar")) fcs.capTo = b.value;
});
$("d-note").addEventListener("submit", (ev) => {
  const form = ev.target.closest("form.tadd, form.capbar, form.tactf");
  if (!form) return;
  ev.preventDefault();
  if (form.classList.contains("tactf")) runRowAction(form);
  else if (form.classList.contains("capbar")) sendLine(form, "form.capbar", (t) => runAction(form.elements.a.value, { target: t.trim() }));
  else sendLine(form, "form.tadd", (t) => addTask(form.dataset.id, t));
});
// A `+` line's or the capture bar's text goes to `send`. It is cleared before the write so the
// redraw does not keep it, and put back when nothing was written.
async function sendLine(form, sel, send) {
  const input = form.elements.t, text = input.value;
  if (!text.trim()) { input.focus(); return false; }
  input.value = "";
  const ok = await send(text);
  const again = [...$("d-note").querySelectorAll(sel)].find((f) => f.dataset.id === form.dataset.id);
  if (!ok && again && !again.elements.t.value) again.elements.t.value = text;
  return ok;
}
// A row's action names the row by its line as the menu opened on it, with the form's filled
// fields (a ticked flag is "1").
function runRowAction(form) {
  const m = fcs.menu;
  if (!m) return Promise.resolve(false);
  const params = { target: m.line };
  for (const el of form.querySelectorAll("input[name]")) {
    if (el.type === "checkbox") { if (el.checked) params[el.name] = "1"; } else if (el.value.trim()) params[el.name] = el.value.trim();
  }
  const why = rowRefused(form.dataset.actName, params);
  if (why) { fcs.err = why; fcs.did = null; renderFocus(); return Promise.resolve(false); }
  const a = abRow(form.dataset.actName);
  if (a && a.confirm !== "no") { rowAsk(m, a, params); return Promise.resolve(false); }
  return runAction(form.dataset.actName, params);
}
// What the table would refuse in a row's form, said before any confirm (hub-core notes.rs `mv`).
function rowRefused(name, p) {
  if (name !== "focus-move") return "";
  if (p.tag && p.untag) return "Move takes a tag or untag, not both.";
  return p.to || p.tag || p.untag ? "" : "Move needs a profile to move to, a tag, or untag.";
}
// What is typed in the open menu is kept by row and field, so a repaint after a refusal draws it back.
const keepMenuField = (ev) => {
  const f = ev.target.closest && ev.target.closest("form.tactf"), m = fcs.menu;
  if (!f || !m || !ev.target.name) return;
  ((m.vals ||= {})[f.dataset.actName] ||= {})[ev.target.name] = ev.target.type === "checkbox" ? ev.target.checked : ev.target.value;
  rowAskDrop();
};
$("d-note").addEventListener("change", keepMenuField);
$("d-note").addEventListener("input", (ev) => {
  keepMenuField(ev);
  const e = fcs.edit;
  if (!e || ev.target.id !== "f-edit") return;
  e.text = ev.target.value; keepDraft(e); editStatus();
});
$("d-note").addEventListener("keydown", (ev) => {
  const e = fcs.edit;
  if (!e || ev.target.id !== "f-edit" || !(ev.ctrlKey || ev.metaKey) || (ev.key !== "s" && ev.key !== "Enter")) return;
  ev.preventDefault();
  saveEdit(e.stale ? e.stale.hash : e.base);
});
// A part of the note in the nav opens its fold and scrolls to it.
$("d-nav").addEventListener("click", (e) => {
  const b = e.target.closest("[data-jump]");
  if (!b) return;
  const k = b.dataset.jump;
  const d = [...$("d-note").querySelectorAll("[data-k]")].find((x) => x.dataset.k === k);
  if (!d) return;
  d.open = true; fcs.open[k] = true;
  d.scrollIntoView({ block: "start", behavior: "smooth" });
});
OUTBOX.changed = () => { if (st.tab === "daily") dayNav(); };

// `#daily/outbox` swaps the note for the outbox editor (outbox.js OUTBOX), which keeps its own
// reads.
TABS.daily = {
  show() {
    $("d-note").hidden = outboxOpen();
    $("outbox").hidden = !outboxOpen();
    dayNav();
    // A page opened straight on the outbox has read no note yet; one read brings the nav's places.
    if (outboxOpen()) { OUTBOX.show(); return focusQ.show(); }
    // A different note than the one drawn starts from its own top.
    if (fcs.data && fcs.data.note.target !== focusTarget().split(/[|#]/)[0].trim()) { fcs.data = null; fcs.copied = false; $("daily").scrollTop = 0; }
    // Another note than the one being edited closes the editor; the draft stays on the device.
    if (fcs.edit && fcs.edit.target !== focusTarget()) fcs.edit = null;
    if (fcs.edit) fcs.edit.drawn = false;
    fcs.menu = null; fcs.did = null;
    loadActs();
    return focusQ.show();
  },
  onEvent(ev) {
    OUTBOX.onEvent(ev);
    focusQ.onEvent(ev);
  },
};
