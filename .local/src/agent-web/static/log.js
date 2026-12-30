"use strict";
// The Log tab: the hub's Log tab (Prefix i, then 6) for the browser. It reads day-log's
// records through /api/log and /api/log/history; every number here is in the record already.

// The charts show this many days; the day picker can step back through the fetched history.
const LOG_CHART_DAYS = 30;
const LOG_HISTORY_DAYS = 120;
// A failed re-read keeps what was drawn: err is the day's, herr the history's.
const lst = { day: null, rec: null, hist: [], err: null, herr: null, open: {} };

// The day's record (the URL's day, or today) and the history the charts and the stepper read.
const logPath = () => "/api/log" + (lst.day ? "?date=" + lst.day : "");
const LOG_HISTORY = "/api/log/history?days=" + LOG_HISTORY_DAYS;

const shownDay = () => (lst.rec && lst.rec.date) || lst.day;
// The day a past-day link, the stepper, the keys and the chart bars all write: Work's `wday`. The
// shown day stays up until the next one arrives, so stepping never flashes or jumps.
const workDay = () => new URLSearchParams(st.views.log || "").get("wday") || "";
const urlDay = () => { const d = workDay(); return /^\d{4}-\d{2}-\d{2}$/.test(d) ? d : null; };
function syncDay() { const d = urlDay(); if (d !== lst.day) { lst.day = d; logQ.read(); } }
// A day step writes Work's `wday` and syncs Day; Work reads that day when it next shows.
function goDay(d) { setQuery(tblSet(st.views.log, { day: d || "today" }, "w")); syncDay(); }
function stepDay(n) {
  const ds = lst.hist.map((r) => r.date), i = ds.indexOf(shownDay());
  const j = i + n;
  if (i >= 0 && j >= 0 && j < ds.length) goDay(j === ds.length - 1 ? null : ds[j]);
}

const hm = (iso) => clock(new Date(iso).getTime());
const weekday = (d) => new Date(d + "T12:00").toLocaleDateString(undefined, { weekday: "short" });

// Areas keep one colour across the whole window: the top slots go to the busiest areas.
function areaColors(rows) {
  const tot = {};
  for (const r of rows) for (const [a, n] of Object.entries(r.areas)) tot[a] = (tot[a] || 0) + n;
  const top = Object.keys(tot).sort((a, b) => tot[b] - tot[a] || a.localeCompare(b)).slice(0, 3);
  return { top, of: (a) => (top.includes(a) ? SLOTS[top.indexOf(a)] : OTHER) };
}

function historyCharts(sel) {
  const rows = lst.hist.slice(-LOG_CHART_DAYS);
  if (!rows.length) return "";
  const ac = areaColors(rows);
  const lab = (d, i) => (i % 5 === 0 || d === sel ? d.slice(8) : "");
  const merged = columns(rows.map((r, i) => {
    const other = Object.entries(r.areas).filter(([a]) => !ac.top.includes(a)).reduce((s, [, n]) => s + n, 0);
    return {
      key: r.date, label: lab(r.date, i),
      tip: `${weekday(r.date)} ${r.date}: ${r.merged} merged in ${r.repos} repo(s)\n` + Object.entries(r.areas).sort((a, b) => b[1] - a[1]).map(([a, n]) => `${a} ${n}`).join("\n"),
      segs: [...ac.top.map((a) => ({ v: r.areas[a] || 0, color: ac.of(a) })), { v: other, color: OTHER }],
    };
  }), { sel });
  return `<div class="panel"><h3>Merged per day ${legend([...ac.top.map((a) => [a, ac.of(a)]), ["Other", OTHER]])}</h3>${merged}</div>` + ciChart(rows, lab, sel);
}

// Runner-hours on the CI pool per day (hub_core::boards::CiDay, ci-cost's numbers as day-log
// recorded them): gating PRs, then the rest of the pool. A day ci-cost did not measure is empty.
function ciChart(rows, lab, sel) {
  if (!rows.some((r) => r.ci)) return "";
  const h = (n) => n.toFixed(1) + " h";
  const cols = columns(rows.map((r, i) => {
    const c = r.ci, col = { key: r.date, label: lab(r.date, i) }, day = `${weekday(r.date)} ${r.date}: `;
    if (!c) return { ...col, tip: day + "not measured", segs: [] };
    return {
      ...col,
      tip: day + `${h(c.pool_h)} on the pool, ${h(c.gate_h)} gating, ${c.runs} pool runs` + (c.gate_p50_min == null ? "" : `, gate p50 ${c.gate_p50_min} min`),
      segs: [{ v: c.gate_h, color: SLOTS[0] }, { v: Math.max(0, c.pool_h - c.gate_h), color: OTHER }],
    };
  }), { sel, yfmt: (v) => (v < 10 ? v.toFixed(1) : Math.round(v)) + " h" });
  return `<div class="panel"><h3>CI hours per day ${legend([["Gate", SLOTS[0]], ["Rest of the pool", OTHER]])}</h3>${cols}</div>`;
}

