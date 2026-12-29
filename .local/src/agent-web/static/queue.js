"use strict";
// The Flow tab: its two inner tabs (hub_core::layout), each under the rail (flow.js). Work is the
// picked entry's panel head and one table; Stats is the head line, the verdict lines, the picked
// entry's snapshot figures and the lanes. Every table on it is the one task list
// (hub_core::tasks::all) under a stage's preset, read from /api/tasks/<stage>: the rail's counts
// are those lists' totals. The state table lists up next
// (what can start now), held, running, on a PR or done today (`/api/tasks/<stage>`), on the shared
// table (table.js) with only the columns that state needs; hub-core filters, sorts and pages, and
// the durations are its `timing` minutes. Running and on a PR carry `[all N] [stuck M]`, the stuck
// rows amber; a held item an unanswered ask holds leads the held list as "needs you". A
// row that is an item carries the item's view (`detail`); it opens in place with everything the
// table cuts, with the row actions the pipeline names for its state (actbar.js) and re-rank for an
// active one; one an ask holds draws the answer card of the Needs you row that stands for it
// (waiting.js `needAnswer`), so Answer and Park work here and Home's Needs you stays the one list.
// The done chip lists what finished today, and Log what came before. The page never writes the
// store itself; every change goes through agent-queue, and the SSE `queue` event re-reads it.
// Design: ~/.config/agentctl/QUEUE.md.
// The agent backlog's panel is its own table (/api/tasks/backlog: the agent board's open rows with
// fleet-dispatch's ranking, `as of` its snapshot's time) under its own view keys (cq, cs, csort,
// cdir, cpg), each row with the board verbs the pipeline's backlog names (Start, Sooner, Later,
// Priority, Drop). Its rows are read only while that panel is picked (dashboards rule 10). The
// inbox's panel is the waiting lines with their triage (triage.js, /api/tasks/inbox), the intake
// link's is its gates and hours (flow-intake.js), and the dispatch link's its controls
// (flow-dispatch.js), each read the same way.

const Q_PRIORITIES = ["urgent", "high", "normal", "low"];
// The line's snapshot is written every 10 minutes; a minute is plenty.
const FLOW_REFRESH_MS = 60e3;
// The queue form's modes in the human's words; the option values stay what agent-queue takes.
const Q_MODE = { oneshot: "Run to PR", plan: "Plan first" };
// table: the one table's summary; items: its page of rows, each an item's view (`qOf`); state: the
// chip of the stage the server served (`ready`, `running`, `on a PR`, `done`); all, stuck, only: the `[all N] [stuck M]`
// counts and the filter on ("", `stuck`);
// needs: every item an ask holds, whatever the view; sel: the opened row's slug and selRow
// its row when it is one the table does not hold. The read is the tab's own (refreshQueue): it
// also follows an item's link.
const qst = tblTab({
  tab: "flow", id: "qt", el: "q-list", on: "flow", scroller: "flow", refresh: () => refreshQueue(),
  // The bar sorts (on a phone) by the picked state's own columns only.
  table: (t) => t.table && { ...t.table, columns: qCols(t.table) },
  hint: "search, or project:dotfiles kind:fix -acct:k1",
  state: {
    table: null, items: [], state: "", all: 0, stuck: 0, only: "", selRow: null, needs: 0, sel: "",
    projects: [], projectsErr: null, msg: "", bad: false, draft: null, fieldsKey: null,
    // hist: an opened row's History fold, by slug: {} while reading, then {data} or {err}.
    hist: {},
    // need: an opened ask-held row's Needs you rows, by slug: {rows} once read (empty when none
    // stands for it), {rows: [], err} when the read failed.
    need: {},
    open: {},
  },
  head: (t) => qInnerStrip() + qHead() + (t.msg ? (t.bad ? errPanel(t.msg) : `<div class="cline muted">${esc(t.msg)}</div>`) : "") + qFlow(),
  lead: () => qInnerStrip() + qHead(),
  // On Work the picked panel holds the table, the Candidates instead, or no table at all; Stats
  // draws no table.
  wrap: (h) => (qOnStats() ? "" : innerWrap("flow", "state", qPanelBody(h))),
  body: qBody,
  draw: (html) => {
    // Focus in the Candidates' bar: their table repaints around it. Otherwise a redraw keeps a
    // reply half typed into an answer card, and paint keeps each table panel's scroll.
    if (qcd.repaint()) return;
    abKeep(() => keepTyping("#flow .kb-card", () => paint($("q-list"), html, qst.open)));
  },
});

// Whether Stats is the inner tab open (`#flow/stats`). A section link (`#flow/candidates`) is
// Work's: app.js innerRoute makes it Work's arg, with the section left to scroll to.
const qOnStats = () => innerOf("flow", st.arg)[0] === "stats";
// The item a link names (`#flow/<slug>`), "" when the arg is an inner tab's id or empty.
const qItemArg = () => (INNER_TABS.flow.tabs.some((t) => t[0] === st.arg) ? "" : st.arg);
// The states the one table lists, by their chip, each with the stage its read is under
// (`/api/tasks/<stage>`), and back. The keys are one per
// stage, since query.js keys a read by its path.
const Q_STAGE = { ready: "queued", held: "held", running: "running", "on a PR": "review", done: "done", active: "active" };
// The lists with no rail node, each a chip under the rail with what it lists: the queued items that
// cannot start yet, and every in-progress stage together (hub-core `tasks::ACTIVE`).
const Q_CHIPS = {
  active: "Every task in progress: up next, held, running and on a PR.",
  held: "Queued work that cannot start yet. Its waiting on cell says what comes first.",
};
const qIsChip = (key) => Object.hasOwn(Q_CHIPS, key);
// Such a chip as a rail entry, so a pick, the URL and the panel treat it as a state's.
const qChipEntry = (key) => ({ key, label: key, table: { tab: "flow", section: "state", state: key } });
const Q_PICKS = Object.keys(Q_STAGE);
const Q_CHIP = Object.fromEntries(Object.entries(Q_STAGE).map(([c, s]) => [s, c]));
// An old `s=stuck` is running with its filter on.
const qUrlState = () => {
  const s = (new URLSearchParams(st.views.flow || "").get("s") || "").toLowerCase();
  return s === "stuck" ? "running" : Q_PICKS.find((x) => x.toLowerCase() === s) || "";
};
const Q_KEYS = Object.values(Q_STAGE).map((s) => `/api/tasks/${s}`);
const Q_CANDS = "/api/tasks/backlog";
// The intake trace's read, drawn by intake.js under Flow's intake panel. It is declared here, since
// flowQ names it at load and queue.js loads before intake.js.
const INTAKE_TRACE_API = "/api/log/intake";
// A tasks row as the table draws it: the item's view when an item works it (`detail`, what the
// opened row, its actions and History read), else the row's own facts (a closed board row in done).
const qOf = (r) => (r.detail ? { ...r.detail, _row: r }
  : { slug: r.key, title: r.title, project: r.project, state: r.stage, status: r.status, pr: r.pr, _row: r });
// The chip a rail entry opens the table on, "" for one whose view is elsewhere (or the backlog's).
const qChipOf = (e) => (e?.table?.tab === "flow" && e.table.section === "state" ? e.table.state : "");

// The API's query: the view keys, the filter (`only`) and the item a link opened.
function qParams() {
  const p = tblParams(st.views.flow), only = new URLSearchParams(st.views.flow || "").get("only");
  if (only) p.set("only", only);
  return p;
}

// The backlog is the agent board's open rows with fleet-dispatch's ranking joined on
// (/api/tasks/backlog, tasks rows), read while the backlog's panel is picked (on its pick, on the
// snapshot's own event and after a board verb, which can move its row) and dropped when another
// is. The rows are the shared table under their own view keys (cq, cs, csort, cdir, cpg): the
// server searches every row and sends one page, with the pager under it.
const CAND_COLS = { order: ["#", "n"], project: ["project"], id: ["key"], title: ["task"], start: ["start"], why: ["why"], blocked: ["blocked"] };
const qcd = tblTab({
  tab: "flow", id: "qc", el: "qc-fold", on: "flow", pre: "c", api: Q_CANDS,
  hint: "search, or project:dotfiles", state: { msg: "", dropping: null, why: "" },
  // Picked away while the read ran: no rows are kept, so a pick again reads afresh.
  got: (t) => { if (!qCandShown()) t.data = null; },
  wrap: (h) => `<div data-tbl="c">${h}</div>`,
  head: (t) => qCandHead(t), body: (t) => qCandBody(t), render: () => qCandPaint(),
});

