// What the phone render harness answers for /api/*: one payload per endpoint, keyed by path.
// Shapes are the ones the page reads (see the sibling tests/agent-web/*.test.mjs), column, state
// and facet keys are the COLUMNS, STATES and FACETS of the hub-core row they name.
import { readFileSync } from "node:fs";

export const NOW = 1794000000;
const ago = (min) => NOW - min * 60;
const iso = (s) => new Date(s * 1000).toISOString();

// Long on purpose: a phone table that survives these survives real rows.
const TEXT = [
  "fix(agent-web): the shared table scrolls inside its own box on a phone and the page never moves sideways again",
  "feat(hub): a Done view of board rows, every row ticked done across all lab sheets, by day and project, with the PR",
  "fix(claude-acct): RUNS-OUT from current burn, ON-PACE with slack, and a Claude-only fleet line under the headline",
  "fix(wt): find what wrote a module-store path into submodule.External/unity-core.url and stop it at the source",
  "chore(ci): the nightly Tests and Multi jobs pin one runner image, so a red means the code and not a moved base image",
  "feat(playground): the lobby keeps its place through a host migration when the second player drops on a slow link",
  "fix(notes): the sync layer retries a rejected push once after a fetch instead of leaving the sheet a day behind",
  "docs(fleet): the shepherd runbook names the one nudge per fact rule and what a stalled session owes the human",
];
const SLUGS = ["phone-table-scroll", "done-view-board-rows", "claude-acct-runs-out", "wt-module-store-url", "ci-nightly-pin-image", "playground-host-migration", "notes-sync-retry", "fleet-shepherd-runbook"];
const PROJECTS = ["agent-runtime", "notes-cockpit", "game-core-playground", "care-directory", "homelab-config", "agent-runtime"];
const REPOS = ["Kblack0610-lab/.dotfiles", "Kblack0610/.dotfiles-private", "studio/game-core-playground", "studio/care-directory", "Kblack0610/homelab-config", "Kblack0610-lab/.dotfiles"];
const pick = (list, i) => list[i % list.length];
// A hub_core::display::Shown as it serializes (no `full`: the words are never cut here); the page reads each such field through shownFull.
const shown = (role, text) => ({ role, text });

const col = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
function facet(key, values) {
  return { key, on: [], clear: "", values: values.map((value, i) => ({ value, n: values.length - i, pct: Math.floor(100 * (values.length - i) / values.length), on: false, q: `${key}:${value}` })) };
}
// A hub_core::table Summary as it serializes; the first state chip keeps every row. A few words
// carry the tone hub_core::vocab::tone gives them, so a screenshot shows the tiles' hues. A chip is
// its name, or [name, count] where the count's width matters.
const TONE = { failed: "bad", red: "bad", trip: "bad", error: "bad", attention: "warn", held: "warn", blocked: "warn", human: "warn", "needs you": "warn", stalled: "warn", ok: "ok", done: "ok" };
// `sums` is the figures a selection adds up, [column, hub_core::table::Sum]; row i reads i + 1 times 1.5.
function table(n, columns, states = ["all"], facets = {}, sums = []) {
  return {
    q: "", state: [states[0]].flat()[0], sort: "", dir: "desc", total: n, shown: n,
    states: states.map((s, i) => { const [name, count] = [s].flat(); return { name, n: count ?? (i ? Math.max(1, n - i) : n), tone: i ? TONE[name] : undefined }; }),
    columns: columns.map(col),
    facets: Object.entries(facets).map(([k, v]) => facet(k, v)),
    picks: { sums: sums.map(([key, unit]) => ({ key, unit })), rows: Array.from({ length: n }, (_, i) => ({ key: `pick-${i}`, ...(sums.length ? { n: sums.map(() => 1.5 * (i + 1)) } : {}) })) },
  };
}
const rows = (n, f) => Array.from({ length: n }, (_, i) => f(i));

// Home: hub_core::home needs and proposals, and `page`, the sections hub_core::home_view words them as.
const NEED = ["plan", "ask", "perm", "turn", "blocked", "red"];
// The wording the server sends beside each kind (hub_core::home NeedKind::label).
const NEED_LABELS = ["Plan to approve", "Question", "Permission", "Your turn", "Blocked", "Failing"];
// Every capped Home list holds more rows than the page draws (hub_core::home SHOWN), the Needs you list at the 83 that read 2783 px live (ar-2038): Home must stay under budget however long they run.
const NEEDS = 83, PROPOSALS = 12;
// The page size the server sends, read from hub-core so a change to it moves the fixture too.
const HOME_SHOWN = Number(readFileSync(new URL("../../../.local/src/hub-core/src/home.rs", import.meta.url), "utf8").match(/pub const SHOWN: usize = (\d+);/)[1]);
const GRAFANA = "https://grafana.example";
const pager = (n) => ({ page: 1, pages: Math.ceil(n / HOME_SHOWN), per: HOME_SHOWN });
const vcol = (key, o = {}) => ({ key, name: key, ...o });
const homeNeeds = rows(NEEDS, (i) => ({ kind: i % 2 ? "ask" : "session", id: `need-${i}`, need: pick(NEED, i), label: pick(NEED_LABELS, i), holds: `${3 - (i % 3)} waiting`, holds_line: `holds ${3 - (i % 3)}, ${i % 2 ? "high" : "normal"}`, what: "", rank: i + 1, project: pick(PROJECTS, i), since: ago(25 + i * 37), score: { holds: 3 - (i % 3), priority: i % 2 ? "high" : "normal" }, text: shown("note", pick(TEXT, i)), target: `agent-${i}` }));
const proposals = rows(PROPOSALS, (i) => ({ id: `prop-${i}`, stream: pick(["dream", "docs-cleanup", "sentinel"], i), project: pick(PROJECTS, i), title: shown("name", pick(TEXT, i + 2)), created: iso(ago(120 + i * 60)), error: null, why: shown("note", pick(TEXT, i)), evidence: "", does: "queue", expires: null, verb: "queue" }));
const streams = ["dream", "docs-cleanup", "sentinel"].map((stream, i) => ({ stream, project: pick(PROJECTS, i), count: PROPOSALS / 3 }));
// Proposals as /api/home and /api/home/proposals send it: one row per stream (hub_core::proposals::by_stream).
const propSection = {
  id: "proposals", head: { name: shown("title", "Proposals"), count: `${PROPOSALS} from 3 streams`, tone: "plain" },
  parts: [{ kind: "table", pre: "t", id: "home-str", hint: "search, or project:dotfiles",
    view: table(streams.length, ["stream", "project", "newest", "oldest", "count"], ["all"], { project: PROJECTS.slice(0, 3) }),
    cols: [vcol("stream", { lead: true, flex: 12 }), vcol("project"), vcol("newest", { num: true }), vcol("oldest", { num: true }), vcol("count", { num: true, named: true })],
    rows: streams.map((r, i) => ({ key: r.stream, cells: [{ v: r.stream }, { v: r.project }, { v: `${10 * (i + 1)}m` }, { v: `${i + 1}d0h` }, { v: String(r.count) }] })) }],
};
// What the server sends (agent-web home.rs home_shown): Needs you page 1 at SHOWN.
const home = {
  errors: [], health: [{ name: "dispatch", tone: "ok" }, { name: "shepherd", tone: "warn" }, { name: "sentinel", tone: "ok" }], vitals: null,
  needs: homeNeeds.slice(0, HOME_SHOWN), proposals, proposals_head: shown("sub", `${PROPOSALS} from 3 streams`), proposals_failed: false,
  page: [
    { id: "errors", parts: [] },
    { id: "needs", parts: [{ kind: "table", pre: "n", id: "home-need", hint: "search, or kind:ask project:dotfiles -kind:red",
      head: { name: shown("title", "Needs you"), count: String(NEEDS), tone: "plain" },
      view: { ...table(NEEDS, ["rank", "kind", "project", "waited", "holds", "what"], ["all", "Plan to approve", "Question", "Permission", "Your turn", "Blocked", "To do", "Failing", "Stopped"], { project: PROJECTS.slice(0, 3) }), pager: pager(NEEDS) },
      cols: [vcol("rank", { num: true }), vcol("kind"), vcol("project"), vcol("waited", { num: true }), vcol("holds", { clamp: true }), vcol("what", { lead: true, flex: 40 })],
      rows: homeNeeds.slice(0, HOME_SHOWN).map((n, i) => ({ key: `${n.kind}:${n.id}`, cells: [{ v: String(i + 1) }, { v: n.label }, { v: n.project }, { v: `${i + 1}h` }, { v: `${3 - (i % 3)} waiting`, tone: "dim" }, { v: n.text.text }] })) }] },
    propSection,
  ],
};
// Since last night (hub_core::briefing::NightPage): the night's fields and its section.
const nightRows = rows(2, (i) => ({ name: pick(["dispatch", "ci"], i), link: "#fleet", level: pick(["warn", "bad"], i), line: shown("note", TEXT[i + 3]), details: [], fix: null }));
const briefing = {
  since: iso(ago(600)), since_label: { epoch: 0, text: "since last night" }, errors: [], ok_line: shown("note", "4 more lanes green"), rows: nightRows,
  page: [{ id: "night", head: { name: shown("title", "Since last night"), tone: "bad", says: shown("note", "since since last night") }, parts: [
    { kind: "table", pre: "", id: "home-night", hint: "", cols: [vcol("area", { lead: true }), vcol("state", { name: "level", pill: true }), vcol("what", { flex: 20 }), vcol("fix"), vcol("details", { clamp: true })],
      rows: nightRows.map((r) => ({ cells: [{ v: r.name, href: r.link }, { v: r.level, tone: r.level }, { v: r.line.text }, { v: "" }, { v: "" }] })) },
    { kind: "line", runs: [{ text: shown("note", "4 more lanes green"), tone: "dim" }] },
  ] }],
};

// A table's page size as agent-web pages it (hub_core::layout::page_rows): its PAGE_ROWS entry, else
// FOLD_ROWS, read from layout.rs so a change there moves the fixture.
const LAYOUT = readFileSync(new URL("../../../.local/src/hub-core/src/layout.rs", import.meta.url), "utf8");
const FOLD_ROWS = Number(LAYOUT.match(/pub const FOLD_ROWS: usize = (\d+);/)[1]);
export const pageRows = (section) => {
  const m = LAYOUT.match(new RegExp(`\\("${section}",\\s*(\\d+)\\)`));
  return m ? Number(m[1]) : FOLD_ROWS;
};
// Queue: hub_core::queue, live-sized: the active items of 2026-11-12 (637), titles that wrap and a note on some.
// hub_core::tasks::Row's COLUMNS, in its order: every /api/tasks table's (the Tasks tab and each of
// Flow's stage tables).
const TASK_COLS = ["section", "type", "area", "title", "epic", "priority", "state", "when", "project", "owner", "id", "version", "size", "tier", "since", "text", "profile", "tag", "rows", "stage", "source", "worker", "account", "order", "in", "run", "hold", "pr", "ci", "stuck", "status", "start", "why", "blocked", "closed", "answer", "plan", "cost", "finished", "lands"];
// The Flow tab's one table: the picked state's rows (/api/tasks/<stage>, up next's preset
// `stage:queued`), every column, the page size of `flow/state`, no chips (the rail picks the
// stage). Up next is the pick a page opens on; finished work is Log's.
const QUEUE_BAR = table(582, TASK_COLS, [], { project: PROJECTS.slice(0, 3), priority: ["urgent", "high"], source: ["human", "board"], type: ["fix", "feat"], account: ["main", "bnb"] });
QUEUE_BAR.states = [];
QUEUE_BAR.state = "";
// Past the 24 titles the cycle makes, each item says which round it is, so no two cards read the same.
const qTitle = (i) => `${i % 3 ? TEXT[i % TEXT.length] : `${TEXT[i % TEXT.length]}, and ${TEXT[(i + 1) % TEXT.length]}`}${i >= 24 ? `, round ${Math.floor(i / 24) + 1}` : ""}`;
const qItem = (i, state, o = {}) => ({ slug: `${pick(SLUGS, i)}-${i}`, title: shown("name", qTitle(i)), project: pick(PROJECTS, i), state, status: "ok", priority: pick(["urgent", "high", "normal"], i), start: null, hold: "", waits_for: "", source: pick(["human", "board"], i), row_id: i % 2 ? `ar-${1100 + i}` : "", mode: "oneshot", plan_label: "", type: pick(["fix", "feat", "chore"], i), size: pick(["s", "m", "l"], i), account: pick(["main", "bnb", "alt"], i), pr: i > 3 ? `#${1590 + i}` : "", pr_label: i > 3 ? `#${1590 + i}` : "", pr_url: i > 3 ? `https://github.com/Kblack0610-lab/.dotfiles/pull/${1590 + i}` : "", pr_merged: false, note: i % 4 ? "" : TEXT[(i + 3) % TEXT.length], unproven: false, timing: { in_state: 14 + i * 9, wait: 3 + i, run: 22 + i * 6 }, ...o });
// A tasks row for a queue item: the row's own cells, and the item's view as its `detail`.
const qRow = (it, stage, o = {}) => ({ key: it.slug, stage, title: it.title, project: it.project, priority: it.priority, source: it.source, account: it.account, pr: it.pr, in: it.timing.in_state, run: it.timing.run, detail: it, ...o });
const queue = (() => {
  const p = paged({ rows: rows(QUEUE_BAR.total, (i) => qRow(qItem(i, "queued", { start: i + 1 }), "queued", { order: i + 1 })), table: QUEUE_BAR }, "flow/state");
  // Up next's `qt` table as hub_core::flow::items describes it: its start order first, each row
  // keyed by its item and draggable (its own order, page 1, no search).
  const cols = [{ key: "order", name: "#", num: true }, { key: "title", name: "title", flex: 20 }, { key: "project", name: "project" }, { key: "priority", name: "priority" }, { key: "in", name: "waited", num: true }, { key: "lands", name: "lands" }];
  const cells = (r) => [{ v: String(r.order) }, { v: r.title.text }, { v: r.project, href: `#projects/${r.project}` }, { v: r.priority, ...(r.priority === "urgent" ? { tone: "warn" } : {}) }, { v: `${r.in}m` }, { v: "no estimate", tone: "dim" }];
  const qt = { kind: "table", pre: "", id: "qt", hint: "search, or project:dotfiles kind:fix -acct:k1", view: p.table, cols, rows: p.rows.map((r) => ({ key: r.key, drag: true, cells: cells(r) })) };
  return { at: NOW, stage: "queued", preset: "stage:queued", today: "2026-11-21", errors: [], page: [{ id: "state", parts: [qt] }], rows: p.rows, all: QUEUE_BAR.total, stuck: 0, only: "", needs_you: 6, sel: null };
})();
// The agent board's panel: /api/tasks/backlog (preset `stage:backlog owner:agent -state:doing`), the agent
// board's open rows with fleet-dispatch's ranking joined on, the first page of rows on the shared table.
const candRow = (i) => ({ key: `ar-${1400 + i}`, stage: "backlog", profile: "personal", project: pick(PROJECTS, i), owner: "agent", id: `ar-${1400 + i}`, raw: `- [ ] ${TEXT[i % TEXT.length]} #id/ar-${1400 + i}`, text: TEXT[i % TEXT.length], title: shown("name", TEXT[i % TEXT.length]), priority: i % 7 ? pick(["high", "normal"], i) : "urgent", why: shown("note", `${pick(PROJECTS, i)} is behind its pace and this row unblocks ${TEXT[(i + 2) % TEXT.length]}`), verdict: i % 5 ? "start" : "hold", held: i % 5 === 0, area: "ui", blocked: i % 4 ? [] : [shown("note", "no worker covers the project"), shown("note", "size l over the slot")], start: pick(["oneshot", "plan"], i) });
const CAND_TABLE = table(2612, TASK_COLS, [], { project: PROJECTS.slice(0, 3), blocked: ["no worker", "size"] });
CAND_TABLE.states = [];
CAND_TABLE.state = "";
// The page hub_core::flow::backlog::section describes over those rows (agent-web tasks.rs `staged`).
const candCells = (c) => [
  { v: String(c.order) }, { v: c.project, href: `#projects/${c.project}` }, { v: c.id }, { v: c.title.text },
  { v: c.start, tone: c.held ? "warn" : "plain", ctl: { ctl: "cand", target: "", board: { profile: c.profile, project: c.project, owner: c.owner, raw: c.raw, id: c.id, priority: c.priority, held: c.held } } },
  { v: c.why.text, tone: "dim" },
  { v: c.blocked.length ? "" : "-", more: c.blocked.map((b) => ({ text: b, tone: c.priority === "urgent" ? "bad" : "warn" })) },
];
const CAND_COLS = [["order", "#", true], ["project", "project"], ["id", "key"], ["title", "task", false, 30], ["start", "start"], ["why", "why"], ["blocked", "blocked"]]
  .map(([key, name, num, flex]) => ({ key, name, ...(num && { num }), ...(flex && { flex }) }));
const candidates = (() => {
  const p = paged({ rows: rows(CAND_TABLE.total, (i) => ({ order: i + 1, ...candRow(i) })), table: CAND_TABLE }, "candidates");
  const line = (text, tone) => ({ kind: "line", runs: [{ text: shown("note", text), tone }] });
  const parts = [line("3 urgent blocked", "warn"), line(`Worked on today, and no worker covers a row: ${PROJECTS.slice(2, 4).join(", ")}`, "warn"), { kind: "keys", keys: "p promotes the selected row" },
    { kind: "table", pre: "c", id: "qc", hint: "search, or project:dotfiles", view: p.table, cols: CAND_COLS, rows: p.rows.map((r) => ({ cells: candCells(r) })), empty: shown("note", "No open board row to start.") }];
  const head = { name: shown("note", "Candidates"), count: "412 auto", tone: "warn", says: shown("note", "as of 13:10"), fold: { key: "candidates", hotkey: "C" } };
  return { stage: "backlog", preset: "stage:backlog owner:agent -state:doing", today: "2026-11-21", errors: [], page: [{ id: "candidates", head, parts }] };
})();
// /api/flow: hub_core::flow::Rail as `line`: six states, the link feeding each before it, the head's
// entry open and the head naming it: up next past its bound, so the page opens on its table.
const RAIL = [["inbox", "inbox", { tab: "daily", state: "", section: "" }], ["backlog", "agent board", { tab: "flow", state: "", section: "candidates" }], ["queued", "up next", { tab: "flow", state: "ready", section: "state" }], ["running", "running", { tab: "flow", state: "running", section: "state" }], ["review", "on a PR", { tab: "flow", state: "on a PR", section: "state" }], ["done", "done today", { tab: "log", state: "", section: "" }]];
const LINKS = [["intake", "want", "backlog"], ["promote", "backlog", "queued"], ["dispatch", "queued", "running"], ["land", "review", "done"]];
const flow = {
  grafana: GRAFANA,
  line: {
    head: { text: shown("note", "Bottleneck: up next, 9 held: hold. Owner: fleet-dispatch run, kick, start."), tone: "warn", key: "queued" }, open: "queued", order: ["inbox", "intake", "backlog", "promote", "queued", "dispatch", "running", "review", "land", "done"], unplaced: [], moves_note: null, as_of: "13:20", stale: false, reading: false, error: null, absent: false, stages_error: null,
    nodes: RAIL.map(([key, label, table], i) => ({ key, label: shown("name", label), count: String(12 - i), subs: key === "queued" ? [{ text: shown("note", "past bound, +41 in 24h"), to: null, hot: true }, { text: shown("note", "23 ready"), to: null, hot: false }] : key === "running" ? [{ text: shown("note", "7 waiting"), to: { tab: "home", state: "", section: "" }, hot: false }] : [], hot: key === "queued", stopped: false, tone: key === "queued" ? "warn" : "plain", word: key === "queued" ? "past bound" : "ok", to: table, table, stop: null, facts: [{ label: shown("chip", "Age"), value: shown("note", `p90 ${20 + i}m, oldest ${40 + i}m, limit 7h`) }], problems_n: key === "running" ? 2 : 0, problems: key === "running" ? [{ time: "01:16", subject: shown("name", SLUGS[0]), kind: "failed", n: 1, why: shown("note", TEXT[0]), text: shown("note", `01:16 ${SLUGS[0]} failed ${TEXT[0]}`), item: SLUGS[0] }, { time: "00:42", subject: shown("name", "inbox line"), kind: "left held", n: 1, why: shown("note", TEXT[1]), text: shown("note", `00:42 inbox line ${TEXT[1]}`), item: null }] : [], moves: key === "running" ? [{ id: "requeue", kind: "loop", label: shown("name", "requeue"), count: 64, path: "running -> up next", to: "queued" }] : [], said: [] })),
    links: LINKS.map(([key, from, to], i) => ({ key, label: shown("name", key), from, to, path: `${from} -> ${to}`, owner: "fleet-dispatch", count: 100 + i * 50, state: key === "dispatch" ? "held" : "on", tone: key === "dispatch" ? "bad" : "plain", word: key === "dispatch" ? "held" : "on", switch: key === "dispatch" ? "release" : "hold", stop: key === "dispatch" ? shown("note", "human: verify the gate change") : null, held: null, hot: false, facts: [], problems_n: 0, problems: [], said: [] })),
  },
  // hub_core::flow::stats `verdict`: Stats' verdict lines, each with its Run now.
  said: [
    { kind: "line", runs: [{ text: shown("name", "dispatch:"), tone: "head" }, { text: shown("note", "Dispatch held: verify the gate change."), tone: "bad" }] },
    { kind: "ctl", ctl: "runner", target: "fleet-dispatch" },
  ],
};

