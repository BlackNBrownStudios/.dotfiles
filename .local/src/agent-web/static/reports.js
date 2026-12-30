"use strict";
// The Reports tab: what agents filed for the human, from hub_core::reports (the one reader;
// notes-cli `notes report` owns the files). /api/reports is the head (the moved count, the unread
// count); Today and Archive are each a table on the shared table, from /api/reports/today and
// /api/reports/archive. A row opens in place: its body is the note `/api/focus` reads, and opening
// an unread report marks it read (`POST /api/reports/read`). `#reports/<id>` opens that report
// and `#reports/<date>` that day (Daily's Refs line), each link served by hub_core::links. The
// Rundowns inner tab is the shepherd's kept sum-ups (shepherd.js reads and words them).

// Nothing watches ~/.notes (dashboards.md rule 9 is open on it), so the open tab re-reads on a
// timer; a report lands a few times a day.
const REPORTS_REFRESH_MS = 60e3;
const REPORT_DATE = /^\d{4}-\d{2}-\d{2}$/;
// A report id is its day and slug.
const REPORT_ID = /^\d{4}-\d{2}-\d{2}-./;
// data: the head (the day, the moved count, the unread count); open: each fold's state; sel: the
// open report's id; body: the open report's body html (or its read error) by id; marked: the ids
// a read was sent for (a mark-read's answer is the head, via querySet, so a re-read sent before it
// lands on nothing); pending: the URL has not been acted on since the tables were read.
const rps = { data: null, err: null, open: {}, sel: null, body: {}, marked: new Set(), asked: null, pending: true };

// The arg when it names a record (a report id or a day) rather than an inner tab.
const reportArg = () => (INNER_TABS.reports.tabs.some((t) => t[0] === st.arg) ? "" : st.arg || "");

// Both lists are tables on the shared table (table.js `tblTab`, docs/dashboards.md rule 7):
// hub_core::reports `Row for Row`, served under the view keys `t` (Today) and `a` (Archive), so a
// day's reports filter by state, filer or day, and a filtered list is a link. Today's state chips
// (needs you, unread, read, digest, capture) are what its four sections were; `day:2026-12-01`
// is what an Archive day's fold was.
const REPORT_COLS = { report: ["report"], from: ["from"], state: ["state"], when: ["when", "n"] };
const rptNeeds = (t) => (t.data.table.states.find((c) => c.name === "needs you") || {}).n || 0;

const rptToday = tblTab({
  tab: "reports", id: "rt", el: "reports", pre: "t", api: "/api/reports/today",
  hint: "search, or from:inbox-triage state:unread day:2026-12-01",
  shown: () => st.tab === "reports",
  wrap: (h) => `<div data-tbl="t">${h}</div>`,
  head: (t) => secHead("reports", "Reports", tblCount(t.data.table), rptNeeds(t) ? "warn" : ""),
  body: (t) => reportsBody(t, "No reports."),
  render: () => renderReports(),
});
const rptArchive = tblTab({
  tab: "reports", id: "ra", el: "reports", pre: "a", api: "/api/reports/archive",
  hint: "search, or from:inbox-triage day:2026-11-30",
  shown: () => st.tab === "reports",
  wrap: (h) => `<div data-tbl="a">${h}</div>`,
  head: (t) => secHead("archive", "Archive", tblCount(t.data.table)),
  body: (t) => reportsBody(t, "No older reports."),
  render: () => renderReports(),
});

function reportsBody(t, none) {
  const d = t.data;
  return d.rows.length ? tblPanel(tblHead(d.table, REPORT_COLS), d.rows.map(reportRow), "", { table: "rrep" }) : tblEmpty(d.table, none, "empty");
}

const allReports = () => [...(rptToday.data?.rows || []), ...(rptArchive.data?.rows || [])];