// The stages table on Stats (/api/flow/stats, hub-core flow/strip.rs `stats`): one row per main
// state, its 24h in and out, its wait p50 and p90, the work it held with its share of the in-flight
// work, and the top reason work stops there, on the shared table under the `f` view keys. A blank
// cell is a figure the snapshot lacks, never a 0. flowQ reads it only while Stats shows (dashboards
// rule 10) and qStats paints it in #flow-stats, under the head and verdict lines.
const STATS_API = "/api/flow/stats";
const statLabels = {
  stage: ["stage"], in: ["in 24h", "n"], out: ["out 24h", "n"], p50: ["wait p50", "n"], p90: ["wait p90", "n"],
  work: ["work held", "n"], share: ["share", "n"], reason: ["top reason"],
};
const statNum = (v, f = String) => `<td class="n">${v == null ? "" : esc(f(v))}</td>`;
const statCells = {
  stage: (x) => `<td>${esc(shownFull(x.label))}</td>`,
  in: (x) => statNum(x.in_24h), out: (x) => statNum(x.out_24h),
  p50: (x) => statNum(x.wait_p50_min, dur), p90: (x) => statNum(x.wait_p90_min, dur),
  work: (x) => statNum(x.work_min, dur), share: (x) => statNum(x.work_pct, (n) => n + "%"),
  reason: (x) => `<td>${x.reason ? esc(`${shownFull(x.reason)} ${x.reason_n}`) : ""}</td>`,
};
const stg = tblTab({
  tab: "flow", id: "flow-st", el: "flow-stats", on: "flow", pre: "f", api: STATS_API,
  hint: "search a stage or a reason",
  // Its own block, so a sort or search here is its view and not the stage table's (table.js tblOf).
  wrap: (h) => `<div data-tbl="f">${h}</div>`,
  body: (t) => tableRows(t.data, statLabels, statCells, "No stage in the snapshot."),
  render: () => statsPaint(),
});

// The table once read, else why it was not (an unread snapshot is never a table of blanks).
function statsHtml() {
  const d = stg.data, why = stg.err || d?.error;
  return why ? errPanel(`Stages ${NOT_READ}: ${why}`) : d ? stg.html() : `<div class="muted">reading</div>`;
}

// A view change on the stages repaints their table alone, around a search in use.
function statsPaint() {
  if (!$("flow-stats")) return;
  if (!stg.repaint()) paint($("flow-stats"), statsHtml(), qst.open);
}

// The lanes table on Stats (/api/flow/lanes, hub-core flow/lanes.rs): each live item's time in
// each in-flight step over the last 24h, longest in its current step first, a row's title opening
// the item. The shared table under the `l` view keys, in a fold under the picked entry's figures;
// flowQ reads it only while Stats shows (dashboards rule 10) and qStats paints it in #flow-lanes.
const LANES_K = "lanes";
const LANES_API = "/api/flow/lanes";
// The stage columns' labels come with the read (`cols`, in IN_FLIGHT order).
const LANE_STEPS = ["queued", "running", "review"];
const laneLabels = (d) => ({
  title: ["item"], project: ["project"], step: ["now"], here: ["here", "n"],
  ...Object.fromEntries(LANE_STEPS.map((k, i) => [k, [shownFull(d?.cols?.[i]) || k, "n"]])),
});
const laneCells = {
  title: (x) => `<td><a href="${esc(hrefTo("queue", x.slug))}" title="${esc(shownFull(x.title))}">${esc(x.title?.text || x.slug)}</a></td>`,
  project: (x) => `<td>${esc(x.project)}</td>`,
  step: (x) => `<td>${esc(shownFull(x.label))}</td>`,
  here: (x) => `<td class="n">${esc(dur(x.here_min))}</td>`,
  ...Object.fromEntries(LANE_STEPS.map((k, i) => [k, (x) => `<td class="n">${x.min[i] ? esc(dur(x.min[i])) : ""}</td>`])),
};
const lnt = tblTab({
  tab: "flow", id: "flow-ln", el: "flow-lanes", on: "flow", pre: "l", api: LANES_API,
  hint: "search, or project:dotfiles step:running",
  wrap: (h) => `<div data-tbl="l">${h}</div>`,
  head: (t) => lanesNote(t.data),
  body: (t) => tableRows(t.data, () => laneLabels(t.data), laneCells, "No live item in the record."),
  render: () => lanesPaint(),
});

// Over the bar: when the record was read (each row's step and minutes are as of then, `here` its
// whole stay so far, the stage columns the last 24h), then the live items it does not hold yet.
const plural = (n, w) => `${n} live item${n === 1 ? "" : "s"} ${w}`;
function lanesNote(d) {
  if (!d) return "";
  const at = d.as_of ? `As of ${clock(d.as_of * 1000)}: here is the whole stay, each stage the last 24h.` : "";
  const miss = [d.newer && plural(d.newer, "queued since then"), d.unrecorded && plural(d.unrecorded, "missing from the record")].filter(Boolean).join(", ");
  return at || miss ? `<div class="cline muted">${esc([at, miss && miss + "."].filter(Boolean).join(" "))}</div>` : "";
}

// The fold: its table once read, else why it was not (an unread record is never an empty table).
function lanesFold(open) {
  const d = lnt.data, why = lnt.err || d?.error;
  const body = why ? errPanel(`Lanes ${NOT_READ}: ${why}`) : d ? lnt.html() : `<div class="muted">reading</div>`;
  return cfold(LANES_K, `Items by time in stage${d?.table ? ", " + d.table.total : ""}`, body, open);
}

// A view change on the lanes repaints their fold alone, around a search in use.
function lanesPaint() {
  if (!$("flow-lanes")) return;
  if (!lnt.repaint()) paint($("flow-lanes"), lanesFold(qst.open), qst.open);
}

// The rail (flow.js) above the table: /api/flow is hub-core's `flow::Rail` over the live
// queue and fleet-bench's snapshot. A queue event re-reads it with the table; the snapshot is a
// file that pushes nothing, so the open tab also re-reads on a cadence (flowQ). Each read waits for
// the line to show: the tab open. The rail is the tab's header, never a fold, so a phone reads it too.
// node: the entry the human picked whose view is not the table's chip (a link, the backlog, the
// inbox, done), "" when they shut the panel, null when the table's state is the pick.
const qfl = { data: null, err: null, node: null };
const refreshFlow = () => {
  if (st.tab !== "flow") return Promise.resolve();
  queryStale("/api/flow");
  return query("/api/flow", { stale: 0, keep: true }).catch(() => null);
};

// The entry whose panel is open: the human's pick; else the state the URL names (or a linked
// item's, which the server served); else the rail's `open`. "" when none is.
function qPicked() {
  const r = qfl.data?.line;
  if (qfl.node !== null || !r) return qfl.node ?? "";
  const chip = qUrlState() || (qst.sel && qst.state);
  if (qIsChip(chip)) return chip;
  const byChip = chip && r.nodes.find((n) => qChipOf(n) === chip);
  return byChip ? byChip.key : r.open || "";
}
const qPick = () => {
  const r = qfl.data?.line, key = qPicked();
  return !r ? null : qIsChip(key) ? [qChipEntry(key), false] : railEntry(r, key);
};

// The rail's own pick (its `open`) names a state of the table that the read did not serve: the URL
// takes that chip and the table is read under it, once.
function qSync() {
  const want = qChipOf(qPick()?.[0]);
  if (!want || !qst.table || want === qst.state) return;
  // A read that already asked for it and got another state is the server's answer: asking again loops.
  if (new URLSearchParams(st.views.flow || "").get("s") === want) return;
  setQuery(tblSet(st.views.flow, { s: want, only: "" }));
  refreshQueue();
}