// Projects keep their colour for the day: the top slots go to the busiest (rec.projects is
// hub_core::boards::project_order, merges first), the rest share Other.
function projColors(rec) {
  const top = (rec.projects || []).slice(0, SLOTS.length);
  return { top, of: (p) => (top.includes(p) ? SLOTS[top.indexOf(p)] : OTHER) };
}

// Merges per local hour, one stacked column per hour coloured by project, from the grid
// hub_core::boards::merges_by_hour serves as rec.hours.
function byHour(rec) {
  const g = rec.hours || { hours: [], rows: [] }, pc = projColors(rec);
  const hh = (h) => String(h).padStart(2, "0");
  const cols = Array.from({ length: 24 }, (_, h) => {
    const i = g.hours.indexOf(h);
    const at = g.rows.map((r) => [r.project, i < 0 ? 0 : r.counts[i]]).filter(([, n]) => n);
    const total = at.reduce((a, [, n]) => a + n, 0);
    const other = at.filter(([p]) => !pc.top.includes(p)).reduce((a, [, n]) => a + n, 0);
    return {
      key: "h" + h, label: h % 3 === 0 ? hh(h) : "",
      tip: `${hh(h)}:00 ${total} merged` + at.map(([p, n]) => `\n${p} ${n}`).join(""),
      segs: [...pc.top.map((p) => ({ v: at.find(([q]) => q === p)?.[1] || 0, color: pc.of(p) })), { v: other, color: OTHER }],
    };
  });
  const merged = new Set(g.rows.map((r) => r.project));
  const items = [...pc.top.filter((p) => merged.has(p)).map((p) => [p, pc.of(p)]), ...(g.rows.some((r) => !pc.top.includes(r.project)) ? [["Other", OTHER]] : [])];
  return { chart: columns(cols, { height: 110 }), legend: items.length ? legend(items) : "" };
}

// Sessions with a time record are a table on the shared table (table.js `tblTab`, docs/dashboards.md
// rule 7): hub_core::log_bench `Row for BenchSession`, served under the view keys `b` for the day
// shown, so the day's sessions filter by phase or state (merged, stalled, red) and a filtered list
// is a link. A session leads with what it works on (its plan's name); on a phone the row is that
// line plus phase, PRs and hours working, and a tap shows the rest. Its cost is Costs Spend's
// session row, not a column here; the rows still run costliest first.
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
  head: (t) => secHead("", "Sessions with a time record", tblCount(t.data.table)),
  body: (t) => benchBody(t.data),
  // A day read in flight draws once, with its record.
  render: () => renderLog(),
});

function benchBody(d) {
  const row = (s) => `<tr><td class="wrap" title="${esc(s.plan || "")}">${esc(shownFull(s.name) || s.plan || shortTarget(s.target))}</td><td class="n">${esc(s.phase || "-")}</td><td class="n">${s.prs_merged ?? "-"}</td><td class="n">${hrs(s.working_h)}</td><td class="n">${hrs(s.waiting_h)}</td><td class="n">${hrs(s.stalled_h)}</td><td class="n">${s.ci_reds ?? "-"}</td><td class="n">${s.peak_k ?? "-"}k</td><td class="muted" title="${esc(s.target)}">${esc(clip(shortTarget(s.target), 30))}</td></tr>`;
  return d.rows.length ? tblPanel(tblHead(d.table, BENCH_COLS), d.rows.map(row), "", { table: "bench" }) : tblEmpty(d.table, "No sessions.", "empty");
}

// A day with no session at all draws nothing; a table not yet read, or one that failed, says so.
function benchPart() {
  // The rows read for another day are not drawn under this one's header.
  if (logBench.data?.table) return logBench.moved() || !logBench.data.table.total ? "" : logBench.html();
  return logBench.err ? errPanel(logBench.err, { card: true }) : "";
}

