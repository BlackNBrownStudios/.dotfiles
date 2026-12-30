"use strict";
// The Log tab: the hub's Log tab (Prefix i, then 6) for the browser. Day is the page hub-core
// describes (hub_core::day, the one the hub TUI draws too), served by /api/log; page.js draws it.

// A failed re-read keeps what was drawn.
const lst = { day: null, data: null, err: null, open: {} };
const logPath = () => "/api/log" + (lst.day ? "?date=" + lst.day : "");

// The day a past-day link, the stepper, the keys and the chart bars all write: Work's `wday`. The
// shown day stays up until the next one arrives, so stepping never flashes or jumps.
const workDay = () => new URLSearchParams(st.views.log || "").get("wday") || "";
const urlDay = () => { const d = workDay(); return /^\d{4}-\d{2}-\d{2}$/.test(d) ? d : null; };
function syncDay() { const d = urlDay(); if (d !== lst.day) { lst.day = d; logQ.read(); } }
// A day step writes Work's `wday` and syncs Day; Work reads that day when it next shows. The
// latest day is "today", so its URL carries no day.
function goDay(d) { setQuery(tblSet(st.views.log, { day: d && d !== lst.data?.latest ? d : "today" }, "w")); syncDay(); }
function stepDay(n) { const d = lst.data && (n < 0 ? lst.data.prev : lst.data.next); if (d) goDay(d); }

// Sessions with a time record are a table on the shared table (table.js `tblTab`, docs/dashboards.md
// rule 7): hub_core::log_bench `Row for BenchSession`, served under the view keys `b` for the day
// shown, so the day's sessions filter by phase or state (merged, stalled, red) and a filtered list
// is a link.
const BENCH_COLS = {
  name: ["what", "wrap"], phase: ["phase", "n"], prs: ["PRs", "n"], working: ["working", "n"], waiting: ["waiting", "n"],
  stalled: ["stalled", "n"], reds: ["CI reds", "n"], ctx: ["peak ctx", "n"], session: ["session"],
};
const hrs = (h) => (h == null ? "-" : `${h}h`);
const logBench = tblTab({
  tab: "log", id: "lb", el: "log-day", pre: "b", api: "/api/log/bench",
  shown: () => logShows("day"),
  hint: "search, or phase:2/4 state:stalled",
  params: (p) => { if (lst.day) p.set("date", lst.day); },
  wrap: (h) => `<div data-tbl="b">${h}</div>`,
  body: (t) => benchBody(t.data),
  // A day read in flight draws once, with its record.
  render: () => renderLog(),
});

function benchBody(d) {
  const row = (s) => `<tr><td class="wrap" title="${esc(s.plan || "")}">${esc(shownFull(s.name) || s.plan || shortTarget(s.target))}</td><td class="n">${esc(s.phase || "-")}</td><td class="n">${s.prs_merged ?? "-"}</td><td class="n">${hrs(s.working_h)}</td><td class="n">${hrs(s.waiting_h)}</td><td class="n">${hrs(s.stalled_h)}</td><td class="n">${s.ci_reds ?? "-"}</td><td class="n">${s.peak_k ?? "-"}k</td><td class="muted" title="${esc(s.target)}">${esc(clip(shortTarget(s.target), 30))}</td></tr>`;
  return d.rows.length ? tblPanel(tblHead(d.table, BENCH_COLS), d.rows.map(row), "", { table: "bench" }) : tblEmpty(d.table, "No sessions.", "empty");
}

// The rows read for another day are not drawn under this one's head; a failed read says so.
const benchPart = () => (logBench.data?.table ? (logBench.moved() ? "" : logBench.html()) : logBench.err ? errPanel(logBench.err, { card: true }) : "");
// The page's sessions section draws its head over the shared table in place of its `lb` rows.
const daySection = (s) => (s.id === "sessions" ? viewSection({ ...s, parts: [] }, lst.open) + benchPart()
  : s.id === "history" ? innerWrap("log", "history", viewSection(s, lst.open)) : viewSection(s, lst.open));