// A section's link scrolls to it; Candidates' picks the backlog and Inbox's the inbox, whose
// panels they are. app.js innerRoute has made the link's id the section (an old link
// layout::MOVED sends here names it itself).
function qTakeArg() {
  if (st.tab !== "flow") return;
  const panel = { candidates: "backlog", inbox: "inbox", gates: "intake", intake: "intake", controls: "dispatch" }[st.section];
  // The intake trace has its own head under the gates, so its link scrolls there.
  if (panel) { qfl.node = panel; if (st.section !== "intake") st.section = "state"; }
}
// The table's read: the picked chip's stage (up next with none) and the view, an old `s=stuck` as
// running's stuck filter; a link to an item (`#flow/<slug>`) asks for the page that holds it
// (`sel`), a finished one too, and the server serves the stage it is in.
function qPath() {
  const p = qParams(), old = (p.get("s") || "").toLowerCase() === "stuck";
  p.delete("s");
  if (old && !p.get("only")) p.set("only", "stuck");
  const item = st.tab === "flow" && qItemArg();
  if (item) p.set("sel", item);
  const q = p.toString();
  return `/api/tasks/${Q_STAGE[qUrlState()] || "queued"}` + (q ? "?" + q : "");
}
// The table read again (after a write, a pick, a filter); from any tab it keeps the nav badge.
const refreshQueue = () => {
  qTakeArg();
  queryStale(Q_KEYS);
  return query(qPath(), { stale: 0, keep: true }).catch(() => null).then(() => flowQ.settle());
};

// The table's answer, shown or not (the badge counts on every tab).
let qGotData = null;
function qTake(p, path) {
  const d = p.data, rowless = !!d && !Array.isArray(d.rows);
  qst.err = p.err || (rowless ? `Queue ${NOT_READ}: the answer has no rows` : null);
  if (d && !rowless && d !== qGotData) {
    qGotData = d;
    Object.assign(qst, { table: d.table, items: d.rows.map(qOf), state: Q_CHIP[d.stage] || "ready", all: d.all, stuck: d.stuck, only: d.only || "", needs: d.needs_you });
    if (d.sel) qst.selRow = d.sel;
  }
  renderQueueBadge();
  // What follows is for the answer to the read the open tab asked for.
  if (st.tab !== "flow" || !d || rowless || p.fetching || p.path !== path) return;
  // Any arg is an item (`#flow/<slug>`, a Home row or a session page's link): it opens, and the URL
  // names its state and page, so the next read keeps it on screen. One no read finds is searched
  // for once on every row, and the read that answers opens it.
  const arg = qItemArg();
  if (arg) {
    const pg = d.table.pager?.page;
    if (d.rows.some((r) => qOf(r).slug === arg) || d.sel?.slug === arg) {
      st.arg = ""; qSelect(arg); qfl.node = null;
      setQuery(d.sel?.state === "done" ? st.views.flow : tblSet(st.views.flow, { s: qst.state, only: qst.only, pg: pg > 1 ? String(pg) : "" }));
    } else if (tblParams(st.views.flow).get("q") !== arg) {
      setQuery(tblSet(st.views.flow, { q: arg }));
    } else st.arg = "";
  }
  // The rail may have answered first, before there was a table to set its chip on.
  if (!qItemArg()) qSync();
  readNeed();
}

function renderQueueBadge() {
  const n = qst.needs;
  $("queue-badge").innerHTML = n ? `<span class="kb-badge">${n}</span>` : "";
}

// This item's panes; hub-core `with_items` makes that join. An item that recorded its window has
// that one pane. One that recorded only a shared tmux session has every pane in it.
const qPanes = (i) => st.agents.filter((a) => a.items.includes(i.slug));

// The one pane that is this item's, when the join found exactly one.
function qAgent(i) {
  const p = qPanes(i);
  return p.length === 1 ? p[0] : null;
}

// An ask-held item's answer card (hub-core `QueueRow::needs`, state_word "needs"): the one its Needs you row draws (waiting.js `needAnswer`, the
// row from /api/home/need), so it answers and parks here through the routes Home uses. A row with
// nothing to answer in place, none read yet, or a failed read says it waits and links the count
// of what waits on the human (Home::waiting, the badge's number).
const qHeld = (i) => i.state_word === "needs";
function qNeeds(i) {
  if (!qHeld(i)) return "";
  const n = qst.need[i.slug], cards = (n?.rows || []).map(needAnswer).filter(Boolean).join("");
  if (cards) return cards;
  const w = st.waiting;
  const count = w === null ? NOT_READ : w ? `<a href="${esc(w.href)}">${w.count} on Home</a>` : "";
  return `<div class="qhold"${i.session ? ` title="tmux session ${esc(i.session)}"` : ""}>Waiting on you${count ? `: ${count}` : ""}</div>` +
    (n?.err ? errPanel(`Needs you not read: ${n.err}`) : "");
}

// The PR: the label and link hub-core words (`owner/repo#N` as agent-land records it), and for a
// done item whether the ledger recorded the merge. An older bare number or URL keeps its link.
function qPr(i) {
  if (!i.pr) return "";
  if (!i.pr_label) return /^https?:\/\//.test(i.pr) ? `<a href="${esc(i.pr)}" target="_blank" rel="noopener">PR</a>` : `PR ${esc(i.pr)}`;
  const link = i.pr_url ? `<a href="${esc(i.pr_url)}" target="_blank" rel="noopener">${esc(i.pr_label)}</a>` : esc(i.pr_label);
  return `PR ${link}${i.state === "done" ? (i.pr_merged ? " merged" : " merge not recorded") : ""}`;
}

// A done item's dollars (hub-core's cost: unknown shows "-", never $0) and the flag for a finish
// that shows nothing for its work.
const qCost = (i) => (i.state === "done" ? `<span title="dollars of the sessions that worked it">${i.cost_label ? esc(i.cost_label) : "-"}</span>` : "");
const qProof = (i) => (i.unproven ? `<span class="qbad" title="finished ok with no PR and no report">! no PR, no proof</span>` : "");

// A duration in minutes, exact: "42m", "1h05", "2d3h"; "-" when the item has not reached the stage.
// Hub-core's `timing` is the only source; the page works nothing out from the stamps.
function qMin(m) {
  if (m == null || isNaN(m)) return "-";
  if (m < 60) return `${m}m`;
  if (m < 1440) return `${Math.floor(m / 60)}h${String(m % 60).padStart(2, "0")}`;
  return `${Math.floor(m / 1440)}d${Math.floor((m % 1440) / 60)}h`;
}

// Each state's columns: key -> [header, class], by hub_core::tasks::Row's column keys. The
// server's order holds (its `COLUMNS`), and a column a state leaves out is in the opened row and
// still searchable (`source:human`, `account:k1`). `order` is the start order of the up-next
// items (`QueueRow::start`), so sorting on it reads what starts next; `in` is the time in the
// state: waited, or age; `status` is how a done one closed.
const Q_COLS = {
  ready: { order: ["#", "n"], title: ["title"], project: ["project"], priority: ["priority"], in: ["waited", "n"], lands: ["lands"] },
  held: { title: ["title"], project: ["project"], priority: ["priority"], hold: ["waiting on"], in: ["waited", "n"], lands: ["lands"] },
  running: { title: ["title"], project: ["project"], run: ["run", "n"], pr: ["pr"], ci: ["ci"], lands: ["lands"] },
  "on a PR": { title: ["title"], project: ["project"], hold: ["waiting on"], in: ["age", "n"], pr: ["pr"], ci: ["ci"], lands: ["lands"] },
  done: { title: ["title"], project: ["project"], status: ["closed"], pr: ["pr"], run: ["run", "n"] },
  active: { title: ["title"], project: ["project"], stage: ["stage"], run: ["run", "n"], hold: ["waiting on"], in: ["in state", "n"], pr: ["pr"], ci: ["ci"], lands: ["lands"] },
};
// The stage cell's words: the rail node's label (the pipeline's), a stage with no node by its id.
const qStageWord = (s) => shownFull(qfl.data?.line?.nodes.find((n) => n.key === s)?.label) || s;
// The columns the picked state draws.
const qColSet = () => Q_COLS[qst.state] || Q_COLS.ready;
const qCols = (t) => t.columns.filter((c) => qColSet()[c.key]);

