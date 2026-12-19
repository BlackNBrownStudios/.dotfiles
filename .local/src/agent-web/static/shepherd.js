"use strict";
// Sessions' Shepherd inner tab. The capacity header's shepherd part is `hub_core::capacity`'s;
// this tab holds the full pass, what Binks owes (each line the last `fleet-shepherd check` handed to a pass: its role, how
// long it has been due, and whether the last pass left it unhandled) and every rundown and chat
// answer the shepherd kept (`fleet-shepherd log --rundown`, one file each in
// ~/.agent/shepherd/rundowns), which Reports' Rundowns inner tab draws. The chat is the shepherd's own session:
// opening it shows its transcript and a box that types into its pane, so an answer it gives there
// is also kept as a rundown. The lines a pass skipped on purpose, with why, are the shepherd's
// skips in Log's Actions section.

// open: the rundowns the reader opened (each starts shut, dashboards rule 4).
const RUNDOWNS_PRE = "rd";
const shst = { data: null, err: null, open: new Set() };

// One read answers both places it shows: Sessions' Shepherd inner tab and Reports' Rundowns, at the
// Rundowns page (Reports' `rd` keys) the URL names. A failed re-read keeps the last answer.
const shepPath = () => { const q = tblParams(st.views.reports, RUNDOWNS_PRE).toString(); return "/api/shepherd" + (q ? "?" + q : ""); };
function shepTake(p) {
  if (p.data !== undefined && p.path === shepPath()) shst.data = p.data;
  shst.err = p.err;
}
// Read again (after a skip, a page picked).
const refreshShepherd = () => { queryStale("/api/shepherd"); return Promise.all([shepRepQ.read(), shepSessQ.read()]); };

