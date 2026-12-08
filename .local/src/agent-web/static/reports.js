"use strict";
// The Reports tab: what agents filed for the human, from /api/reports (hub_core::reports, the one
// reader; notes-cli `notes report` owns the files). Today is the tiles, then Needs you, Today's
// stream, Digests and Your notes (those two folded); Archive is every other report by day, a fold
// each. A row opens in place: its body is the note `/api/focus` reads, and opening an unread report
// marks it read (`POST /api/reports/read`). `#reports/<id>` opens that report and `#reports/<date>`
// that day (Daily's Refs line), each link served by hub_core::links.

// Nothing watches ~/.notes (dashboards.md rule 9 is open on it), so the open tab re-reads on a
// timer; a report lands a few times a day.
const REPORTS_REFRESH_MS = 60e3;
const REPORT_DATE = /^\d{4}-\d{2}-\d{2}$/;
// What an empty section says; a folded one with nothing in it is not drawn.
const REPORTS_EMPTY = { needs: "Nothing needs you.", stream: "No reports." };
// data: the view; open: each fold's state; sel: the open report's id; body: the open report's body
// html (or its read error) by id; marked: the ids a read was sent for. A mark-read's answer is the
// view (querySet), so a re-read sent before it lands on nothing.
const rps = { data: null, err: null, open: {}, sel: null, body: {}, marked: new Set() };

// The arg when it names a record (a report id or a day) rather than an inner tab.
const reportArg = () => (INNER_TABS.reports.tabs.some((t) => t[0] === st.arg) ? "" : st.arg || "");

const allReports = (d) => [...d.sections.flatMap((s) => s.rows), ...d.archive.flatMap((a) => a.rows)];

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

// The head names each column's phone role, so table.js's tblStamp lays a row out as lead and glance.
const REPORTS_HEAD = `<tr><th data-role="lead">report</th><th>from</th><th data-role="glance">state</th><th class="n" data-role="glance">when</th></tr>`;
const reportTable = (rows) => tblTable(REPORTS_HEAD, rows.map(reportRow), "rrep");

// A section of Today: its head, its rows; Digests and Your notes start folded, and any fold stays
// as the reader leaves it.
function reportSection(s) {
  const n = s.rows.length;
  if (!n && s.folded) return "";
  const head = secHead(s.folded ? "" : s.id, s.title, n, s.id === "needs" && n ? "warn" : "");
  const inner = n ? reportTable(s.rows) : `<div class="empty">${esc(REPORTS_EMPTY[s.id] || "")}</div>`;
  if (!s.folded) return head + inner;
  return fold("sec-d", head, inner, { k: "sec:" + s.id, id: `sec-${s.id}`, open: rps.open["sec:" + s.id] ?? false });
}

// Today: the tiles and the moved line over Needs you, then each section in Today's group.
function reportsToday(d) {
  const hue = (t) => (t.level === "warn" && t.n ? "var(--b-needs)" : "var(--c-other)");
  const tiles = `<div class="kb-tiles">${d.tiles.map((t) => tile(esc(t.label), t.n, hue(t))).join("")}</div>`;
  const moved = d.moved ? `<div class="muted">${esc(d.moved)}</div>` : "";
  const sec = (id) => { const s = d.sections.find((x) => x.id === id); return s ? reportSection(s) : ""; };
  return innerWrap("reports", "needs", tiles + moved + sec("needs")) + innerWrap("reports", "stream", sec("stream")) +
    innerWrap("reports", "digests", sec("digests")) + innerWrap("reports", "captures", sec("captures"));
}

// Archive: a fold per day, shut unless the reader opened it or a link names it. A day is a record
// (`data-rec`), where a link lands, so the sidebar outline lists Archive and never each day.
function reportsArchive(d) {
  let html = secHead("archive", "Archive", d.archive.length);
  if (!d.archive.length) return html + `<div class="empty">No older reports.</div>`;
  html += d.archive.map((a) => fold("sec-d", `<b>${esc(a.date)}</b> <span class="muted">${esc(a.count)}</span>`, reportTable(a.rows),
    { k: "day:" + a.date, id: `sec-day-${a.date}`, attrs: " data-rec", open: rps.open["day:" + a.date] ?? false })).join("");
  if (d.older_days) html += `<div class="muted more">+${d.older_days} older days</div>`;
  return html;
}

function renderReports() {
  const el = $("reports"), d = rps.data;
  const head = pageHead("", "Reports");
  if (!d) { paint(el, innerStrip("reports") + head + readPanel(rps.err, "reading the reports"), rps.open); return; }
  paint(el, innerStrip("reports") + head + (rps.err ? readPanel(rps.err) : "") +
    reportsToday(d) + innerWrap("reports", "archive", reportsArchive(d)), rps.open);
  seekSection();
}

function reportsBadge() {
  const n = rps.data ? rps.data.unread : 0;
  $("reports-badge").innerHTML = n ? `<span class="kb-badge">${n}</span>` : "";
}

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
  try { rps.data = querySet("/api/reports", await mutate({ route: "/api/reports/read", params: { id: r.id }, throws: true })); reportsBadge(); } catch (e) { rps.err = e.message; rps.marked.delete(r.id); }
  if (st.tab === "reports") renderReports();
}

// What the URL names: a report opens (on Archive when it left Today, its day's fold open), a past
// day opens its fold on Archive, today's date is Today's top.
function openArg() {
  const a = reportArg(), d = rps.data;
  if (!a || !d) return;
  if (REPORT_DATE.test(a)) {
    rps.sel = null;
    if (a === d.today) { innerGo("reports", "today"); return; }
    rps.open["day:" + a] = true;
    st.section = "day-" + a;
    innerGo("reports", "archive");
    return;
  }
  const r = allReports(d).find((x) => x.id === a);
  if (!r) return;
  rps.sel = r.id;
  st.section = "r-" + r.id;
  const day = d.archive.find((x) => x.rows.some((y) => y.id === r.id));
  if (day) { rps.open["day:" + day.date] = true; innerGo("reports", "archive"); }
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

// The URL is acted on when the tab is shown and when the first view arrives, never on a re-read,
// so a refresh never pulls the reader back to the report it names. The badge takes every answer.
const rpsQ = queryTab("reports", {
  reads: () => ["/api/reports"],
  got(p) {
    const first = !rps.data;
    if (p.data !== undefined) rps.data = p.data;
    rps.err = p.err;
    reportsBadge();
    if (first && rps.data && st.tab === "reports") openArg();
  },
  draw: renderReports,
  ms: REPORTS_REFRESH_MS,
});
TABS.reports = {
  show() { openArg(); return rpsQ.show(); },
  onEvent: rpsQ.onEvent,
};
// The nav's badge counts unread reports from the first load, before the tab is opened: the copy
// this browser kept at once, then this read, which the tab's own show shares.
{ const k = queryPeek("/api/reports"); if (k && k.data !== undefined) { rps.data = k.data; reportsBadge(); } }
query("/api/reports", { keep: true }).catch(() => null);