// The CI cell: fleet-sessions' word for the row's own session's PR, in hub-core's hue for it.
const qCiCell = (i) => !i.ci ? `<td class="muted">-</td>` : `<td>${statePill(i.ci, i.ci_tone)}</td>`;

// The PR cell: hub-core's label as a link; a done item with no recorded merge says so on hover.
function qPrCell(i) {
  if (!i.pr) return `<td class="muted">-</td>`;
  const link = i.pr_url ? `<a href="${esc(i.pr_url)}" target="_blank" rel="noopener">${esc(i.pr_label || i.pr)}</a>` : esc(i.pr_label || i.pr);
  const flag = i.state === "done" && i.pr_label && !i.pr_merged ? ` <span class="muted" title="merge not recorded">?</span>` : "";
  return `<td>${link}${flag}</td>`;
}

// What an up-next or review item waits on (hub-core `Item::waits_for`): an ask, a merge, a report.
function qHoldCell(i) {
  if (!i.waits_for) return `<td class="muted">-</td>`;
  return `<td title="${esc(i.waits_for)}">${esc(i.waits_for)}</td>`;
}

// The one fact under a title: why a stuck row is, else a running one's phase (the record cell's
// second line, ui.md rule 9: `rec2`; without one, a single line).
function qSub(i) {
  if (i.stuck) return i.state_why || i.state_word || "";
  if (i.state === "running") { const p = qAgent(i)?.phases; return p ? `phase ${p.done}/${p.total}` : ""; }
  return "";
}
function qTitleCell(i) {
  const title = shownFull(i.title) || i.slug, sub = qSub(i);
  const bt = `<span class="bt">${esc(title)}</span>`;
  return sub ? rec2(bt, title, esc(sub), sub) : clamp1(bt, title);
}

// A done item's status (agent-queue: ok, failed, or how it ended) as its pill's level.
const qDoneLevel = (s) => (s === "failed" ? "bad" : !s || s === "ok" ? "ok" : "neutral");

// When it should land, hub-core's word (fleet-bench landing): amber once late, muted with no estimate.
const qLandsCell = (l) => `<td class="${l === "late" ? "warn" : !l || l === "no estimate" ? "muted" : ""}">${esc(l || "-")}</td>`;

// One cell of a row, by the column's key.
function qCell(key, i, links) {
  const t = i.timing || {};
  switch (key) {
    case "order": return `<td class="n">${i.start ?? ""}</td>`;
    case "title": return `<td class="btitle">${qTitleCell(i)}</td>`;
    case "project": return `<td>${tblLink(links.project, i.project)}</td>`;
    case "priority": return `<td${i.priority === "urgent" ? ` class="warn"` : ""}>${i.priority ? esc(i.priority) : "-"}</td>`;
    case "hold": return qHoldCell(i);
    case "stage": return `<td>${esc(qStageWord(i._row.stage) || "-")}</td>`;
    case "status": return `<td>${i.state === "done" ? statePill(i.status || "ok", qDoneLevel(i.status)) : statePill(i.state_word || i.state)}</td>`;
    case "in": return `<td class="n">${qMin(t.in_state)}</td>`;
    case "run": return `<td class="n">${qMin(t.run)}</td>`;
    case "pr": return qPrCell(i);
    case "ci": return qCiCell(i);
    case "lands": return qLandsCell(i._row.lands);
    default: return `<td></td>`;
  }
}

// Whether a drop writes the queue order: the up-next table on its first page in its own order (no
// search, no sort picked), where a row's neighbours are the items it starts between. A drop on
// any other view would not read as what was dropped, and page 2's top is not the queue's first.
const qDragOn = (t) => qst.state === "ready" && !qst.only && !(t.q || "").trim() && !t.sort && (t.pager?.page ?? 1) === 1;

// A row, amber when stuck, and when it is the opened one its detail under it across every column.
function qRow(cols, t) {
  const drag = qDragOn(t);
  return (i, n) => {
    const open = i.slug === qst.sel, links = tblLinks(t, n);
    return `<tr class="qr${i.stuck ? " warn" : ""}${open ? " sel" : ""}" data-slug="${esc(i.slug)}"${drag && i.state === "queued" && i.start != null ? tblDragRow(i.slug) : ""}>${cols.map((c) => qCell(c.key, i, links)).join("")}</tr>` +
      (open ? `<tr class="wdet"><td colspan="${cols.length}">${qDetail(i)}</td></tr>` : "");
  };
}

// The rows of the picked state, the page the server sent (`layout` flow/state) in a scroll box,
// with the pager under it (tblTab adds it). With none, what the view is, and Clear search when a
// search emptied it.
function qBody() {
  const t = qst.table, labels = qColSet();
  if (!qst.items.length) {
    const q = (t.q || "").trim(), what = qst.only === "stuck" ? "Nothing stuck" : "No item";
    const where = ` ${qst.state === "ready" ? "up next" : qst.state}`;
    return `<div class="kb-card muted">${esc(q ? `${what} matches "${q}".` : `${what}${where}.`)}` +
      (q ? ` <button type="button" class="btn sm" data-tqc="">Clear search</button>` : "") + `</div>`;
  }
  return tblPanel(tblHead(t, labels), qst.items.map(qRow(qCols(t), t)));
}

// A finished item a link opened: the table does not hold it, so it is drawn alone with its detail.
function qOpened() {
  const i = qst.selRow;
  if (!i || i.slug !== qst.sel || qst.items.some((x) => x.slug === i.slug)) return "";
  return `<div class="panel">${qDetail(i)}</div>`;
}

// What the item names, each to its page (hub-core Item::links): session, project, row, each PR and its CI runs.
const qLinks = (i) => ((i.links || []).length ? `<div class="cline qlinks">${i.links.map((l) => `${l.what === "ci" ? "" : esc(l.what) + " "}${tblLink(l.href, shownFull(l.text))}`).join(", ")}</div>` : "");

// An opened row, drawn under it: every header, the stages with the minutes between them (hub-core's `timeline`),
// the task as typed, its history (read on opening), and for an active item what it needs from the human and its actions.
function qDetail(i) {
  // A row with no queue item behind it has only its own cells: a plain card of them.
  if (i._row && !i._row.detail) return `<div class="kb-card qitem ${esc(i.state)}">${cardHead(shownFull(i.title) || i.slug, [])}${cardLine([esc(i.project), esc(i.state), i.status && esc(i.status), i.pr && esc(i.pr)])}</div>`;
  const active = i.state !== "done";
  const a = qAgent(i);
  const p = a && a.phases;
  const t = i.timing || {};
  const line = (i.timeline || []).map((s) =>
    `${esc(s.step)}${s.at ? " " + stamp(s.at) : s.sha ? " " + esc(s.sha.slice(0, 8)) : ""}${s.gap_min != null ? ` (+${qMin(s.gap_min)})` : ""}`).join(" -> ");
  const prio = i.priority && i.priority !== "low" ? cchip(`prio ${esc(i.priority)}`, esc(i.priority)) : "";
  const prios = Q_PRIORITIES.map((x) => `<option${x === i.priority ? " selected" : ""}>${x}</option>`).join("");
  const bars = qBars(i);
  const acts = active
    ? `<div class="opts">${a && a.question && a.question.kind === "plan" ? "" : approveButtons(a)}${a ? `<button class="btn sm${a.actions && a.actions.includes("approve-plan") ? "" : " primary"}" data-open="${esc(i.slug)}">Open session</button>` : ""}` +
      bars + `<select data-bump="${esc(i.slug)}" title="priority"${pendingAttrs(`bump:${i.slug}`)}>${prios}</select></div>`
    : bars ? `<div class="opts">${bars}</div>` : "";
  return `<div class="kb-card qitem ${esc(i.state)}">${cardHead(shownFull(i.title) || i.slug, [prio])}` +
    cardLine([esc(i.project), i.harness && `<span title="harness">${esc(i.harness)}</span>`, p ? `phase ${p.done}/${p.total}` : "", active ? etaText(p) : "", qPr(i), qCost(i), qProof(i)]) + qLinks(i) +
    (line ? `<div class="cline">${line}</div>` : "") +
    (shownFull(i.note) ? `<div class="qhold">${esc(shownFull(i.note))}</div>` : "") +
    (active ? qNeeds(i) : "") + (active && p && shownFull(p.next) ? `<div class="qnext">${clamp1(`Next: ${esc(p.next.text)}`, `Next: ${shownFull(p.next)}`)}</div>` : "") +
    cfold(`task:${i.slug}`, "Full task and details", facts([
      ["state", i.state === "done" ? `done, ${i.status || "ok"}` : i.state], ["in state", qMin(t.in_state)], ["wait", qMin(t.wait)], ["run", qMin(t.run)],
      ["project", i.project], ["row", i.row_id], ["hold", i.waits_for], ["kind", i.type], ["size", i.size], ["points", i.points], ["acct", i.account], ["pr", i.pr_label || i.pr],
      ["cancelled by", i.cancelled_by], ["cancel reason", shownFull(i.cancel_why)], ["slug", i.slug], ["mode", [i.mode, i.weight].filter(Boolean).join(", ")], ["tags", i.tags], ["from", i.from],
      ["session", i.session], ["plan", i.plan], ["phases", i.phases],
    ]) + `<div class="q">${esc(i.task || "")}</div>`, qst.open) + qHist(i) + acts + `</div>`;
}