function renderLog() {
  const el = $("log-day"), head = pageHead("", "Day");
  if (lst.err && !lst.rec) { el.innerHTML = head + `<div class="empty">${esc(lst.err)}</div>`; return; }
  if (!lst.rec) { el.innerHTML = head + '<div class="empty">Loading...</div>'; return; }
  if (logBench.repaint()) return;
  const rec = lst.rec, day = rec.date;
  const ds = lst.hist.map((r) => r.date), i = ds.indexOf(day);
  const total = (rec.usage || []).find((u) => u.project === "TOTAL") || {};
  // hub_core::boards::day_counts and waiting_total: every figure on these tiles is the server's.
  const nWait = rec.waiting_total, n = rec.counts;
  let html = head + `<div class="bhead daynav">
    <span><button class="btn" data-step="-1"${i > 0 ? "" : " disabled"}>Previous day</button>
    <b>${weekday(day)} ${esc(day)}</b> <span class="muted">${rec.live ? "live" : "closed"}, gathered ${rec.gathered_at ? hm(rec.gathered_at) : "?"}</span>
    <button class="btn" data-step="1"${i >= 0 && i < ds.length - 1 ? "" : " disabled"}>Next day</button>
    <button class="btn" data-today${lst.day ? "" : " disabled"}>Today</button></span>
    <span class="muted">[ ] day, t today${(rec.unreadable || []).length ? `, ${NOT_READ}: ` + esc(rec.unreadable.join(", ")) : ""}</span></div>${stalePanel(lst.err || lst.herr)}`;
  html += `<div class="kb-tiles roomy">${tile(TILE_WORD.merged, n.merged, "var(--c1)", `${n.repos} repo(s)`)}${tile(TILE_WORD.open, n.open, "var(--b-working)")}${
    tile(TILE_WORD.waiting, nWait, nWait ? "var(--b-needs)" : "var(--b-done)", `${n.nightly} nightly, ${n.asks} asks`, st.waiting ? st.waiting.href : "")}${tile(TILE_WORD.sessions, total.sessions ?? "-", "var(--c3)", "with token use that day")}</div>`;
  if (rec.bench && rec.bench.headline) html += `<div class="headline muted">${esc(rec.bench.headline)}</div>`;
  // Rows before pictures (docs/dashboards.md rule 3): the sessions table, then the charts that sit under it.
  html += benchPart();
  const hours = byHour(rec);
  html += `<div class="panel"><h3>Merged by hour ${hours.legend}</h3>${hours.chart}</div>`;
  html += innerWrap("log", "history", `<div id="sec-history">${historyCharts(day)}</div>`);
  const tl = rec.timeline || [];
  if (tl.length) html += fold("sec-d", secHead("", "Timeline", tl.length), `<div class="panel feed">${tl.slice().reverse().map((l) => `<div class="tl1">${esc(l)}</div>`).join("")}</div>`, { k: "timeline", open: secOpen(lst.open, "timeline") });
  paint(el, html, lst.open);
}

$("log").addEventListener("click", (e) => {
  const t = e.target;
  const step = t.closest("[data-step]");
  if (step) { stepDay(Number(step.dataset.step)); return; }
  if (t.closest("[data-today]")) { goDay(null); return; }
  const col = t.closest(".cc[data-key]");
  if (col && /^\d{4}-/.test(col.dataset.key)) { const ds = lst.hist.map((r) => r.date); goDay(col.dataset.key === ds[ds.length - 1] ? null : col.dataset.key); return; }
});
document.addEventListener("keydown", (e) => {
  if (!logShows("day") || e.ctrlKey || e.metaKey || e.altKey || e.target.closest("input, textarea, select")) return;
  if (e.key === "[") stepDay(-1);
  else if (e.key === "]") stepDay(1);
  else if (e.key === "t") goDay(null);
});

// The Day inner tab's reads. The shown day stays up until the next day's record lands; any record
// written changes the history charts, so a log event reads both again.
const logQ = tblReads(logBench, {
  tab: "log-day",
  reads: () => [logPath(), LOG_HISTORY, logBench.path()],
  keys: ["/api/log", "/api/log/history"],
  got(p, path) {
    if (p.key === "/api/log") {
      if (p.data !== undefined && p.path === path) lst.rec = p.data;
      lst.err = p.errPath === path ? p.err : null;
      return;
    }
    if (p.data !== undefined) lst.hist = p.data;
    lst.herr = p.err;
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