// The day section's head is the page's, with the stepper under its says line; the history
// section sits in its own inner tab's group.
function renderLog() {
  const el = $("log-day"), d = lst.data;
  if (!d) { el.innerHTML = pageHead("", "Day") + readPanel(lst.err, "Loading."); return; }
  if (logBench.repaint()) return;
  const [day, ...rest] = d.page;
  const nav = `<div class="bhead daynav"><span><button class="btn" data-step="-1"${d.prev ? "" : " disabled"}>Previous day</button>
    <button class="btn" data-step="1"${d.next ? "" : " disabled"}>Next day</button>
    <button class="btn" data-today${lst.day ? "" : " disabled"}>Today</button></span></div>`;
  paint(el, pageHead("", "Day") + viewSays(day.head) + nav + stalePanel(lst.err) + viewParts(day.parts, lst.open) + rest.map(daySection).join(""), lst.open);
}

$("log").addEventListener("click", (e) => {
  const t = e.target;
  const step = t.closest("[data-step]");
  if (step) { stepDay(Number(step.dataset.step)); return; }
  if (t.closest("[data-today]")) { goDay(null); return; }
  const c = viewClick(e, new URLSearchParams());
  if (c && "wday" in c.patch) goDay(c.patch.wday);
});
document.addEventListener("keydown", (e) => {
  if (!logShows("day") || e.ctrlKey || e.metaKey || e.altKey || e.target.closest("input, textarea, select")) return;
  if (e.key === "[") stepDay(-1);
  else if (e.key === "]") stepDay(1);
  else if (e.key === "t") goDay(null);
});

// The Day inner tab's reads. The shown day stays up until the next day's answer lands; any record
// written changes the history charts, so a log event reads it again.
const logQ = tblReads(logBench, {
  tab: "log-day",
  reads: () => [logPath(), logBench.path()],
  keys: ["/api/log"],
  got(p, path) {
    if (p.data !== undefined && p.path === path) lst.data = p.data;
    lst.err = p.errPath === path ? p.err : null;
  },
  draw: () => renderLog(),
  kinds: ["log"],
  shown: () => logShows("day"),
});
// Log's Changes section: fleet-state's transitions over the last day, newest first. /api/log/changes
// answers the section hub-core describes (hub_core::changes::feed, the one the hub TUI draws too)
// and page.js draws it; its switch sets `noisy`, which lists the sync and tree lines too.
const chg = { data: null, err: null, noisy: "" };
const changesPath = () => `/api/log/changes${chg.noisy ? "?noisy=1" : ""}`;
function renderLogChanges() {
  const el = $("log-changes"), head = pageHead("", "Changes");
  if (!chg.data) { el.innerHTML = head + readPanel(chg.err, "Loading."); return; }
  paint(el, head + stalePanel(chg.err) + chg.data.page.map((s) => viewParts(s.parts)).join(""));
}
$("log-changes").addEventListener("click", (e) => {
  const c = viewClick(e, new URLSearchParams({ noisy: chg.noisy }));
  if (!c || !("noisy" in c.patch)) return;
  chg.noisy = c.patch.noisy;
  changesQ.show();
});
// fleet-state writes every minute: Changes reads again on its event while it shows.
const changesQ = queryTab("log", {
  shown: () => logShows("changes"),
  reads: () => [changesPath()],
  got(p) { if (p.data !== undefined) chg.data = p.data; chg.err = p.err; },
  draw: renderLogChanges,
  kinds: ["watch"],
});
LOG_PARTS.push({ sec: "changes", show: changesQ.show, onEvent: changesQ.onEvent });

// The page is the layout's inner tabs (hub_core::layout, app.js INNER_TABS), one per record: the
// strip first, each section in its inner tab's group. An inner tab reads its own sections' data
// when it shows (dashboards rule 10), so opening Log reads Work alone.
function logInner(id) {
  if (id === "day") { syncDay(); logQ.show(); }
  for (const p of LOG_PARTS) if (homeOf("log", p.sec)[0] === id) p.show();
}
TABS.log = {
  show() {
    $("log-strip").innerHTML = innerStrip("log");
    // index.html's sections; the day's history is drawn with renderLog, which groups it there.
    for (const el of $("log").querySelectorAll(':scope > [id^="sec-"]')) innerHide("log", el.id.slice(4), el);
    logInner(innerOf("log", st.arg)[0]);
    seekSection();
  },
  inner: logInner,
  onEvent(ev) { logQ.onEvent(ev); for (const p of LOG_PARTS) p.onEvent(ev); },
};