// The registry's row actions for a state (pipeline `actions`, served by state on the rail).
const qActs = (state) => qfl.data?.line?.actions?.[state] || [];

// An opened row's actions, each on its record: an item row on the slug, the repo hold on the
// repo its PR is in, for 4 hours. A session row is the agent's (approveButtons, Open session).
// A done item reopens only from a failed close: agent-queue refuses an ok one without the PR
// that was not its work (--unland), which is no button's call. Wire to task is offered only on an
// item with no board row (its `row:`, a `board:` origin, or the row the task list joined it to):
// agent-queue link refuses one that has a row.
const qWired = (i) => !!(i.row || /^board:[^:]+:./.test(i.from || "") || i._row?.id);
function qBars(i) {
  const names = qActs(i.state).filter((n) => (n !== "item-reopen" || i.status === "failed") && (n !== "item-link" || !qWired(i)));
  if (!names.length) return "";
  // Each bar keeps its own record's rows as they are read (actbar.js opts.on), so a detail drawn
  // before /api/action answers fills in when it does.
  // A running item has a live session, which agent-queue drop closes with it.
  const label = i.state === "running" ? { label: { "item-cancel": "Stop and cancel" } } : {};
  return actBar(`item:${i.slug}`, names, { target: i.slug }, refreshQueue, { on: "item", ...label }) +
    (i.repo ? actBar(`repo:${i.slug}`, names, { target: i.repo, hours: "4" }, refreshQueue,
      { on: "hold", ask: `Hold ${i.repo} for 4 hours? Dispatch skips its rows and agent-land merges no PR into it.` }) : "");
}

// An opened row's History fold (hub-core item_history): read when it opens, dropped when it shuts.
const HIST_K = "hist:";
function qHist(i) {
  const h = qst.hist[i.slug], d = h && h.data;
  const sum = d ? `History, ${d.attempts} attempt${d.attempts === 1 ? "" : "s"} (${d.steps} step${d.steps === 1 ? "" : "s"}${d.steps > d.lines.length ? `, last ${d.lines.length}` : ""})` : "History";
  const inner = !h ? "" : h.err ? errPanel(`History ${NOT_READ}: ${h.err}`, { card: true }) : !d ? `<div class="muted">Reading history...</div>`
    : d.lines.length ? d.lines.map((l) => `<div class="cline"><span class="muted">${stamp(l.at)}</span> ${esc(shownFull(l.text))}</div>`).join("")
    : `<div class="muted">No steps in the last ${d.days} days.</div>`;
  return cfold(HIST_K + i.slug, sum, inner, qst.open);
}
// Another row (or none) opened: the History of the one shut goes with it, read and fold state both,
// so opening it again starts shut and reads afresh; so does its Needs you row.
function qSelect(slug) {
  qst.sel = slug;
  if (qst.selRow?.slug !== slug) qst.selRow = null;
  qst.hist = {};
  qst.need = {};
  for (const k of Object.keys(qst.open)) if (k.startsWith(HIST_K)) delete qst.open[k];
}
async function readHist(slug) {
  const h = (qst.hist[slug] = {});
  try { h.data = await query(`/api/queue/history?slug=${encodeURIComponent(slug)}`, { stale: 0 }); } catch (e) { h.err = e.message; }
  // A fold shut while it read dropped this read; only the current one paints.
  if (qst.hist[slug] === h) qst.render();
}

// The opened row's Needs you rows, read when an ask-held row opens and on each queue read while it
// is open (an answer here or on another surface moves them), so its cards are the list's rows as
// they stand now. A failed read drops the cards, so none answers an ask that may have closed.
async function readNeed() {
  const i = qst.items.find((x) => x.slug === qst.sel) || (qst.selRow?.slug === qst.sel ? qst.selRow : null);
  if (!i || !qHeld(i)) return;
  const slug = i.slug;
  try { qst.need[slug] = { rows: await query(`/api/home/need?slug=${encodeURIComponent(slug)}`, { stale: 0 }) }; }
  catch (e) { qst.need[slug] = { rows: [], err: e.message }; }
  if (st.tab === "flow" && qst.sel === slug) qst.render();
}

const Q_DLG = "q-new";
// The page head: no count (each state counts on the rail), and on the right the rail's age, its
// graph and the one action, Add to queue, which opens the dialog.
const qHead = () => pageHead("flow", "Flow", null, railAge(qfl.data?.line, qfl.data?.grafana) + dialogButton(Q_DLG, "Add to queue"));

// The add dialog's fields, from the draft, so a close and reopen keeps what was typed.
function qFields() {
  const d = qst.draft || (qst.draft = { project: "", mode: "oneshot", priority: "high", tags: "", task: "", after: "" });
  const opt = (list, cur) => list.map((v) => `<option${v === cur ? " selected" : ""}>${esc(v)}</option>`).join("");
  return `<label>Task<textarea id="q-task" placeholder="The whole task, as you would type it to a session (Ctrl+Enter adds it)" autofocus>${esc(d.task)}</textarea></label>` +
    `<div class="kb-dlg-row">` +
    `<label>Project<select id="q-project"><option value="">Pick one</option>${opt(qst.projects, d.project)}</select></label>` +
    `<label>Start<select id="q-mode">${["oneshot", "plan"].map((m) => `<option value="${m}"${m === d.mode ? " selected" : ""}>${Q_MODE[m]}</option>`).join("")}</select></label>` +
    `<label>Priority<select id="q-priority">${opt(Q_PRIORITIES, d.priority)}</select></label></div>` + qProjectsErr() +
    `<label>Tags<input id="q-tags" placeholder="ui, at:02:30" value="${esc(d.tags)}" autocomplete="off"></label>` +
    `<label>After<input id="q-after" placeholder="ar-7149, fix-x" value="${esc(d.after)}" autocomplete="off"></label>` +
    `<div class="muted">Run to PR starts when a slot frees, by priority, and ends at a PR; Plan first opens a planning session now. at:HH:MM waits for that time. After holds it until each named item or row closed ok. A row already on the board is queued with its Start, not here.</div>`;
}

// The projects' failed read, in the dialog under the row that holds their select; the next show of Flow reads again.
const qProjectsErr = () => (qst.projectsErr ? errPanel(`Projects ${NOT_READ}: ${qst.projectsErr}`) : "");

// Mount the dialog once, and draw its fields again when the project list changes, never while it
// is open; a change that came while it was open is drawn when it closes.
function qDialog() {
  const dlg = dialogMount(Q_DLG, "Add to queue", "", { submit: "Add to queue" });
  if (!dlg.dataset.wired) {
    dlg.dataset.wired = "1";
    $(Q_DLG + "-form").addEventListener("submit", (e) => { e.preventDefault(); qAdd(); });
    for (const ev of ["input", "change"]) dlg.addEventListener(ev, qSaveDraft);
    dlg.addEventListener("keydown", (e) => { if (e.target.id === "q-task" && e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); qAdd(); } });
    dlg.addEventListener("close", qDialog);
  }
  const key = qst.projects.join(",") + "|" + (qst.projectsErr || "");
  if ((key === qst.fieldsKey && $("q-task")) || dlg.open) return;
  qst.fieldsKey = key;
  $(Q_DLG + "-body").innerHTML = qFields();
}