// /api/flow/lanes: hub_core::flow::lanes `section`, one row per live item with its minutes in each
// in-flight step over 24h, longest in its current step first, under a note on when the record was
// read, all in a fold counting the items; a page of the shared table under the `l` keys.
const LANE_TABLE = table(40, ["title", "project", "step", "here", "queued", "running", "review"], ["all"], { project: PROJECTS.slice(0, 3), step: ["on a PR", "running"] });
const fmin = (m) => (m < 60 ? `${m}m` : m < 1440 ? `${Math.floor(m / 60)}h${String(m % 60).padStart(2, "0")}m` : `${Math.floor(m / 1440)}d${Math.floor((m % 1440) / 60)}h`);
const FLOW_LANE_COLS = [["title", "item", false, 24], ["project", "project"], ["step", "now"], ["here", "here", true], ["queued", "up next", true], ["running", "running", true], ["review", "on a PR", true]]
  .map(([key, name, num, flex]) => ({ key, name, ...(num && { num }), ...(flex && { flex }) }));
const flowLanes = (() => {
  const p = paged({ rows: rows(LANE_TABLE.total, (i) => [
    { v: TEXT[i % TEXT.length], href: `#flow/item-${i}` }, { v: pick(PROJECTS, i) }, { v: pick(["up next", "running", "on a PR"], i) }, { v: fmin(2000 - i * 40) },
    ...[i * 7, 300 - i, i % 3 ? 900 : 0].map((m) => ({ v: m ? fmin(m) : "" }))]), table: LANE_TABLE }, "lanes");
  const note = { kind: "line", runs: [{ text: shown("note", "As of 13:10: here is the whole stay, each stage the last 24h. 2 live items queued since then, 3 live items missing from the record."), tone: "dim" }] };
  const t = { kind: "table", pre: "l", id: "flow-ln", hint: "search, or project:dotfiles step:running", view: p.table, cols: FLOW_LANE_COLS, rows: p.rows.map((cells) => ({ cells })), empty: shown("note", "No live item in the record.") };
  const fold = { kind: "fold", fold: { key: "lanes" }, name: shown("name", `Items by time in stage, ${LANE_TABLE.total}`), parts: [note, t] };
  return { page: [{ id: "lanes", parts: [fold] }] };
})();

// /api/flow/stats: hub_core::flow::stats `stages`, one row per main stage in rail order; a page of
// the shared table under the `f` keys. A figure the snapshot lacks is blank.
const STATS_TABLE = table(4, ["stage", "in", "out", "p50", "p90", "work", "share", "reason"]);
const STATS_COLS = [["stage", "stage"], ["in", "in 24h", true], ["out", "out 24h", true], ["p50", "wait p50", true], ["p90", "wait p90", true], ["work", "work held", true], ["share", "share", true], ["reason", "top reason", false, 20]]
  .map(([key, name, num, flex]) => ({ key, name, ...(num && { num }), ...(flex && { flex }) }));
const flowStats = (() => {
  const p = paged({ rows: rows(STATS_TABLE.total, (i) => [
    { v: pick(["backlog", "up next", "running", "on a PR"], i) }, { v: String(40 - i * 3) }, { v: i ? String(31 - i * 2) : "" }, { v: fmin(360 + i * 45) }, { v: fmin(1140 + i * 90) },
    { v: i ? fmin(1500 * i) : "" }, { v: i ? `${30 + i * 5}%` : "" }, { v: i % 2 ? `${pick(TEXT, i)} ${31 - i}` : "", tone: "dim" }]), table: STATS_TABLE }, "stats");
  const t = { kind: "table", pre: "f", id: "flow-st", hint: "search a stage or a reason", view: p.table, cols: STATS_COLS, rows: p.rows.map((cells) => ({ cells })), empty: shown("note", "No stage in the snapshot.") };
  return { page: [{ id: "stages", parts: [t] }] };
})();

// Projects: hub_core::projects.
const projects = {
  table: table(6, ["project", "state", "profile", "stage", "version", "prio", "intake", "open", "net7d", "doing", "hot", "done", "7d", "pts", "pts7d", "window", "due", "pace", "run", "wait", "queued", "shipped", "oldest"], ["all", "in flight", "waiting"], { profile: ["personal", "bnb"], stage: ["alpha", "beta"], state: ["on track", "at risk", "late"] }),
  cards: rows(6, (i) => ({ name: `${pick(PROJECTS, i)}${i === 5 ? "-web" : ""}`, state: pick(["on track", "at risk", "late"], i), state_level: pick(["ok", "warn", "bad"], i), profile: pick(["personal", "bnb", "gigantic"], i), stage: pick(["alpha", "beta", "live"], i), version: `0.${i}.${i + 2}`, prio: i + 1, progress: { open: 40 - i * 4, done: 60 + i * 3, closed_7d: 11 - i, done_weight: 90 + i * 4, closed_weight_7d: 15 - i }, doing: 2 + i % 2, hot: i % 3, net7d_cell: i % 2 ? "-40" : "+12", growing: i % 2 === 0, window: { version: `0.${i}.${i + 2}`, committed: 80 - i * 5, delivered: 20 + i * 3, due: "2026-11-30", days_left: 12 - i }, window_says: `${20 + i * 3}/${80 - i * 5} due 11-30`, window_cell: `${20 + i * 3}/${80 - i * 5}`, due_cell: `${12 - i}d`, pace: 1.4 + i / 10, running: [], waiting: i % 2, queued: 4 - i % 3, today: { shipped: 3 - i % 3, checks: i % 2 }, oldest: iso(ago(4000 + i * 1000)), summary: [`v0.1.${i} window ${i}/84 rows, due 11-22 (4 days left)`, "closed 103 in 7d, 239 in 28d", "no target"], goal: shown("note", pick(TEXT, i + 1)), counts: { open: 40 - i * 4 }, note_says: "", status: { headline: { role: "note", text: TEXT[i] }, rows: [["Done", pick(TEXT, i + 1)], ["Doing", pick(TEXT, i + 2)], ["Next", pick(TEXT, i + 3)], ["Needs you", "nothing."]].map(([l, v]) => ({ label: { role: "chip", text: l }, value: { role: "note", text: v } })) }, status_date: "2026-11-21" })),
  unlinked: [shown("title", "side-quest"), shown("title", "old-lab")], errors: [],
};

// Deliverables: hub_core::deliverables, one row per open feature epic.
const deliverables = {
  table: table(5, ["project", "epic", "sys", "step", "brief", "plan", "done", "prs", "left"], ["all", "verify"], { project: PROJECTS.slice(0, 3), sys: ["gameplay", "ui", "save"] }),
  rows: rows(5, (i) => ({ project: pick(PROJECTS, i), profile: "personal", id: `ep-${i + 1}`, title: shown("title", TEXT[i]), system: pick(["gameplay", "ui", "save"], i), done: 9 - i, total: 15, percent: 60 - i * 7, done_says: shown("chip", `${60 - i * 7}% ${9 - i}/15`), step: pick(["rows", "landed", "plan"], i), brief_says: shown("chip", pick(["yes", "no"], i)), plan_says: shown("chip", `${i}/5`), prs: i, left: 6 + i })),
  verify: 2, coverage: { linked: 1013, open_rows: 2600, none: ["infra", "demo-web"] },
  says: "Deliverables (5 open, 2 ready to verify)",
  coverage_says: shown("note", "Coverage: 1,013 linked / 2,600 open rows (39%)"), no_epic_says: shown("note", "no feature epic: infra, demo-web"),
};

// A project page (hub_core::page) as big as unity-core-playground's on 2026-11-12, which read
// 33,558 px before it had inner tabs: 16 systems, 1,000 items needing the human, a 29-check stage
// and a long timeline. render.mjs holds each of its inner tabs to the height budget.
export const BIG_PROJECT = { profile: "personal", name: "agent-runtime" };
const SYSTEMS = ["gameplay", "ci", "ui", "save", "netcode", "audio", "input", "render", "tools", "build", "perf", "art", "levels", "ai", "store", "docs"];
const needs = (kind, n, says) => ({ kind, says: shown("note", `${n} ${says}`), items: rows(n, (i) => `ep-${i + 1}: ${TEXT[i % TEXT.length]}`) });
// Its Releases tab (hub_core::project_releases): a long line, its apps, and a Legacy fold of 60.
const bigVer = (n, status, line) => ({ version: `v0.${Math.floor(n / 10)}.${n % 10}`, status, level: status === "legacy" ? "neutral" : "ok", line_text: shown("sub", line), done: 20, total: 24, progress_text: shown("sub", "20 of 24 rows done"), cut_text: shown("sub", `v0.${Math.floor(n / 10)}.${n % 10} 11-12 14:02`), href: `#releases/versions/agent-runtime%2F0.${Math.floor(n / 10)}.${n % 10}` });
const bigApp = (i, line) => ({ app: `agent-runtime-${i}`, status_text: shown("chip", "ok"), level: "ok", live_text: shown("sub", "v0.4.0 prod"), released_text: shown("note", "11-10"), line_text: shown("sub", line), href: `#releases/apps/agent-runtime-${i}` });
const bigReleases = {
  versions: rows(30, (i) => bigVer(99 - i, pick(["released", "cut", "unreleased"], i), "on the line")), apps: rows(6, (i) => bigApp(i, "line from v0.4.0")),
  legacy_versions: rows(60, (i) => bigVer(59 - i, "legacy", "before the line")), legacy_apps: rows(4, (i) => bigApp(i + 6, "no line (no releaseFrom)")),
  line_text: shown("sub", "line from v0.4.0"), legacy_says: shown("note", "60 versions, 4 apps from before the release line"), elsewhere: [], errors: [],
};
const bigPage = {
  project: BIG_PROJECT.name, flow: { ideas: 41, briefs: 9, plans: 12, epics: 30, rows: 412, landed: 37, verified: 4 },
  releases: { level: "ok", says: shown("note", "0.4.0 prod ok") }, alerts: { level: "warn", says: shown("note", "1 firing of 9 watches") },
  gate: { stage: "beta", met: 9, total: 29, fail: 4, human: 2 }, next_says: "beta: 9 of 29 met, 4 failing", errors: [],
  need_count: 1000,
  need_groups: [needs("verify", 600, "epics landed with no live proof"), needs("ask", 250, "asks waiting on you"), needs("red", 150, "red watches on this project")],
  next_rows: rows(29, (i) => ({ result: pick(["FAIL", "HUMAN", "PASS", "PASS", "PASS"], i), requirement: TEXT[i % TEXT.length], stage: "beta" })),
  systems_says: "16 systems, 30 open epics",
  systems: SYSTEMS.map((id, i) => ({ id, percent: 5 + i * 6, features: 2 + i % 3, features_done: i % 2, standing: 1, open_rows: 40 + i * 7, criteria_met: i % 5, criteria_total: 5, wave: { title: shown("title", TEXT[i % TEXT.length]), percent: 30 + i, more: i % 4 } })),
  shipped_says: "3 versions", shipped: ["0.4.0 (Nov 10)", "0.3.2 (Oct 28)", "0.3.1 (Oct 14)"],
  timeline: { says: "40 events in 14 days", notes: [], lines: rows(40, (i) => ({ line: shown("note", `11-${String(12 - (i % 12)).padStart(2, "0")} ${TEXT[i % TEXT.length]}`), url: "", level: pick(["ok", "ok", "warn"], i) })), older: 160 },
  release_tab: bigReleases,
};

// The Project page's lists (hub_core::project_lists): each answers its rows and a table summary under its own view prefix.
const SYS_COLS = ["system", "done", "features", "standard", "open", "criteria", "wave"];
const VER_COLS = ["version", "status", "line", "rows", "cut"], APP_COLS = ["app", "status", "deployed", "released", "line", "flags"];
const VER_STATES = ["all", "released", "cut", "unreleased", "legacy"];
const listOf = (items, columns, states, facets) => ({ rows: items, table: table(items.length, columns, states, facets) });
const projectLists = {
  systems: listOf(bigPage.systems, SYS_COLS),
  versions: listOf(bigReleases.versions, VER_COLS, VER_STATES, { line: ["on the line"] }),
  "legacy-versions": listOf(bigReleases.legacy_versions, VER_COLS, VER_STATES, { line: ["before the line"] }),
  apps: listOf(bigReleases.apps, APP_COLS, ["all", "attention"], { status: ["ok"] }),
  "legacy-apps": listOf(bigReleases.legacy_apps, APP_COLS, ["all", "attention"], { status: ["ok"] }),
};

// Board: hub_core::tasks.
const board = {
  table: table(8, TASK_COLS, ["mine", "open", "next", "planned", "scheduled", "stuck", "started", "human", "epics", "tree", "done", "off"], { project: PROJECTS.slice(0, 3), owner: ["agent", "human"], priority: ["high", "normal"] }),
  rows: rows(8, (i) => ({ sheet: `~/.notes/lab/projects/current/${pick(PROJECTS, i)}/tasks.md`, raw: `- [ ] ${TEXT[i]}`, label: pick(["Now", "Next", "Later"], i), when: pick(["queued, ETA 14:10", "", "running 40m"], i), id: `ar-${1100 + i}`, priority: pick(["high", "normal", "low"], i), project: pick(PROJECTS, i), lane: pick(["agent", "human"], i), owner: pick(["agent", "human"], i), state: pick(["todo", "doing"], i), state_word: pick(["open", "doing"], i), version: "0.2", game: "", size: pick(["s", "m"], i), tier: "", since: iso(ago(2000 + i * 300)), text: TEXT[i], title: shown("name", TEXT[i]), summary: shown("sub", ""), epic: i % 2 ? "" : "ui to standard", tags: ["requested"], worker: i % 3 ? "" : `agent-${i}`, ask: "" })),
  projects: PROJECTS.slice(0, 5).map((project) => ({ profile: "personal", project, inbox: 2 })),
  focus: [{ profile: "personal", open: 12 }],
};

// Tasks: /api/tasks, hub_core::tasks::all as one list, each row with its pipeline stage and that stage's actions.
const FLOW_STATES = ["inbox", "backlog", "queued", "running", "review", "done"];
const STAGE_ACTIONS = { backlog: ["start", "promote", "demote", "prio", "drop"], queued: ["dispatch-start", "item-return", "item-cancel"], running: ["interrupt", "park", "stop", "item-cancel"], review: ["item-requeue", "hold-repo", "item-cancel"], done: ["item-reopen"], inbox: [] };
const tasks = {
  today: "2026-11-21", errors: [],
  // The live counts of 2026-12-21, so the tiles are as wide as real ones (render.mjs's strip check).
  table: table(8, TASK_COLS, [["every task", 652], ["open", 287], ["next", 15], ["planned", 100], ["scheduled", 29], ["human", 61], ["stuck", 0], ["started", 82], ["epics", 267], ["tree", 575], ["done", 344]], { project: PROJECTS.slice(0, 3), owner: ["agent", "human"], priority: ["high", "normal"], stage: FLOW_STATES, source: ["board", "queue", "inbox"] }),
  rows: rows(8, (i) => ({ key: `ar-${1100 + i}`, sheet: "", raw: `- [ ] ${TEXT[i]}`, label: "Now", when: pick(["queued, ETA 14:10", "", "running 40m"], i), id: `ar-${1100 + i}`, priority: pick(["high", "normal", "low"], i), project: pick(PROJECTS, i), lane: pick(["agent", "human"], i), owner: pick(["agent", "human"], i), depth: 0, state: "todo", version: "", size: pick(["s", "m"], i), tier: "", since: iso(ago(2000 + i * 300)), text: TEXT[i], title: shown("name", TEXT[i]), summary: shown("sub", ""), epic: i % 2 ? "" : "ui to standard", tags: [], type: pick(["fix", "feat"], i), area: "ui", stage: pick(FLOW_STATES, i), source: pick(["board", "queue", "inbox"], i), worker: i % 3 ? "" : `agent-${i}`, item: i % 2 ? "" : `task-${i}`, pr: "", account: "", started: "", why: "", verdict: "", blocked: [], actions: STAGE_ACTIONS[pick(FLOW_STATES, i)] })),
};

// Projects > Sprints: /api/sprints, hub_core::tasks::SprintRow per open or queued window (`table`),
// then each project's last score (hub_core::project_sprints::LastScore, `last_table`).
const SPRINT_COLS = ["project", "version", "started", "cut", "left", "done", "finish", "build"];
const sprints = {
  rows: PROJECTS.slice(0, 6).map((project, i) => ({ profile: "personal", project, version: `v0.${i + 1}.0`, queued: i % 3 === 2, started: "11-19 14:25", cut: "11-20 15:59", left: shown("chip", i % 3 === 2 ? "queued" : "6h"), done: shown("chip", `${i}/5`), finish: shown("chip", "~15:40"), late: false, build: "none" })),
  table: { ...table(6, SPRINT_COLS, ["all", "open", "queued", "late"], { project: PROJECTS.slice(0, 5), build: ["none", "held"] }), links: PROJECTS.slice(0, 6).map((project, i) => ({ version: `#projects/personal%2F${project}/sprint/v0.${i + 1}.0` })) },
  heads: Object.fromEntries(SPRINT_COLS.map((k) => [k, k.toUpperCase()])),
  past_heads: { version: "VERSION", opened: "OPENED", cut: "CUT", committed: "COMMITTED", delivered: "DELIVERED", carried: "CARRIED", dropped: "DROPPED", interrupted: "INTERRUPTED", timing: "TIMING" },
  last_heads: { project: "PROJECT", version: "VERSION", line: "SCORE" },
  group_head: "AREA",
  last: PROJECTS.slice(0, 4).map((project, i) => ({ profile: "personal", project, version: `v0.${i}.0`, line: shown("note", "delivered 4 of 5") })),
  last_table: { ...table(4, ["project", "version", "line"]), links: PROJECTS.slice(0, 4).map((project, i) => ({ project: `#projects/personal%2F${project}`, version: `#projects/personal%2F${project}/sprint/v0.${i}.0` })) },
};

