"use strict";
// Sessions' Runners inner tab: every agentctl runner with no timer, and the leads (a scheduled one is a Schedules row), what it is doing and why it is deployed. One
// table (the shared one, table.js), its KIND (lead or a lane) explained in the README; a row opens its runner's page, and a lead's UNDER counts the live
// sessions it oversees, which are the Sessions inner tab's rows. Who pays, where the tokens go and
// what Langfuse sees are Costs' (costs.js). A judge's verdicts are on its runner page.
// Both pages are hub-core's sections (`fleet::page`), the same the hub's Runners draws: the list
// from /api/fleet, `#sessions/runners/<runner>` from /api/fleet/runner, read only when it opens;
// app.js routes the retired `#fleet/<runner>` there. This file wires their controls and clicks.

// The Runners table's view keys in `#sessions?...`, beside the Sessions table's plain ones.
const RUNNERS_PRE = "r";
// The runner page open, "" on the table.
const runnerName = () => pageId("sessions", "runners");
const runnersShown = () => !st.sel && sessShows("runners");

// The list's one section: its controls, errors, legend and unled line, then the runners table.
function runnersSplit(d) {
  const parts = d?.page?.[0]?.parts || [], i = parts.findIndex((p) => p.kind === "table");
  return i < 0 ? { lead: parts, table: null } : { lead: parts.slice(0, i), table: parts[i] };
}
// A read also answers the open runner page.
const fst = tblTab({
  tab: "sessions", id: "runners", el: "ov-runners", on: "scroll", pre: RUNNERS_PRE, api: "/api/fleet", hint: "search, or kind:lead state:failed -who:shepherd",
  shown: () => runnersShown() && !runnerName(),
  table: (t) => { const x = runnersSplit(t.data).table; return x && viewSummary(x); },
  head: (t) => { const s = runnersSplit(t.data); return viewParts(s.lead) + (s.table ? viewTableHead(s.table) : ""); },
  body: (t) => { const x = runnersSplit(t.data).table; return x ? viewRows(x) : ""; },
  after: () => { if (runnerName()) renderRunners(); },
});

// The answer judge's verdicts are a table of their own (`v` keys, hub_core::fleet::AskVerdict),
// filtered on the server so the tiles count every verdict, not only the rows it sends: the
// ask-judge runner page, which keeps them in the Sessions URL.
const VERDICTS_PRE = "v";

// The runner page's lists, each a table under its own view keys in the Sessions URL beside
// Runners' `r` and the verdicts' `v` (hub_core::fleet::page::RUNNER_TABLES, which writes this line).
const RUNNER_TABLES = { runs: "ur", activity: "ua", recent_calls: "uc", rules: "ue", cells: "uj", steps: "us" };

// The open runner page: whose, what it read, the run whose log is shown (its row's key), and which
// folds are open (by data-k, kept on toggle).
const rst = { name: "", data: null, err: null, log: null, sel: "", folds: {} };

// The open runner page's path, with its lists' and verdicts' views; null on the table.
function runnerPath() {
  const name = runnerName();
  if (!name) return null;
  const v = tblViews(st.views.sessions, [...Object.values(RUNNER_TABLES), VERDICTS_PRE]);
  return "/api/fleet/runner?name=" + encodeURIComponent(name) + (v ? "&" + v : "");
}
// Read again (after an action on the page, a view change on one of its tables).
const refreshRunner = () => fleetQ.refresh();

// The list's reload, and a runner's verbs: a KIND=call runner has no pass to start or stop, so
// hub-core marks only its reload (`page::RELOAD_CTL` with its name).
const ovbar = (h) => `<div class="ovbar">${h}</div>`;
VIEW_CTL["runners-reload"] = (c) => ovbar(c.target
  ? actBar(`runner:${c.target}`, ["runners-reload"], {}, refreshRunner)
  : actBar("runners", ["runners-reload"], {}, () => fst.refresh()));
VIEW_CTL["runner-verbs"] = (c) =>
  ovbar(actBar(`runner:${c.target}`, ["runner-run", "runner-stop", "runner-restart", "runners-reload"], { target: c.target }, refreshRunner));

// Table `id` of the open runner page; the runs mark the one whose log is open.
const RUNS_ID = "runner-" + RUNNER_TABLES.runs;
function runnerFind(id) {
  const x = viewTables(rst.data?.page || []).find((t) => t.id === id);
  if (!x || id !== RUNS_ID || !rst.sel) return x;
  return { ...x, rows: x.rows.map((r) => (r.key === rst.sel ? { ...r, kind: "sel" } : r)) };
}