function renderQueue() {
  // A picked panel's listeners, once.
  if (qInboxShown()) TRIAGE.bind();
  if (qIntakeShown() || qDispatchShown()) settingsOnFlow();
  qDialog();
  if (qst.repaint()) return;
  if (!$("q-list")) $("flow").innerHTML = `<div id="q-list"></div>`;
  qst.render();
}

// The inner tabs' strip over the page head. Stats' button counts its lines in red or amber
// (flow.js `railFlagged`), so a blocked dispatch still shows on Work (dashboards rule 5).
function qInnerStrip() {
  const f = railFlagged(qfl.data?.line);
  return innerStrip("flow", [], { stats: f.n }, { stats: f.tone });
}

// The rail under the page head, always open, on both inner tabs. Work: the active chip, then the
// picked entry's panel card: its label and count, state, question and its own controls (flow.js
// `railPanel`); the table or the Candidates follow it (`qPanelBody`). Stats: `qStats`.
function qFlow() {
  const r = qfl.data?.line;
  const rail = r ? railHtml(r, qPicked()) : `<div class="flow muted">${qfl.err ? esc(qfl.err) : "reading"}</div>`;
  return rail + (qOnStats() ? innerWrap("flow", "stats", qStats(r)) : innerWrap("flow", "state", qChips() + qPanelHead()));
}

// Stats under the rail: the one worst thing in its tone (hub-core `Rail::head`), every verdict
// line with its Run now, the moves note and what was not read (flow.js `railStats`), the stages
// table, then the picked entry's figures (`railFigures`, the snapshot's age on top) and the lanes fold.
function qStats(r) {
  if (!r) return "";
  const p = qPick(), e = p?.[0];
  const figs = e && !qIsChip(e.key) ? railFigures(e, p[1], qst.open, railSnap(r)) : `<div class="muted fnote">Pick a stage on the rail for its figures.</div>`;
  return `<div id="sec-stats">${railStats(r)}<div id="flow-stats">${statsHtml()}</div>${figs}<div id="flow-lanes">${lanesFold(qst.open)}</div></div>`;
}

function qPanelHead() {
  const p = qPick();
  if (!p) return "";
  const [e, isLink] = p, chip = qChipOf(e);
  const acts = e.key === "dispatch" ? actBar("dispatch", ["dispatch-reap", "dispatch-restore"], {}, refreshQueue) : "";
  const head = qIsChip(e.key) ? qChipHead(e.key) : railPanel(e, isLink, acts);
  return head + (chip && chip !== "ready" && chip !== "held" ? qOnlyChips() : "");
}

// The chips under the rail: each picked like a rail node (qRailPick), the same again shuts it.
function qChips() {
  const chip = (key) => {
    const on = qPicked() === key;
    return `<button${on ? ' class="on"' : ""} data-qchip="${key}" aria-pressed="${on}">${key}</button>`;
  };
  return `<div class="flow seg">${Object.keys(Q_CHIPS).map(chip).join("")}</div>`;
}
// Its panel head: the label and the table's total, what it lists, no rail facts (it is no state).
function qChipHead(key) {
  const n = qst.state === key ? qst.all ?? "-" : "-";
  return `<div id="sec-state" class="spanel kb-card"><div class="fhead rhead"><div class="ftitle">${secHead("", key, n, "", "h3")}</div>` +
    `<div class="muted fq">${Q_CHIPS[key]}</div></div></div>`;
}

// Running and on a PR filter to their stuck rows: `[all N] [stuck M]`, the pick (`only`) in the URL.
function qOnlyChips() {
  // `v` is the pick, "" for all; its label is TILE_WORD's.
  const pick = (v, n) => `<button class="kb-tile${qst.only === v ? " on" : ""}${n ? "" : " zero"}"${v && n ? ' data-tone="warn"' : ""} data-qonly="${v}" aria-pressed="${qst.only === v}">` +
    `<span class="tl">${TILE_WORD[v || "all"]}</span><span class="tv">${n}</span></button>`;
  return `<div class="kb-tiles stiles kb-scroll">${pick("", qst.all)}${pick("stuck", qst.stuck)}</div>`;
}

// Under the panel head: the table (bar and rows, `h`) when the pick is a state it lists, the
// Candidates for the backlog, the waiting lines for the inbox, the gates and hours for the intake
// link, the controls for the dispatch link, a finished item a link opened, else nothing.
function qPanelBody(h) {
  const e = qPick()?.[0];
  if (qChipOf(e)) return qOpened() + h;
  if (e?.key === "backlog") return qOpened() + `<div id="qc-fold">${qCandFold()}</div>`;
  if (e?.key === "inbox") return qOpened() + TRIAGE.html();
  if (e?.key === "intake") return qOpened() + INTAKE.html();
  if (e?.key === "dispatch") return qOpened() + DISPATCH.html();
  return qOpened();
}

// The entry whose panel shows under Work's panel head, "" on Stats or off Flow: its reads follow it
// (dashboards rule 10).
const qWorkPick = () => (st.tab === "flow" && !qOnStats() && qPick()?.[0]?.key) || "";
// The inbox's panel reads its lines when it is picked and on the kinds that move one.
const qInboxShown = () => qWorkPick() === "inbox";
const qIntakeShown = () => qWorkPick() === "intake";
const qDispatchShown = () => qWorkPick() === "dispatch";

// The board verbs on a candidate row, as the pipeline's backlog `actions` name them: Start queues it,
// Sooner and Later are the board's promote and demote (one release), Priority re-ranks it, and
// Drop asks why before it posts.
const CAND_ACTS = { start: "Start", promote: "Sooner", demote: "Later", drop: "Drop" };
// A verb finds its row by the board's address of it (two rows can share an id: one board row on
// two sheets), so a re-read that re-ranks or pages the panel never points it at another row.
const qCandId = (c) => [c.profile, c.owner, c.project, c.raw].join(":");
// A control's pending id: its verb on the row's id, which a priority change leaves alone (the raw
// text carries the priority); a row with no id falls back to its text.
const qCandPend = (verb, c) => `cand:${verb}:${[c.profile, c.owner, c.project, c.id || c.raw].join(":")}`;
function qCandActs(c) {
  const k = esc(qCandId(c));
  if (qcd.dropping === qCandId(c)) {
    return `<input data-cdropwhy="${k}" value="${esc(qcd.why || "")}" placeholder="why drop it"> <button class="btn sm danger" data-cdropgo="${k}"${pendingAttrs(qCandPend("drop", c))}>Drop</button> <button class="btn sm" data-cdropno="1">Keep</button>`;
  }
  // A held row does not start: the board's own Row::actions withholds Start from it.
  return qActs("backlog").filter((v) => v !== "start" || !c.held).map((v) => v === "prio"
    ? `<select data-cprio="${k}" title="priority"${pendingAttrs(qCandPend("priority", c))}>${Q_PRIORITIES.map((x) => `<option${x === c.priority ? " selected" : ""}>${x}</option>`).join("")}</select>`
    : CAND_ACTS[v] ? `<button class="btn sm" data-cact="${v}" data-k="${k}"${pendingAttrs(qCandPend(v, c))}>${CAND_ACTS[v]}</button>` : "").join(" ");
}