// Sessions: hub_core::session_table, live-sized: 342 rows on 2026-11-12, of which the server sends
// the first page, and a lane a session under the table.
const BUCKET = ["WORKING", "STALLED", "NEEDS", "WORKING", "LANDED", "DONE"];
const SESSION_ROWS = 342;
const sessions = {
  table: table(SESSION_ROWS, ["bucket", "activity", "project", "task", "by", "pr", "phases", "idle", "ctx", "acct", "harness", "model", "close", "item", "source", "session", "machine"], ["all", "running", "needs you", "stalled", "ended today"], { project: PROJECTS.slice(0, 3), harness: ["claude", "codex"] }),
  rows: rows(SESSION_ROWS, (i) => ({ key: `s-${i}`, target: `agent-${i}`, session_id: `${String(i).padStart(8, "0")}-aaaa-bbbb-cccc-000000000000`, bucket: pick(BUCKET, i), activity: shown("note", pick(["editing", "gate", "review"], i)), project: pick(PROJECTS, i), task: shown("name", qTitle(i)), by: pick(["dispatch", "hand", "resume"], i), pr: i > 2 ? String(1590 + i) : "", pr_state: i > 2 ? "open" : "", ci: i > 2 ? pick(["PASS", "FAIL", "PENDING"], i) : "", agent: { host: "cachyos-x86_64-main" }, phases_done: i % 6, phases_total: 5, idle_min: 2 + i * 6, ended: null, context_tokens: i % 4 ? 40000 + i * 900 : null, context_window: i % 4 ? 200000 : null, context_pct: i % 4 ? Math.round((40000 + i * 900) / 2000) : null, cost_usd: 1.5 + i * 2.25, account: pick(["main", "bnb", "alt"], i), harness: pick(["claude", "codex"], i), model: pick(["opus", "sol"], i), source: pick(["queue", "hand"], i) })),
  spend_usd: 41.5, buckets: ["NEEDS", "STALLED", "WORKING", "LANDED", "DONE"], errors: [],
};
Object.assign(sessions, paged(sessions, "sessions/sessions"));
// Sessions > Lanes: hub_core::agent_lanes as /api/lanes serves it, 12 lanes (9 live on 2026-12-21).
const LANE_COLS = ["harness", "model", "items", "landed", "redo", "per_pr"];
const LANE = [["codex", "sol", "4", "75%", "1", "-"], ["claude", "opus", "10", "75%", "2", "$5.00"], ["opencode", "glm", "-", "-", "-", "-"]];
const agentLanes = {
  table: { ...table(12, LANE_COLS, ["all", "work"], { harness: ["claude", "codex"] }), links: rows(12, (i) => ({ model: `#sessions/sessions?q=harness%3A%3D${pick(LANE, i)[0]}%20model%3A%3D${pick(LANE, i)[1]}&s=all` })) },
  rows: rows(12, (i) => ({ cells: Object.fromEntries(LANE_COLS.map((c, k) => [c, pick(LANE, i)[k]])) })),
  errors: [], work_days: 7,
};
const capacity = { parts: [{ text: { role: "note", text: "14 hand, 18 dispatched (0/40 run units), 7 other" }, warn: false, quiet: true, action: null, confirm: { role: "note", text: "" } }, { text: { role: "note", text: "dispatch on, next 20:30, held: load 41.2 (1-min load 41.2, 15-min 38.9, 39.5 cores busy; the pace reads the lower while the 15-min load is within it) on 14 cores is over the 0.7 pace" }, warn: false, quiet: false, action: null, confirm: { role: "note", text: "" } }, { text: { role: "note", text: "shepherd timer stopped" }, warn: true, quiet: false, action: "runners-reload", confirm: { role: "note", text: "Reload the runners?" } }], unlinked: 0, errors: [] };
// GET /api/action: hub-core action_table rows as a page reads them, the ones the bars draw.
const row = (name, label, on, o = {}) => ({ name, label, describe: `${label.toLowerCase()} it`, danger: false, confirm: "once", on, params: [], ...o });
const TARGET = [{ name: "target", kind: "word", required: true }];
// GET /api/action: the P4 runner, queue and shepherd rows.
const runnerRows = [
  row("runner-run", "Run now", "runner", { params: TARGET }), row("runner-stop", "Stop", "runner", { danger: true, confirm: "twice", params: TARGET }),
  row("runner-restart", "Restart", "runner", { params: TARGET }), row("runners-reload", "Reload", "runners"),
  row("dispatch-reap", "Reap", "dispatch", { danger: true, confirm: "twice" }), row("dispatch-restore", "Restore", "dispatch", { params: [{ name: "server", kind: "word", required: false }] }),
  row("dispatch-start", "Start now", "item", { params: TARGET }),
  row("shepherd-skip", "Skip", "due", { params: [{ name: "line", kind: "text", required: true }, { name: "why", kind: "text", required: true }] }),
  row("shepherd-say", "Nudge", "session", { params: [{ name: "target", kind: "target", required: true }, { name: "text", kind: "text", required: true }] }),
];
// GET /api/action: the rows Triage, the Flow rail, Focus, Releases and Live settings ask on.
const askRows = [
  row("outbox-edit", "Edit", "intake", { params: [{ name: "target", kind: "line", required: true }, { name: "to", kind: "line", required: true }] }),
  row("outbox-drop", "Drop", "intake", { params: [{ name: "target", kind: "line", required: true }, { name: "why", kind: "line", required: false }] }),
  row("outbox-restore", "Restore", "intake", { params: [{ name: "target", kind: "line", required: true }] }),
  row("intake-apply", "Apply", "intake", { params: [{ name: "only", kind: "line", required: true }] }),
  row("hold-release", "Release", "hold", { params: TARGET }), row("batch-take", "Take all picks", "briefing"), row("renew", "Renew lease", "fleet"),
];
const watch = { state: { sessions: rows(39, (i) => ({ target: `lab/agent-${i}:1`, bucket: pick(BUCKET, i), age_min: 30 + i * 20 })), vocab: { buckets: sessions.buckets }, generated_at: iso(NOW) }, transitions: [],
  // hub_core::boards::lanes: one lane per live session over the last day, as served.
  lanes: { t0: (NOW - 86400) * 1000, until: NOW * 1000, lanes: [] } };
watch.lanes.lanes = watch.state.sessions.map((s) => ({ target: s.target.split("/").pop(), gone: false, segs: [{ a: Math.max(watch.lanes.t0, (NOW - s.age_min * 60) * 1000), b: NOW * 1000, key: s.bucket, title: `${s.bucket} now` }] }));
// Reports' Rundowns: as many as agent-web keeps (shepherd.rs RUNDOWNS), each a long sum-up like the
// live ones, of which the server sends the first page, so the inner tab's height is measured at a live count.
const rundownBody = (i) => `## Your requests\n\n${rows(24, (k) => `- ${SLUGS[(i + k) % SLUGS.length]}-${k}, queued, no open PR, no ETA, waits on: ${TEXT[k % TEXT.length]}`).join("\n")}\n`;
const shepherd = {
  target: "", status: "", pass: null, pass_error: null, ledger: { due: [], lease_at: null, lease_holder: "" },
  rundowns: rows(60, (i) => ({ file: `2026-11-${String(12 - Math.floor(i / 6)).padStart(2, "0")}T${String(2359 - i).padStart(4, "0")}Z.md`, title: shown("name", TEXT[i % TEXT.length].slice(0, 60)), stamp: `2026-11-${String(12 - Math.floor(i / 6)).padStart(2, "0")} 12:${String(i % 60).padStart(2, "0")} UTC`, body: rundownBody(i) })),
};
{ const p = paged({ rows: shepherd.rundowns, table: { shown: shepherd.rundowns.length, pager: null } }, "rundowns"); Object.assign(shepherd, { rundowns: p.rows, rundowns_table: p.table }); }

// Infra: Prometheus instant vectors, and the jobs board from hub_core::jobs.
const runner = (i) => ({ labels: { name: `runner-${i}`, host: pick(["asus-laptop", "mac-mini", "workstation"], i), site: "home", state: "busy", pool: pick(["unity", "default"], i), repo: "game-core-playground", pr: `${1700 + i}`, job_name: "Tests (EditMode)", title: TEXT[i], workflow: "ci", branch: `feat/${SLUGS[i]}` }, value: 600 + i * 120 });
const infra = {
  ok: true, at: NOW, grafana: GRAFANA, down: [],
  instant: { cc: [{ labels: { __name__: "cc:overall_status" }, value: 0 }, { labels: { __name__: "cc:asks_open" }, value: 2 },
    ...["workstation", "asus-laptop"].flatMap((host, i) => [["cc:host_cores", 24], ["cc:host_cpu_busy_ratio", 0.7 - i / 2], ["cc:host_mem_used_ratio", 0.5], ["cc:host_load1", 12], ["cc:host_temp_c", 71]].map(([__name__, value]) => ({ labels: { __name__, host }, value })))], red: [], runners: rows(4, runner), waiting: [], gates: [], hourly: [], local_hourly: [], failed: [], local_failed: [], recent: [], recent_dur: [], cores: [] },
};
const jobs = {
  table: table(7, ["state", "source", "name", "runs", "started", "took", "result", "host", "detail"], ["all", "running", "queued", "done", "failed"], { source: ["forgejo", "github", "local"], result: ["ok", "failed"] }),
  jobs: rows(7, (i) => ({ state: pick(["running", "done", "failed"], i), source: pick(["forgejo", "github", "local"], i), name: `Tests (EditMode) ${SLUGS[i]}`, started: ago(10 + i * 11), finished: i % 3 ? ago(i * 3) : null, secs: 240 + i * 90, result: pick(["", "ok", "failed"], i), ok: i % 3 === 1, host: pick(["workstation", "asus-laptop", "mac-mini"], i), runs: 1, next: null, url: "https://github.com/Kblack0610-lab/.dotfiles/actions/runs/1", log: null, detail: shown("note", TEXT[i]) })),
  window_secs: 86400, at: NOW, ci: { level: "ok", says: "CI green" }, errors: [],
};
// Runners: hub_core::ci's glance and counts; the CI runners section itself is in infra.page.
infra.ci = { glance: { busy: 73, queued: 145, up: 19, expected: 19, pending_line: null, units: null,
    head: shown("note", "73 jobs running, 15 runs (145 jobs) waiting (oldest 1h19m), drains in ~17m at 37 jobs/h (light last), CPU used 91/144 cores (63%), 19/19 runners up, 2053 done 1h (98% passed), 31185 done 24h, 98% passed") }, hosts: 3, slots: 6, busy: 4, queued: 1, oldest: ago(25), red: [], day: { runs: 40, pass: 0.9, failed_main: 1, failed_branch: 3, cancelled: 2, cancelled_share: 0.05, local: 5, local_pass: 0.8, read: true }, local: { says: { role: "note", text: "Local Unity: 3 failed in 24h" }, n: 3, level: "bad", href: "#infra/jobs?q=source%3Aunity%20result%3Afail%20result%3Atimeout%20result%3Aerror", link: null } };
// Log: Day as /api/log answers it (the page hub_core::day describes), and the actions table from hub_core::actions.
const dayHead = (name, o = {}) => ({ name: shown("name", name), count: null, tone: "plain", says: null, fold: null, ...o });
const dayTile = (label, value, hue, sub) => ({ label: shown("name", label), value: shown("chip", value), hue, sub: sub ? [{ text: shown("note", sub), tone: "dim" }] : [] });
const dayChart = (id, go, name, unit, bars) => ({ kind: "chart", id, go, seek: null, name: shown("name", name), height: go ? 140 : 110, sel: go ? "2026-11-05" : null, every: go ? 5 : 3, unit, bars, legend: [{ name: shown("name", "agent-web"), hue: "c1" }, { name: shown("name", "hub"), hue: "c2" }] });
const dayBar = (key, label, a, b) => ({ key, bar_label: label, tip: shown("note", `${key}: ${a + b}`), none: false, segs: [{ v: a, hue: "c1" }, { v: b, hue: "c2" }] });
const log = {
  date: "2026-11-05", prev: "2026-11-04", next: null, latest: "2026-11-05",
  page: [
    { id: "day", head: dayHead("Day", { says: shown("note", "Thu 2026-11-05  live, gathered 12:00") }), parts: [
      { kind: "tiles", tiles: [dayTile("MERGED", "6", "c1", "4 repo(s)"), dayTile("OPEN", "3", "b-working"), dayTile("WAITING", "0", "b-done", "0 nightly, 0 asks"), dayTile("SESSIONS", "42", "c3", "with token use that day")] },
      { kind: "line", runs: [{ text: shown("note", "212 merged this week, 52% first try"), tone: "dim" }] },
    ] },
    { id: "sessions", head: dayHead("Sessions with a time record", { count: "3" }), parts: [{ kind: "table", pre: "b", id: "lb", hint: "", cols: [], rows: [] }] },
    { id: "hours", head: null, parts: [dayChart("log-hours", "", "Merged by hour", "count", Array.from({ length: 24 }, (_, h) => dayBar(`h${h}`, String(h).padStart(2, "0"), h % 5, h % 3)))] },
    { id: "history", head: dayHead("History"), parts: [dayChart("log-merged", "wday", "Merged per day", "count", rows(5, (i) => dayBar(`2026-11-0${i + 1}`, `0${i + 1}`, 9, 7)))] },
  ],
};
// Flow's intake trace: hub_core::intake_trace, one row a line with its steps as chips under the
// words: the longest trail a line takes (inbox to merge) down to a refusal's two steps.
const INTAKE_SHOWN = pageRows("intake");
const INTAKE_TRAIL = [
  ["inbox", "captured from outbox"], ["triage", "routed to demo"], ["triage", "filed in demo"], ["gate", "admitted", "ok"], ["row", "row de-1 opened"],
  ["item", "queued as de-1"], ["dispatch", "started in lab:demo-1"], ["session", "session 4eba05fd"], ["item", "de-1: running -> review (ok)"], ["pr", "merged Kblack0610-lab/.dotfiles#1612 at 01234567", "ok"],
];
const INTAKE_STATES = ["landed", "running", "refused", "left", "filed", "queued", "dropped", "review"];
const INTAKE_TOTAL = 118;
const logIntake = {
  table: table(INTAKE_TOTAL, ["when", "state", "reached", "project", "line"], ["all", "refused", "left", "dropped", "filed", "queued", "running", "review", "done", "landed"], { project: PROJECTS.slice(0, 5) }),
  rows: rows(INTAKE_SHOWN, (i) => {
    const state = pick(INTAKE_STATES, i);
    const refused = state === "refused";
    const steps = refused ? [{ phase: "gate", word: shown("note", "turned away by the daily cap"), tone: "bad", n: 2, at: ago(30 + i * 40), last: ago(20 + i * 40), why: shown("note", "demo has taken its 10 new agent rows for today"), by: "fleet-bench", link: null }]
      : INTAKE_TRAIL.slice(0, state === "landed" ? 10 : 3 + (i % 6)).map(([phase, word, tone], k) => ({ phase, word: shown("note", word), tone: tone || null, n: 1, at: ago(30 + i * 40 - k), last: ago(30 + i * 40 - k), why: null, by: "inbox-triage", link: k > 3 ? "#queue?q=de-1" : null }));
    return { id: `de-${i}`, line: shown("note", TEXT[i % TEXT.length]), project: pick(PROJECTS, i), state, reached: steps[steps.length - 1].phase, when: ago(30 + i * 40), stopped: refused ? shown("note", "turned away by the daily cap: demo has taken its 10 new agent rows for today") : null, steps };
  }),
  errors: [],
};
logIntake.table.pager = { page: 1, pages: Math.ceil(INTAKE_TOTAL / INTAKE_SHOWN), per: INTAKE_SHOWN };

// Sessions' Runners: hub_core::fleet::page::runners_page, live-sized: 42 runners on 2026-11-12, a
// FOR up to 152 characters and a DOING NOW up to 390, so a row that wraps shows here as it does live.
// hub_core::view's parts as they serialize (`frun` and `fline`: the file's `run` is defined below).
const frun = (text, tone = "plain", href) => ({ text: shown("note", text), tone, ...(href ? { href } : {}) });
const fline = (text, tone = "plain") => ({ kind: "line", runs: [frun(text, tone)] });
const fcols = (spec) => spec.map(([key, name, o]) => ({ key, name, ...o }));
const fhead = (name, count, tone = "plain", says) => ({ name: shown("title", name), ...(count != null ? { count: String(count) } : {}), tone, ...(says ? { says: shown("note", says) } : {}) });
const ftiles = (list) => ({ kind: "tiles", tiles: list.map(([label, value, hue, sub = []]) => ({ label: shown("note", label.toUpperCase()), value: shown("note", String(value)), hue, sub: sub.map((s) => frun(s, "dim")) })) });
const ffold = (key, name, parts) => ({ kind: "fold", fold: { key }, name: shown("note", name), parts });
const RUNNERS = 42;
const RUNNER_COLS = [["kind", "kind"], ["who", "who", { lead: true }], ["state", "state", { pill: true }], ["cost", "cost 24h", { num: true }], ["since", "since", { num: true }],
  ["for", "for"], ["doing", "doing now", { flex: true }], ["under", "under it"]];
const fleet = { page: [{ id: "runners", parts: [
  { kind: "ctl", ctl: "runners-reload", target: "" },
  ffold("kinds", "What each kind means", ["lead runs or watches the sessions", "deliver ships rows", "observe reports", "maintain keeps the machine"].map((t) => fline(t, "dim"))),
  { kind: "table", pre: "r", id: "runners", hint: "search, or kind:lead state:failed -who:shepherd", head: fhead("Runners", RUNNERS, "plain", "$48.20 in 24h"),
    view: table(RUNNERS, RUNNER_COLS.map(([k]) => k), ["all", "lead", "deliver", "observe", "learn", "maintain", "held", "failed", "working", "stalled"], { kind: ["deliver", "observe"], state: ["working", "held"] }),
    cols: fcols(RUNNER_COLS),
    rows: rows(RUNNERS, (i) => {
      const who = `${pick(SLUGS, i)}-${i}`, state = pick(["working", "held", "idle", "failed"], i);
      return { key: who, cells: [{ v: pick(["lead", "deliver", "observe", "maintain"], i), tone: "dim" }, { v: who, href: `#sessions/runners/${who}` },
        { v: state, tone: { held: "warn", failed: "bad" }[state] || "plain" }, i % 2 ? { v: `$${(1.2 * i).toFixed(2)}`, href: "#costs" } : { v: "-" }, { v: `${20 + i * 15}m` },
        { v: pick(TEXT, i + 1) }, { v: i % 3 ? pick(TEXT, i) : `FAILED ${pick(TEXT, i)} why: ${pick(TEXT, i + 2)} (1 failed 24h)` }, { v: i % 5 ? "" : "4 sessions", tone: "dim" }] };
    }),
    empty: shown("note", "No runner without a timer in ~/.config/agentctl/agents; scheduled ones are on Schedules.") },
] }] };

// Projects' Ladder: hub_core::stages::page's two pages, each staged project against its next stage
// under the gate, filer and kinds tiles, then stages.md's Requirements.
const STAGES = ["idea", "dev", "alpha", "beta", "prod"];
const stile = (label, value, tone, sub, href) => ({ label: shown("name", label), value: shown("name", value), hue: "c-other", ...(tone ? { tone } : {}), sub: [frun(sub, "dim")], ...(href ? { href } : {}) });
const LAD_COLS = [["project", "project"], ["type", "type"], ["stage", "stage"], ["next", "next"], ["met", "met", { num: true }], ["failing", "failing", { num: true }], ["filed", "filed", { num: true }]];
const stages = { failing: 4, page: [{ id: "stages", parts: [
  { kind: "tiles", tiles: [stile("GATE", "warn", "warn", "report only until 2026-11-19 (in 6 days), then a failing row blocks a stage move"),
    stile("FILER", "no data", "", "last 04:30 today: 6 filed, 1 met, 0 epics", "#schedules?q=name:=project-index"), stile("KINDS", "no data", "", "on fix feat chore docs; off legal store")] },
  { kind: "line", runs: [frun("Read from", "dim"), frun("stages.md")] },
  { kind: "table", pre: "l", id: "p-lad", hint: "search, or stage:dev type:game", head: fhead("Projects by stage", 5, "bad"),
    view: table(5, LAD_COLS.map(([k]) => k), ["all", "failing", "met", "not read"], { type: ["game", "app", "infra"], stage: STAGES.slice(1) }), cols: fcols(LAD_COLS),
    rows: rows(5, (i) => {
      const name = pick(PROJECTS, i), profile = pick(["personal", "bnb"], i), fail = i < 3 ? 3 - i : 0;
      return { key: `${profile}/${name}`, cells: [{ v: name, href: `#projects/${profile}%2F${name}%2Fstage`, tip: `${profile}/${name}` }, { v: pick(["game", "app", "infra"], i) }, { v: STAGES[1 + (i % 4)] },
        { v: STAGES[Math.min(4, 2 + (i % 4))] }, { v: i === 4 ? "-" : `${4 + i}/9` },
        i === 4 ? { v: "not read", tone: "bad", tip: "project-stage-check: no stage beta-2 in stages.md" } : { v: String(fail), tone: fail ? "bad" : "plain", more: [frun("2 todo", "dim")] },
        { v: `${3 - (i % 3)}/${i}` }] };
    }),
    empty: shown("note", "No project is at dev or later.") },
] }] };
const REQ_COLS = [["stage", "stage"], ["applies", "applies"], ["requirement", "requirement", { flex: 20, clamp: true }], ["check", "check"], ["by", "by"]];
const stageReqs = { page: [{ id: "requirements", parts: [
  { kind: "table", pre: "r", id: "p-req", hint: "search, or stage:prod check:human applies:game", head: fhead("Requirements", 6),
    view: table(6, REQ_COLS.map(([k]) => k), ["all", "test", "human", "not yet"], { stage: STAGES, applies: ["base", "game", "store"], check: ["test", "human", "not yet"] }), cols: fcols(REQ_COLS),
    rows: rows(6, (i) => ({ cells: [{ v: STAGES[i % 5] }, { v: i % 3 ? "game store" : "base" }, { v: TEXT[i] },
      { v: pick(["test", "human", "not yet"], i), tone: pick(["plain", "warn", "dim"], i), tip: pick(["`test -f README.md`", "human", "not yet: a store check"], i) }, { v: i % 2 ? "fix-ci" : "-" }] })),
    empty: shown("note", "stages.md has no Requirements rows.") },
] }] };