function reportBody(r) {
  const b = rps.body[r.id];
  const inner = !b ? `<div class="empty">reading</div>` : b.err ? errPanel(`Report ${NOT_READ}: ${b.err}`, { card: true }) : `<div class="md">${b.html}</div>`;
  return `<tr class="wdet"><td colspan="4">${inner}</td></tr>`;
}

function reportRow(r) {
  // A report names its filer, or nothing; a digest or a capture has no filer, so its kind says what it is.
  const open = r.id === rps.sel, from = r.from || (r.kind === "report" ? "" : r.kind);
  const row = `<tr class="wr${open ? " sel" : ""}${r.unread ? " unread" : ""}" id="sec-r-${esc(r.id)}" data-href="${esc(r.link)}">` +
    `<td>${rec2(esc(r.title.text), shownFull(r.title), esc(r.summary.text), shownFull(r.summary))}</td><td class="muted rfrom" title="${esc(from)}">${esc(from)}</td>` +
    `<td>${statePill(r.state, r.level)}</td><td class="n">${when(r.at)}</td></tr>`;
  return open ? row + reportBody(r) : row;
}

// The page: the moved tile, then Today's table and Archive's and the rundowns, each in its inner
// tab's group. A read with focus in either table's bar repaints around the control only.
function renderReports() {
  const el = $("reports"), d = rps.data;
  const head = pageHead("", "Reports"), rundowns = innerWrap("reports", "rundowns", rundownsHtml());
  // The rundowns are the shepherd's read, so they draw while the reports' is out or failed.
  if (!d) {
    const wait = readPanel(rps.err, "reading the reports");
    paint(el, innerStrip("reports") + head + innerWrap("reports", "reports", wait) + innerWrap("reports", "archive", wait) + rundowns, rps.open);
    return;
  }
  if (rptToday.repaint() || rptArchive.repaint()) return;
  // Unread reports past the stream's week: a tile that opens the Archive holding them.
  const moved = d.moved ? `<div class="kb-tiles roomy">${tile(TILE_WORD.moved, esc(String(d.moved)), "", "unread", hrefTo("section", "reports/archive"), "warn")}</div>` : "";
  // A table not yet read says so (or why it could not be), in its own inner tab's group.
  const part = (t) => (t.data?.table ? t.html() : t.err ? errPanel(t.err, { card: true }) : `<div class="empty">Loading...</div>`);
  paint(el, innerStrip("reports") + head + (rps.err ? readPanel(rps.err) : "") +
    innerWrap("reports", "reports", moved + part(rptToday)) + innerWrap("reports", "archive", part(rptArchive)) +
    rundowns, rps.open);
  seekSection();
}

function reportsBadge() {
  const n = rps.data ? rps.data.unread : 0;
  $("reports-badge").innerHTML = n ? `<span class="kb-badge">${n}</span>` : "";
}

// Both tables read together; each repaints the page as its answer lands, so the first to arrive is not held for the other.
const readReportTables = () => Promise.all([rptToday.refresh(), rptArchive.refresh()]);

// A report's body, read once per open: the note's sections as the Daily tab's reader splits them.
// Its own entry (`#report`), so it never takes Daily's: its kept note or its read out. A failed read
// is kept only to say why; the next open reads it again.
async function readBody(r) {
  try {
    const v = await query("/api/focus?t=" + encodeURIComponent(r.target) + "#report");
    rps.body = {}; rps.body[r.id] = { html: v.sections.map((s) => ((t) => (t ? `<h3>${esc(t)}</h3>` : ""))(shownFull(s.title)) + md(s.markdown, { notes: true })).join("") };
  } catch (e) { rps.body = { [r.id]: { err: e.message } }; }
  if (st.tab === "reports" && rps.sel === r.id) renderReports();
}