// One cell of a ranked row, by its column's key: rank, project, id, title, how it would start
// (hub-core's label) with its board verbs, why, and each reason nothing would start it (bad on an
// urgent row).
function qCandCell(key, c, L) {
  switch (key) {
    case "order": return `<td class="n">${c.order ?? ""}</td>`;
    case "project": return `<td>${tblLink(L.project, c.project)}</td>`;
    case "id": return `<td>${esc(c.id || "")}</td>`;
    case "title": return `<td class="wrap">${esc(shownFull(c.title))}</td>`;
    case "start": return `<td class="${c.held ? "warn" : ""}">${esc(c.start || "")} ${qCandActs(c)}</td>`;
    case "why": return `<td class="wrap muted">${esc(shownFull(c.why))}</td>`;
    case "blocked": return `<td>${(c.blocked || []).map((b) => `<span class="cchip ${c.priority === "urgent" ? "bad" : "warn"}">${esc(shownFull(b))}</span>`).join(" ") || "-"}</td>`;
    default: return `<td></td>`;
  }
}
// A row's cells in the server's column order, as tblHead draws the headers.
const qCandRow = (c, L, cols = Object.keys(CAND_COLS)) => `<tr>${cols.map((k) => qCandCell(k, c, L)).join("")}</tr>`;

function qCandBody(t) {
  const d = t.data, v = d.table, rows = d.rows || [], cols = v.columns.map((c) => c.key).filter((k) => CAND_COLS[k]);
  if (!rows.length) return tblEmpty(v, "No open board row to start.");
  return tblPanel(tblHead(v, CAND_COLS), rows.map((c, i) => qCandRow(c, tblLinks(v, i), cols)));
}

// Over the bar (a failed re-read is tblTab's stalePanel, above it): urgent rows blocked, a board verb's answer, the projects worked on today
// that no worker covers, and the auto count with the read time.
function qCandHead(t) {
  const d = t.data, gap = d.uncovered || [];
  return (d.urgent_blocked ? `<div class="cline warn">${d.urgent_blocked} urgent blocked</div>` : "") +
    (t.msg ? errPanel(t.msg) : "") +
    (gap.length ? `<div class="cline warn">Worked on today, and no worker covers a row: ${gap.map(esc).join(", ")}</div>` : "") +
    `<div class="cline muted"><b>auto</b> ${d.auto}${d.as_of ? `, <b>as of</b> ${esc(d.as_of)}` : ""}</div>`;
}

// The backlog's panel: its rows once read, else the read's error or the wait.
const qCandShown = () => qWorkPick() === "backlog";
function qCandFold() {
  if (qcd.data) return qcd.html();
  return qcd.err ? errPanel(`Candidates ${NOT_READ}: ${qcd.err}`, { card: true }) : `<div class="kb-card muted">Reading candidates...</div>`;
}

// A read of the candidates repaints their panel alone, so the queue's search box and a reply half
// typed in an answer card are left as they are; with focus in their own bar, only around it.
function qCandPaint() {
  if (!qCandShown()) return;
  if (!$("qc-fold")) { qst.render(); return; }
  if (!qcd.repaint()) paint($("qc-fold"), qCandFold(), qst.open);
}

// A row is found by its address (`qCandId`) in the panel's rows, as the board finds it. `body` is
// the verb and its own fields; the row's address is added here, as board.js sends it. A priority
// shows at once and holds over the re-read the board's cache answers from before the write; its
// raw carries the priority, so the row's raw becomes the one the server answers (`row`), the
// address a second pick sends before that re-read lands.
async function qBoard(k, body, pending) {
  const c = (qcd.data?.rows || []).find((r) => qCandId(r) === k);
  if (!c) return;
  const at = (d, f) => { const x = d?.rows?.find((r) => qCandId(r) === k); return x ? (f(x), d) : undefined; };
  const prio = body.verb === "priority";
  const run = mutate({
    action: "board-write", params: { ...body, profile: c.profile, project: c.project, owner: c.owner, raw: c.raw }, pending,
    patch: prio ? { [Q_CANDS]: (d) => at(d, (x) => { x.priority = body.priority; }) } : null,
    into: prio ? { [Q_CANDS]: (d, a) => (a.record?.row ? at(d, (x) => { x.raw = a.record.row; }) : undefined) } : null,
    invalidates: [Q_CANDS, ...Q_KEYS, "/api/board"], say: (m) => { qcd.msg = m; },
  });
  qcd.msg = ""; qcd.dropping = null; qcd.why = "";
  qcd.render();
  const r = await run;
  if (r) qcd.msg = r.output || `${body.verb} ${c.id || shownFull(c.title)}: done.`;
  qcd.render();
}

function qSaveDraft() {
  if (!$("q-task")) return;
  qst.draft = {
    project: $("q-project").value, mode: $("q-mode").value, priority: $("q-priority").value,
    tags: $("q-tags").value, task: $("q-task").value, after: $("q-after").value,
  };
}

// Add from the dialog: a refusal stays in it with the draft, a success closes it and says so
// under the head.
async function qAdd() {
  if (mutating(Q_DLG)) return;
  qSaveDraft();
  const d = qst.draft;
  if (!d.project) { dialogSay(Q_DLG, qst.projectsErr ? `Projects ${NOT_READ}, so none can be picked: ${qst.projectsErr}` : "Pick a project."); $("q-project").focus(); return; }
  if (!d.task.trim()) { dialogSay(Q_DLG, "Type the task."); $("q-task").focus(); return; }
  qst.msg = ""; dialogSay(Q_DLG, "");
  // Where a new item sits in a filtered, paged table is the server's to say: the table reads again.
  const r = await mutate({ action: "item-add", params: d, pending: Q_DLG, invalidates: [...Q_KEYS, "/api/flow"], say: (m) => dialogSay(Q_DLG, m) });
  if (r) {
    // agent-queue says "<state> <slug> -> <file>", then the plan start's own lines.
    qst.msg = (r.output || "queued").split(" -> ")[0].replace(/^(\w+) /, (m, w) => w[0].toUpperCase() + w.slice(1) + ": ");
    qst.bad = false;
    qst.draft = Object.assign({}, d, { task: "", after: "" });
    for (const id of ["q-task", "q-after"]) $(id).value = "";
    dialogClose(Q_DLG);
  }
  renderQueue();
}

// A priority picked on a row: the row shows it at once, the item the server answers replaces it
// (its start place and words), and a refusal puts the old one back and says why above the table.
function qBump(sel) {
  const slug = sel.dataset.bump, priority = sel.value, key = queryKey(qPath()), at = (d, f) => {
    const x = Array.isArray(d?.rows) && d.rows.find((r) => r.detail?.slug === slug)?.detail;
    return x ? (f(x), d) : undefined;
  };
  qst.msg = "";
  return mutate({
    action: "item-bump", params: { target: slug, priority }, pending: sel.dataset.pending,
    patch: { [key]: (d) => at(d, (x) => { x.priority = priority; }) },
    into: { [key]: (d, a) => (a.item ? at(d, (x) => Object.assign(x, a.item)) : undefined) },
    invalidates: ["/api/flow"],
    say: (m) => { qst.msg = m; qst.bad = true; renderQueue(); },
  });
}

// A queued row dropped between two others (tblDrag): its place in the queue, written by
// agent-queue place through the action row item-place. The row moves at once and the order the
// server gave replaces it when the table is read again; a refusal puts the table back and says why.
function qPlace(slug, at) {
  const key = queryKey(qPath());
  const move = (d) => {
    const rows = d?.rows, from = Array.isArray(rows) ? rows.findIndex((r) => r.detail?.slug === slug) : -1;
    if (from < 0) return undefined;
    // The start numbers stay where they are: the row now at a place takes that place's number.
    const starts = rows.map((r) => r.detail?.start), [row] = rows.splice(from, 1);
    const to = at.first ? 0 : rows.findIndex((r) => r.detail?.slug === at.after) + 1;
    if (!at.first && to === 0) return undefined;
    rows.splice(to, 0, row);
    rows.forEach((r, n) => { if (r.detail) r.detail.start = starts[n]; });
    return d;
  };
  qst.msg = "";
  return mutate({
    action: "item-place", params: { target: slug, ...(at.first ? { first: "1" } : { after: at.after }) }, pending: `place:${slug}`,
    patch: { [key]: move },
    invalidates: [...Q_KEYS, "/api/flow"],
    after: () => { qst.msg = `Placed ${slug} ${at.first ? "first" : "after " + at.after}.`; qst.bad = false; renderQueue(); },
    say: (m) => { qst.msg = m; qst.bad = true; renderQueue(); },
  });
}
tblDrag($("flow"), qPlace);