// Coverage: hub_core::departments::page, every typed project's department cells, worst first.
const DEPTS = ["product", "engineering", "ops", "design", "analytics", "marketing", "legal", "support", "money"];
// Each cell word with its tone (hub_core::departments::Cell::tone as a view::Tone).
const CELLS = [["red", "bad"], ["amber", "warn"], ["off", "dim"], ["ok", "ok"]];
const COV_COLS = [["project", "project"], ["type", "type"], ["stage", "stage", { named: true }], ...DEPTS.map((d) => [d, d, { pill: true, ...(d === "legal" || d === "money" ? { named: true } : {}) }])];
const coverage = { page: [{ id: "coverage", parts: [
  { kind: "table", pre: "c", id: "p-cv", hint: "search, or type:game stage:beta", head: fhead("Coverage", 4, "bad", "2 red cells | 14 off cells"),
    view: { ...table(4, COV_COLS.map(([k]) => k), ["all", "red", "amber", "off", "ok"], { type: ["game", "app"] }), legend: shown("note", "red: a required department has a gap; amber: a gap before it is due; off: no source yet") },
    cols: fcols(COV_COLS),
    rows: rows(4, (i) => {
      const name = PROJECTS[i + 1], at = `#projects/bnb%2F${name}`;
      return { key: `bnb/${name}`, cells: [{ v: name, href: at }, { v: pick(["game", "app"], i) }, { v: pick(["dev", "alpha", "beta"], i) },
        ...DEPTS.map((d, j) => { const [v, tone] = pick(CELLS, i + j); return { v, tone, ...(v === "off" ? {} : { href: `${at}%2Fdepartments%2F${d}` }) }; })] };
    }),
    empty: shown("note", "No typed project: project-map.json gives none a type.") },
] }] };

// One runner's page, hub_core::fleet::page::runner_page at the counts its reader sends (runs,
// activity and calls at 20, an extras block's rows at 10, every conf line), sized from live
// inbox-triage and shepherd on 2026-11-15, which read 4,955 and 3,310 px at 1400x900 before the
// page capped them. Each list is its first page of RUNNER_ROWS rows, the cap agent-web sends,
// read from its source, under a summary counting all.
const RUNNER_ROWS = Number(readFileSync(new URL("../../../.local/src/agent-web/src/fleet.rs", import.meta.url), "utf8").match(/pub const RUNNER_ROWS: usize = (\d+);/)[1]);
const ACTIVITY = ["moved 0 from the outbox, filed 0, left 0, refused 0, answered 0, asked you 0, batch 40", "2 due, none urgent, last pass 30m ago: no new pass"];
// A lane's instructions at the live length (`judge-eval prompts ask-judge`, 360 lines on 2026-11-23); the page folds them.
const instructions = (name) => `=== ${name} ===\nmodel: claude-opus-5-5\n\n--- PROMPT policy.md ---\n` + rows(120, (i) => `## Rule ${i}\n\n${TEXT[i % TEXT.length]}\n`).join("\n");
// A list as page.rs `list` sends it: its first page of RUNNER_ROWS rows of `n`, under its keys.
const runnerList = (pre, n, spec, states, cell, o = {}) => {
  const t = table(n, spec.map(([k]) => k), states), pages = Math.ceil(n / RUNNER_ROWS);
  return { kind: "table", pre, id: `runner-${pre}`, hint: "search", cols: fcols(spec), rows: rows(Math.min(n, RUNNER_ROWS), cell),
    view: pages < 2 ? t : { ...t, pager: { page: 1, pages, per: RUNNER_ROWS } }, ...o };
};
const kv = (list) => ({ kind: "table", pre: "", id: "", hint: "", cols: fcols([["key", "key", { lead: true }], ["value", "value", { flex: true }]]), rows: list.map(([k, v]) => ({ cells: [{ v: k }, { v, tone: "dim" }] })) });
const CALL_COLS = [["when", "when", { num: true }], ["took", "took", { num: true }], ["model", "model"], ["cost", "$", { num: true }], ["tokens", "tokens", { num: true }], ["ok", "ok", { pill: true }], ["trace", "trace"]];
const CELL_COLS = [["type", "type"], ["level", "level"], ["verdicts", "verdicts", { num: true }], ["scored", "scored", { num: true }], ["precision", "precision [95%]", { num: true, named: true }],
  ["pending", "pending", { num: true }], ["live", "live", { named: true }], ["audited", "audited", { num: true }], ["raised", "raised", { num: true }]];
const RULE_COLS = [["rule", "rule"], ["calls", "calls", { num: true }], ["scored", "scored", { num: true }], ["precision", "precision", { num: true }], ["false_defer", "false defer", { num: true }], ["live", "live", { named: true }]];
const extrasSection = {
  ingest: () => ({ id: "intake", head: fhead("Intake"), parts: [
    ftiles([["moved", 40, "c1", ["in 7d"]], ["filed", 12, "c1", ["in 7d"]], ["planned", 9, "c1", ["in 7d"]], ["refused", 30, "c1", ["in 7d"]]]),
    ffold("steps", "Intake steps in 7 days (10)", [runnerList("us", 10, [["when", "when", { num: true }], ["action", "action"], ["project", "from -> to"], ["line", "line", { flex: true }], ["why", "why"], ["by", "by"]],
      ["all", "filed", "dup", "planned", "left", "asked", "refused"],
      (i) => ({ cells: [{ v: "10:20" }, { v: pick(["refused", "planned"], i), tone: i % 2 ? "plain" : "warn", ...(i % 2 ? { more: [frun(`ucp-${2277 + i}`, "dim")] } : {}) }, { v: "unity-core-playground", tone: "dim" },
        { v: TEXT[i % TEXT.length] }, { v: i % 2 ? "12 plan lines" : `no open task matches '- [ ] ${TEXT[i % TEXT.length]}'`, tone: "dim" }, { v: "inbox-plan", tone: "dim" }] }))]),
    { kind: "line", runs: [frun("all on Log", "plain", "#log/actions?q=source:ingest&hours=168")] },
  ] }),
  dispatch: () => ({ id: "dispatch", head: fhead("Dispatch judge"), parts: [
    ftiles([["dispatch", 12, "b-done", ["80 in 7d"]], ["failed", 9, "b-needs", ["40 in 7d"]], ["skip", 9, "c-other", ["51 in 7d"]], ["started", 12, "c1", ["sessions, 24h"]], ["reaped", 10, "c3", ["sessions, 24h"]], ["filled", 0, "c2", ["queue items, 24h"]]]),
    { kind: "table", pre: "", id: "", hint: "", cols: fcols([["when", "when", { num: true }], ["project", "project"], ["owner", "owner"], ["row", "row"], ["verdict", "verdict", { pill: true }], ["tier", "tier", { num: true }], ["defined", "defined"], ["reason", "reason", { flex: true }]]),
      rows: rows(RUNNER_ROWS, (i) => ({ cells: [{ v: "10:20" }, { v: pick(PROJECTS, i) }, { v: "-" }, { v: `ar-${1990 - i}` }, { v: pick(["dispatch", "skip", "failed"], i), tone: pick(["ok", "dim", "bad"], i) }, { v: String(1 + (i % 3)) }, { v: i % 2 ? "no" : "yes" }, { v: TEXT[i % TEXT.length], tone: "dim" }] })),
      more: shown("note", `+${10 - RUNNER_ROWS} older`) },
  ] }),
  judge: () => ({ id: "judge", head: fhead("Answer judge"), parts: [
    fline("prompt 3fa1c2d", "dim"),
    ftiles([["agree", 40, "b-done", ["88.9% precision"]], ["disagree", 5, "b-needs", ["kappa 0.7"]], ["deferred", 3, "c-other", ["judge said: ask you"]], ["pending", 20, "b-stalled", ["judged, unanswered"]], ["unscored", 2, "c3", ["free text, no option named"]]]),
    ffold("cells", "By type and level (self, repo, fleet), under the current prompt", [runnerList("uj", 8, CELL_COLS, ["all", "live", "off"],
      (i) => ({ cells: [{ v: pick(["credential_or_account", "agent_policy", "scope", "(no type)"], i) }, { v: pick(["self", "repo", "fleet"], i) }, { v: String(4 + i) }, { v: String(i) }, { v: i ? "66.7% [20.8-93.9]" : "-" }, { v: "1" }, { v: i % 2 ? "no" : "yes", tone: i % 2 ? "dim" : "ok" }, { v: String(i) }, { v: i % 3 ? "25%" : "-" }] }))]),
    fline("7d: 40% answered, 43.8% would answer, 88.9% right", "dim"),
    runnerList("v", 200, [["when", "when", { num: true }], ["project", "project"], ["type", "type"], ["said", "said"], ["question", "question", { flex: 20, clamp: true }], ["why", "why", { flex: 20, clamp: true }], ["you", "you", { named: true }]],
      ["all", "answered", "would answer", "passed", "wrong"],
      (i) => ({ cells: [{ v: "10:20" }, { v: pick(PROJECTS, i) }, { v: pick(["credential_or_account", "agent_policy", "scope"], i) }, { v: pick(["answered", "passed"], i), more: [frun("a", "dim")] }, { v: `${TEXT[i % TEXT.length]}?` },
        { v: `knowledge: "${TEXT[(i + 1) % TEXT.length]}" ${TEXT[(i + 2) % TEXT.length]}`, tone: "dim" }, { v: pick(["kept", "pending"], i) }] }), { id: "runner-v" }),
  ] }),
};
function runnerPage(name, { running, runs, older, calls, conf, rules = 0, extras, instructed = false }) {
  const total = runs + older;
  const page = [
    { id: "runner", head: fhead(name, null, "plain", "agent"), parts: [
      { kind: "keys", keys: "[ ] runner  Esc all runners" },
      { kind: "line", runs: [{ text: shown("note", TEXT[7]), tone: "plain" }] },
      { kind: "ctl", ctl: "runner-verbs", target: name },
      ftiles([["state", running ? "running" : "idle", running ? "b-working" : "c1", running ? ["since 06:40"] : []], ["next", "-", "c1", ["no timer, no retry"]], ["runs_14d", total, "c1", ["0 failed"]], ["calls_24h", calls, "c1", ["0 errors, $4.86"]]]),
      { kind: "line", runs: [frun("status:", "dim"), frun(ACTIVITY[0])] },
    ] },
    { id: "runs", head: fhead("Runs", total, "plain", "14 days of runs.jsonl"), parts: [
      { kind: "keys", keys: "Enter log" },
      ...(runs ? [{ kind: "line", runs: [frun("runs/failed by day:", "dim"), ...rows(14, (i) => frun(`11-${String(2 + i).padStart(2, "0")} ${3 + i}/0`, "plain"))] },
        runnerList("ur", runs, [["started", "started", { num: true }], ["took", "took", { num: true }], ["result", "result", { pill: true }], ["detail", "detail", { flex: true }]], ["all", "running", "waiting", "done", "failed"],
          (i) => ({ key: `agentctl|${name}|${ago(480 + i * 600)}`, cells: [{ v: "06:40" }, { v: "2m51s" }, running && !i ? { v: "running", tone: "plain" } : { v: pick(["NOOP", "WORKED"], i), tone: "ok" }, { v: `inv ${(0x35a8b1da + i).toString(16)}`, tone: "dim" }] }),
          older ? { more: shown("note", `+${older} older`) } : {})]
        : [fline("no run in 14 days", "dim")]),
    ] },
    { id: "status", head: fhead("Status and activity", null, "plain", "its status file, then activity.log"), parts: [
      kv([["detail", ACTIVITY[0]], ["item", "unity-core-playground"], ["next", ""], ["project", ""], ["state", "working"], ["updated", "10:58"]]),
      runnerList("ua", 20, [["when", "when", { num: true }], ["outcome", "outcome", { pill: true }], ["text", "text", { flex: true }]], ["all", "passed", "failed", "blocked"],
        (i) => ({ cells: [{ v: "10:58" }, { v: pick(["NOOP", "WORKED"], i), tone: "ok" }, { v: pick(ACTIVITY, i), tone: "dim" }] })),
    ] },
    { id: "calls", head: fhead("Calls", null, "plain", "calls.jsonl"), parts: [
      { kind: "table", pre: "", id: "", hint: "", cols: fcols([["span", "", { lead: true }], ["calls", "calls", { num: true }], ["errors", "errors", { num: true }], ["tokens", "tokens", { num: true }], ["cost", "$", { num: true }], ["p50", "p50", { num: true }]]),
        rows: [["24h", calls, "634.6k", calls ? "$4.86" : "-"], ["7d", calls * 5, "3.0M", calls ? "$24.30" : "-"]].map(([s, n, t, c]) => ({ cells: [{ v: s }, { v: String(n) }, { v: "0" }, { v: t }, { v: c }, { v: "9.0s" }] })) },
      ...(calls ? [runnerList("uc", calls, CALL_COLS, ["all", "ok", "error"], (i) => ({ cells: [{ v: "10:30" }, { v: "12.6s" }, { v: "claude-opus-5-5", tone: "dim" }, { v: "$0.73" }, { v: "89.9k" }, { v: "ok", tone: "ok" }, { v: "Langfuse", href: `https://langfuse.example/sessions/${i}` }] }))] : []),
    ] },
    { id: "registry", head: fhead("Registry"), parts: [
      { kind: "line", runs: [frun("distill", "head"), frun("write no, task no, bash no, mcp none", "dim")] },
      { kind: "line", runs: [frun("role:", "dim"), frun("reads and returns data", "dim")] },
      fline("model claude-opus-5-5  prompt -  effect acts", "dim"),
      fline(`trigger always on | 24h: ${calls} calls, 0 errors, $4.86, 634.6k tokens, p95 12.6s`),
      ...(rules ? [ffold("rules", "Per rule, under its current prompt", [runnerList("ue", rules, RULE_COLS, ["all", "live", "off"],
        (i) => ({ cells: [{ v: pick(["proceed_or_hold", "credential_or_account", "scope", "agent_policy"], i) }, { v: String(6 + i) }, { v: String(i) }, { v: i ? `${80 + i}%` : "-" }, { v: "-" }, { v: i % 2 ? "no" : "yes", tone: i % 2 ? "dim" : "ok" }] }))])] : []),
    ] },
    ...(extras ? [extrasSection[extras]()] : []),
    { id: "conf", head: fhead("Conf", null, "plain", `~/.config/agentctl/agents/${name}.conf`), parts: [
      ffold("conf", `${conf} settings`, [kv(rows(conf, (i) => [`KEY_${i}`, i % 5 ? `value-${pick(SLUGS, i)}` : TEXT[i % TEXT.length]]))]),
      ...(instructed ? [ffold("instructions", "Instructions", [fline(`judge-eval prompts ${name}: its prompt files, schema and the gates it is held to`, "dim"), { kind: "pre", text: instructions(name) }])] : []),
    ] },
  ];
  // The runs the page shows, beside it for their logs (fleet.rs `runner_json`).
  const shownRuns = rows(Math.min(runs, RUNNER_ROWS), (i) => ({ source: "agentctl", job: name, state: running && !i ? "running" : "done", ok: running && !i ? null : true, result: running && !i ? "running" : pick(["NOOP", "WORKED"], i),
    started: ago(480 + i * 600), finished: running && !i ? null : ago(470 + i * 600), secs: 171, detail: shown("note", `inv ${(0x35a8b1da + i).toString(16)}`), log: { kind: "runner", name, out: [0, 100], err: [0, 0] }, runs: 1 }));
  return { name, page, runs: shownRuns, titles: shownRuns.map((j) => `${j.result} 06:40`) };
}
// The runner pages render.mjs measures, each `#sessions/runners/<name>`.
export const RUNNER_PAGES = {
  "inbox-triage": runnerPage("inbox-triage", { running: true, runs: 20, older: 12, calls: 20, conf: 20, extras: "ingest" }),
  shepherd: runnerPage("shepherd", { runs: 20, older: 1118, calls: 0, conf: 22 }),
  "dispatch-judge": runnerPage("dispatch-judge", { runs: 0, older: 0, calls: 20, conf: 19, rules: 12, extras: "dispatch", instructed: true }),
  "ask-judge": runnerPage("ask-judge", { runs: 0, older: 0, calls: 20, conf: 23, rules: 6, extras: "judge", instructed: true }),
};

// GET /api/action: hub_core::action_table's Sentinel and pager rows, as Def serializes them.
const WATCH_PARAM = { name: "target", kind: "word", required: true };
const sentinelRows = [
  { name: "recheck", label: "Recheck", describe: TEXT[0], danger: false, confirm: "no", on: "watch", params: [{ ...WATCH_PARAM, required: false }] },
  { name: "resolve", label: "Resolve", describe: TEXT[1], danger: false, confirm: "once", on: "watch", params: [WATCH_PARAM, { name: "pr", kind: "pr", required: true }] },
  { name: "watch-pause", label: "Pause", describe: TEXT[1], danger: false, confirm: "once", on: "watch", params: [WATCH_PARAM] },
  { name: "watch-resume", label: "Resume", describe: TEXT[2], danger: false, confirm: "no", on: "watch", params: [WATCH_PARAM] },
  { name: "sentinel-run", label: "Run a pass", describe: TEXT[2], danger: false, confirm: "once", on: "sentinel", params: [] },
  { name: "flush", label: "Resend now", describe: TEXT[3], danger: false, confirm: "no", on: "pager", params: [] },
];

// One table as hub_core::table::page leaves it: the rows of `page`, and the pager when there is more than one,
// paged at its hub_core::layout PAGE_ROWS entry (pageRows).
function paged(part, section, page = 1) {
  const per = pageRows(section), pages = Math.ceil(part.rows.length / per);
  if (pages < 2) return part;
  return { table: { ...part.table, pager: { page, pages, per } }, rows: part.rows.slice((page - 1) * per, page * per) };
}