// A runner page re-read while the human types in one of its lists' bars repaints only around that
// bar, and the other lists' rows, so the search box keeps focus.
function renderRunners() {
  const el = $("ov-runners");
  if (!el || !runnersShown()) return;
  if (!runnerName()) { fst.render(); return; }
  const tabs = viewTables(rst.data?.page || []).map((x) => VIEW_TABS.get(x.id)).filter(Boolean);
  const busy = tabs.find((t) => t.repaint());
  if (busy) { for (const t of tabs) if (t !== busy && $(`${t.id}-body`)) t.redraw(); return; }
  renderRunner(el);
}

// Run `i` of the runs table's page: its log through Infra's reader and the run's byte range.
async function runnerLog(i) {
  const d = rst.data, j = d?.runs[i];
  if (!j) return;
  rst.sel = runnerFind(RUNS_ID)?.rows[i]?.key || "";
  const log = rst.log = { title: d.titles[i], text: "Loading..." };
  renderRunners();
  log.text = await jobLogText(j);
  if (rst.log === log) renderRunners();
}

// `#sessions/runners/<runner>`: hub-core's sections in order, the open run's log under its runs.
function renderRunner(el) {
  // Back to the list with the Runners view only: the page's own keys stay on the page.
  const rv = tblParams(st.views.sessions, RUNNERS_PRE).toString();
  const back = `<a class="btn sm" href="${withQuery(hrefTo("section", "sessions/runners"), rv)}">All runners</a>`;
  const r = rst.data;
  if (!r) { paint(el, `<div class="bhead"><span>${esc(runnerName())}</span>${back}</div>${readPanel(rst.err, "Loading...")}`, rst.folds); return; }
  viewTables(r.page).forEach((x) => pageTable(x, "sessions", "ov-runners", runnerFind, refreshRunner, renderRunners, undefined, "scroll"));
  const [lead, ...rest] = r.page;
  let h = `<div class="bhead"><span></span>${back}</div>` + stalePanel(rst.err) + viewLead(lead, rst.folds);
  for (const s of rest) {
    h += viewSection(s, rst.folds);
    if (s.id === "runs" && rst.log) h += `<h3 class="sub">Log <span class="muted">${esc(rst.log.title)}</span></h3><pre class="panel joblog">${esc(rst.log.text)}</pre>`;
  }
  paint(el, h, rst.folds);
}

$("scroll").addEventListener("click", (e) => {
  const t = e.target;
  if (st.sel || !t.closest("#ov-runners") || t.closest("a, button, select, input")) return;
  const row = t.closest("tr[data-key]");
  if (!row) return;
  if (!runnerName()) {
    // A runner's row opens its page, the link its WHO cell carries.
    const a = row.querySelector('a[href*="runners/"]');
    if (a) location.hash = a.getAttribute("href");
    return;
  }
  if (row.closest(`[data-tbl="${RUNNER_TABLES.runs}"]`)) runnerLog([...row.parentElement.querySelectorAll("tr[data-key]")].indexOf(row));
});

// Runners reads the table, or the runner page open, while it shows: again on their events (the chain
// record, which dispatch's day and the ingest page read, pushes as `outbox`), and on
// Infra's cadence so the ages and a runner page's status move with no event (the tick lives only
// while Runners shows). A failed re-read keeps the last page under why.
const fleetQ = tblReads(fst, {
  shown: runnersShown,
  reads: () => [runnerName() ? runnerPath() : fst.path()],
  keys: ["/api/fleet/runner"],
  got(p) {
    const want = runnerPath();
    if (!want || (p.path !== want && p.errPath !== want)) return;
    if (p.data !== undefined && p.path === want) rst.data = p.data;
    rst.err = p.errPath === want ? p.err : null;
  },
  draw: renderRunners,
  kinds: ["fleet", "asks", "sessions", "outbox"],
  ms: INFRA_REFRESH_MS,
});
// TABS.sessions (sessions.js) calls these for the Runners inner tab.
function runnersShow() {
  const name = runnerName();
  if (rst.name !== name) Object.assign(rst, { name, data: null, err: null, log: null, sel: "", folds: {} });
  return fleetQ.show();
}
function runnersEvent(ev) {
  fleetQ.onEvent(ev);
}