// A rail entry picked: one whose view is a state of the table sets that chip in the URL (the
// stuck filter and page drop) and reads it; any other opens its panel; the open one again shuts.
function qRailPick(key) {
  const r = qfl.data?.line, e = r && (qIsChip(key) ? qChipEntry(key) : railEntry(r, key)?.[0]);
  if (!e) return;
  if (qPicked() === key) { qfl.node = ""; qcd.data = null; qst.render(); return; }
  const chip = qChipOf(e);
  qfl.node = chip ? null : key;
  // The candidates are read only while their panel is picked: another pick drops them.
  if (!qCandShown()) qcd.data = null;
  if (!chip) { qst.render(); flowQ.read(); return; }
  setQuery(tblSet(st.views.flow, { s: chip, only: "" }));
  qst.render();
  refreshQueue().then(qst.top);
}
$("flow").addEventListener("click", (e) => {
  const t = e.target;
  if (railClick(t, qfl.data?.line, () => qst.render())) return;
  const chip = t.closest("[data-qchip]");
  if (chip) { qRailPick(chip.dataset.qchip); return; }
  const point = t.closest("[data-rail]");
  if (point) { qRailPick(point.dataset.rail); return; }
  const only = t.closest("[data-qonly]");
  if (only) { setQuery(tblSet(st.views.flow, { s: qst.state, only: only.dataset.qonly })); refreshQueue().then(qst.top); return; }
  // An opened ask-held row's answer card (an ask's or a session's) answers as on Home, then reads
  // the row again: the answer or the park moves it.
  const card = t.closest(".kb-card[data-t], .kb-card[data-id]");
  if (card) { answerCard(card, e).then(readNeed); return; }
  if (t.dataset.cact === "drop") { qcd.dropping = t.dataset.k; qcd.why = ""; qcd.render(); return; }
  if (t.dataset.cact) { qBoard(t.dataset.k, { verb: t.dataset.cact }, t.dataset.pending); return; }
  if (t.dataset.cdropno) { qcd.dropping = null; qcd.render(); return; }
  if (t.dataset.cdropgo) {
    const why = qcd.why.trim();
    if (!why) { qcd.msg = "Say why it is dropped."; qcd.render(); return; }
    qBoard(t.dataset.cdropgo, { verb: "drop", why }, t.dataset.pending);
    return;
  }
  if (t.dataset.open) {
    const a = qAgent(qst.items.find((i) => i.slug === t.dataset.open) || qst.selRow || {});
    if (a) openAgent(a);
    return;
  }
  // A click on a row (not its PR link) opens its detail; the same row again shuts it.
  const row = t.closest("tr.qr");
  if (row && !t.closest("a")) {
    qSelect(qst.sel === row.dataset.slug ? "" : row.dataset.slug);
    qst.render();
    readNeed();
  }
});
// The drop reason is kept as it is typed, so a redraw of the candidates draws it again.
$("flow").addEventListener("input", (e) => { if (e.target.dataset?.cdropwhy) qcd.why = e.target.value; });
$("flow").addEventListener("change", (e) => {
  const t = e.target;
  if (t.dataset.bump) qBump(t);
  if (t.dataset.cprio) qBoard(t.dataset.cprio, { verb: "priority", priority: t.value }, t.dataset.pending);
});
// A History fold reads on opening, and the toggle a redraw fires while it reads asks for none; an
// answer card's Full log reads as it does on Home.
$("flow").addEventListener("toggle", (e) => {
  askTrace(e, () => qst.render());
  const k = e.target.dataset?.k;
  if (!k || !k.startsWith(HIST_K)) return;
  const slug = k.slice(HIST_K.length);
  if (e.target.open && !qst.hist[slug]) { readHist(slug); qst.render(); }
  else if (!e.target.open && qst.hist[slug]) { delete qst.hist[slug]; qst.render(); }
}, true);
$("flow").addEventListener("keydown", (e) => {
  answerOnEnter(e);
});

// Flow's reads, all at once: the table, the rail, the projects the add form picks from (once), and
// the picked panel's rows (Candidates, the inbox, the intake's hours, the settings intake and dispatch edit, and the dispatch picture). A panel the
// rail's answer opens reads as it lands, still beside the table's read.
const flowQ = queryTab("flow", {
  reads: () => [qPath(), "/api/flow", !qst.projects.length && "/api/queue/projects",
    qOnStats() && stg.path(), qOnStats() && lnt.path(), qCandShown() && qcd.path(), qInboxShown() && triTable().path(), qIntakeShown() && "/api/log/intake/hours", qIntakeShown() && intakeTab.path(), (qIntakeShown() || qDispatchShown()) && settingsPath(), (qIntakeShown() || qDispatchShown()) && settingsProjectsPath(), qDispatchShown() && DNOW_PATH],
  keys: [...Q_KEYS, "/api/flow", "/api/queue/projects", STATS_API, LANES_API, Q_CANDS, TRI_API, TRI_DROPPED_API, "/api/log/intake/hours", INTAKE_TRACE_API, "/api/settings", "/api/settings/projects", "/api/dispatch/now"],
  got(p, path) {
    if (Q_KEYS.includes(p.key)) return qTake(p, path);
    if (p.key === "/api/flow") { if (p.data !== undefined) qfl.data = p.data; qfl.err = p.err; if (st.tab === "flow" && p.data) qSync(); return; }
    if (p.key === "/api/queue/projects") { if (p.data !== undefined) qst.projects = p.data; qst.projectsErr = p.err; return; }
    if (p.key === STATS_API) return stg.take(p);
    if (p.key === LANES_API) return lnt.take(p);
    if (p.key === Q_CANDS) return qcd.take(p);
    if (p.key === TRI_API) return tri.take(p);
    if (p.key === TRI_DROPPED_API) return triDropped.take(p);
    if (p.key === "/api/log/intake/hours") { if (p.data !== undefined) fin.hours = p.data; fin.err = p.err; return; }
    if (p.key === INTAKE_TRACE_API) { if (p.path === intakeTab.path() || p.errPath === intakeTab.path()) intakeTab.take(p); return; }
    if (p.key === "/api/settings") { if (p.data !== undefined) sset.data = p.data; sset.err = p.err; }
    if (p.key === "/api/settings/projects") { if (p.data !== undefined) sset.projects = p.data; sset.projectsErr = p.err; }
    if (p.key === "/api/dispatch/now") { if (p.data !== undefined) dnow.data = p.data; dnow.err = p.err; }
  },
  draw() {
    renderQueue();
    qCandPaint();
    if (qInboxShown()) triRender();
    if (qIntakeShown()) { intakePaint(); intakeTab.render(); }
    if (qDispatchShown()) dispatchPaint();
  },
  // A pick or a filter reads only the table: the rail moves when the queue does. fleet-dispatch
  // writes the candidates' snapshot. Outbox lines move in bursts: the panels wait for quiet.
  kinds: { queue: [...Q_KEYS, "/api/flow", "/api/dispatch/now"], candidates: [Q_CANDS], settings: ["/api/settings", "/api/dispatch/now"], "settings-projects": ["/api/settings/projects"] },
  ms: FLOW_REFRESH_MS, every: ["/api/flow", STATS_API, "/api/dispatch/now"],
});

TABS.flow = {
  show() {
    // A link that names a state (`#flow/state?s=running`) picks it over the last panel picked.
    if (qUrlState()) qfl.node = null;
    qTakeArg();
    return flowQ.show();
  },
  // Work and Stats read differently (the lanes are Stats' alone): the one now shown reads and draws.
  inner() { return flowQ.show(); },
  // A read starts only while Flow shows; a kind that fell while it did not is read on its next show.
  onEvent(ev) {
    flowQ.onEvent(ev);
    if (qInboxShown()) TRIAGE.onEvent(ev);
    if (qIntakeShown()) INTAKE.onEvent(ev);
  },
};
// The nav badge needs one read on any tab. It waits for app.js's route (whose listener runs first:
// app.js loads before this file) so a linked view (`#flow?s=ready`) reads once, with its view,
// and the Flow tab's own show() makes that read there.
document.addEventListener("DOMContentLoaded", () => { if (st.tab !== "flow") refreshQueue(); });