// Costs: the page hub_core::costs::page describes (hub_core::view), as agent-web's costs.rs answers it;
// costs.test.mjs pins how page.js draws each part.
const run = (text, tone = "plain", href) => ({ text: shown("note", text), tone, ...(href ? { href } : {}) });
// A figure tile as hub_core::view::Tile::figure serializes it: a tone only when judged.
const fig = (label, value, tone, sub, href) => ({ label: shown("name", label), value: shown("name", value), hue: "b-working", ...(tone ? { tone } : {}), sub: sub ? [run(sub, "dim")] : [], ...(href ? { href } : {}) });
const vcols = (keys, nums = []) => keys.map((key) => ({ key, name: key.replace(/_/g, " "), ...(nums.includes(key) ? { num: true } : {}) }));
const vrow = (vs, o = {}) => ({ cells: vs.map((v) => (typeof v === "string" ? { v } : v)), ...o });
const vswitch = (label, key, picks, on) => ({ kind: "switch", label, key, hotkey: "", opts: picks.map((p) => ({ pick: p, name: shown("name", p), on: p === on })) });
// Providers: the section hub_core::infra::page::providers_section describes, beside its level, as
// agent-web's providers_doc serves it, one minor incident.
const PROV_INC = "DigitalOcean: Managed Kubernetes Worker Node Connectivity (minor)";
const pcols = ["provider", "state", "incident"].map((key, i) => ({ key, name: key, num: false, cap: 0, drop: i === 2 ? 1 : 0, ...(i === 2 ? { flex: 12 } : {}) }));
const prows = ["DigitalOcean", "GitHub", "Claude", "Cloudflare", "AWS"].map((name, i) => {
  const tone = i ? "plain" : "warn", href = `https://status.${name.toLowerCase()}.com`;
  return { cells: [{ v: name, tone, href }, { v: i ? "ok" : "incident", tone }, { v: i ? "-" : "Managed Kubernetes Worker Node Connectivity (minor)", tone, ...(i ? {} : { href: "https://stspg.io/x" }) }] };
});
infra.providers = { level: "warn", page: [{ id: "providers", head: { name: shown("title", "Providers"), count: "1", tone: "warn" }, parts: [
  { kind: "line", runs: [{ text: shown("note", PROV_INC), tone: "warn" }] },
  { kind: "table", pre: "v", id: "infra-v", hint: "search, or state:incident", view: table(5, ["provider", "state", "incident"], ["all", "incident", "unreachable"]), cols: pcols, rows: prows, empty: shown("note", "No provider matches.") },
] }] };
// Infra's Machines inner tab: the page hub_core::infra::page describes, as agent-web's infra.rs serves it
// under page (infra.test.mjs pins how page.js draws it).
const MACH_PAGE_COLS = ["machine", "state", "booked", "cpu", "6h", "load", "mem", "temp", "disk", "running", "next", "up"];
const QUEUED_PAGE_COLS = ["job", "pool", "ref", "n", "wait", "needs", "can", "starts"];
const CI_MACH_COLS = ["machine", "state", "units", "taken", "real", "mem", "jobs", "running"];
const RUN_PAGE_COLS = ["host", "slot", "state", "pool", "ran", "usual", "job", "ref"];
const POOL_PAGE_COLS = ["pool", "state", "running", "waiting", "oldest", "done_1h", "done_5h", "done", "usual", "pass", "machines"];
// Space's keys are hub_core::workload::HostSpace's COLUMNS; a class slot no class fills (c3 on) is not drawn.
const SPACE_KEYS = ["machine", "state", "cores", "free", "runaway", "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "other", "mem", "disk"];
const SPACE_DRAWN = ["machine", "state", "cores", "free", "runaway", "c1", "c2", "other", "mem", "disk"];
const named = (cols, keys) => cols.map((c) => (keys.includes(c.key) ? { ...c, named: true } : c));
// A table with no view's phone roles (hub_core::view::Col::role), a glance fact worded by its header.
const TAKEN_COLS = [["kind", "taken by"], ["pods", "pods"], ["each", "each"], ["units", "units"], ["share", "share"]];
const ptile = (label, value, hue) => ({ label: shown("name", label), value: shown("figure", value), hue, sub: [] });
infra.page = [
  { id: "machines", parts: [
    { kind: "tiles", tiles: [ptile("machines up", "2 of 2", "ok"), ptile("CI jobs", "73 running", "plain")] },
    { kind: "table", pre: "sp", id: "infra-sp", hint: "search, or state:runaway", head: { name: shown("title", "Space"), count: "2", tone: "plain" },
      view: table(2, SPACE_KEYS, ["all", "runaway", "no split"]), cols: named(vcols(SPACE_DRAWN, ["cores", "free", "c1", "c2", "other", "mem", "disk"]), ["free"]),
      rows: [["workstation", { v: "runaway", tone: "warn" }, "24", "6.5", { v: "hub tmux 4.5c", tone: "warn" }, "9.0", "4.2", "0.3", "40/64G", "120/500G"], ["asus-laptop", "ok", "16", "13.5", "-", "1.2", "0.8", "0.5", "8.8/16G", "200/500G"]].map((r) => vrow([{ v: r[0], href: `#infra/machines/${r[0]}` }, ...r.slice(1)])) },
    { kind: "table", pre: "m", id: "infra-m", hint: "search machines", head: { name: shown("title", "Machines"), count: "2", tone: "plain" },
      view: table(2, MACH_PAGE_COLS, ["all", "busy", "down"]), cols: vcols(MACH_PAGE_COLS, ["load", "temp"]),
      rows: ["workstation", "asus-laptop"].map((h, i) => vrow([{ v: h, href: `#infra/machines/${h}` }, { v: "up", tone: "ok" }, `${2 - i} of 4`, { v: `${70 - i * 50}%`, meter: { frac: 0.7 - i / 2 } }, "55%", "12", "50%", "71C", "40 of 500G", i ? "-" : "[unity] game-core-playground", "-", "3d"])) },
  ] },
  { id: "pools", parts: [
    { kind: "table", pre: "p", id: "infra-p", hint: "search job kinds", head: { name: shown("title", "Job kinds"), count: "2", tone: "plain" },
      view: table(2, POOL_PAGE_COLS), cols: named(vcols(POOL_PAGE_COLS, ["running", "waiting", "done_1h", "done_5h", "done"]), ["waiting"]),
      rows: [["unity", { v: "waiting", tone: "warn" }, "3", "3", "2h28m", "2", "9", "72", "21m", "24%", "workstation 2"], ["default", "running", "1", "0", "-", "4", "11", "40", "2m", "80%", "asus-laptop 1"]].map((r) => vrow([{ v: r[0], href: `#infra/pools/${r[0]}` }, ...r.slice(1)])) },
  ] },
  { id: "ci", head: { name: shown("title", "CI runners"), tone: "warn", says: infra.ci.glance.head }, parts: [
    { kind: "tiles", tiles: [fig("failed 24h", "4", "warn", "", "#infra/runs?bs=red"), fig("CI pool", "48", "", "units, 1 per CI core"), fig("taken", "28.0", "", "58%"), fig("free", "20.0", "", "42%"), fig("real use", "21.6", "", "45%")] },
    { kind: "table", pre: "", id: "infra-pool", hint: "",
      cols: named(TAKEN_COLS.map(([key, name], i) => ({ key, name, ...(i ? { num: true } : {}) })), ["pods", "units", "share"]),
      rows: [["arc-unity-test", "3", "6.25", "18.8", 0.39], ["arc-repo-dotfiles", "4", "1.00", "4.0", 0.08], ["free", "", "", "20.0", 0]].map(([k, p, e, u, f]) => vrow(f
        ? [k, p, e, u, { v: `${Math.round(f * 100)}%`, meter: { frac: f, hue: "c1" } }]
        : [k, p, e, u, "42%"].map((v) => ({ v, tone: "dim" })))) },
    { kind: "table", pre: "", id: "infra-cm", head: { name: shown("title", "CI machines"), count: "2", tone: "plain" },
      cols: vcols(CI_MACH_COLS, ["units", "taken", "real", "mem", "jobs"]).map((c) => (c.key === "taken" ? { ...c, named: true } : c)), rows: [["workstation", "up", "32", "24 75%", "70%", "40G", "3", "[unity] game-core-playground x3"], ["asus-laptop", "up", "16", "4 25%", "20%", "8G", "1", "[light] platform"]].map((r) => vrow([{ v: r[0], href: `#infra/machines/${r[0]}` }, { v: r[1], tone: "ok" }, ...r.slice(2)])) },
    { kind: "fold", fold: { key: "ci-pods", hotkey: "e" }, name: shown("note", "4 jobs running, one per pod"), parts: [
      { kind: "table", pre: "r", id: "infra-r", hint: "search, or host:razer-laptop pool:unity", head: { name: shown("title", "Runners"), count: "4", tone: "plain" },
        view: table(4, RUN_PAGE_COLS), cols: vcols(RUN_PAGE_COLS, ["ran", "usual"]),
        rows: rows(4, (i) => vrow([{ v: pick(["workstation", "asus-laptop"], i), href: `#infra/machines/${pick(["workstation", "asus-laptop"], i)}` }, String(i + 1), "busy", { v: pick(["unity", "light"], i), tone: "dim" }, i ? `${i * 4}m` : { v: "1h56m!", tone: "warn" }, { v: "21m", tone: "dim" }, `Tests (EditMode) ${SLUGS[i]}`, { v: `${pick(REPOS, i)}#${410 + i}`, tone: "dim" }])) },
    ] },
  ] },
  { id: "waiting", parts: [
    { kind: "table", pre: "w", id: "infra-w", hint: "search, or pool:unity can:razer-laptop", head: { name: shown("title", "Waiting for a runner"), count: "0", tone: "plain" },
      view: table(0, QUEUED_PAGE_COLS, ["all", "stuck", "free"]), cols: vcols(QUEUED_PAGE_COLS, ["n", "wait"]), rows: [], empty: shown("note", "Nothing waiting.") },
  ] },
];

// Log's sessions with a time record: the section hub_core::log_bench describes, served apart from
// the day's record.
const BENCH_KEYS = ["name", "phase", "prs", "working", "waiting", "stalled", "reds", "ctx", "session"];
const BENCH_TABLE = table(3, BENCH_KEYS, ["all", "merged", "stalled", "red"], { phase: ["2/4"] });
for (const c of BENCH_TABLE.columns) c.role = c.key === "name" ? "lead" : ["phase", "prs", "working"].includes(c.key) ? "glance" : "";
const logBench = {
  table: BENCH_TABLE,
  page: [{ id: "sessions", head: dayHead("Sessions with a time record", { count: "3" }), parts: [{
    kind: "table", pre: "b", id: "lb", hint: "search, or phase:2/4 state:stalled", view: BENCH_TABLE, empty: shown("note", "No sessions."),
    cols: vcols(BENCH_KEYS, BENCH_KEYS.slice(1, -1)).map((c) => (c.key === "name" ? { ...c, name: "what", flex: 16 } : c)),
    rows: rows(3, (i) => vrow([{ v: TEXT[i].slice(0, 48), tip: shown("note", SLUGS[i]) }, "2/4", "2", "1.5h", "0.2h", "0h", "1", "310k", { v: `unity-core-playground-agent-${i}`, tone: "dim", tip: shown("note", `lab/unity-core-playground-agent-${i}:1`) }])),
  }] }],
};

// Alerts: the page hub_core::alerts::page describes, as agent-web's alerts.rs answers it; alerts.test.mjs
// pins how alerts.js wires it. Firing's rows are a view of Alert, an Alertmanager rule in three places
// one row with its count; each watch's name and quarantine cells carry its controls (`ctl`).
// A state tile (hub_core::view::Tile::state): a system, its state word, why under it, its page.
const vstate = (name, word, tone, why, href) => ({ label: shown("title", name), value: shown("title", word), hue: "c-other", tone, sub: why ? [run(why, "dim")] : [], ...(href ? { href } : {}) });
const vctl = (ctl, target = "", more = {}) => ({ ctl, target, ...more });
const vhead = (name, count, tone = "plain", says) => ({ name: shown("title", name), count: String(count), tone, ...(says ? { says: shown("note", says) } : {}), fold: { key: name.toLowerCase() } });
const ALERT_COLS = ["sev", "what", "project", "system", "source", "since", "owner", "state"];
const alertRows = [...rows(6, (i) => {
  const source = pick(["sentinel", "red_now", "infra"], i), what = SLUGS[i], owner = i % 2 ? "-" : `${SLUGS[i]} fixing`;
  return vrow([{ v: pick(["high", "normal", "low"], i), tone: i % 3 ? "dim" : "bad" }, what, { v: pick(PROJECTS, i), tone: "dim" }, { v: "-", tone: "dim" }, { v: source, tone: "dim" }, `${20 + i * 45}m`,
    i % 2 ? owner : { v: owner, href: `#queue/${SLUGS[i]}` }, { v: pick(["fixing", "no owner", "error"], i), tone: i % 3 ? "bad" : "warn" }], { go: { key: "sel", pick: `${source}\x1f${what}\x1f${TEXT[i + 1]}`, how: "flip" } });
}), vrow([{ v: "normal", tone: "dim" }, "HomelabCriticalVulnerability (3 alerts)", { v: "-", tone: "dim" }, { v: "-", tone: "dim" }, { v: "alertmanager", tone: "dim" }, "1h30m", "-", { v: "firing", tone: "bad" }],
  { go: { key: "sel", pick: "alertmanager\x1fHomelabCriticalVulnerability\x1f", how: "flip" } })];
const WATCH_COLS = ["name", "state", "severity", "project", "system", "since", "lastrun", "place", "quarantine"];
const watchRows = rows(4, (i) => {
  const name = SLUGS[i], state = pick(["TRIP", "ERROR", "OK", "new"], i), flags = { hold: { paused: i === 3, held: i === 0, can: i === 1 } };
  const hold = vctl("watch-hold", name, flags);
  return vrow([{ v: name, ctl: vctl("watch", name) }, { v: i === 3 ? `paused (was ${state})` : i === 0 ? `${state}/Q` : state, tone: i === 2 ? "ok" : i === 1 ? "bad" : "warn" }, { v: "high", tone: "dim" }, { v: pick(PROJECTS, i), tone: "dim" },
    { v: "-", tone: "dim" }, "10:20", "10:58", { v: TEXT[i], tone: "dim" },
    i === 0 ? { v: "until Tue 1 Dec 14:30 by human", tone: "warn", more: [run("waits on the upstream fix", "dim")], ctl: hold } : { v: "", ctl: hold }]);
});
const alerts = {
  at: NOW, tone: "bad", errors: [], quarantine_hours: [4, 24, 72, 168],
  counts: { firing: 7, tripped: 4, errors: 2, no_owner: 2, fixes_open: 1, fixes_settled: 0, history: 3, history_older: 0, watches: 4, watches_tripped: 1, watches_error: 1, watches_new: 1, watches_paused: 1, watches_quarantined: 1, alertmanager: 1, alertmanager_alerts: 3 },
  strip: { firing: 7, fixes: 1, watches: 3 },
  page: [
    { id: "health", head: vhead("Health", 2, "bad"), parts: [
      { kind: "tiles", tiles: [
        vstate("ntfy", "warn", "warn", "2 pages waiting, oldest 3m"),
        vstate("agents", "warn", "warn", "86 open, 11 stalled", "#sessions"),
        vstate("ci", "red", "bad", "stuck runs: .dotfiles, 22d, no jobs (2 runs); playground, 3h", "#ci"),
        vstate("machines", "warn", "warn", "", "#infra"), vstate("prod", "warn", "warn", ""),
        vstate("others ok", "7", "ok", "k3s, projects, llm, spend, queue, home, other"),
      ] },
      { kind: "line", runs: [run("Read 10:58", "dim")] },
    ] },
    { id: "firing", head: vhead("Firing", 7, "bad", "4 trip, 2 error, 2 no owner, 1 alertmanager (3 alerts)"), parts: [
      { kind: "table", pre: "", id: "al", hint: "search, or project:dotfiles system:fleet source:sentinel state:no owner",
        view: table(7, ALERT_COLS, ["all", "trip", "error", "no owner"], { sev: ["high", "normal", "low"], source: ["sentinel", "red_now", "infra"], state: ["fixing", "no owner", "error"] }),
        cols: vcols(ALERT_COLS, ["since"]), rows: alertRows, empty: shown("note", "No firing row matches.") },
      { kind: "keys", keys: "/ searches" },
    ] },
    { id: "fixes", head: vhead("Fixes", 1, "plain", "1 open"), parts: [
      { kind: "table", pre: "f", id: "al-f", hint: "search, or outcome:fixing project:dotfiles", view: table(1, ["outcome", "row", "red", "project", "queued"], ["open", "settled", "all"], { outcome: ["fixing"], project: PROJECTS.slice(0, 1) }),
        cols: vcols(["outcome", "row", "red", "project", "queued"], ["queued"]), rows: [vrow([{ v: "Fixing", tone: "warn" }, "-", { v: TEXT[0], more: [run(`item ${SLUGS[0]}`, "plain", `#queue/${SLUGS[0]}`)] }, { v: PROJECTS[0], tone: "dim" }, "30m"])], empty: shown("note", "No fix is open.") },
    ] },
    { id: "watches", head: vhead("Watches", 4, "warn", "3 of 4 need a look, 1 paused, 1 quarantined"), parts: [
      { kind: "ctl", ...vctl("sentinel") },
      { kind: "table", pre: "w", id: "al-w", hint: "search, or project:dotfiles system:fleet severity:high",
        view: table(4, WATCH_COLS, ["all", "trip", "error", "new", "ok", "quarantined", "paused"], { severity: ["high"], project: PROJECTS.slice(0, 2) }), cols: vcols(WATCH_COLS, ["since", "lastrun"]), rows: watchRows, empty: shown("note", "No watch matches.") },
    ] },
    { id: "history", head: vhead("History", 3, "plain", "pages in 7 days"), parts: [
      { kind: "line", runs: [run("2 pages waiting for ntfy", "warn")] },
      { kind: "ctl", ...vctl("flush", "", { count: 2 }) },
      { kind: "table", pre: "p", id: "al-p", hint: "search, or priority:high", view: table(2, ["at", "priority", "title"], ["all", "page", "clear"], { priority: ["high", "default"] }),
        cols: vcols(["at", "priority", "title"], ["at"]), rows: rows(2, (i) => vrow([iso(ago(5 + i)), { v: pick(["high", "default"], i), tone: "dim" }, `Sentinel: ${TEXT[i]}`])), empty: shown("note", "No page matches.") },
      { kind: "table", pre: "h", id: "al-h", hint: "search, or verb:tripped", view: table(3, ["when", "actor", "verb", "prio", "source", "text"], ["all", "loud", "failed"], { actor: ["sentinel"], verb: ["tripped"] }),
        cols: vcols(["when", "verb", "text"], ["when"]), rows: rows(3, (i) => vrow([`${10 - i}:30`, { v: "tripped", tone: "dim" }, `Sentinel: ${TEXT[i]}`])), empty: shown("note", "No alert paged this week.") },
    ] },
  ],
};
// Schedules: the page hub_core::schedules::page describes, as agent-web's schedules.rs answers it;
// schedules.test.mjs pins how page.js and schedules.js draw it.
const SCHED_COLS = ["kind", "name", "state", "schedule", "next", "last", "took", "passed", "failed", "streak", "triage"];
const SCHED_TABLE = table(7, ["kind", "name", "state", "schedule", "next", "last", "took", "passed", "failed", "streak", "triage", "result", "repo"], ["all", "failing", "stale", "never", "off", "ok", "no-purpose"], { kind: ["runner", "timer"], state: ["failing", "ok"], repo: ["dotfiles", "homelab-config"], result: ["ok", "failed"] });
const schedules = {
  at: NOW, table: SCHED_TABLE,
  page: [
    { id: "table", parts: [
      { kind: "tiles", tiles: [fig("scheduled", "7"), fig("failing", "2", "bad"), fig("stale", "2", "warn"), fig("never ran", "0"), fig("off", "1"), fig("no purpose", "0")] },
      { kind: "line", runs: [run("CI read 4m ago", "dim")] },
      { kind: "table", pre: "", id: "sched", hint: "search, or kind:ci state:failing -name:dream", view: SCHED_TABLE, cols: vcols(SCHED_COLS, ["next", "last", "took", "passed", "failed"]), empty: shown("note", "Nothing is scheduled."),
        rows: Array.from({ length: 7 }, (_, i) => vrow([pick(["runner", "timer"], i), `fleet-${SLUGS[i]}`, { v: pick(["ok", "failing", "stale", "off"], i), tone: pick(["plain", "bad", "warn", "dim"], i) }, pick(["every 5m", "daily 04:00", "hourly"], i), "-", "12-29", `${30 + i * 200}s`, "12-29", i % 2 ? "12-28" : "-", i % 3 ? `red ${1 + i}` : `green ${1 + i}`, { v: i % 3 === 1 ? TEXT[i] : "", tone: "dim" }], { go: { key: "open", pick: `${pick(["runner", "timer"], i)}|fleet-${SLUGS[i]}`, how: "flip" } })) },
    ] },
  ],
};
// Log's Work table: the section hub_core::worklog::page describes, as agent-web's worklog.rs
// answers it: the first page of WORK_SHOWN rows (hub_core::layout::page_rows("work")) of a
// live-sized table, and its pager; work.test.mjs pins how page.js and work.js draw it.
const WORK_SHOWN = pageRows("work");
const WORK_TOTAL = 3235;
const WORK_COLS = ["type", "title", "project", "pr", "status", "plan", "cost", "finished"]; // hub_core::tasks::WORK
const WORK_TABLE = { ...table(WORK_TOTAL, WORK_COLS, [], { project: PROJECTS.slice(0, 5), type: ["fix", "feat", "chore"] }), pager: { page: 1, pages: Math.ceil(WORK_TOTAL / WORK_SHOWN), per: WORK_SHOWN } };
const WORK_STATE = { failed: "bad", cancelled: "dim", done: "ok" };
const WORK_NAMES = { type: "kind", title: "what", status: "state", finished: "when" };
const logWork = {
  table: WORK_TABLE,
  page: [{ id: "work", parts: [{ kind: "table", pre: "", id: "work", hint: "search, or project:notes status:failed type:fix", view: WORK_TABLE, empty: shown("note", "No work matches."),
    cols: vcols(WORK_COLS, ["cost", "finished"]).map((c) => ({ ...c, name: WORK_NAMES[c.key] || c.name, ...(c.key === "title" ? { flex: 20 } : {}) })),
    rows: Array.from({ length: WORK_SHOWN }, (_, i) => { const st = pick(["failed", "cancelled", "done", "done", "done"], i); return vrow([{ v: pick(["fix", "feat", "chore"], i), tone: "dim" }, TEXT[i % TEXT.length], pick(PROJECTS, i), { v: `.dotfiles#${1580 + i}`, href: "https://github.com/Kblack0610-lab/.dotfiles/pull/1" }, { v: st, tone: WORK_STATE[st] }, { v: i % 3 ? "" : `${SLUGS[i % SLUGS.length]} P${1 + (i % 9)}`, tone: "dim" }, `$${(1.25 * i).toFixed(2)}`, { v: iso(ago(30 + i * 90)).slice(5, 16).replace("T", " "), tone: "dim" }]); }) }] }],
};
// Log's Actions: the section hub_core::actions::page describes, as agent-web's feed.rs answers it;
// actions.test.mjs pins how page.js and actions.js draw it.
const ACT_KEYS = ["when", "actor", "verb", "prio", "source", "text"];
const ACT_TABLE = table(7, ACT_KEYS, ["all", "loud", "failed"], { actor: ["shepherd", "dispatch", "sentinel"], verb: ["page", "nudge", "start"] });
const actions = {
  table: ACT_TABLE, counts: { actor: { shepherd: 3, dispatch: 2, sentinel: 2 }, verb: { page: 3, nudge: 2, start: 2 } },
  page: [{ id: "actions", parts: [{ kind: "table", pre: "", id: "actions", hint: "search, or actor:shepherd verb:nudge -actor:dispatch", view: ACT_TABLE, cols: vcols(ACT_KEYS, ["when"]), empty: shown("note", "No action matches."),
    rows: Array.from({ length: 7 }, (_, i) => vrow([{ v: `0${i}:1${i}`, tone: "dim" }, pick(["shepherd", "dispatch", "sentinel"], i), { v: pick(["page", "nudge", "start"], i), tone: "head" }, pick(["high", "normal"], i), { v: pick(["fleet-lead", "cron"], i), tone: "dim" }, TEXT[i]])) }] }],
};
// Log's Changes: the section hub_core::changes::feed describes, as agent-web's /api/log/changes
// answers it: the noisy switch, then the last day of watch.log newest first.
const CHG_TO = ["WORKING", "NEEDS", "STALLED", "DONE"];
const logChanges = {
  page: [{ id: "changes", parts: [{ ...vswitch("show", "noisy", ["", "1"], ""), hotkey: "s", opts: [{ pick: "", name: shown("note", "stage changes"), on: true }, { pick: "1", name: shown("note", "sync and tree too"), on: false }] },
    { kind: "table", pre: "", id: "changes", hint: "", empty: shown("note", "No changes in the last day."), cols: [{ key: "when", name: "when", drop: 1 }, { key: "session", name: "session", drop: 2 }, { key: "what", name: "what", flex: 20 }],
      rows: Array.from({ length: 12 }, (_, i) => { const to = pick(CHG_TO, i); return vrow([{ v: `1${i % 10}:0${i % 6}`, tone: "dim" }, { v: `dotfiles-agent-${i}:1`, tip: shown("note", `hub/dotfiles-agent-${i}:1`) }, { v: `${pick(CHG_TO, i + 1)} -> ${to} (busy)`, tone: to === "DONE" ? "ok" : "plain" }]); }) }] }],
};
const COST_CUT = ["model", "harness", "sessions", "tokens", "cost", "share", "landed", "redo", "reverts", "per_pr", "src"];
const COST_TABLE = table(6, COST_CUT, ["all"], { model: ["opus-5-5", "gpt-5-codex"], runner: ["queue"] }, [["tokens", "tokens"], ["cost", "usd"]]);
const BURN_COLS = ["source", "kind", "live", "bar", "used", "gone", "reserve", "room", "burn", "keeps", "at_burn", "if_idle", "runs_out", "resets", "five_hour", "five_hour_resets", "cost_24h"];
const PERIOD_COLS = ["period", "total", "days", "per_day", "per_session", "vs_prev", "est", "landed", "per_pr", "fleet"];
const TOK_COLS = ["tool", "calls", "output", "share", "carried", "time", "avg"];
const BILL_COLS = ["bill", "group", "kind", "cap", "spent", "month", "note"];
const costs = {
  at: NOW, errors: [], amber: ["burn"], table: COST_TABLE,
  page: [
    { id: "totals", parts: [
      { kind: "tiles", tiles: [
        { label: shown("name", "FLEET 24H"), value: shown("chip", "about $859"), hue: "c2", sub: [] },
        { label: shown("name", "SPEND 7d"), value: shown("chip", "$2,204"), hue: "c1", sub: [] },
        { label: shown("name", "SPEND 30d"), value: shown("chip", "$8,120"), hue: "c-other", sub: [] },
        { label: shown("name", "LAZER DIRECT"), value: shown("chip", "$1.25"), hue: "c3", sub: [run("+1 unpriced", "warn")] },
      ] },
      { kind: "line", runs: [run("as of:", "dim"), run("token snapshot 10:50", "dim"), run("trends in Grafana", "plain", GRAFANA)] },
    ] },
    { id: "sessions", head: { name: shown("title", "Spend table"), count: "3", tone: "plain", says: shown("note", "last 24h, +$172 not in a session row") }, parts: [
      vswitch("group", "g", ["who", "project", "harness", "account", "sessions"], "who"),
      { kind: "table", pre: "gr", id: "costs-grp", hint: "", view: table(4, ["name", "sessions", "cost", "share", "per_session", "est"]), cols: vcols(["name", "sessions", "cost", "share", "per_session", "est"], ["sessions", "cost", "share", "per_session", "est"]), rows: [
        vrow(["total", "6", "$1,140", "87%", "$190", "40%"], { kind: "total", go: { key: "gv", pick: "", how: "set" } }),
        ...[["queue items", "3", "$760", "58%", "$253", "50%"], ["shepherd", "2", "$280", "21%", "$140", "0%"], ["dream", "1", "$100", "8%", "$100", "30%"]].map((r) => vrow(r, { go: { key: "gv", pick: r[0], how: "flip" }, opens: false })),
      ] },
    ] },
    { id: "spend", head: { name: shown("title", "Spend"), tone: "plain", says: shown("note", "Nov $1,579/day vs Oct $1,102/day (+43%)"), fold: { key: "spend" } }, parts: [
      { kind: "chart", id: "costs-days", go: "day", seek: "sessions", name: shown("note", "$/day, last 30 days"), height: 160, sel: "", every: 7,
        bars: rows(7, (i) => {
          const key = `2026-11-${String(6 + i).padStart(2, "0")}`, usd = i === 2 ? null : 900 + i * 70;
          return { key, bar_label: key.slice(5), tip: shown("note", usd == null ? `${key}: no figure` : `${key}: $${usd}`), ...(usd == null ? { none: true } : {}), segs: usd == null ? [] : [{ v: usd * 0.8, hue: "c1" }, { v: usd * 0.2, hue: "c4" }] };
        }),
        legend: [{ name: shown("note", "billed"), hue: "c1" }, { name: shown("note", "estimated from tokens"), hue: "c4" }] },
      { kind: "fold", fold: { key: "costs-per" }, name: shown("note", "Year, month and day rows"), parts: [
        { kind: "table", pre: "h", id: "costs-per", hint: "", view: table(2, PERIOD_COLS), cols: vcols(PERIOD_COLS, PERIOD_COLS.slice(1)), rows: [vrow(["2026", "$48,410", "42", "$1,153", "$9.40", "-", "40%", "310", "$156", "$1,020"], { kind: "total" }), vrow(["2026-11", "$14,210", "12", "$1,579", "$9.90", "+43%", "38%", "96", "$148", "$1,240"])] },
      ] },
    ] },
    { id: "table", parts: [
      vswitch("window", "w", ["24h", "7d", "30d"], "7d"),
      vswitch("by", "by", ["session", "model", "harness", "tool", "project", "runner", "kind"], "model"),
      { kind: "table", pre: "", id: "costs-table", hint: "search: harness:codex -model:opus", view: COST_TABLE, cols: vcols(COST_CUT, ["sessions", "tokens", "cost", "share", "landed", "redo", "reverts", "per_pr"]),
        rows: rows(6, (i) => vrow([pick(["opus-5-5", "sonnet-4-5", "gpt-5-codex", "haiku-4-5", "lazer/qwen3-coder-next-long-model-name", "lazer/deepseek-v3-2-exp"], i), pick(["claude", "codex", "opencode"], i), String(120 - i * 15), `${900 - i * 100}M`, `$${(300 - i * 40).toFixed(2)}`, `${30 - i * 4}%`, "0.80", "1", "0", "$4.10", "outcomes"])) },
      { kind: "line", runs: [run("6 of 6 rows, $300", "dim")] },
      { kind: "fold", fold: { key: "costs-notes" }, name: shown("title", "Notes"), parts: [
        { kind: "line", runs: [run("rows: fleet-cost session rows: the live file for 24h, the nightly snapshot days for 7d and 30d", "dim")] },
        { kind: "line", runs: [run("landed, redo, rev and $/PR are fleet-bench models over 14d, per family, queue items only", "dim")] },
      ] },
    ] },
    { id: "burn", head: { name: shown("title", "Burn"), tone: "bad", says: shown("note", "4.5 pts/h vs 1.4 sustainable, 3.3x OVER, 39 live, carries ~11"), fold: { key: "burn" } }, parts: [
      { kind: "line", runs: [run("Drip", "dim"), run("15 started in 1h, 349 in 24h"), run("fleet-assess says HOLD", "warn")] },
      { kind: "table", pre: "a", id: "costs-burn", hint: "", view: table(3, BURN_COLS, ["all", "over"], { kind: ["claude"] }), cols: vcols(BURN_COLS, ["live", "used", "gone", "reserve", "burn", "keeps", "at_burn", "if_idle", "five_hour", "cost_24h"]),
        rows: [["alt", 9, 55, 25], ["bnb", 17, 7, 1], ["main", 13, 33, 12]].map(([n, live, used, gone]) => vrow([n, "claude", String(live), { v: `${used}%`, meter: { frac: used / 100, mark: gone / 100 } }, `${used}%`, `${gone}%`, "7%", "room, 4 points spare", "1.50", "0.45", "68%", "55%", "-", "11-15 09:00", "40%", "14:00", "$41"])) },
    ] },
    { id: "tokens", head: { name: shown("title", "Where the tokens go"), tone: "plain", says: shown("note", "7d 9.1B, tool output 31.0%"), fold: { key: "tokens", hotkey: "u" } }, parts: [
      vswitch("window", "tw", ["day", ""], ""),
      { kind: "line", runs: [run("7d to 11-14, 453 sessions", "dim")] },
      { kind: "table", pre: "t", id: "costs-tok", hint: "", view: table(3, TOK_COLS), cols: vcols(TOK_COLS, ["calls", "output", "share", "carried", "avg"]),
        rows: [["Bash", "41,200", "1.2B", "38.0%", "1.9B", "4h 10m", "360ms"], ["Read", "22,900", "610M", "19.0%", "1.1B", "40m", "105ms"], ["Other (12)", "9,300", "200M", "6.0%", "300M", "1h 2m", "400ms"]].map((r, i) => vrow(r, i === 2 ? { go: { key: "tok", pick: "Other", how: "join" }, opens: false } : {})) },
    ] },
    { id: "budget", head: { name: shown("title", "Budget"), tone: "plain", says: shown("note", "$1,210 so far, $1,690 by month end"), fold: { key: "budget" } }, parts: [
      { kind: "line", runs: [run("month 2026-11, caps $2,000, as of 10:40", "dim")] },
      { kind: "line", runs: [run("By group ", "dim"), run("ai $980 so far, $1,370 by month end; infra $230 so far, $320 by month end")] },
      { kind: "table", pre: "b", id: "costs-bill", hint: "search bills", view: table(2, BILL_COLS), cols: vcols(BILL_COLS, ["cap", "spent", "month"]),
        rows: [vrow(["Anthropic", "ai", "plan", "$1,500", "$900", "$1,260", ""]), vrow(["Hetzner", "infra", "metered", "$300", "$230", "$320", ""])] },
    ] },
  ],
};

// Settings: hub_core::settings_page::Page, what /api/settings answers (agent-web src/settings.rs).
const setItem = (key, label, kind, value, def, source, extra = {}) => ({
  key, label: shown("name", label), kind, value, value_text: String(value), default: def, default_text: String(def), source,
  source_text: shown("sub", source === "override" ? "override since Mon 09:00" : source === "window" ? "window to Tue 22:00" : "default"),
  until: null, by: source === "default" ? "" : "agent-web", since: source === "default" ? "" : "Mon 09:00", min: null, max: null, values: [], range: shown("sub", ""),
  description: shown("note", "How far past the line a session may start."), reader: "claude-acct room", scope: "fleet", level: "ok", note: shown("note", ""), overridden: source !== "default", stale: false,
  schedule: [{ value: String(value), from: "-", until: "-", by: "agent-web", state: "In force", start: null, can_end: source !== "default" }, { value: String(def), from: "-", until: "-", by: "config file", state: "Default", start: null, can_end: false }],
  ...extra,
});
// A project's gate flip and focus pick, as hub_core::flow::{gates, controls} describe them.
const gateCell = (ctl, r, field, on, off) => ({ v: r[field] === on ? on : off, tone: r[field] === on ? "" : "warn", ctl: { ctl, target: `${r.profile}/${r.name}`, flip: { to: r[field] !== on, confirm: false } } });
const focusOpts = (r, hours) => {
  const on = r.prio === "focus";
  const o = (pick, text, set = false) => ({ pick, name: shown("note", text), on: set });
  return [o("normal", "normal", !on), on ? o("keep", `focus until ${r.focus_until}`, true) : o("focus", "focus"), ...hours.map((h) => o(`focus:${h}`, `focus ${h}h`))];
};
const PROJECT_SWITCHES = [
  { profile: "personal", name: "dotfiles", stage: "build", intake: "open", inbox: "on", dispatch: "on", prio: "normal", focus_until: "" },
  { profile: "personal", name: "home-config", stage: "build", intake: "paused", inbox: "off", dispatch: "on", prio: "focus", focus_until: "12-01 14:30" },
];
// Fleet as settings.rs serves it: the keys it keeps (`items`, SettingRow rows: an item plus its
// section) and hub_core::settings_view::fleet's section over them, cut to its own view.
const SETTING_COLS = ["setting", "section", "value", "source", "by", "since", "key"];
const SETTING_STATES = ["all", "changed", "window", "stale", "human", "locked"];
const FLEET_SETTINGS = [
  setItem("pace.PACE_SLACK_PCT", "Pace slack", "int", 9, 5, "override", { min: 0, max: 50, range: shown("sub", "0 to 50"), stale: true, section: shown("title", "Pace") }),
  setItem("pace.RESERVE_PCT", "Pace reserve", "int", 10, 7, "window", { min: 0, max: 50, range: shown("sub", "0 to 50"), section: shown("title", "Pace") }),
  ...rows(SLUGS.length, (i) => setItem(`runner.${pick(SLUGS, i)}.ENABLED`, `${pick(SLUGS, i)} on`, "enum", "yes", "yes", "default", { values: ["yes", "no"], section: shown("title", "Runners") })),
  setItem("hook.release-guard.MODE", "Release guard", "locked", "-", "-", "locked", { section: shown("title", "Hooks"), schedule: [], reason: shown("note", "A pushed tag cannot be taken back."), file: ".claude/hooks/release-guard.py", rule: "hook-release-guard" }),
];
const SOURCE_TONE = { override: "ok", window: "warn" };
const settingRow = (it) => vrow([
  { v: it.label.text, tone: "head", tip: it.description, ...(it.stale ? { more: [run("stale", "warn")] } : {}) },
  { v: it.section.text, tone: "dim" },
  it.kind === "locked" ? { v: "locked", tone: "dim" } : { v: it.value_text, ctl: { ctl: "setting", target: it.key, sole: true } },
  it.kind === "locked" ? { v: "locked", tone: "dim" } : { v: it.source_text.text, tone: SOURCE_TONE[it.source] || "dim" },
  ...[it.by, it.since, it.key].map((v) => ({ v, tone: "dim" })),
], { key: it.key });
const fleetPage = (items) => [{ id: "fleet", parts: [
  { kind: "line", runs: [run("15 settings, 2 off default, 1 windows, next ends Tue 22:00."), run("1 stale older than 14 days: promote or end each.", "warn")] },
  { kind: "table", pre: "f", id: "set-fleet", hint: "search, or section:Runners", head: { name: shown("title", "Keys"), count: `${items.length} of ${items.length}`, tone: "plain" },
    view: table(items.length, SETTING_COLS, SETTING_STATES, { section: [...new Set(items.map((it) => it.section.text))], source: ["default", "override", "window"] }),
    cols: SETTING_COLS.map((key) => ({ key, name: key, ...(key === "setting" ? { flex: 16 } : key === "source" ? { pill: true } : {}) })), rows: items.map(settingRow), empty: shown("note", "No setting is in the registry.") },
  { kind: "keys", keys: "Set or end a value in agent-web's Settings." },
] }];
const settings = {
  error: null,
  tally: { total: 15, overridden: 2, windows: 1, next_end: NOW + 7200, next_end_text: shown("sub", "Tue 22:00"), stale: 1, unreadable: 0, stale_days: 14, window_max_days: 7 },
  items: FLEET_SETTINGS,
  page: fleetPage(FLEET_SETTINGS),
  // Only Flow's sections ride as groups: Fleet's keys are the table above.
  groups: [
    { id: "dispatch", inner: "dispatch", title: shown("title", "Dispatch"), items: [
      setItem("dispatch.ENABLED", "Dispatch running", "bool", "true", "true", "default"),
      setItem("dispatch.MODE", "Mode", "enum", "open", "open", "default", { values: ["open", "clock", "closed"] }),
    ] },
  ],
  // The Projects group as settings.rs serves it: Flow's Gates and Controls sections
  // (hub_core::flow::gates and hub_core::flow::controls), each with its registry control and table.
  projects: {
    error: null,
    intake: { page: [{ id: "intake-gates", head: { name: shown("title", "Gates"), count: "2 boards", tone: "plain" }, parts: [{ kind: "ctl", ctl: "settings-group", target: "intake" }, {
      kind: "table", pre: "gb", id: "flow-gb", hint: "search, or intake:paused", view: table(2, ["project", "intake", "inbox"], ["all", "paused", "inbox off"], { intake: ["open", "paused"], inbox: ["on", "off"] }),
      cols: ["project", "intake", "inbox"].map((key) => ({ key, name: key })),
      rows: PROJECT_SWITCHES.map((r) => ({ cells: [{ v: `${r.profile}/${r.name}` }, gateCell("gate-intake", r, "intake", "open", "paused"), gateCell("gate-inbox", r, "inbox", "on", "off")] })),
    }] }] },
    dispatch: { page: [{ id: "dispatch-controls", head: { name: shown("title", "Controls"), count: "2 projects", tone: "plain" }, parts: [{ kind: "ctl", ctl: "settings-group", target: "dispatch" }, {
      kind: "table", pre: "dp", id: "flow-dp", hint: "search, or dispatch:off", view: table(2, ["project", "stage", "dispatch", "focus"], ["all", "focus"], { stage: ["build"], dispatch: ["on"], focus: ["normal", "focus"] }),
      cols: ["project", "stage", "dispatch", "focus"].map((key) => ({ key, name: key })),
      rows: PROJECT_SWITCHES.map((r) => ({ cells: [{ v: `${r.profile}/${r.name}`, tone: "head" }, { v: r.stage, tone: "dim" }, gateCell("gate-dispatch", r, "dispatch", "on", "off"),
        { v: r.prio === "focus" ? `until ${r.focus_until}` : "-", tone: r.prio === "focus" ? "warn" : "dim", ctl: { ctl: "project-focus", target: `${r.profile}/${r.name}`, opts: focusOpts(r, [2, 8, 24]) } }] })),
    }] }] },
  },
};

// Releases' Flags: the page hub_core::releases::page::flags describes, what /api/settings/apps
// answers; no app is set up here, so its table is empty.
const settingsApps = { page: [{ id: "flags", head: { name: shown("title", "Flags"), count: "0", tone: "plain" }, parts: [
  { kind: "line", runs: [run("Flips commit to", "dim"), run("o/home-config"), run("master", "dim")] },
  { kind: "table", pre: "rf", id: "rel-rf", hint: "search, or app:site", view: table(0, ["app", "name", "value", "gates"]),
    cols: [{ key: "app", name: "app" }, { key: "name", name: "flag" }, { key: "value", name: "value" }, { key: "gates", name: "gates", flex: 12 }], rows: [], empty: shown("note", "No flag in these files.") },
] }] };
// The big project's Releases tab: each app's flag count (hub_core::app_flags::Counts), /api/settings/apps/counts.
const flagCounts = { error: null, apps: rows(10, (i) => ({ app: `agent-runtime-${i}`, flags: i % 3 ? 13 : 0, text: shown("note", i % 3 ? "13 flags" : "no flags") })) };

// Settings' live switches: hub_core::settings_live::Live, what /api/settings/live answers.
const settingsLive = {
  stages: {
    error: null, states: [],
    rows: [
      { stage: "intake", to: "backlog", path: "want -> agent board", hold: "", held: null },
      { stage: "promote", to: "queued", path: "agent board -> up next", hold: "promote", held: null },
      { stage: "dispatch", to: "running", path: "up next -> running", hold: "dispatch", held: { resource: "dispatch", kind: "resource", by: "human", since: "Mon 30 Nov 08:00", until: "Mon 30 Nov 12:00", reason: shown("note", "deploy window for the agent-web release"), can_release: true, level: "ok" } },
      { stage: "land", to: "done", path: "on a PR -> done today", hold: "land", held: null },
    ],
  },
  holds: {
    error: null, hours: [1, 4, 12, 24], on_flow: ["dispatch"],
    // settings.rs draws the rows cut to the view in `page` and names every hold in `held`.
    held: [{ resource: "dispatch", by: "human", until: "Mon 30 Nov 12:00", level: "ok" }, { resource: "mac-desktop", by: "agent-23", until: "-", level: "ok" }],
  },
  mode: { error: null, mode: "quiet", level: "low", by: "hand", part: "day", window: "08:00-22:00", clock_mode: "full", off_clock: true, modes: [{ name: "full", level: "high" }, { name: "quiet", level: "low" }, { name: "night", level: "max" }] },
  // hub_core::settings_view::switches: the mode and the lease, the line to Flow, the holds.
  page: [
    { id: "settings-switches", head: { name: shown("title", "Switches"), tone: "warn" }, parts: [
      { kind: "table", pre: "", id: "set-switches", hint: "", cols: [{ key: "switch", name: "switch", role: "lead" }, { key: "now", name: "in force", flex: 20 }],
        rows: [vrow([{ v: "Machine mode", tone: "head" }, { v: "quiet", tone: "warn", more: [run("low load, set by hand", "dim")], ctl: { ctl: "live-mode", target: "", lead: true } }])] },
      { kind: "line", runs: [run("Set by hand: the clock wants full in the day (08:00-22:00). Auto gives it back.", "warn")] },
      { kind: "ctl", ctl: "live-lease", target: "" },
    ] },
    { id: "settings-stages", head: { name: shown("title", "Stages"), tone: "plain" }, parts: [{ kind: "line", runs: [run("Each stage's switch and hold is on its connector on the", "dim"), run("Flow tab.", "plain", "#flow"), run("Held now: dispatch.")] }] },
    { id: "settings-holds", head: { name: shown("title", "Holds"), count: "2", tone: "plain" }, parts: [
      { kind: "ctl", ctl: "hold-form", target: "" },
      { kind: "table", pre: "h", id: "set-holds", hint: "search, or kind:claim", view: table(2, ["resource", "kind", "by", "since", "until", "why"], ["all", "resource", "claim"], { kind: ["resource", "claim"], by: ["human", "agent-23"] }),
        cols: [...vcols(["resource", "kind", "by", "since", "until"]), { key: "why", name: "why", flex: 16 }], rows: [
          vrow([{ v: "dispatch", tone: "head" }, { v: "resource", tone: "dim" }, { v: "human", tone: "dim" }, "Mon 30 Nov 08:00", "Mon 30 Nov 12:00", { v: "deploy window for the agent-web release", ctl: { ctl: "hold-release", target: "dispatch" } }]),
          vrow([{ v: "mac-desktop", tone: "head" }, { v: "claim", tone: "dim" }, { v: "agent-23", tone: "dim" }, "Mon 30 Nov 09:10", "-", { v: "driving the store console", more: [run("its holder releases it", "dim")] }]),
        ], empty: shown("note", "Nothing is held.") },
      { kind: "keys", keys: "Change these in agent-web's Settings." },
    ] },
  ],
};

// Releases: the Apps page hub_core::releases::page describes (hub_core::view), as agent-web's releases.rs
// answers it; releases.test.mjs pins how releases.js wires it. One row per app, its cells worded in hub-core.
const REL_STATUS = [["ok", "ok"], ["drift", "bad"], ["released", "warn"]];
const relRow = (i) => {
  const project = pick(PROJECTS, i), [status, tone] = pick(REL_STATUS, i);
  return vrow([{ v: project, href: `#projects/${project}` }, { v: pick(["draft", "alpha", "beta", "prod"], i), tone: pick(["ok", "warn"], i), tip: shown("note", "alpha: no alpha target deployed") },
    `v1.${i}.0 prod`, { v: status, tone }, { v: pick(["Operational", "Partial outage: api", "no check"], i), tone: pick(["ok", "bad", "dim"], i) },
    { v: `2 ok, 1 ${status}`, tone: status === "ok" ? "plain" : "warn" }, `v1.${i}.0 3h ago`, "2h ago by agent"], { go: { key: "app", pick: project, how: "set" } });
};
const relCols = [["project", "app"], ["stage", "stage"], ["live", "deployed"], ["status", "status"], ["checks", "checks"], ["channels", "channels"], ["released", "released"], ["last_deploy", "last deploy"]].map(([key, name]) => ({ key, name }));
// hub_core::releases::build::form: Releases' Queue build dialog, the lead part before the Apps table.
const CUT = { key: "action", is: "cut" }, RESEND = { key: "action", is: "resend" };
const buildIn = (key, label, entry, shows, focus = false) => ({ key, label, entry, shows, focus });
const buildPick = (key, label, opts) => buildIn(key, label, { kind: "pick", opts: opts.map(([value, name]) => ({ value, name })) });
const buildForm = {
  kind: "form", id: "rel-new", name: "Queue build", submit: "Queue", done: "Queued", action: "build-queue",
  rows: [
    [buildPick("action", "Build", [["cut", "Cut a version"], ["resend", "Resend a tag"]]), buildPick("when", "When", [["now", "As soon as it can"], ["night", "In the night window"], ["at", "At a time"]]),
      buildIn("at", "Time", { kind: "time" }, { key: "when", is: "at" })],
    [buildIn("version", "Version", { kind: "text", ph: "0.5.6", list: [] }, CUT, true), buildIn("sha", "Commit", { kind: "text", ph: "newest green main", list: [] }, CUT)],
    [buildIn("tag", "Tag", { kind: "text", ph: "v0.5.5", list: ["v1.2.0", "v1.1.0"] }, RESEND, true)],
    [buildIn("players", "Players", { kind: "checks", opts: ["linux", "windows", "server", "mac"] }, RESEND)],
  ],
  notes: [{ text: "A cut tags the newest green Tests (all) commit of main.", shows: CUT }, { text: "Held while urgent game work holds the pool." }],
};
const releases = {
  page: [{
    id: "table", head: { name: shown("title", "Apps"), count: "6", tone: "warn", says: shown("note", "What is deployed where, and which builds made it?") },
    parts: [
      { kind: "tiles", tiles: [fig("apps", "6"), fig("drift", "2", "bad"), fig("ok", "2", "ok"), fig("released", "2", "ok")] },
      { kind: "line", runs: [run("refreshed 10:58 (2m ago)", "dim")] },
      buildForm,
      { kind: "table", pre: "", id: "rel", hint: "search, or stage:alpha channel:prod status:drift",
        view: table(6, ["project", "stage", "live", "status", "checks", "channels", "released", "last_deploy", "channel", "id"], ["all", "attention", "ok"], { project: PROJECTS.slice(0, 3), stage: ["draft", "alpha"], status: ["ok", "drift"] }),
        cols: relCols, rows: rows(6, relRow), empty: shown("note", "No app matches.") },
      { kind: "fold", fold: { key: "rel-coverage" }, name: shown("title", "Coverage"), parts: [{ kind: "line", runs: [run("prev 6/6, deployed 5/6")] }] },
      { kind: "tiles", tiles: [fig("Release runs", "3", "bad", "in 30d, 1 failed", "#infra/runs?bq=release:*")] },
    ],
  }],
  look: true, errors: [],
};
const builds = {
  table: table(6, ["started", "state", "repo", "workflow", "class", "branch", "took", "usual", "eta", "owner", "release", "title", "forge", "event", "id", "pr", "cost"], ["all", "running", "queued", "red", "green"], { repo: REPOS.slice(0, 2), forge: ["github"], event: ["push", "pull_request"], state: ["green", "red"] }),
  rows: rows(6, (i) => ({ forge: "github", repo: pick(REPOS, i), id: 9000 + i, attempt: 1, started: ago(20 + i * 30), state: pick(["running", "green", "red"], i), level: pick(["warn", "ok", "bad"], i), workflow: "ci", name: "ci", class: "gate", cost_usd: null, branch: `feat/${SLUGS[i]}`, took: 300 + i * 60, usual: { median: 280 + i * 30, p90: 520 + i * 40 }, eta: pick([NOW + 240, null, null], i), owner: "agent", release: i === 1 ? { project: PROJECTS[1], tag: "v1.1.0" } : null, event: pick(["push", "pull_request"], i), title: shown("name", TEXT[i]), url: "https://github.com/Kblack0610-lab/.dotfiles/actions/runs/1", prs: [] })),
  more: 0, summary: "6 builds, 1 red", at: NOW, stale_after: 3600, errors: [],
  counts: { total: 6, running: 2, queued: 0, red: 2, recent_red: 2 }, look: true,
};
// hub_core::jobs::page::jobs_page: one Jobs section over those rows, each keyed source|name|started|finished|state.
const JOB_COLS = [["state", "state"], ["source", "source"], ["name", "name"], ["runs", "runs", 1], ["started", "started", 1], ["took", "took", 1], ["result", "result"], ["host", "host"], ["detail", "detail"]];
jobs.titles = jobs.jobs.map((j) => `${j.source} ${j.name}`);
jobs.page = [{
  id: "jobs", head: { name: shown("title", "Jobs"), count: "7", tone: "plain" },
  parts: [{ kind: "line", runs: [{ text: shown("note", "CI:"), tone: "dim" }, { text: shown("note", "CI green"), tone: "ok", href: "#infra/runs" }] },
    { kind: "line", runs: [{ text: shown("note", "Read 10:00, over the last 1d0h."), tone: "dim" }] },
    { kind: "table", pre: "", id: "jobs", hint: "search, or source:unity result:fail host:workstation", view: jobs.table, empty: shown("note", "No job matches."),
      cols: JOB_COLS.map(([key, name, num]) => ({ key, name, ...(num ? { num: true } : {}) })),
      rows: jobs.jobs.map((j) => vrow([{ v: j.state, tone: j.state === "running" ? "ok" : "plain" }, { v: j.source, tone: "dim" }, { v: j.name, href: `#infra/jobs/${encodeURIComponent(j.name)}` }, { v: "1" }, { v: "10:00" }, { v: "4m" }, { v: j.result || "-", tone: j.ok === false ? "bad" : "plain" }, { v: j.host, tone: "dim", href: `#infra/machines/${j.host}` }, { v: j.detail || "", tone: "dim" }], { key: `${j.source}|${j.name}|${j.started}|${j.finished ?? ""}|${j.state}` })) }],
}];
// hub_core::builds::runs_page: one Runs section over those rows, each keyed forge|repo|id|attempt.
const BLD_COLS = [["started", "started"], ["state", "state"], ["repo", "repo"], ["workflow", "workflow"], ["class", "class"], ["branch", "branch"], ["took", "took"], ["usual", "usual"], ["eta", "eta"], ["owner", "owner"], ["release", "release"], ["title", "change"]];
builds.page = [{
  id: "runs", head: { name: shown("title", "Runs"), count: "6", tone: "warn", says: shown("note", builds.summary) },
  parts: [{ kind: "table", pre: "", id: "bld", hint: "search a run, or repo:binks state:red release:*", view: builds.table, empty: shown("note", "No run matches."),
    cols: BLD_COLS.map(([key, name]) => ({ key, name })),
    rows: builds.rows.map((r) => vrow([{ v: "10:0" + (r.id % 10) }, { v: r.state, tone: { bad: "bad", warn: "warn" }[r.level] || "plain" }, { v: r.repo, href: `#projects/${r.repo}` }, { v: r.name, href: `#infra/runs/${r.id}` }, { v: r.class, tone: "dim" }, { v: r.branch, tone: "dim" }, { v: "5m" }, { v: "-", tone: "dim" }, { v: "-" }, { v: r.owner, tone: "dim" }, { v: r.release ? r.release.tag : "-", tone: "dim" }, { v: r.title.text, tone: "dim" }], { key: `${r.forge}|${r.repo}|${r.id}|${r.attempt}` })) }],
}];
// Releases > Timeline: hub_core::releases::page::flow_read over a 7d window; `MARKS` and `windows`
// copy lanes.rs MARKS and WINDOWS, which a change there must follow.
const LANE_KEYS = ["green", "red", "running", "queued", "other"];
const seg = (i, key, a, b) => ({ a, b, key, title: shown("note", `${key} ${TEXT[i % TEXT.length].slice(0, 40)}`), link: "#infra/runs", n: 1 + (i % 3) });
const flowLane = (label, sub, n, keyOf) => ({ label: shown("name", label), sub: shown("sub", sub), segs: rows(n, (i) => { const a = NOW - 7 * 86400 + Math.round(((i + 0.5) * 7 * 86400) / n); return seg(i, keyOf(i), a, a + 1200); }) });
const MARKS = [["red", "failed", "wait", "X", "bad"], ["running", "running", "accent", ">", "warn"], ["queued", "queued", "busy", "~", "warn"], ["reached", "reached the channel", "c6", "^", "head"], ["tag", "tagged", "c5", "T", "head"], ["green", "passed", "idle", "=", "ok"], ["other", "cancelled or skipped", "c-other", "-", "dim"]].map(([key, name, hue, ch, tone]) => ({ key, name, hue, ch, tone }));
const laneSet = (name, l) => ({ kind: "lanes", name: shown("title", name), t0: NOW - 7 * 86400, t1: NOW, from: "11-04 10:00", to: "now", marks: MARKS, lanes: l, empty: shown("note", "") });
const lanes = {
  project: PROJECTS[0], window: "7d", keep_days: 30, projects: [...new Set(PROJECTS)].sort(), windows: ["24h", "7d", "30d"],
  page: [{ id: "swimlanes", head: { name: shown("title", "Timeline"), tone: "plain", says: shown("note", `${PROJECTS[0]}, window 7d`) }, parts: [
    { kind: "ctl", ctl: "rel-flow", target: PROJECTS[0] }, { kind: "keys", keys: "[ ] project  w window" }, { kind: "legend", marks: MARKS },
    laneSet("CI", rows(6, (i) => flowLane(pick(["tests", "lint", "rust", "release", "nightly", "other workflows"], i), `${8 + i} runs, ${i % 3} red`, 8 + i, (j) => pick(LANE_KEYS, i + j)))),
    laneSet("Release", [flowLane("agent-web", "", 3, (j) => pick(["tag", "green", "reached"], j)), flowLane("agent-web", "beta", 2, () => "reached")]),
  ] }],
};
// Pipelines: hub_core::pipelines rows, one per workflow of each repo.
const PIPE_STATE = ["red", "amber", "ok", "off"];
const pipeline = (i) => ({ state: pick(PIPE_STATE, i), why: shown("note", `${pick(["last run on main failed", "late for its 02:00 start", "last run on main passed", "held from the night"], i)} 11-11 22:04`), forge: "github", repo: pick(REPOS, i), project: pick(PROJECTS, i), pipeline: shown("title", pick(["Tests (all)", "Multi (all)", "Checks", "Vuln scan", "Nightly build", "Release"], i)), file: `.github/workflows/${pick(["test", "multi", "checks", "vuln-scan", "nightly", "release"], i)}.yml`, trigger: pick(["dispatch, cron", "pr, push", "cron"], i), nightly: pick(["on", "held", ""], i), schedule: pick(["02:00 daily", "09:00 Mon", ""], i), next: i % 3 === 2 ? null : NOW + 3600 * (i + 1), runner: i % 3 === 0 ? "playground-night" : null, last: ago(60 + i * 200), last_id: 42000 + i, last_result: pick(["failure", "success"], i), pass: 40 + i * 10, runs: 12 + i, usual: 1500 + i * 60, p90: 2400 + i * 60, running: i % 2 });
const pipelines = {
  at: NOW, summary: "6 pipelines in 5 repos, 2 red, 1 held from the night", red: 2, errors: [],
  rows: rows(6, pipeline),
  table: { ...table(6, ["state", "repo", "pipeline", "file", "trigger", "nightly", "schedule", "next", "last", "pass", "runs", "usual", "p90", "running"], ["all", "red", "amber", "ok", "off"], { repo: PROJECTS.slice(0, 5), trigger: ["dispatch", "cron", "pr"], nightly: ["on", "held"] }), links: [] },
};
pipelines.page = [{ id: "pipelines", parts: [{ kind: "table", id: "pip", pre: "l", hint: "search pipelines", head: { name: shown("title", "Pipelines"), count: "6", tone: "bad" },
  cols: vcols(["state", "repo", "pipeline", "trigger", "nightly", "schedule", "next", "last", "pass", "runs", "usual", "p90"], ["pass", "runs", "usual", "p90"]).map((c) => c.key === "pipeline" ? { ...c, flex: 10 } : c),
  view: pipelines.table, rows: pipelines.rows.map((r) => vrow([{ v: r.state, tone: r.state === "red" ? "bad" : "plain", tip: r.why }, r.project, { v: r.pipeline.text, tip: shown("note", r.file) }, r.trigger, r.nightly || "-", r.schedule || "-", "02:00", "failure 2h", `${r.pass}%`, String(r.runs), "25m", "40m"], { key: `${r.repo}|${r.file}` })),
}] }];
// Tests: hub_core::junit's suites of the picked run of one repo's test workflow, and the quarantine.
const testRun = (id, o = {}) => ({ repo: "studio/game-core-playground", id, attempt: 1, branch: "main", sha: "abc1234", title: TEXT[4], state: "red", level: "bad", started: ago(90), prs: [], url: "https://github.com/studio/game-core-playground/actions/runs/1", ...o });
const suite = (i) => ({ tier: pick(["EditMode", "PlayMode"], i), suite: `Game.Core.${pick(["Lobby", "HostMigration", "Inventory", "Yard"], i)}Tests`, tests: 40 + i, passed: 38 + i - (i % 2), failed: i % 2, quarantined: 0, skipped: 1, time: 60 + i * 12.5, state: i % 2 ? "failed" : "passed", level: i % 2 ? "bad" : "ok" });
const TEST_COLS = ["suite", "state", "tier", "tests", "failed", "quarantined", "skipped", "time"];
const laneSuiteRow = (run) => (s, i) => vrow([{ v: s.suite, tip: s.suite }, { v: s.state, tone: s.level === "bad" ? "bad" : "plain" }, s.tier, String(s.tests), { v: String(s.failed), tone: s.failed ? "bad" : "dim" }, { v: "0", tone: "dim" }, { v: String(s.skipped), tone: "dim" }, `${Math.round(s.time / 60)}m`], { key: `${run}|${s.tier}|${s.suite}`, opens: false });
// hub_core::infra::page::suites::lane_table: the lane's head, its suite rows and its view.
const testLane = (workflow, runs, suites, { says, tone = "bad", note = null } = {}) => ({
  workflow, run: runs[0] || null, pinned: false, runs, fold: null, note, errors: [],
  table: {
    pre: "t", id: "tst", head: { name: shown("title", workflow.replace(/\.ya?ml$/, "")), count: String(suites.length), tone, ...(says ? { says: shown("note", says) } : {}) },
    view: table(suites.length, TEST_COLS, ["all", "failed", "quarantined", "skipped", "passed"], {}),
    cols: [{ key: "suite", name: "suite", flex: 16 }, { key: "state", name: "state", pill: true }, ...vcols(["tier"]), ...vcols(["tests", "failed", "quarantined", "skipped", "time"], ["tests", "failed", "quarantined", "skipped", "time"]).map((c) => (c.key === "failed" ? { ...c, named: true } : c))],
    rows: suites.map(laneSuiteRow(runs[0]?.id)),
    ...(suites.length ? {} : { empty: shown("note", `${workflow}: no finished run in the ledger`) }),
  },
});
// Flake: hub_core::flake_read's cases of the picked repo, worst first, the gate's false-red line under them.
const FLAKE_COLS = ["case", "verdict", "fails", "bound", "flips", "cause", "patterns"];
const flakeCase = (i) => {
  const broken = i === 0, flaky = i % 2 === 1, f = broken ? 50 : flaky ? 9 + i : 0, n = broken ? 50 : 400;
  return { case: `Game.Core.${pick(["Lobby", "HostMigration", "Inventory", "Yard"], i)}Tests.${pick(["JoinsAfterTheHostLeavesOnASlowLink", "KeepsItsPlace", "DropsTheSecondPlayer"], i)}`, class: "Game.Core.Tests", verdict: broken ? "broken" : flaky ? "flaky" : "stable", level: broken ? "bad" : flaky ? "warn" : "ok", f, n, fails: shown("chip", `${f}/${n}`), upper: broken ? 1 : 0.04, bound: shown("chip", broken ? "100.0%" : "4.1%"), flip_count: broken ? 0 : i, flips: shown("chip", broken ? "0" : i % 3 === 1 ? `${i}o` : `${i}`), cause: broken ? "" : pick(["clock", "order", "network"], i), patterns: broken ? [] : ["wait", "clock", "static"].slice(0, 1 + (i % 3)) };
};
const flake = {
  repo: "studio/game-core-playground", scored: ago(120), cases: 240, gate: { says: "gate false-red, 7 days: 22 of 1,015 (2.2%)  budget 0.5%", level: "bad" }, stale: null, error: null,
  rows: rows(6, flakeCase),
  table: { ...table(240, FLAKE_COLS, ["flagged", "flaky", "broken", "thin", "stable", "all"], { verdict: ["flaky", "broken"], cause: ["clock", "order", "network"] }), shown: 6 },
};
const tests = {
  at: NOW, stale_after: 1800, repos: ["studio/game-core-playground", "Kblack0610-lab/.dotfiles"], repo: "studio/game-core-playground",
  totals: { suites: 5, tests: 200, passed: 193, failed: 2, skipped: 5, failed_suites: 2, time: 380 },
  lanes: [
    testLane("test.yml", [testRun(43001, { event: "schedule" }), testRun(43000, { state: "green", level: "ok", branch: "feat/yard" })], rows(4, suite), { says: "166 tests in 4 suites: 2 failed, 4 skipped, 160 passed" }),
    testLane("playmode.yml", [testRun(43002, { state: "green", level: "ok", event: "schedule" })], rows(1, suite), { tone: "plain", says: "34 tests in 1 suite: 0 failed, 1 skipped, 33 passed" }),
    testLane("soak.yml", [], [], { tone: "plain" }),
  ],
  errors: [],
  table: table(5, ["state", "tier", "suite", "tests", "failed", "quarantined", "skipped", "time"], ["all", "failed", "quarantined", "skipped", "passed"], { tier: ["EditMode", "PlayMode"] }),
  flake,
};

// Every card in hub_core::cards::ORDER, one per tab, a link as its href; /api/opening sends them by section (cards::overview).
const kcard = (tab, title, big, unit, tone, bar, parts, first = [], { first_head = "Where to look first", ...o } = {}) => ({ tab, title, big: { role: "note", text: big }, unit, tone,
  bar: bar.map(([t, n]) => ({ tone: t, n })), parts: parts.map(([label, value, t = "ok"]) => ({ label: { role: "name", text: label }, value: { role: "note", text: value }, tone: t })),
  lists: [{ head: { role: "name", text: first_head }, rows: first.map(([text, sub, t = "warn"]) => ({ text: { role: "name", text }, sub: { role: "sub", text: sub ?? "" }, tone: t, link: null })) }],
  counted: { role: "note", text: `counted by the ${title} tab` }, error: null, link: `#${tab}`, ...o });
const GRID_CARDS = [
  kcard("needs", "Needs you", "5", "waiting on you", "warn", [["warn", 5]], [["Asks", "4", "warn"], ["Sessions", "1", "warn"]],
    [], { lists: [] }),
  kcard("red", "Main red", "2", "repos red on main", "bad", [["bad", 2]], [], [["unity-core-playground", "nightly", "bad"], ["trader", "nightly", "bad"]], { first_head: "Red" }),
  kcard("flow", "Flow", "4", "merged today", "warn", [["ok", 4], ["warn", 1]], [["Inbox", "6"], ["On a PR", "5", "warn"], ["Merged", "4"]], [["review", "5 waiting 2h"]], { first_head: "Bottleneck" }),
  kcard("sessions", "Sessions", "39", "live sessions", "warn", [["ok", 34], ["warn", 3], ["bad", 2]], [["Working", "34"], ["Need you", "3", "warn"], ["Stalled", "2", "bad"]], [["trader-x", "stalled 3h", "bad"], ["binks", "ask 40m"]]),
  kcard("board", "Tasks", "4115", "open rows, 277 doing", "bad", [["ok", 3882], ["warn", 232], ["bad", 1]], [["Doing", "277"], ["Requested", "232", "warn"], ["Late", "1", "bad"]], [["submit Shape City", "shape-city - backlog, due 11-17", "bad"], ["one tag table for intake lines", "agent-runtime - next up"]]),
  kcard("queue", "Queue", "12", "queued, 7 running", "warn", [["ok", 7], ["warn", 5]], [["Ready", "9"], ["Held", "3", "warn"], ["Done 24h", "41"]], [["review", "5 waiting 2h"]], { first_head: "Bottleneck" }),
  kcard("alerts", "Alerts", "3", "firing", "bad", [["bad", 1], ["warn", 2]], [["Red", "1", "bad"], ["Amber", "2", "warn"], ["Owned", "1"]], [["gateway 5xx", "home-k3s", "bad"], ["chain-doctor_fail", "stale 2h"]]),
  kcard("done", "Done today", "62", "shipped", "ok", [], [["PRs merged", "85"], ["Checks", "9"]], [["unity-core-playground", "30 shipped, 2 checks, 25 PRs", "ok"], ["dotfiles", "21 shipped, 40 PRs", "ok"]], { first_head: "By project", link: "#queue" }),
  kcard("providers", "Providers", "2", "not ok", "warn", [["ok", 4], ["warn", 2]], [["Ok", "4"], ["Not ok", "2", "warn"]], [], { link: "#infra/providers" }),
  kcard("health", "Health", "11 of 12", "machines up", "bad", [["ok", 11], ["bad", 1]], [["Domains down", "0"], ["Domains warn", "1", "warn"], ["Domains up", "6"], ["Vitals", "5/6", "warn"]], [["mac-mini", "down 2h", "bad"]], { link: "#infra" }),
  kcard("ci", "CI", "4", "CI running", "bad", [["ok", 5], ["bad", 1]], [["Queued", "1"], ["Runners up", "5/6", "bad"], ["No runner", "0"], ["Stuck", "0"]], [["runner-3 down", "CI runner", "bad"], ["app CI", "oldest queued, 4m x1"]], { link: "#ci" }),
  kcard("costs", "Costs", "$412", "estimated, 24h", "ok", [["ok", 3]], [["5h left", "62%"], ["Week", "41%"], ["Est.", "18%"]], [["agent-runtime", "$210", "ok"]]),
  kcard("releases", "Releases", "6", "apps", "warn", [["ok", 5], ["warn", 1]], [["Draft", "1", "warn"], ["Failed", "0"], ["Pinned", "2"]], [["binks", "draft gate"]]),
  kcard("schedules", "Schedules", "41", "scheduled", "ok", [["ok", 39], ["warn", 2]], [["Failing", "2", "warn"], ["Streak", "1"]], []),
  kcard("projects", "Projects", "-", "no data", "neutral", [], [], [], { error: { role: "note", text: "lab: unreadable" } }),
];

// hub_core::reports as agent-web serves it: /api/reports is the head, /api/reports/today and
// /api/reports/archive are each a page of rows and a table summary. Today leads with what needs
// the human; Archive is a week of days, the titles long so a phone row cuts instead of widening
// the page.
const dayOf = (min) => iso(ago(min)).slice(0, 10);
const REPORT_TODAY = dayOf(0);
function reportRow(i, date, state, kind = "report") {
  const slug = pick(SLUGS, i), id = `${date}-${slug}`;
  return {
    id, kind, date, title: { role: "title", text: pick(TEXT, i) }, summary: { role: "sub", text: pick(TEXT, i + 3) }, from: pick(PROJECTS, i),
    at: iso(ago(20 + i * 35)), state, level: state === "needs you" ? "warn" : "", unread: state === "needs you" || state === "unread",
    target: `journal/refs/${date}/${slug}`, link: `#reports/${id}`,
  };
}
const REPORT_COLS = ["report", "from", "state", "when", "day", "id"].map((key) => ({ ...col(key), role: key === "report" ? "lead" : key === "state" || key === "when" ? "glance" : "" }));
const reportList = (rows, states) => ({ rows, table: { ...table(rows.length, [], states, { from: PROJECTS.slice(0, 4) }), columns: REPORT_COLS } });
const reportArchive = Array.from({ length: 7 }, (_, d) => {
  const date = dayOf(1440 * (d + 1));
  return [0, 1, 2].map((i) => reportRow(d * 3 + i, date, i ? "read" : "unread"));
}).flat();
const reports = { today: REPORT_TODAY, moved: 2, unread: 4 };
const reportsToday = reportList([
  ...[0, 1].map((i) => reportRow(i, REPORT_TODAY, "needs you")),
  ...[2, 3, 4, 5, 6].map((i) => reportRow(i, REPORT_TODAY, i < 4 ? "unread" : "read")),
  reportRow(7, REPORT_TODAY, "digest", "digest"), reportRow(8, REPORT_TODAY, "capture", "capture"),
], ["all", "needs you", "unread", "read", "digest", "capture"]);
const reportsArchiveList = reportList(reportArchive, ["all", "unread", "read"]);

// The one order every surface draws (hub_core::cards::ORDER), read from hub-core so a change there
// moves the fixture too.
const CARDS_RS = readFileSync(new URL("../../../.local/src/hub-core/src/cards.rs", import.meta.url), "utf8");
const ids = (name) => [...CARDS_RS.match(new RegExp(`pub const ${name}: &\\[&str\\] = &\\[([^\\]]*)\\]`))[1].matchAll(/"(\w+)"/g)].map((m) => m[1]);
const byTab = (tab) => GRID_CARDS.find((c) => c.tab === tab) ?? (() => { throw new Error(`hub_core::cards has a card "${tab}" that fixtures.mjs GRID_CARDS lacks`); })();
const CARD_ORDER = ids("ORDER");
// The Overview (hub_core::cards::overview): each section's cards by cards::SECTION, here in ORDER, over the vitals and a Directory of two systems.
const SECTION = new Map([...CARDS_RS.match(/pub const SECTION: &\[\(&str, &str\)\] = &\[([^\]]*)\]/)[1].matchAll(/\("(\w+)", "(\w+)"\)/g)].map((m) => [m[1], m[2]]));
const overview = [["work", "Work"], ["agents", "Agents"], ["ops", "Ops"]].map(([site, title]) => ({ site, title, cards: CARD_ORDER.filter((t) => SECTION.get(t) === site).map(byTab) }));
// /api/factory: hub_core::factory::definitions, the base and one project file merged over it.
const factoryStage = (stage, worker, to, when) => ({ stage, worker, outputs: ["verdict"], routes: to ? [{ to, when }] : [], max_runs: stage === "build" ? 5 : null });
const factoryRow = (project, hash, changes) => ({ project, file: project ? `projects/${project}.json` : "factory.json", hash, changes, stages: [factoryStage("plan", "planner: plan on claude, opus, effort high", "build", ""), factoryStage("build", "builder: build on claude, sonnet (floor sonnet), effort medium", "land", "verdict pr"), factoryStage("land", "the session before (agent-land)", "", "")], gates: [{ gate: "subtract", when: "" }, { gate: "review", when: "tier 3" }] });
const factory = { errors: [], rows: [factoryRow(null, "a9f0bfa06a0c", []), factoryRow(pick(PROJECTS, 0), "0b1c2d3e4f50", [{ path: "stages.build.max_runs", base: "5", value: "3" }])] };
export const openingStrip = [
  ["Health", "11 of 12", "bad", "#infra"], ["Providers", "2", "warn", "#infra/providers"], ["Inbox", "6", "ok", "#flow"],
  ["Needs you", "5", "warn", "#home"], ["Projects", "-", "neutral", "#projects"], ["Up next", "9", "ok", "#flow"],
  ["Running", "7", "ok", "#flow"], ["CI", "4", "bad", "#ci"], ["Done today", "62", "ok", "#flow"],
].map(([label, value, tone, link]) => ({label: shown("title", label), value: shown("note", value), sub: [], hue: "c-other", tone, href: link}));
// Work's Home leaves out the Needs you card its table leads with (hub_core::opening::LEAD_CARD).
const LEAD_CARD = { work: "needs" };
const opening = (site) => ({strip: openingStrip, sections: overview.filter((s) => site === "kblab" || s.site === site)
  .map((s) => (LEAD_CARD[site] ? { ...s, cards: s.cards.filter((c) => c.tab !== LEAD_CARD[site]) } : s))});