// A stamp as the reader's local time; the file keeps UTC.
function shepWhen(stamp) {
  const d = new Date(stamp.replace(" UTC", "Z").replace(" ", "T"));
  return isNaN(d) ? esc(stamp) : esc(d.toLocaleString([], { weekday: "short", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" }));
}

function rundownCard(r) {
  return fold("kb-card rd", `<b>${esc(shownFull(r.title))}</b> <span class="muted">${shepWhen(r.stamp)}</span>`, `<div class="rd-body md">${md(r.body)}</div>`,
    { attrs: ` data-file="${esc(r.file)}"`, open: shst.open.has(r.file) });
}

// Minutes since an epoch in seconds, as "12m"; "-" when the ledger does not say.
const shepAge = (t) => (t ? dur((Date.now() / 1e3 - t) / 60) : "-");

// Skip asks why; the shepherd keeps the line out of its passes while it stays due. Its bar is keyed
// by the line's key (the fleet crate's shepherd/receipts.rs Keyer), since the line's minutes move with every check, plus
// its place among the lines sharing that key (the key folds the minutes, so two lines can share it).
function dueRow(d, i = 0, all = []) {
  const n = all.slice(0, i).filter((x) => x.key === d.key).length, key = `due:${d.key}${n ? `#${n + 1}` : ""}`;
  const flag = d.unhandled ? `<span class="pill ask">unhandled</span>` : "";
  return `<div class="kb-card"><div class="pills">${flag}<span class="pill">${esc(d.role || "?")}</span>` +
    `<span class="pill">due ${shepAge(d.first_seen)}</span></div><div class="rd-body">${esc(d.line)}</div>` +
    `<div class="rd-body">${actBar(key, ["shepherd-skip"], { line: d.line }, refreshShepherd)}</div></div>`;
}

// The pass card: hub-core shepherd::Card words `fleet-shepherd stats`, the numbers the Queue chip and Home Assistant show.
function passHtml(c, err) {
  if (!c) return `<div class="empty">fleet-shepherd stats gave nothing${err ? `: ${esc(err)}` : ""}.</div>`;
  const pills = c.flags.map((f) => `<span class="pill ask">${esc(shownFull(f))}</span>`).join("");
  const attach = c.attach ? ` <code>${esc(c.attach)}</code>` : "", why = shownFull(c.why);
  return `<div class="kb-card">` +
    (pills ? `<div class="pills">${pills}</div>` : "") + (why ? `<div class="rd-body">${esc(why)}</div>` : "") +
    `<div class="rd-body">${esc(shownFull(c.now))}${attach}</div><div class="rd-body">${esc(shownFull(c.last))}</div>` +
    `<div class="rd-body muted">${esc(shownFull(c.totals))}</div></div>`;
}

function dueHtml(l) {
  const pass = l.lease_at ? `last pass ${shepAge(l.lease_at)} ago (${esc(l.lease_holder)})` : "no pass yet";
  const owed = l.due.length ? l.due.map(dueRow).join("")
    : `<div class="empty">Nothing due: the last check found nothing to move.</div>`;
  const skips = `<div class="row-end"><button class="btn" data-skips>Skipped on purpose, in Actions</button></div>`;
  return `<h3 class="sub">Due <span class="muted">${l.due.length}, ${pass}</span></h3>${owed}${skips}`;
}

// The Shepherd inner tab: its chat, the pass and what is due.
function renderShepherd() {
  const el = $("ov-shepherd");
  if (!el || st.sel || !sessShows("shepherd")) return;
  const d = shst.data;
  const chat = d && d.target ? `<button class="btn" data-chat>Chat: open ${esc(d.target)} (${esc(d.status)})</button>`
    : '<span class="muted">No shepherd armed. Its lease is set when fleet-shepherd starts a pass.</span>';
  const pass = shst.err ? errPanel(shst.err, { card: true }) : !d ? '<div class="empty">Loading.</div>'
    : passHtml(d.pass, d.pass_error) + dueHtml(d.ledger);
  abKeep(() => paint(el, `<div class="ovbar">${chat}</div>${pass}`));
}

// Reports' Rundowns inner tab: the shepherd's kept sum-ups, a report to the human, newest first,
// the page the server sent (hub_core::layout::page_rows("rundowns") a page) under its pager.
// reports.js draws it in its inner tab's group.
const rundownsShown = () => st.tab === "reports" && innerShown("reports", homeOf("reports", "rundowns"));
function rundownsHtml() {
  const d = shst.data;
  const head = secHead("rundowns", "Rundowns", d?.rundowns.length ? `${d.rundowns_table.shown} newest` : null);
  return head + (shst.err ? errPanel(shst.err, { card: true }) : !d ? '<div class="empty">Loading.</div>'
    : d.rundowns.length ? `<div data-tbl="${RUNDOWNS_PRE}">` +
      d.rundowns.map(rundownCard).join("") + tblPager(d.rundowns_table) + `</div>`
    : '<div class="empty">No rundowns kept yet. The shepherd writes one with <code>fleet-shepherd log --rundown</code> each time it sums up the fleet or answers you in its session.</div>');
}
// Each place reads only while it shows (rule 10), again on the shepherd's event; a link or Back
// that moved the Rundowns page since the last read reads it again.
// TABS.reports calls it.
const shepRepQ = queryTab("reports", { shown: rundownsShown, reads: () => [shepPath()], got: shepTake, draw: () => renderReports(), kinds: ["shepherd"] });
// Sessions' Shepherd inner tab (TABS.sessions calls it); a session coming or going moves the chat line.
const shepSessQ = queryTab("sessions", { shown: () => !st.sel && sessShows("shepherd"), reads: () => [shepPath()], got: shepTake, draw: renderShepherd, kinds: ["shepherd", "sessions"] });

$("scroll").addEventListener("click", (e) => {
  if (st.sel) return;
  if (e.target.dataset.skips !== undefined) showActions("shepherd", "skip");
  else if (e.target.dataset.chat !== undefined) {
    const a = shst.data && st.agents.find((x) => x.target === shst.data.target);
    if (a) openAgent(a);
  }
});
$("reports").addEventListener("click", (e) => {
  if (tblOf(e) !== RUNDOWNS_PRE) return;
  const v = tblPatch(e);
  if (v) { setQuery(tblSet(st.views.reports, v, RUNDOWNS_PRE)); shepRepQ.read(); }
});
// Remember which rundowns are open, so a re-render after a new one keeps the reader's place.
$("reports").addEventListener("toggle", (e) => {
  const f = e.target.dataset && e.target.dataset.file;
  if (f) { if (e.target.open) shst.open.add(f); else shst.open.delete(f); }
}, true);