// Opening an unread report marks it read, once; the answer is the view as it is after.
async function markRead(r) {
  if (!r.unread || rps.marked.has(r.id)) return;
  rps.marked.add(r.id);
  let ok = false;
  try { rps.data = querySet("/api/reports", await mutate({ route: "/api/reports/read", params: { id: r.id }, throws: true })); reportsBadge(); ok = true; } catch (e) { rps.err = e.message; rps.marked.delete(r.id); }
  // The tables are not re-read: under a `state:unread` view the read would drop the row the reader
  // is in. The loaded row says read; the next poll brings the counts.
  for (const x of allReports()) if (x.id === r.id && ok) Object.assign(x, { unread: false, state: "read", level: "" });
  if (st.tab === "reports") renderReports();
}

// What the URL names: a report opens (in Today or Archive, whichever holds it), a past day filters
// Archive to it, today's date is Today's top. A report the loaded pages do not hold is asked for
// by id (the `id` column pins one record), and found by the read that answers.
function openArg() {
  const a = reportArg(), d = rps.data;
  if (!a || !d || !rptToday.data) return;
  if (REPORT_DATE.test(a)) {
    rps.sel = null;
    if (a === d.today) { innerGo("reports", "today"); return; }
    innerGo("reports", "archive");
    // The day only narrows an Archive the reader has not already searched.
    if (!tblParams(st.views.reports, "a").get("q")) rptArchive.view({ q: "day:" + a });
    return;
  }
  const r = allReports().find((x) => x.id === a);
  if (!r) {
    // Not a report id (a retired section anchor like `#reports/needs`): Today's top, no search.
    if (!REPORT_ID.test(a)) { innerGo("reports", "today"); return; }
    if (rps.asked === a) return;
    rps.asked = a;
    const pin = (q, pre) => tblSet(q, { q: "id:=" + a }, pre);
    setQuery(pin(pin(st.views.reports, "t"), "a"));
    readReportTables().then(() => { rps.asked = null; if (allReports().some((x) => x.id === a)) openArg(); });
    return;
  }
  rps.sel = r.id;
  st.section = "r-" + r.id;
  innerGo("reports", rptArchive.data?.rows.some((x) => x.id === r.id) ? "archive" : "today");
  if (!rps.body[r.id] || rps.body[r.id].err) readBody(r);
  markRead(r);
}

$("reports").addEventListener("click", (e) => {
  const t = e.target;
  if (t.closest("a") || t.closest("summary") || t.closest("tr.wdet")) return;
  const tr = t.closest("tr.wr");
  if (!tr) return;
  // The open row shuts in place; another opens through its link, so Back returns to the list.
  if (tr.classList.contains("sel")) { rps.sel = null; innerGo("reports", innerOf("reports", st.arg)[0]); renderReports(); return; }
  location.hash = tr.dataset.href;
});

// The head and both tables are the tab's reads. The URL is acted on when the tab is shown and when
// the first read of all three has landed, never on a re-read, so a refresh never pulls the reader
// back to the report it names. The badge takes every answer of the head.
const rpsQ = tblReads([rptToday, rptArchive], {
  tab: "reports",
  reads: () => ["/api/reports", rptToday.path(), rptArchive.path()],
  keys: ["/api/reports"],
  got(p) {
    if (p.data !== undefined) rps.data = p.data;
    rps.err = p.err;
    reportsBadge();
  },
  draw() {
    if (rps.pending && rps.data && rptToday.data) { rps.pending = false; openArg(); }
    renderReports();
  },
  ms: REPORTS_REFRESH_MS,
});
// The rundowns read only while their inner tab shows (shepherd.js `shepRepQ`, dashboards rule 10).
TABS.reports = {
  show() { rps.pending = true; shepRepQ.show(); return rpsQ.show(); },
  inner() { shepRepQ.show(); },
  onEvent(ev) { rpsQ.onEvent(ev); shepRepQ.onEvent(ev); },
};
// The nav's badge counts unread reports from the first load, before the tab is opened: the copy
// this browser kept at once, then this read, which the tab's own show shares.
{ const k = queryPeek("/api/reports"); if (k && k.data !== undefined) { rps.data = k.data; reportsBadge(); } }
query("/api/reports", { keep: true }).catch(() => null);