const vital = (label, value, tone, note) => ({ label: shown("title", label), value: shown("note", value), hue: "c-other", ...(tone ? { tone } : {}), sub: [{ text: shown("note", note), tone: "dim" }] });
const vitals = { grafana: "", vitals: { head: shown("sub", "1 of 2 off target"), all_ok: false, tiles: [vital("Cost", "$12.54", "ok", "per merged item"), vital("Outcome", "340h", "warn", "oldest request, limit 72h")] } };
const systems = ["Photos", "Grafana"].map((name) => ({ name: shown("title", name), section: shown("title", "Ops"), host: `${name.toLowerCase()}.example`, url: `https://${name.toLowerCase()}.example` }));
const directory = { rows: systems, skipped: [], unlisted: [], table: { ...table(systems.length, ["system", "section", "host"], ["all"], { section: ["Ops"] }), links: systems.map((s) => ({ system: s.url })) } };
// Scorecard: /api/scorecard as scorecard.rs serves it, the page hub_core::scorecard::page describes. Its Bottlenecks, Queue and
// Models are page tables with no view, so their phone roles come from hub-core (scorecard::BOTTLENECKS, QUEUE, agent_lanes::Lane).
const scTable = (id, keys, nums, rs, named = []) => ({ kind: "table", pre: "", id, hint: "", cols: vcols(keys, nums).map((c) => (named.includes(c.key) ? { ...c, named: true } : c)), rows: rs, empty: shown("note", "none") });
const scSection = (id, name, parts) => ({ id, head: { name: shown("title", name), count: "4", tone: "plain" }, parts });
const scorecard = {
  at: NOW,
  page: [
    scSection("bottlenecks", "Bottlenecks", [scTable("scorecard-bottlenecks", ["what", "h", "unit", "detail"], ["h"],
      rows(4, (i) => vrow([`${pick(["CI wait", "Red reruns", "Queue wait", "Review"], i)} ${SLUGS[i]}`, `${(4.2 - i).toFixed(1)}`, pick(["runs", "items"], i), TEXT[i]])), ["h"])]),
    scSection("queue", "Queue", [scTable("scorecard-queue", ["project", "done", "ok", "failed", "cancelled", "prs", "wait", "to_pr"], ["done", "ok", "failed", "cancelled", "prs", "wait", "to_pr"],
      rows(4, (i) => vrow([pick(PROJECTS, i), `${20 - i}`, `${18 - i}`, `${i}`, "0", `${15 - i}`, `${3 + i}m`, `${9 + i}m`])), ["done", "failed", "wait"])]),
    scSection("models", "Models", [scTable("scorecard-models", ["harness", "model", "items", "landed", "redo", "per_pr"], ["items", "landed", "redo", "per_pr"],
      rows(4, (i) => vrow(["claude", `claude-opus-5-${i}`, `${30 - i}`, `${25 - i}`, `${i}`, `$${(1.5 + i).toFixed(2)}`])), ["landed"])]),
  ],
};
export const FIXTURES = {
  "/api/scorecard": scorecard, "/api/agents": [], "/api/asks/parked": { rows: [], table: { total: 0, shown: 0, state: "all", states: [], facets: [], columns: [], sort: "back", dir: "asc", page: 1, pages: 1, from: 0 } }, "/api/home/waiting": { count: home.needs.length, sessions: 0, href: "#home" }, "/api/session-options": { accounts: [] },
  "/api/home": home, "/api/opening?site=kblab": opening("kblab"), "/api/opening?site=work": opening("work"), "/api/opening?site=agents": opening("agents"), "/api/opening?site=ops": opening("ops"), "/api/vitals": vitals, "/api/directory": directory, "/api/briefing": briefing, "/api/home/proposals": { proposals, section: propSection },
  "/api/tasks/queued": queue, "/api/flow": flow, "/api/flow/lanes": flowLanes, "/api/flow/stats": flowStats, "/api/factory": factory, "/api/tasks/backlog": candidates, "/api/queue/projects": PROJECTS.slice(0, 5),
  "/api/projects": projects, "/api/deliverables": deliverables, "/api/coverage": coverage, "/api/stages": stages, "/api/stages/requirements": stageReqs, "/api/board": board, "/api/tasks": tasks, "/api/sprints": sprints, [`/api/projects/${BIG_PROJECT.name}/page`]: bigPage, ...Object.fromEntries(Object.entries(projectLists).map(([k, v]) => [`/api/projects/${BIG_PROJECT.name}/lists/${k}`, v])),
  "/api/lanes": agentLanes, "/api/sessions/table": sessions, "/api/sessions/capacity": capacity, "/api/sessions/snapshot": { down: false, text: shown("note", "up: nothing spun down") }, "/api/watch": watch, "/api/shepherd": shepherd,
  "/api/alerts": alerts, "/api/action": [...runnerRows, ...askRows, ...sentinelRows], "/api/infra": infra, "/api/jobs": jobs,
  "/api/log": log, "/api/tasks/work": logWork, "/api/log/bench": logBench, "/api/log/intake": logIntake, "/api/actions": actions, "/api/log/changes": logChanges,
  "/api/fleet": fleet, "/api/schedules": schedules, "/api/costs": costs, "/api/settings": settings, "/api/settings/live": settingsLive, "/api/settings/apps": settingsApps, "/api/settings/apps/counts": flagCounts, "/api/releases": releases, "/api/releases/lanes": lanes, "/api/builds": builds,
  "/api/pipelines": pipelines, "/api/tests": tests, "/api/reports": reports, "/api/reports/today": reportsToday, "/api/reports/archive": reportsArchiveList,
  ...Object.fromEntries(Object.entries(RUNNER_PAGES).map(([name, r]) => [`/api/fleet/runner?name=${name}`, r])),
};
