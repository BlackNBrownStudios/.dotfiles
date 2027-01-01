// Unit tests for the Projects tab (.local/src/agent-web/static/projects.js and the rows of
// board.js it opens), run by `node --test` from tests/unit/agent_web_queue.bats. The page's
// real scripts load into one vm context; only the DOM is a stub. The cards' join and numbers
// are hub_core::projects, tested in Rust; this checks how its answer is drawn.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const boxes = {};
const box = (id) => (boxes[id] ||= Object.assign(el(), {
  innerHTML: "", scrollTop: 0, hidden: false, textContent: "", dataset: {}, querySelectorAll: () => [],
  on: {}, addEventListener(ev, f) { (this.on[ev] ||= []).push(f); },
}));
const doc = { getElementById: box, addEventListener() {}, createElement: el, body: el(), querySelector: el, querySelectorAll: () => [] };
const timers = [];
const typed = () => { for (const f of timers.splice(0)) f?.(); };
const ctx = vm.createContext({
  console,
  URLSearchParams,
  // A search waits for typing to pause (TBL_SEARCH_MS); `typed()` is that pause.
  setTimeout: (f) => timers.push(f),
  clearTimeout: (i) => { timers[i - 1] = null; },
  document: doc,
  window: { addEventListener() {} },
  // A path in `answers` gets that body (a string is a 502 with it as the text, an Error is a
  // fetch that got no answer, as the browser rejects one); /api/board
  // answers from `board` as the server would, and the rest get []. `sent` is every request but
  // the tab-open counter's (tabs-app.test.mjs counts those).
  answers: {},
  sent: [],
  fetch: async (u, opts) => {
    if (u.startsWith("/api/tab-hit?")) return { ok: true, status: 204, headers: { get: () => "" } };
    ctx.sent.push({ u, body: opts && opts.body });
    const a = u.startsWith("/api/board") ? board(u) : ctx.answers[u];
    if (a instanceof Error) throw a;
    if (typeof a === "string") return { ok: false, status: 502, statusText: "Bad Gateway", text: async () => a, headers: { get: () => "text/plain" } };
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => a ?? [] };
  },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "changelog.js", "charts.js", "app.js", "table.js", "select.js", "page.js", "actions.js", "board.js", "convo.js", "task.js", "ladder.js", "departments.js", "projects.js", "sprints.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });

// hub_core::projects::Status as sent: the headline, then a Fact (chip label, note value) per labelled line.
const shown = (role, text, full) => ({ role, text, ...(full ? { full } : {}) });
const NOTE = { headline: shown("note", "landed it"), rows: [{ label: shown("chip", "Done"), value: shown("note", "the arena (#9).") }, { label: shown("chip", "Needs you"), value: shown("note", "cut at the cap...", "cut at the cap and then the rest of the line") }] };

const card = (o) => ({
  profile: "bnb", name: "demo", stage: "alpha", version: "v0.1.0", goal: shown("note", "ship the menu"),
  progress: { open: 2, done: 1, open_weight: 3, done_weight: 1, closed_7d: 1, closed_weight_7d: 1 },
  window: { version: "v0.1.0", opened: "2026-11-15", due: "2026-11-22", committed: 4, delivered: 1, open: 3, dropped: 0, interrupted: 0, days_left: 4 }, window_says: "1/4 due 11-22", window_share: 25, window_cell: "1/4", due_cell: "4d",
  requested: 1, inbox: 2, running: [], flight: { says: { role: "note", text: "In flight: 0 running -> Flow (project:demo)" }, n: 0, level: "neutral", href: "#flow?q=project:demo" }, waiting: 0, queued: 0, status: { headline: null, rows: [] }, status_date: "",
  doing: 0, hot: 0, net7d_cell: "-", growing: false, today: { shipped: 0, checks: 0 }, oldest: "-",
  summary: ["v0.1.0 window 1/4 rows, due 11-22 (4 days left)", "closed 1 in 7d, 1 in 28d", "no target"], in_flight: false, pace: 0.3, ...o,
});
// The Summary hub_core::table sends beside the cards the view kept out of `total`.
const listTable = (kept, total = kept.length, o = {}) => ({
  q: "", state: "", sort: "", dir: "desc", total, shown: kept.length,
  states: [{ name: "all", n: kept.length }, { name: "in flight", n: kept.filter((c) => c.in_flight).length }, { name: "waiting", n: kept.filter((c) => c.waiting).length }],
  columns: ["project", "state", "profile", "stage", "version", "prio", "open", "net7d", "doing", "hot", "done", "7d", "pts", "pts7d", "window", "due", "pace", "run", "wait", "queued", "shipped", "oldest"]
    .map((key) => ({ key, sort: "", next_sort: key, next_dir: "desc" })),
  facets: [{ key: "stage", on: [], clear: "", values: [{ value: "alpha", n: kept.length, pct: 50, on: false, q: "stage:alpha" }] }], ...o,
});
const list = (cards = [card()], o = {}) => ({ cards, unlinked: [], errors: [], table: listTable(cards), ...o });
// What /api/projects/<name>/lists/<kind> answers: the rows and the Summary hub_core::table sends with them.
const plist = (cols, rows, o = {}) => ({
  rows, table: { q: "", state: "", sort: "", dir: "desc", total: rows.length, shown: rows.length, states: [{ name: "all", n: rows.length }],
    columns: cols.map((key) => ({ key, sort: "", next_sort: key, next_dir: "desc" })), facets: [], ...o },
});
const P_SYS_COLS = ["system", "done", "features", "standard", "open", "criteria", "wave"];
const rows = [
  { profile: "bnb", project: "demo", owner: "agent", state: "open", priority: "high", section: "next", actions: ["start", "done", "promote", "demote", "move", "edit", "prio", "tag", "drop"], label: "NEXT UP (1)", when: "", text: "fix(ui): fix the menu, so back returns", title: { role: "title", text: "fix the menu" }, summary: { role: "sub", text: "so back returns" }, type: "fix", area: "ui", epic: "ui to standard", raw: "- [ ] fix(ui): fix the menu, so back returns", sheet: "a.md", tags: [] },
  { profile: "personal", project: "garden", owner: "human", state: "open", priority: "low", section: "backlog", label: "BACKLOG (1)", when: "queued  ~11-12", text: "water the beds", title: { role: "title", text: "water the beds" }, summary: { role: "sub", text: "" }, raw: "- [ ] water the beds", sheet: "b.md", tags: [] },
];
// The Summary hub_core::table sends beside the rows, for these rows.
const tableOf = (q, total, kept) => ({
  q, state: "", sort: "", dir: "desc", total, shown: kept.length,
  states: [{ name: "all", n: kept.length }, { name: "urgent", n: 0 }],
  columns: ["section", "type", "area", "title", "epic", "priority", "state", "when", "project", "owner", "id", "version", "size", "tier", "since", "text", "profile", "tag"]
    .map((key) => ({ key, sort: "", next_sort: key, next_dir: "desc" })),
  facets: [{ key: "owner", on: [], clear: "", values: [{ value: "agent", n: 1, pct: 50, on: false, q: "owner:agent" }] }],
});
const projects = [{ profile: "bnb", project: "demo", inbox: 0 }, { profile: "personal", project: "garden", inbox: 0 }];
const focus = [{ profile: "personal", open: 3 }, { profile: "bnb", open: 1 }];
// What /api/board answers: `scope` narrows the rows, `q` is a word of a row's text or `id:<prefix>`.
function board(u) {
  const p = new URLSearchParams(u.split("?")[1] || ""), scope = p.get("scope"), q = p.get("q") || "";
  const mine = rows.filter((r) => !scope || r.profile + "/" + r.project === scope);
  const kept = mine.filter((r) => (q.startsWith("id:") ? (r.id || "").startsWith(q.slice(3)) : r.text.includes(q)));
  // totals is the whole board's, whatever the view: agent 3, never the table's 2; tiers is the scope's agent board and epics.
  return { today: "2026-11-05", projects, rows: kept, focus, totals: { open: 7, doing: 0, human: 4, agent: 3, epic_open: 2, epic_backlog: 5 }, tiers: scope ? "Open 1 | Release epics 1 | Epic backlog 0" : "Sprint 2/5 | Open 3 | Release epics 2 | Epic backlog 5", table: tableOf(q, mine.length, kept) };
}
const read = () => ({ cards: box("p-cards").innerHTML, head: box("p-head").innerHTML, pane: box("p-pane").innerHTML + box("p-pane2").innerHTML, rows: box("b-tbl").innerHTML });
function draw(data, open = null) {
  ctx.input = { data, feed: board("/api/board"), open };
  vm.runInContext(`for (const k of [...QUERY.keys()]) if (k.endsWith("/page")) QUERY.delete(k); st.tab = "projects"; st.arg = ""; st.views.projects = ""; pst.data = input.data; pst.err = null; pst.viewed = ""; bst.feed = input.feed; pst.open = null;
    if (input.open) pOpen(input.open); else renderProjects();`, ctx);
  return read();
}
const settle = () => new Promise((r) => setImmediate(r));
// The same, once the rows it asked for have come back.
// A page just opened: nothing an earlier test ticked is still selected.
async function drawn(data, open) {
  vm.runInContext("PICKED.clear()", ctx);
  draw(data, open);
  await settle(); await settle();
  return read();
}
// The opened project's Rows (bnb/demo) under this view, once its rows have come back. Every
// project's rows are the Tasks tab (tasks.test.mjs).
async function onBoard(view = "") {
  ctx.view = view;
  ctx.answers = { "/api/projects": list(), "/api/projects/demo/page": page };
  ctx.input = { data: list() };
  vm.runInContext(`st.tab = "projects"; st.arg = "bnb/demo"; st.views.projects = view; pst.open = null; pst.data = input.data; pOpen("bnb/demo");`, ctx);
  await settle(); await settle();
  return read();
}
// A click on the page, on a target with these data attributes, inside a row when `row` is set.
function click(id, dataset, row) {
  const target = { id: "", dataset, closest: (sel) => (sel === "tr[data-row]" && row != null ? { dataset: { row } } : null) };
  for (const f of box(id).on.click) f({ type: "click", target });
}

test("the list is one table row per project with its counts, and the card's words stay on the card", () => {
  const running = [{ slug: "s1", title: shown("title", "wire the bar"), project: "demo", phases: { done: 1, total: 3, next: shown("next", "web") } }];
  const { cards } = draw(list([card({ running, state: "at risk", state_level: "warn", queued: 2, waiting: 1, in_flight: true, prio: "focus", net7d_cell: "+120", growing: true, status: NOTE, status_date: "2026-11-05", pace: 4.3, doing: 1, hot: 1, today: { shipped: 3, checks: 1 }, oldest: "30h" }), card({ profile: "personal", name: "garden", state: "parked", state_level: null, stage: "", version: null, window: null, window_share: null, window_says: "no window", window_cell: "no window", due_cell: "-", summary: "no version no rows", oldest: "" })], { unlinked: [shown("note", "dotfiles: tidy")] }));
  assert.match(cards, /<h2 class="sec" id="sec-cards">Projects <span class="n">2<\/span><\/h2>/);
  assert.doesNotMatch(cards, /qstats|progress is the open version/, "the in-flight count is its state chip");
  assert.doesNotMatch(cards, /Board/, "every project's rows are the Board inner tab");
  assert.match(cards, /id="projects-tiles".*id="projects-q"/s);
  assert.match(cards, />in flight<.*>waiting</s);
  assert.doesNotMatch(cards, />ALL</, "no tile is every row");
  assert.match(cards, /data-tsort="project".*data-tsort="pace"[^>]*>pace\/wk<.*data-tsort="queued"/s);
  assert.match(cards, /<tr class="jr" tabindex="0" data-open="bnb\/demo"><td>demo<\/td><td><span class="cchip state warn">At risk<\/span><\/td><td>bnb<\/td><td>alpha<\/td><td>v0\.1\.0<\/td><td>focus<\/td><td>-<\/td><td class="n">2<\/td><td class="n warn">\+120<\/td><td class="n">1<\/td><td class="n warn">1<\/td><td class="n">1<\/td><td class="n">1<\/td><td class="n">1<\/td><td class="n">1<\/td><td class="n">1\/4<\/td><td class="n">4d<\/td><td class="n">4\.3<\/td><td class="n">1<\/td><td class="n">1<\/td><td class="n">2<\/td><td class="n">3<\/td><td class="n">30h<\/td><\/tr>/);
  assert.match(cards, /<tr class="jr" tabindex="0" data-open="personal\/garden"><td>garden<\/td><td><span class="cchip state">Parked<\/span><\/td><td>personal<\/td><td>-<\/td><td>-<\/td><td>-<\/td><td>-<\/td>.*<td class="n">no window<\/td><td class="n">-<\/td><td class="n">0\.3<\/td>.*<td class="n">0<\/td><td class="n">-<\/td><\/tr>/, "no hot row is not lit, and an empty oldest is a dash");
  for (const moved of ["ship the menu", "wire the bar", "landed it", "#requested", "class=\"kb-card qitem"]) {
    assert.doesNotMatch(cards, new RegExp(moved), `${moved} is the opened card's`);
  }
  assert.match(cards, /<details data-k="unlinked" open><summary><h2 class="sec">Not on a card <span class="n">1<\/span><\/h2><\/summary>.*dotfiles: tidy/s);
});

test("the list's view goes to the server, and a view that keeps nothing says so", async () => {
  draw(list());
  ctx.answers = { "/api/projects?q=stage%3Abeta": list([], { table: listTable([], 1) }) };
  ctx.sent = [];
  const target = { dataset: { tsearch: "" }, value: "stage:beta" };
  for (const f of box("p-cards").on.input) f({ type: "input", target });
  typed();
  assert.equal(vm.runInContext(`st.views.projects`, ctx), "q=stage%3Abeta");
  await settle(); await settle();
  assert.ok(ctx.sent.some((s) => s.u === "/api/projects?q=stage%3Abeta"));
  assert.ok(!ctx.sent.some((s) => s.u.startsWith("/api/board")), "the list's view is not the rows'");
  const { cards } = read();
  assert.match(cards, /Projects <span class="n">0 of 1<\/span><\/h2>/);
  assert.match(cards, /No project matches\./);
});

test("a re-read keeps the search box the human is typing in", () => {
  draw(list());
  box("p-cards").innerHTML = "the box in use";
  ctx.document.activeElement = { id: "projects-q", dataset: {} };
  vm.runInContext(`renderProjects()`, ctx);
  ctx.document.activeElement = undefined;
  assert.equal(box("p-cards").innerHTML, "the box in use");
  assert.match(box("projects-tiles").innerHTML, /in flight/);
  assert.match(box("projects-facets").innerHTML, /data-tsv/, "the bar keeps its sort dropdown");
  assert.match(box("projects-facets").innerHTML, /class="tfacet[^"]* thd" data-fkey="stage"/, "stage's dropdown is in the filter row under its header, and in the bar only for the phone's sheet");
});

test("with a project open every card is read, and an answer for a list no longer on screen is dropped", async () => {
  draw(list());
  ctx.answers = { "/api/projects": list(), "/api/projects/demo/page": page };
  ctx.sent = [];
  vm.runInContext(`st.arg = "bnb/demo"; st.views.projects = "q=menu"; refreshProjects();`, ctx);
  await settle(); await settle();
  assert.ok(ctx.sent.some((s) => s.u === "/api/projects"), "the query is the rows'");
  assert.ok(!ctx.sent.some((s) => s.u.startsWith("/api/projects?")));
  // A search's answer that lands once a project opened is not the open project's list; that
  // project's own read fails here, so nothing else replaces what is on screen.
  draw(list([card({ name: "kept" })]));
  ctx.answers = { "/api/projects?q=menu": list([card({ name: "stale" })]), "/api/projects": new Error("held") };
  vm.runInContext(`st.views.projects = "q=menu"; refreshProjects(); st.arg = "bnb/demo";`, ctx);
  await settle(); await settle();
  assert.equal(vm.runInContext(`pst.data.cards[0].name`, ctx), "kept");
});

const page = {
  project: "demo", flow: { ideas: 3, briefs: 1, plans: 1, epics: 2, rows: 5, landed: 1, verified: 0 },
  need_count: 5,
  need_groups: [
    { kind: "verify", says: shown("note", "1 epic landed with no live proof"), items: [shown("note", "verify: Saves (4 of 4 rows landed, no live proof)")] },
    { kind: "plan", says: shown("note", "2 plans with no epic"), items: [shown("note", "plan with no epic: a"), shown("note", "plan with no epic: <b>")] },
    { kind: "stage", says: shown("note", "1 beta check failing, 1 for a human"), items: [shown("note", "HUMAN sign off"), shown("note", "FAIL a soak test")] },
  ],
  alerts: { says: shown("note", "2 watches, 1 firing"), level: "bad", link: "#alerts?q=project:demo" },
  checks: { says: shown("note", "Partial outage: api"), level: "bad", link: "#releases/apps/demo" },
  systems: [
    { id: "ui", head: shown("sub", "ui 25% 1 feature, 0 done criteria 5 of 7"), percent: 25, closed: "+1 closed, 1 verified", criteria_met: 5, criteria_total: 7,
      features: 1, features_done: 0, standing: 1, open_rows: 3, wave: { id: "de-9", title: shown("title", "Menus"), percent: 25, more: 2 },
      epics: [{ id: "de-9", line: shown("note", "Menus 25% [rows]") }] },
    { id: "ci", head: shown("sub", "ci criteria 1 of 2"), percent: null, epics: [], closed: "", criteria_met: 1, criteria_total: 2, features: 0, features_done: 0, standing: 0, open_rows: 0, wave: null },
  ],
  systems_says: shown("sub", "2 systems, 1 open epics (2 rows with no epic)"), next_says: shown("sub", "beta 4 of 12 met, 1 failing, 1 human, 6 not checkable yet"),
  gate: { stage: "beta", met: 4, total: 12, fail: 1, human: 1 },
  // hub-core sorts them (`Requirement::rank`): failing first, then a human's.
  next_rows: [{ stage: "beta", result: "FAIL", requirement: shown("note", "a soak test") }, { stage: "beta", result: "HUMAN", requirement: shown("note", "sign off") }, { stage: "beta", result: "TODO", requirement: shown("note", "a playtest") }],
  shipped_says: shown("sub", "none yet"), shipped: [], errors: [],
  release_tab: { versions: [], apps: [], legacy_versions: [], legacy_apps: [], line_text: shown("note", "no app releases under this project, so no line"), legacy_says: shown("note", "0 versions, 0 apps"), elsewhere: [], errors: [] },
  timeline: { says: shown("note", "7d: 1 commit (1 red on CI), 1 PR"), older: 3, notes: [shown("note", "PRs: the origin is not GitHub")], lines: [
    { line: shown("note", "2h  commit  fix the menu  CI red"), level: "bad", url: "https://ci.example/run/1" },
    { line: shown("note", "3h  PR      #7 opened: <menu>"), level: "ok", url: "javascript:alert(1)" },
  ] },
};
// The pane of inner tab `id` in the drawn page.
const pinOf = (pane, id) => (pane.match(new RegExp(`<div data-pin="${id}"( hidden)?>(.*?)</div>(?=<div data-pin=|$)`, "s")) || [])[0] || "";

test("an opened project is a header and an inner tab strip over Overview, never every epic's tasks", async () => {
  ctx.answers = { "/api/projects/demo/page": page, "/api/projects/demo/lists/systems": plist(P_SYS_COLS, page.systems) };
  const running = [{ slug: "s1", title: shown("title", "wire the bar"), project: "demo", row: "ar-9", phases: { done: 1, total: 3, shown: "1/3", next: shown("next", "web") } }];
  const flight = { says: { role: "note", text: "In flight: 1 running -> Flow (project:demo)" }, n: 1, level: "neutral", href: "#flow?q=project:demo" };
  const c = card({ running, flight, state: "on track", state_level: "ok", counts: "1 running, 0 waiting, 0 queued; 1 rows #requested, 2 in the inbox", status: NOTE, status_date: "2026-11-05", versions: [{ version: "v0.2.0 <b>", epics: 2, done_weight: 5, total_weight: 20 }] });
  let { head, pane } = draw(list([c]), "bnb/demo");
  assert.match(head, /<span class="ctitle">demo<\/span><span class="cchip state ok">On track<\/span><span class="cchip ">alpha<\/span>/, "the state pill leads the chips");
  assert.match(head, /<div class="pgoal">ship the menu<\/div><div class="kb-tiles roomy"><div class="kb-tile" style="--c:var\(--c-other\)"><span class="tl">v0\.2\.0 &lt;b&gt;<\/span><span class="tv">5 of 20<\/span><span class="ts1">points done, 2 open epics<\/span><\/div><\/div><\/div>/, "a tile per version, its name escaped");
  assert.match(pinOf(pane, "overview"), /Reading the page\.\.\./);
  await settle();
  ({ head, pane } = read());
  assert.match(head, /<div class="psum"><div>v0\.1\.0 window 1\/4 rows, due 11-22 \(4 days left\)<\/div><div>closed 1 in 7d, 1 in 28d<\/div><div>no target<\/div><\/div>/, "a line per fact, every number named");
  // ui.md rule 8: every figure and state of the head is a tile. The chain's counts, in its order:
  assert.match(head, /<span class="tl">ideas<\/span><span class="tv">3<\/span><\/div><div class="kb-tile"[^>]*><span class="tl">briefs<\/span><span class="tv">1<\/span>.*<span class="tl">verified<\/span><span class="tv">0<\/span>/s);
  // A badge is a state tile in its level's hue, opening the page that holds it in full.
  assert.match(head, /<a class="kb-tile" href="#alerts\?q=project:demo" title="2 watches, 1 firing" data-tone="bad"><span class="tl">alerts<\/span><span class="tv">red<\/span><span class="ts1">2 watches, 1 firing<\/span><\/a>/);
  // The checks tile opens the app's status page, and sits between releases and alerts.
  assert.match(head, /<a class="kb-tile" href="#releases\/apps\/demo"[^>]*><span class="tl">checks<\/span><span class="tv">red<\/span><span class="ts1">Partial outage: api<\/span><\/a><a class="kb-tile" href="#alerts/);
  // The next stage's gate: checks met of the total, amber while one fails, opening Stage.
  assert.match(head, /<a class="kb-tile" href="#projects\/[^"]*stage" title="beta 4 of 12 met, 1 failing, 1 human, 6 not checkable yet" data-tone="warn"><span class="tl">next stage<\/span><span class="tv">4 of 12<\/span>/);
  const gate = (g) => vm.runInContext(`nextTile(${JSON.stringify({ gate: g, next_says: "beta" })})`, ctx);
  assert.doesNotMatch(gate({ stage: "beta", met: 4, total: 12, fail: 0, human: 1 }), /data-tone/, "unmet checks with none failing are grey, never green");
  assert.match(gate({ stage: "beta", met: 12, total: 12, fail: 0, human: 0 }), /data-tone="ok"/, "green once every check is met");
  // NEGATIVE CONTROL: no figure is left in a line of small text (the page's read time is a sentence).
  const clines = (head.match(/<div class="cline[^>]*>.*?<\/div>/g) || []).filter((l) => /\d/.test(l) && !/page read/.test(l));
  assert.deepEqual(clines, [], "a figure in the head is a tile, never a .cline");
  // The strip: Overview open, its count what needs the human (1 verify, 2 plans, 2 checks), Stage's the failing checks.
  assert.match(head, /role="tablist"><button role="tab" data-ptab="overview" class="on" aria-selected="true" tabindex="0"[^>]*>Overview <span class="pill warn">5<\/span><\/button><button role="tab" data-ptab="sprint"[^>]*>Sprint<\/button><button role="tab" data-ptab="rows" class="" aria-selected="false" tabindex="-1">Board<\/button><button role="tab" data-ptab="deliverables"[^>]*>Deliverables<\/button><button role="tab" data-ptab="releases"[^>]*>Releases<\/button><button role="tab" data-ptab="changelog"[^>]*>Changelog<\/button><button role="tab" data-ptab="stage"[^>]*>Stage <span class="pill warn">1<\/span><\/button><button role="tab" data-ptab="activity"[^>]*>Activity<\/button><button role="tab" data-ptab="knowledge"[^>]*>Knowledge<\/button><\/div>$/);
  const over = pinOf(pane, "overview");
  assert.match(over, /^<div data-pin="overview">/, "Overview shows");
  for (const id of ["releases", "changelog", "stage", "activity"]) assert.match(pinOf(pane, id), new RegExp(`^<div data-pin="${id}" hidden>`), `${id} is hidden`);
  assert.equal(pinOf(pane, "rows"), "", "Board is #p-board alone: its head, with New row, is board.js's bHead");
  // Needs you: each kind a shut fold with the inner tab that acts on it.
  assert.match(over, /id="sec-p-needs">Needs you <span class="n">5<\/span><\/h2>/);
  assert.match(over, /<details class="cfold" data-k="pg:need:verify"><summary><b>1 epic landed with no live proof<\/b><\/summary><div>verify: Saves/);
  assert.match(over, /data-k="pg:need:plan"><summary><b>2 plans with no epic<\/b><\/summary><div>plan with no epic: a<\/div><div>plan with no epic: &lt;b&gt;<\/div>/);
  assert.match(over, /data-k="pg:need:stage"><summary><b>1 beta check failing, 1 for a human<\/b> <a href="#" data-pgo="stage">open Stage<\/a><\/summary><div>HUMAN sign off<\/div><div>FAIL a soak test<\/div>/);
  assert.doesNotMatch(over, /<details[^>]* open/, "a group's items are per-row detail and start shut");
  // In flight is a served count linking to Flow filtered to the project, then the card's counts:
  // the table lives on Queue Running only, so no table and no item rows here.
  assert.match(over, /id="sec-p-flight">In flight <span class="n">1<\/span><\/h2><div class="kb-card"><div class="cline"><a href="#flow\?q=project:demo">In flight: 1 running -&gt; Flow \(project:demo\)<\/a><\/div><div class="cline muted">1 running, 0 waiting, 0 queued; 1 rows #requested, 2 in the inbox<\/div>/);
  const flightSec = (over.match(/id="sec-p-flight".*?(?=id="sec-p-systems")/s) || [""])[0];
  assert.doesNotMatch(flightSec, /<table|wire the bar/, "the running items are Queue's table, never drawn here");
  // Systems: one row each, the head's numbers as columns; a system opens Deliverables.
  assert.match(over, /id="sec-p-systems">Systems <span class="n">2<\/span><\/h2><div data-plist="systems"><\/div>/, "the list is the shared table's, in its placeholder");
  const sys = box("p-l-systems").innerHTML;
  assert.match(sys, /data-tbl="ys"/, "its view keys are the ys prefix");
  assert.match(sys, /<tr class="jr" tabindex="0" data-psys="ui"><td>ui<\/td><td class="n">25%<\/td><td class="n">0 of 1<\/td><td class="n">1<\/td><td class="n">3<\/td><td class="n">5 of 7<\/td><td class="wrap">Menus 25% <span class="muted">\+2<\/span><\/td><\/tr>/);
  assert.match(sys, /data-psys="ci"><td>ci<\/td><td class="n">-<\/td><td class="n">-<\/td><td class="n">-<\/td><td class="n">-<\/td><td class="n">1 of 2<\/td><td class="wrap">-<\/td>/);
  // NEGATIVE CONTROL: the leaves the page carries are never drawn.
  assert.doesNotMatch(head + pane, /wire the pause key|data-leaf/);
  // Stage: failing first, then a human's, then the rest.
  assert.match(pinOf(pane, "stage"), /<h2 class="sec warn" id="sec-p-stage">Next stage <span class="n">4 of 12<\/span><\/h2>.*<b>FAIL<\/b> a soak test.*<b>HUMAN<\/b> sign off.*<b>TODO<\/b> a playtest/s);
  const act = pinOf(pane, "activity");
  assert.match(act, /id="sec-p-shipped">Shipped <span class="n">0<\/span><\/h2>/);
  assert.match(act, /id="sec-p-timeline">Timeline <span class="n">5<\/span><\/h2>.*<div class="muted">PRs: the origin is not GitHub<\/div>/s);
  assert.match(act, /<div class="ptl bad"><a href="https:\/\/ci\.example\/run\/1" target="_blank" rel="noopener">2h  commit  fix the menu  CI red<\/a><\/div>/);
  assert.match(act, /<div class="ptl">3h  PR      #7 opened: &lt;menu&gt;<\/div><div class="muted more">\+3 older<\/div>/, "a non-http url is not a link");
  // The note is its headline over a key table; a cut line shows its uncut words on the opened card.
  assert.match(act, /id="sec-p-note">Agent note<\/h2><div class="kb-card"><div class="pstat">landed it<\/div><dl><dt>Done<\/dt><dd>the arena \(#9\)\.<\/dd><dt>Needs you<\/dt><dd>cut at the cap and then the rest of the line<\/dd><\/dl><div class="cline muted"><b>written<\/b> 2026-11-05<\/div><\/div>/);
  assert.doesNotMatch(act, /cut at the cap\.\.\./, "the cap's cut is not drawn where the full text is");
});

test("Knowledge draws the project's docs, notes, asks and queue, says so for a part with nothing, and names a space that could not be read", () => {
  const base = { project: "demo", status: { headline: shown("note", "beta next"), date: "2026-11-20" }, cadence: { target_days: 14, measured_days: 16, cuts: 8, due_on: "2026-12-02", due: true },
    tracker: { system: "github", urls: ["https://example.test/demo"] }, lab: { core: [], docs: [{ path: "docs/briefs/a.md", title: shown("title", "A <brief>"), modified: "2026-11-01" }] },
    repo: null, agent: { plans: [], sessions: [], outcomes: [], lessons: { path: null, count: 0 } }, knowledge: [],
    asks: [{ id: "ask-1", title: shown("title", "pick one") }], queue: [{ slug: "ar-1", state: "running" }], errors: ["agent-queue list: down"] };
  const k = ctx.pKnowledge({ space: base });
  assert.match(k, /id="sec-p-space-head">Status <span class="n">2026-11-20<\/span>/);
  assert.match(k, /<span class="tl">cadence<\/span><span class="tv">14<\/span><span class="ts1">days promised<\/span>.*<span class="tl">measured<\/span><span class="tv">16<\/span><span class="ts1">days over 8 cuts<\/span><\/div><div class="kb-tile" data-tone="warn"><span class="tl">due<\/span><span class="tv">2026-12-02<\/span><span class="ts1">due now<\/span>/s, "the cadence is tiles, the due date amber once due");
  assert.doesNotMatch(k, /<div class="cline[^>]*>[^<]*cadence/, "no cadence figure in a line");
  const fresh = ctx.pKnowledge({ space: { ...base, cadence: { target_days: 14, measured_days: null, cuts: 0, due_on: null, due: false } } });
  assert.match(fresh, /<span class="tl">measured<\/span><span class="tv">-<\/span><span class="ts1">none measured yet<\/span>/);
  assert.doesNotMatch(fresh, /<span class="tl">due<\/span>/, "no date, no due tile");
  assert.match(k, /id="sec-p-space-docs">Lab docs <span class="n">1<\/span><\/h2><div data-plist="lab"><\/div>/, "a doc list is the shared table's, in its placeholder");
  const lab = ctx.pListBody("lab", plist(["file", "title", "modified"], [{ path: "docs/briefs/a.md", title: shown("title", "A <brief>"), modified: "2026-11-01" }]));
  assert.match(lab, /<td class="wrap">docs\/briefs\/a\.md<\/td><td class="wrap">A &lt;brief&gt;<\/td><td class="muted">2026-11-01<\/td>/, "a title is escaped");
  const note = ctx.pListBody("notes", plist(["file", "title", "why"], [{ path: "knowledge/a.md", title: shown("title", "A"), why: "demo" }]));
  assert.match(note, />note<\/button>.*>names it in<\/button>.*<td class="muted">demo<\/td>/s, "a note's why is its column");
  assert.match(ctx.pListBody("lab", plist(["file", "title", "modified"], [])), /No file matches\./);
  assert.match(k, /No repo cloned here\./);
  assert.match(k, /No ADRs\.|No plans\./);
  assert.match(k, /No knowledge note names this project\./);
  // Home's Needs you is the one list of asks: the space counts the project's and links there.
  assert.match(k, /<a href="#home\?nq=kind%3Aask\+project%3Ademo">1 open ask on Home's Needs you<\/a>/);
  assert.doesNotMatch(k, /pick one/, "no copy of the ask");
  assert.match(k, /<b><a class="tl" href="#projects\/rows\/ar-1">ar-1<\/a><\/b> <span class="muted">running<\/span> <\/div>/, "an untitled item is not 'undefined', and its slug opens its task page");
  assert.match(k, /<div class="kb-card err">agent-queue list: down<\/div>/);
  assert.doesNotMatch(k, /undefined/);
  assert.match(ctx.pKnowledge({ space: null }), /could not be read/);
});

test("an inner tab is in the URL, a deep link opens on it, and a system opens Deliverables filtered to it", async () => {
  ctx.answers = { "/api/projects/demo/page": page, "/api/projects": list() };
  await drawn(list(), "bnb/demo");
  vm.runInContext(`pInner("stage")`, ctx);
  assert.equal(vm.runInContext(`st.arg + "|" + pst.inner`, ctx), "bnb/demo/stage|stage");
  vm.runInContext(`pInner("overview")`, ctx);
  assert.equal(vm.runInContext(`st.arg`, ctx), "bnb/demo", "Overview is the bare project");
  // A deep link with an inner tab, by profile/name or by name.
  for (const arg of ["bnb/demo/rows", "demo/rows"]) {
    vm.runInContext(`pst.open = null; st.arg = ${JSON.stringify(arg)}; pDeep();`, ctx);
    assert.equal(vm.runInContext(`pst.open + "|" + pst.inner`, ctx), "bnb/demo|rows", arg);
  }
  // NEGATIVE CONTROL: an unknown tail is no inner tab, and no project matches it.
  assert.deepEqual(JSON.parse(vm.runInContext(`JSON.stringify(pSplit("bnb/demo/nope"))`, ctx)), { key: "bnb/demo/nope", inner: "overview", dept: "", sprint: "" });
  vm.runInContext(`pInner("overview"); st.views.projects = "";`, ctx);
  ctx.sent = [];
  ctx.answers["/api/deliverables?dq=sys%3Aui&scope=bnb%2Fdemo"] = deliv();
  const target = { id: "", dataset: {}, closest: (sel) => (sel === "[data-psys]" ? { dataset: { psys: "ui" } } : null) };
  for (const f of box("projects").on.click) f({ type: "click", target });
  await settle(); await settle();
  assert.equal(vm.runInContext(`st.views.projects + "|" + st.arg`, ctx), "dq=sys%3Aui|bnb/demo/deliverables");
  assert.ok(ctx.sent.some((s) => s.u === "/api/deliverables?dq=sys%3Aui&scope=bnb%2Fdemo"), "Deliverables reads this project's epics");
  assert.match(box("p-deliv").innerHTML, /<h2 class="sec" id="sec-p-build">Deliverables <span class="n">2<\/span><\/h2>/);
  // An epic's row on Deliverables opens Rows filtered to that epic's rows.
  const o = { dataset: { open: "bnb/demo", epic: "de-9", sys: "ui" } };
  const row = { id: "", dataset: {}, closest: (sel) => (sel === "[data-open]" ? o : null) };
  for (const f of box("projects").on.click) f({ type: "click", target: row });
  assert.equal(vm.runInContext(`st.views.projects + "|" + st.arg`, ctx), "dq=sys%3Aui&q=tag%3A%3Dof%2Fde-9&s=tree|bnb/demo/rows");
});

test("a page that cannot be read says why, and a card with no goal says so", async () => {
  ctx.answers = { "/api/projects/demo/page": "fleet-bench epics lists no project demo" };
  draw(list([card({ goal: "", counts: "" })]), "bnb/demo");
  await settle(); await settle();
  const head = box("p-head").innerHTML;
  assert.match(head, /<span class="muted">no goal set<\/span>/);
  assert.match(head, /kb-card err">Could not read projects \(HTTP 502\): fleet-bench epics lists no project demo/);
});

test("opening a card asks for its rows alone and draws them as the shared table", async () => {
  ctx.sent = [];
  const { head, rows: shown } = await drawn(list(), "bnb/demo");
  assert.ok(ctx.sent.some((s) => s.u === "/api/board?scope=bnb%2Fdemo"), "the server scopes the rows");
  assert.match(head, /^<nav class="crumb"[^>]*><a href="#projects" id="p-back">Projects<\/a> <span class="muted">&gt;<\/span> <b>demo<\/b><\/nav>.*v0\.1\.0 window 1\/4/s, "the breadcrumb, then the card");
  assert.match(shown, /<div class="muted qstats">Open 1 \| Release epics 1 \| Epic backlog 0/, "the project's agent board and epics, the hub's words; the row count is the lit tile's");
  assert.match(shown, /data-tsort="section".*data-tsort="type".*data-tsort="area".*data-tsort="title".*data-tsort="epic".*data-tsort="priority".*data-tsort="when".*data-tsort="id"/s);
  assert.doesNotMatch(shown, /data-tsort="pts"/, "the board has no points column");
  assert.doesNotMatch(shown, /data-tsort="(profile|tag|text|version|since)"/, "a query key or a field the opened row holds is not a column");
  // The row leads with its type and area, each its own column, then its title, the whole line
  // under it, then the epic it serves; its id closes the line.
  assert.match(shown, /<tr class="jr" data-row="0"><td><b>NEXT UP \(1\)<\/b><\/td><td>fix<\/td><td>ui<\/td><td class="btitle"><div class="bt">fix the menu<\/div><div class="bsum muted">so back returns<\/div><\/td><td class="bepic">ui to standard<\/td><td><span class="qprio high">high<\/span><\/td>/);
  assert.match(shown, /<code>-<\/code><\/td><\/tr>/, "the id is the last cell");
  assert.doesNotMatch(shown, /water the beds/, "another project's row is not sent");
  assert.doesNotMatch(shown, /href="#daily"/, "one project's rows have no Daily count");
  assert.match(read().rows, /id="board-tiles".*id="board-q"/s);
});

test("a row's line opens its task page by its id cell's link, and a row with no page opens nothing", async () => {
  await drawn(list(), "bnb/demo");
  ctx.location = { hash: "" };
  vm.runInContext(`bst.feed = { ...bst.feed, table: { ...bst.feed.table, links: [{ id: "#projects/rows/dm-1" }] } }; bst.render();`, ctx);
  assert.doesNotMatch(read().rows, /bopen|data-(start|done|tag)=/, "no detail or actions under the line");
  click("b-root", {}, "0");
  assert.equal(ctx.location.hash, "#projects/rows/dm-1");
  ctx.location.hash = "";
  const inLink = { id: "", dataset: {}, closest: (sel) => (sel === "a" ? {} : sel === "tr[data-row]" ? { dataset: { row: "0" } } : null) };
  for (const f of box("b-root").on.click) f({ type: "click", target: inLink });
  assert.equal(ctx.location.hash, "", "a link in the line goes where it points");
  vm.runInContext(`bst.feed = { ...bst.feed, table: { ...bst.feed.table, links: [{}] } }; bst.render();`, ctx);
  click("b-root", {}, "0");
  assert.equal(ctx.location.hash, "", "NEGATIVE CONTROL: no link, no page");
});

// A row action's dialog with these fields typed (by the id after the dialog's), then submitted.
function submit(dlg, vals = {}) {
  for (const [k, v] of Object.entries(vals)) box(`${dlg}-${k}`).value = v;
  for (const f of box(`${dlg}-form`).on.submit || []) f({ type: "submit", preventDefault() {} });
}
const lastWrite = () => JSON.parse(ctx.sent.filter((s) => s.body).pop().body);

test("a start and a done draw their state in the STATE cell before the re-read answers", () => {
  // The cell draws the server's `state_word`, so a patch of `state` alone would leave the old group on screen.
  const patched = (verb) => vm.runInContext(`B_PATCH.${verb}({ id: "dm-1", state: "open", state_word: "blocked" }, {}).state_word`, ctx);
  assert.equal(patched("start"), "doing");
  assert.equal(patched("done"), "done");
});

test("a filtered board with no tiers from notes draws no tiers line, and Refresh keeps the server's view", async () => {
  await onBoard("q=menu");
  assert.equal(read().rows.match(/<tr class="jr/g).length, 1, "the search left one row");
  vm.runInContext(`bst.feed = { ...bst.feed, tiers: null }; bst.render();`, ctx);
  assert.doesNotMatch(read().rows, /\| (Sprint|Open)/, "an older notes sends no tiers: no line, never a 0");
  vm.runInContext(`bst.feed = { ...bst.feed, tiers: "Open 3 | Release epics 2" }; bst.render();`, ctx);
  ctx.sent = [];
  for (const f of box("b-root").on.click) f({ type: "click", target: { id: "b-refresh", dataset: {}, closest: () => null } });
  await settle(); await settle();
  assert.ok(ctx.sent.some((s) => s.u === "/api/board?q=menu&scope=bnb%2Fdemo"), "the re-read keeps the view");
});

// The shared table's summary of `n` rows over `keys` (hub_core::table::Summary), `lead` the phone's lead column.
const sprSum = (keys, n, lead, o = {}) => ({ q: "", state: "", sort: "", dir: "", total: n, shown: n, states: [{ name: "all", n }], facets: [],
  columns: keys.map((key) => ({ key, role: key === lead ? "lead" : "", sort: null, next_sort: key, next_dir: "desc" })), ...o });
// hub_core::tasks::SprintRow as /api/sprints sends it: the `sw` table, a row per window, and its heads.
const SPR_HEADS = { project: "PROJECT", version: "VERSION", started: "STARTED", cut: "CUT", left: "LEFT", done: "DONE", finish: "FINISH (7d rate)", build: "BUILD" };
const sprRow = (o) => ({ profile: "bnb", project: "demo", version: "v0.3.0", queued: false, started: "11-19 14:25", cut: "11-19 15:59", left: shown("chip", "49m"), done: shown("chip", "0/2"), finish: shown("chip", "~15:40"), late: false, build: "none", ...o });
const sprQueued = () => sprRow({ version: "v0.3.1", queued: true, started: "11-19 15:59", cut: "11-20 15:59", left: shown("chip", "queued"), done: shown("chip", "0/1") });
// The other tables' heads ride the same read (hub_core::project_sprints PAST_HEADS, LAST_HEADS, sprint_page::GROUP_HEAD).
const SPR_PAST_HEADS = { version: "VERSION", opened: "OPENED", cut: "CUT", committed: "COMMITTED", delivered: "DELIVERED", carried: "CARRIED", dropped: "DROPPED", interrupted: "INTERRUPTED", timing: "TIMING" };
const SPR_LAST_HEADS = { project: "PROJECT", version: "VERSION", line: "SCORE" };
const sprLink = (project, version) => `#projects/bnb%2F${project}/sprint/${version}`;
const sprAnswer = (rows, o = {}) => ({ rows, table: { ...sprSum(Object.keys(SPR_HEADS), rows.length, "project"), links: rows.map((r) => ({ version: sprLink(r.project, r.version) })) }, heads: SPR_HEADS,
  past_heads: SPR_PAST_HEADS, last_heads: SPR_LAST_HEADS, group_head: "AREA", ...o });
// The unscoped read's Last score table (`sl`), one row per project.
const sprLastOf = (last) => ({ last, last_table: { ...sprSum(Object.keys(SPR_LAST_HEADS), last.length, "project"), links: last.map((l) => ({ version: sprLink(l.project, l.version) })) } });

test("a failed re-read of the sprints keeps the windows and says above them that they were not read", async () => {
  ctx.answers = { "/api/projects": list(), "/api/sprints": sprAnswer([sprRow({})], sprLastOf([])) };
  vm.runInContext(`sprst.data = null; st.tab = "projects"; st.arg = "sprints"; st.views.projects = ""; pst.open = null; TABS.projects.show();`, ctx);
  await settle(); await settle();
  ctx.answers["/api/sprints"] = "notes down";
  vm.runInContext("refreshSprints();", ctx);
  await settle(); await settle();
  assert.match(box("p-sprints").innerHTML, /^<div class="kb-card err">Last read kept, not read again: Could not read sprints \(HTTP 502\): notes down/);
  assert.match(box("p-sw-all").innerHTML, /v0\.3\.0/, "the windows last read stay");
  // NEGATIVE CONTROL: a good read takes the line off.
  ctx.answers["/api/sprints"] = sprAnswer([sprRow({})], sprLastOf([]));
  vm.runInContext("refreshSprints();", ctx);
  await settle(); await settle();
  assert.doesNotMatch(box("p-sprints").innerHTML, /Last read kept/);
});

test("Board shows rows only: the windows are the Sprints tab's", async () => {
  await onBoard("q=menu");
  vm.runInContext(`bst.feed = { ...bst.feed, sprints: ${JSON.stringify(sprAnswer([sprRow({})]))} }; bst.render();`, ctx);
  assert.doesNotMatch(read().rows, /Sprints|v0\.3\.0|de-1/, "a window is not a row");
});

test("Projects > Sprints is the windows' shared table, its version a link to its page, then each project's last score", async () => {
  ctx.answers = { "/api/projects": list(), "/api/sprints": sprAnswer([sprRow({}), sprRow({ project: "late", left: shown("chip", "over"), finish: shown("chip", "~11-20 09:00"), late: true }), sprQueued()], sprLastOf([{ profile: "bnb", project: "demo", version: "v0.2.0", line: shown("note", "delivered 3 of 4") }])) };
  vm.runInContext(`sprst.data = null; queryStale("/api/sprints"); st.tab = "projects"; st.arg = "sprints"; st.views.projects = ""; pst.open = null; TABS.projects.show();`, ctx);
  await settle(); await settle();
  assert.match(box("p-sprints").innerHTML, /<div class="kb-phead"><h2 class="sec" id="sec-sprints">Sprints <span class="n">3<\/span><\/h2><\/div><div id="p-sw-all"><\/div>.*Last score <span class="n">1<\/span>.*<div id="p-sl"><\/div>/s);
  const html = box("p-sw-all").innerHTML, last = box("p-sl").innerHTML;
  assert.match(html, /<div data-tbl="sw">.*id="p-sw-all-q"/s, "the windows draw with their own bar, under their own prefix");
  assert.match(html, /<td><a class="tl" href="#projects\/bnb%2Fdemo\/sprint\/v0\.3\.1">v0\.3\.1<\/a><\/td><td>11-19 15:59<\/td><td>11-20 15:59<\/td><td class="muted">queued<\/td>/, "a queued sprint starts at the open one's cut");
  assert.match(html, />FINISH \(7d rate\)</);
  assert.match(html, /<td>11-19 14:25<\/td><td>11-19 15:59<\/td><td>49m<\/td><td>0\/2<\/td><td>~15:40<\/td><td>-<\/td>/);
  assert.match(html, /<td class="warn">over<\/td>.*<td class="warn">~11-20 09:00 late<\/td>/s, "a finish after the cut is marked late");
  assert.match(last, /<div data-tbl="sl">.*<td>demo<\/td><td><a class="tl" href="#projects\/bnb%2Fdemo\/sprint\/v0\.2\.0">v0\.2\.0<\/a><\/td><td class="wrap muted">delivered 3 of 4<\/td>/s);
  assert.doesNotMatch(html, /data-spr|data-stask|de-1/, "no window folds open to its tasks");
  // A view change re-reads the windows under their own keys.
  ctx.sent = [];
  vm.runInContext(`st.views.projects = "swq=project:late"; refreshSprints();`, ctx);
  await settle(); await settle();
  assert.ok(ctx.sent.some((x) => x.u === "/api/sprints?swq=project%3Alate"), JSON.stringify(ctx.sent));
  // The control: no window at all is a line, never an empty table.
  ctx.answers["/api/sprints"] = sprAnswer([], sprLastOf([]));
  vm.runInContext(`st.views.projects = ""; sprst.data = null; refreshSprints();`, ctx);
  await settle(); await settle();
  assert.match(box("p-sw-all").innerHTML, /No window is open or queued\./);
  assert.match(box("p-sl").innerHTML, /No project has a scored window\./);
});

test("a project's Sprint tab has its windows on one table, the scored past newest first, and By area across sprints", async () => {
  const past = [{ version: "v0.2.0", opened: "11-10", cut: "11-17", committed: 5, delivered: 4, carried: 1, dropped: 0, interrupted: 2, timing: "1d late", line: "delivered 4 of 5" }, { version: "v0.1.0", opened: null, cut: null, committed: 3, delivered: 3, carried: 0, dropped: 0, interrupted: 0, timing: null, line: "delivered 3 of 3" }];
  const past_table = { ...sprSum(Object.keys(SPR_PAST_HEADS), 2, "version"), links: past.map((p) => ({ version: sprLink("demo", p.version) })) };
  const areas = { scope: "bnb/demo", heads: ["v0.1.0", "v0.2.0"].map((version) => ({ version, link: sprLink("demo", version) })),
    lines: [{ group: "Tests, CI and benches", cells: ["3/8", "48/80"] }, { group: "Engine", cells: [null, "40/90"] }], table: sprSum(["group"], 2, "group"), errors: ["v0.0.9: no sprints/v0.0.9.md"] };
  ctx.answers = { "/api/projects/demo/page": page, "/api/sprints?scope=bnb%2Fdemo": sprAnswer([sprRow({}), sprQueued()], { past, past_table, errors: [] }), "/api/sprints/across?scope=bnb%2Fdemo": areas };
  vm.runInContext("sprst.data = null; sprAcross.data = null", ctx);
  draw(list([card({})]), "bnb/demo");
  vm.runInContext(`pInner("sprint");`, ctx);
  await settle(); await settle(); await settle();
  const sprint = pinOf(read().pane, "sprint");
  assert.doesNotMatch(sprint, /hidden/, "the Sprint tab shows");
  const at = (re) => sprint.search(re);
  const [open, pastAt, acrossAt] = [at(/id="sec-p-sprint">Sprint <span class="n">2</), at(/id="sec-p-sprint-past">Past <span class="n">2</), at(/id="sec-p-sprint-across">By area across sprints <span class="n">2</)];
  assert.ok(open >= 0 && open < pastAt && pastAt < acrossAt, sprint);
  assert.doesNotMatch(sprint, /sec-p-sprint-queued/, "queued is a chip of the windows' table, not a section");
  const windows = box("p-sw").innerHTML, pastHtml = box("p-sh").innerHTML, across = box("p-sa").innerHTML;
  assert.match(windows, /<a class="tl" href="#projects\/bnb%2Fdemo\/sprint\/v0\.3\.0">v0\.3\.0<\/a>.*v0\.3\.1.*queued/s, "the open and queued windows share one table");
  assert.match(across, /<th class="n" data-label="v0\.1\.0"><a class="tl" href="#projects\/bnb%2Fdemo\/sprint\/v0\.1\.0">v0\.1\.0<\/a><\/th><th class="n" data-label="v0\.2\.0">/, "one column per window, oldest first, each head a link to its page");
  assert.match(across, /<td>Tests, CI and benches<\/td><td class="n">3\/8<\/td><td class="n">48\/80<\/td>/);
  assert.match(across, /<td>Engine<\/td><td class="n muted">-<\/td>/, "a window with no row of the area says -");
  assert.match(across, /<div class="kb-card err">v0\.0\.9: no sprints\/v0\.0\.9\.md<\/div>/, "a window that failed to read is said");
  assert.match(across, /<div data-tbl="sa">/, "By area across sprints keeps its own view keys");
  assert.ok(pastHtml.indexOf("v0.2.0") >= 0 && pastHtml.indexOf("v0.2.0") < pastHtml.indexOf("v0.1.0"), "newest first");
  assert.match(pastHtml, /<td class="warn">1d late<\/td>/, "a late cut is marked");
  assert.match(pastHtml, /<a class="tl" href="#projects\/bnb%2Fdemo\/sprint\/v0\.2\.0">v0\.2\.0<\/a>/, "a scored version links to its page");
  assert.doesNotMatch(pastHtml, /delivered 4 of 5|data-past/, "no past row folds open");
  assert.match(pastHtml, /<th data-role="lead" data-label="VERSION">/, "Past's heads are the served ones");
  assert.match(across, /<th data-role="lead" data-label="AREA">/, "the area column's head is the served one");
  assert.ok(ctx.sent.some((x) => x.u === "/api/sprints?scope=bnb%2Fdemo"), "the project's windows are read under its scope");
});

test("a sprint page's deep link splits off its version, and its By area rows narrow the rows below", () => {
  const sp = JSON.parse(vm.runInContext(`JSON.stringify(pSplit("bnb/demo/sprint/v0.3.0"))`, ctx));
  assert.deepEqual(sp, { key: "bnb/demo", inner: "sprint", dept: "", sprint: "v0.3.0" });
  const area_heads = { group: "AREA", rows: "ROWS", delivered: "DELIVERED", pending: "OPEN", dropped: "DROPPED", pts: "PTS" };
  const d = { page: { version: "v0.3.0", state: "closed", committed: 3, delivered: 2, open: 1, dropped: 0, interrupted: 1, prev: "#projects/bnb%2Fdemo/sprint/v0.2.0", next: null, head: [{ role: "note", text: "opened 11-19 due 11-20" }, { role: "note", text: "score at the cut: 2/3", full: "score at the cut:  2/3" }], errors: [] },
    areas: [{ group: "Engine", rows: 2, pts: { role: "chip", text: "5/8" } }, { group: "Look and UI", rows: 1, pts: { role: "chip", text: "0/2" } }], area_table: sprSum(Object.keys(area_heads), 2, "group"), area_heads, table: { total: 3 }, rows: [] };
  const html = vm.runInContext(`spgHead(${JSON.stringify(d)})`, ctx);
  assert.match(html, /<a class="tl" href="#projects\/bnb%2Fdemo\/sprint\/v0\.2\.0">previous<\/a> <span class="muted">next<\/span>/, "prev and next are links where there is a neighbour");
  assert.match(html, /<tr class="jr" data-spgroup="group:Engine"/);
  assert.match(html, /<div class="cline">score at the cut:  2\/3<\/div>/, "a head line draws in full, its columns kept");
  // ui.md rule 8: the counts are tiles, the open rows carried once the window is cut.
  assert.match(html, /<div class="kb-card"><div class="kb-tiles roomy"><div class="kb-tile"[^>]*><span class="tl">committed<\/span><span class="tv">3<\/span><\/div>.*<span class="tl">delivered<\/span><span class="tv">2<\/span>.*<span class="tl">carried<\/span><span class="tv">1<\/span>.*<span class="tl">dropped<\/span><span class="tv">0<\/span>.*<span class="tl">interrupts<\/span><span class="tv">1<\/span>/s);
  assert.doesNotMatch(html, /<div class="cline">[^<]*delivered/, "no count in a line");
  assert.match(vm.runInContext(`spgCounts({ state: "open", open: 4 })`, ctx), /<span class="tl">open<\/span><span class="tv">4<\/span>.*<span class="tl">dropped<\/span><span class="tv">-<\/span>/s, "an open window's rows are open; a count not sent is -");
  assert.match(html, /<td class="n">5\/8<\/td>/, "an area's points draw as their chip");
  assert.match(html, /data-spgroup="group:&quot;Look and UI&quot;"/, "a group with spaces is quoted into the query");
  assert.match(html, /<div data-tbl="sb">.*id="spg-area-q"/s, "the rollup is its own shared table, under its own prefix");
});

test("Enter on a row opens its project, and Back shows no list read under the old view", async () => {
  await drawn(list());
  ctx.answers = { "/api/projects?q=menu": list([card({ name: "narrowed" })]), "/api/projects": list(), "/api/projects/demo/page": "not read here" };
  vm.runInContext(`st.views.projects = "q=menu"; refreshProjects();`, ctx);
  await settle(); await settle();
  assert.match(read().cards, /narrowed/);
  const target = { matches: (sel) => sel === "tr[data-open]", dataset: { open: "bnb/demo" } };
  for (const f of box("p-cards").on.keydown) f({ key: "Enter", target });
  assert.equal(vm.runInContext(`pst.open`, ctx), "bnb/demo");
  vm.runInContext(`pGo(null);`, ctx);
  assert.equal(vm.runInContext(`pst.data`, ctx), null, "the filtered answer goes with its view");
  assert.match(box("p-cards").innerHTML, /Reading notes projects/);
  await settle(); await settle();
  assert.equal(vm.runInContext(`pst.data.cards[0].name + pst.viewed`, ctx), "demo");
});

test("a click into a project or Back clears the query; a deep link keeps its own", async () => {
  await drawn(list());
  ctx.answers = { "/api/projects": list(), "/api/projects/demo/page": "not read here" };
  vm.runInContext(`st.views.projects = "q=menu"; pGo("bnb/demo");`, ctx);
  assert.equal(vm.runInContext(`st.views.projects + "|" + st.arg + "|" + pst.open`, ctx), "|bnb/demo|bnb/demo");
  await settle(); await settle();
  vm.runInContext(`st.views.projects = "q=menu"; pGo(null);`, ctx);
  assert.equal(vm.runInContext(`st.views.projects + "|" + st.arg + "|" + pst.open`, ctx), "||null");
  await settle(); await settle();
  ctx.sent = [];
  vm.runInContext(`st.arg = "demo"; st.views.projects = "q=menu"; pDeep();`, ctx);
  await settle(); await settle();
  assert.ok(ctx.sent.some((s) => s.u === "/api/board?q=menu&scope=bnb%2Fdemo"), "the link's view is read");
  assert.equal(vm.runInContext(`st.views.projects`, ctx), "q=menu");
});

test("an opened project's Rows read under its own view, and Back leaves them behind", async () => {
  ctx.sent = [];
  assert.equal((await onBoard("q=menu")).rows.match(/<tr class="jr/g).length, 1, "the view's one row");
  assert.ok(ctx.sent.some((s) => s.u === "/api/board?q=menu&scope=bnb%2Fdemo"), "the project's scope and the view's query");
  ctx.sent = [];
  vm.runInContext(`pGo(null);`, ctx);
  await settle(); await settle();
  assert.ok(!ctx.sent.some((s) => s.u.startsWith("/api/board")), "the list has no rows to read");
  assert.equal(vm.runInContext(`bst.feed`, ctx), null, "the project's rows do not follow");
});

test("Board's head is its title and New row, and no add form is drawn above the tiles (ui.md rule 7)", async () => {
  box("b-new").open = false; // the stub's dialog is shut, so its fields are drawn
  const all = await onBoard();
  assert.match(all.rows, /^<div id="board-head"><div class="kb-phead"><h2 class="sec" id="sec-p-rows">Board<\/h2><div class="kb-pact"><button type="button" class="btn" id="b-refresh">Refresh<\/button><button type="button" class="btn primary" data-dlgopen="b-new">New row<\/button>/,
    "the head comes first, Refresh and its one primary action on it");
  assert.ok(all.rows.indexOf('id="board-head"') < all.rows.indexOf('id="board-tiles"'), "then the tiles (ui.md rule 8)");
  assert.doesNotMatch(all.rows, /id="b-text"|qadd/, "the add form is the dialog's, not the page's");
  assert.match(box("b-new-body").innerHTML, /<label>Row<input id="b-text"[^>]*autofocus><\/label>.*<label>Project<select id="b-proj">/s, "the dialog holds the fields");
});

test("New row opens before the board is read, or when the read fails: its fields are drawn with no projects yet", async () => {
  await onBoard();
  box("b-new").open = false;
  box("b-new-body").innerHTML = "";
  vm.runInContext(`bst.feed = null; bst.controlsKey = "x"; renderBoard();`, ctx);
  assert.match(box("b-new-body").innerHTML, /<input id="b-text"[^>]*>.*<select id="b-proj"><option value="">Pick one<\/option><\/select>/s,
    "a head button with no dialog behind it does nothing when clicked");
});

test("a Rows answer that lands after the project closed is dropped", async () => {
  await onBoard();
  vm.runInContext(`refreshBoard(); pGo(null);`, ctx);
  await settle(); await settle();
  assert.equal(vm.runInContext(`bst.feed`, ctx), null);
});

test("an opened project's Rows hold its rows only, and a stats error is shown, not hidden", async () => {
  const one = await onBoard();
  assert.match(one.rows, /fix the menu/);
  // NEGATIVE CONTROL: another project's row and the Focus count are the Tasks tab's.
  assert.doesNotMatch(one.rows, /water the beds|href="#daily"/);
  assert.match(draw(list([], { errors: ["notes projects failed"] })).cards, /kb-card err">notes projects failed/);
});

test("the board draws the page the server sends with its pager, a click opens the page's row, and a view with nothing says so", async () => {
  await onBoard();
  ctx.input = Array.from({ length: 5 }, (_, i) => ({ ...rows[0], raw: "- [ ] r" + (30 + i), text: "r" + (30 + i), title: { role: "title", text: "r" + (30 + i) }, summary: { role: "sub", text: "" } }));
  vm.runInContext(`bst.feed = { ...bst.feed, rows: input, table: { ...bst.feed.table, shown: 35, total: 35, pager: { page: 2, pages: 2, per: 30 }, links: input.map((r) => ({ id: "#projects/rows/" + r.text })) } }; bst.render();`, ctx);
  assert.match(read().rows, /<td>ui<\/td><td class="btitle"><div class="bt">r34</);
  assert.match(read().rows, /<span class="muted" aria-live="polite">rows 31-35 of 35<\/span>/);
  assert.doesNotMatch(read().rows, /data-all|\+\d+ more/);
  ctx.location = { hash: "" };
  click("b-root", {}, "4");
  assert.equal(ctx.location.hash, "#projects/rows/r34", "the line index is into the page sent");
  vm.runInContext(`bst.feed = { ...bst.feed, rows: [], table: { ...bst.feed.table, shown: 0 } }; bst.render();`, ctx);
  assert.match(read().rows, /<div class="kb-card muted" data-pnone>No row on all\.<\/div>/, "on all with no search there is nothing to clear (table.test covers Show all)");
});

test("the epics chip lists epics with their open and done rows as a link to those rows, and the task rows keep their epic cell", async () => {
  await onBoard("s=epics");
  const epic = { ...rows[0], owner: "human", priority: "high", section: "epics", label: "EPICS (1)", type: "epic", area: "menu", id: "demo-1", raw: "- [ ] epic(menu): the menu", text: "epic(menu): the menu", title: { role: "title", text: "the menu" }, summary: { role: "sub", text: "" }, children: { open: 12, done: 4 } };
  const cols = ["section", "type", "area", "title", "epic", "priority", "state", "when", "project", "owner", "id", "version", "size", "tier", "since", "text", "profile", "tag", "rows"];
  ctx.input = { rows: [epic], table: { ...tableOf("", 1, [epic]), state: "epics", columns: cols.map((key) => ({ key, sort: "", next_sort: key, next_dir: "desc" })), links: [{ rows: "#tasks?q=tag:=of/demo-1" }] } };
  vm.runInContext(`bst.feed = { ...bst.feed, rows: input.rows, table: input.table }; bst.render();`, ctx);
  const html = read().rows;
  assert.match(html, /<a class="tl" href="#tasks\?q=tag:=of\/demo-1">12 open \/ 4 done<\/a>/, "the count opens the epic's rows");
  assert.match(html, /<th[^>]*data-label="epic".*<th[^>]*data-label="rows".*<th[^>]*data-label="priority".*<th[^>]*data-label="project".*<th[^>]*data-label="id"/s, "the head runs epic, rows, priority, project, id");
  assert.doesNotMatch(html, /data-label="(section|owner|when)"|no epic/, "an epic has no section, and is under none");
  // The default chip draws tasks: a task under an epic links up to it, one under none says so.
  const task = { ...rows[0], parent: "demo-1", epic: "the menu" };
  ctx.input = { rows: [task, rows[1]], table: { ...tableOf("", 2, [task, rows[1]]), links: [{ epic: "#tasks?q=id:=demo-1" }, {}] } };
  vm.runInContext(`bst.feed = { ...bst.feed, rows: input.rows, table: input.table }; bst.render();`, ctx);
  const tasks = read().rows;
  assert.match(tasks, /<a class="tl" href="#tasks\?q=id:=demo-1">the menu<\/a>/);
  assert.match(tasks, /<span class="muted">no epic<\/span>/);
  assert.doesNotMatch(tasks, /data-label="rows"/);
});

test("the tree chip steps each title in by its depth, and the owner cell says who does the row", async () => {
  await onBoard("s=tree");
  const epic = { ...rows[1], owner: "human", section: "epics", id: "demo-1", depth: 0, title: { role: "title", text: "the menu" } };
  const story = { ...rows[0], owner: "agent", id: "demo-2", depth: 1, parent: "demo-1", epic: "the menu" };
  const sub = { ...rows[0], owner: "human", id: "demo-3", depth: 2, parent: "demo-2", title: { role: "title", text: "a subtask" } };
  const tree = [epic, story, sub];
  ctx.input = { rows: tree, table: { ...tableOf("", 3, tree), state: "tree", links: [{}, {}, {}] } };
  vm.runInContext(`bst.feed = { ...bst.feed, rows: input.rows, table: input.table }; bst.render();`, ctx);
  const html = read().rows;
  // NEGATIVE CONTROL: a root (depth 0, which board.rs also sends under a picked sort) is not stepped in.
  assert.match(html, /<td class="btitle"><div class="bt">the menu</, "a root is not stepped in");
  assert.match(html, /<td class="btitle" style="--d:1"><div class="bt">fix the menu</);
  assert.match(html, /<td class="btitle" style="--d:2"><div class="bt">a subtask</);
  const sub_line = html.split("<tr").find((r) => r.includes("a subtask"));
  assert.match(sub_line, /<td>demo<\/td><td>human<\/td>/, "the owner, not the agent sheet the row sits on");
});

test("the strip is the list, Sprints and Deliverables; a count is a total once read, never amber", async () => {
  vm.runInContext(`QUERY.delete("/api/projects"); pCount.sprints = null; pCount.deliverables = null;`, ctx);
  draw(list());
  const strip = () => box("p-strip").innerHTML;
  assert.match(strip(), /data-itab="list" class="on"[^>]*>Projects<.*data-itab="sprints" class=""[^>]*>Sprints<.*data-itab="deliverables" class=""[^>]*>Deliverables</s);
  assert.doesNotMatch(strip(), /data-itab="all"|>Board</, "every project's rows are the Tasks tab");
  assert.doesNotMatch(strip(), /span|warn/, "nothing read, nothing counted");
  ctx.answers = { "/api/projects/demo/page": "not read here" };
  vm.runInContext(`pst.data = ${JSON.stringify(list())}; pOpen("bnb/demo");`, ctx);
  assert.equal(strip(), "", "an opened project has its own strip");
  vm.runInContext(`pGo(null);`, ctx);
});

test("a strip click reads only the inner tab it shows, and leaves the old one's view behind", async () => {
  await drawn(list());
  ctx.answers = { "/api/deliverables": deliv(), "/api/projects": list() };
  ctx.sent = [];
  vm.runInContext(`st.views.projects = "q=menu"; innerGo("projects", "deliverables");`, ctx);
  await settle(); await settle();
  assert.equal(vm.runInContext(`st.arg + "|" + st.views.projects`, ctx), "deliverables|");
  assert.deepEqual(ctx.sent.map((s) => s.u), ["/api/deliverables"]);
  assert.match(box("p-strip").innerHTML, /data-itab="deliverables" class="on"[^>]*>Deliverables <span class="muted">2<\/span>/);
});

test("a repaint with the same counts flips the strip's marks in place, so its focus stays", async () => {
  await drawn(list());
  vm.runInContext(`pCount.deliverables = 2; pCount.sprints = null; pStripPaint();`, ctx);
  const strip = box("p-strip");
  strip.innerHTML = "the strip in use";
  vm.runInContext(`renderProjects()`, ctx);
  assert.equal(strip.innerHTML, "the strip in use", "same counts, no rebuild");
  // A count that changes rebuilds it, and the button that had focus gets it back.
  let focused = null;
  strip.querySelector = (sel) => ({ focus() { focused = sel; } });
  ctx.document.activeElement = { dataset: { itab: "deliverables" } };
  strip.contains = () => true;
  vm.runInContext(`pCountSet("deliverables", 7)`, ctx);
  ctx.document.activeElement = undefined;
  delete strip.contains; delete strip.querySelector;
  assert.match(strip.innerHTML, /Deliverables <span class="muted">7<\/span>/);
  assert.equal(focused, '[data-itab="deliverables"]');
});

test("each inner tab keeps its own view: the Sprints search is back after a look at Deliverables", async () => {
  await drawn(list());
  ctx.answers = { "/api/deliverables": deliv(), "/api/projects": list(), "/api/sprints": sprAnswer([sprRow({})], sprLastOf([])), "/api/sprints?swq=project%3Alate": sprAnswer([], sprLastOf([])) };
  vm.runInContext(`innerGo("projects", "sprints");`, ctx);
  await settle(); await settle();
  vm.runInContext(`setQuery("swq=project:late"); innerGo("projects", "deliverables");`, ctx);
  await settle(); await settle();
  assert.equal(vm.runInContext(`st.views.projects`, ctx), "", "Deliverables has its own view");
  ctx.sent = [];
  vm.runInContext(`innerGo("projects", "sprints");`, ctx);
  await settle(); await settle();
  assert.equal(vm.runInContext(`st.views.projects`, ctx), "swq=project:late");
  assert.ok(ctx.sent.some((s) => s.u === "/api/sprints?swq=project%3Alate"), JSON.stringify(ctx.sent));
  vm.runInContext(`setQuery(""); innerGo("projects", "list");`, ctx);
  await settle(); await settle();
});

test("an inner tab reached from an open project with no query of its own leaves the project's search behind", async () => {
  ctx.answers = { "/api/projects": list(), "/api/projects/demo/page": "not read here", "/api/deliverables": deliv() };
  vm.runInContext(`st.tab = "projects"; pst.data = ${JSON.stringify(list())}; pGo("bnb/demo"); setQuery("q=menu"); renderProjects();`, ctx);
  await settle(); await settle();
  ctx.sent = [];
  vm.runInContext(`setTab("projects", "deliverables");`, ctx);
  await settle(); await settle();
  assert.equal(vm.runInContext(`(pst.open) + "|" + st.views.projects`, ctx), "null|");
  assert.ok(!ctx.sent.some((s) => s.u.includes("q=menu")), JSON.stringify(ctx.sent));
  vm.runInContext(`setTab("projects", "list");`, ctx);
  await settle(); await settle();
});

// The Summary hub_core::table sends beside the Deliverables rows.
const deliv = (o = {}) => {
  const rows = [
    { project: "demo", profile: "bnb", id: "de-9", title: sh("Menus <fast>"), system: "ui", done: 3, total: 4, percent: 75, done_says: shown("chip", "75% 3/4"), step: "rows", brief_says: shown("chip", "yes"), plan_says: shown("chip", "2/7"), prs: 3, left: 1 },
    { project: "garden", profile: "personal", id: "ga-1", title: sh("Water"), system: "save", done: 2, total: 2, percent: 100, done_says: shown("chip", "100% 2/2"), step: "landed", brief_says: shown("chip", "no"), plan_says: shown("note", ""), prs: 0, left: 0 },
  ];
  return {
    rows, verify: 1, says: "Deliverables (2 open, 1 ready to verify)",
    coverage_says: sh("Coverage: 74 linked / 79 open rows (94%)"), no_epic_says: sh("no feature epic: home-config"),
    table: {
      q: "", state: "", sort: "", dir: "desc", total: 2, shown: 2,
      states: [{ name: "all", n: 2 }, { name: "verify", n: 1 }],
      columns: ["project", "epic", "sys", "step", "brief", "plan", "done", "prs", "left"].map((key) => ({ key, sort: "", next_sort: key, next_dir: "desc" })),
      facets: [{ key: "sys", on: [], clear: "", values: [{ value: "ui", n: 1, pct: 50, on: false, q: "sys:ui" }] }],
    },
    ...o,
  };
};
const drawDeliv = async (d) => {
  ctx.answers = { "/api/deliverables": d, "/api/projects": list() };
  vm.runInContext(`st.tab = "projects"; st.arg = "deliverables"; st.views.projects = ""; pst.open = null; dst.data = null; dst.err = null; dst.refresh();`, ctx);
  await settle(); await settle();
  return box("p-deliv").innerHTML;
};

test("Deliverables is its own inner tab's table: the head, one row per epic, then the coverage line", async () => {
  const html = await drawDeliv(deliv());
  assert.match(html, /^<div data-tbl="d"><div id="p-del-head"><div class="kb-phead"><h2 class="sec" id="sec-deliverables">Deliverables <span class="n">2<\/span><\/h2>/, "a plain head: no guessed date hues it");
  assert.match(html, /id="p-del-tiles".*id="p-del-q"/s);
  assert.match(html, /data-ts="verify"><span class="tl">verify<\/span><span class="tv">1<\/span>/, "verify is a tile; the plain all is not drawn (tblTiles)");
  assert.match(html, /data-tsort="project".*data-tsort="epic".*data-tsort="sys".*data-tsort="step".*data-tsort="brief".*data-tsort="plan".*data-tsort="done".*data-tsort="prs".*data-tsort="left"/s);
  assert.match(html, /no feature epic: home-config<\/div>/);
  assert.match(html, /<tr class="jr" tabindex="0" data-open="bnb\/demo" data-epic="de-9" data-sys="ui"><td>demo<\/td><td class="wrap" title="de-9">Menus &lt;fast&gt;<\/td><td>ui<\/td><td title="[^"]*">rows<\/td><td>yes<\/td><td class="n" title="plan phases ticked of all">2\/7<\/td><td class="n" title="3 of 4 rows done; the percent is by size">75% 3\/4<\/td><td class="n" title="PRs on the epic's rows">3<\/td><td class="n" title="rows not done yet">1<\/td><\/tr>/);
  assert.match(html, /<td>save<\/td>.*<td class="n" title="rows not done yet">0<\/td><\/tr>/s, "an epic with every row done shows 0 left");
  assert.match(html, /Coverage: 74 linked \/ 79 open rows \(94%\)<div class="c1 wide" title="no feature epic: home-config">/);
  assert.doesNotMatch(await drawDeliv(deliv({ no_epic_says: null })), /no feature epic/, "none to name, no line");
});

test("the Deliverables view keys are d-prefixed, so the project list keeps the plain ones", async () => {
  await drawDeliv(deliv());
  ctx.answers = { "/api/deliverables?dq=sys%3Aui": deliv({ rows: [deliv().rows[0]] }) };
  ctx.sent = [];
  const target = { dataset: { tsearch: "" }, value: "sys:ui", closest: (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "d" } } : null) };
  for (const f of box("p-deliv").on.input) f({ type: "input", target });
  typed();
  assert.equal(vm.runInContext(`st.views.projects`, ctx), "dq=sys%3Aui");
  await settle(); await settle();
  assert.ok(ctx.sent.some((s) => s.u === "/api/deliverables?dq=sys%3Aui"));
  assert.ok(!ctx.sent.some((s) => s.u.startsWith("/api/projects?")), "the list's view is not the deliverables'");
});

test("a Deliverables row opens its project's Deliverables searched to its epic", async () => {
  await drawDeliv(deliv());
  ctx.answers = { "/api/projects": list(), "/api/projects/demo/page": "not read here" };
  const o = { dataset: { open: "bnb/demo", epic: "de-9", sys: "ui" } };
  const target = { id: "", dataset: {}, closest: (sel) => (sel === "[data-open]" ? o : null) };
  for (const f of box("projects").on.click) f({ type: "click", target });
  assert.equal(vm.runInContext(`pst.open + "|" + pst.inner + "|" + st.arg + "|" + st.views.projects`, ctx), "bnb/demo|deliverables|bnb/demo/deliverables|dq=de-9");
});

test("a failed Deliverables read says so and never shows an empty table; one after a good read says so above the rows kept", async () => {
  ctx.answers = { "/api/deliverables": "fleet-bench: not found", "/api/projects": list() };
  // The last test's reads land first: a scoped Deliverables read out would answer into this one.
  for (let i = 0; i < 6; i++) await settle();
  await vm.runInContext(`QUERY.delete("/api/deliverables"); st.tab = "projects"; st.arg = "deliverables"; st.views.projects = ""; pst.open = null; dst.data = null; dst.err = null; dst.refresh();`, ctx);
  const html = box("p-deliv").innerHTML;
  assert.match(html, /class="kb-card err".*fleet-bench: not found/);
  assert.doesNotMatch(html, /<table/);
  await drawDeliv(deliv());
  ctx.answers["/api/deliverables"] = "fleet-bench: not found";
  await vm.runInContext(`dst.refresh();`, ctx);
  const kept = box("p-deliv").innerHTML;
  assert.match(kept, /class="kb-card err">Last read kept[^<]*fleet-bench: not found.*<table/s, "the error sits above the rows the last good read gave");
});

test("a page read that gets no answer says agent-web did not answer, never a bare network error", async () => {
  ctx.answers["/api/projects/game/page?x=1"] = new TypeError("NetworkError when attempting to fetch resource.");
  await assert.rejects(vm.runInContext('api("/api/projects/game/page?x=1")', ctx),
    { message: "agent-web did not answer /api/projects/game/page (NetworkError when attempting to fetch resource.). It may be restarting: retry in a few seconds." });
  const abort = Object.assign(new Error("aborted"), { name: "AbortError" });
  ctx.answers["/api/projects/game/page?x=1"] = abort;
  await assert.rejects(vm.runInContext('api("/api/projects/game/page?x=1")', ctx), (e) => e === abort);
  delete ctx.answers["/api/projects/game/page?x=1"];
});

// Ladder: hub_core::stages::page's two pages (/api/stages, /api/stages/requirements), as the server
// sends them (hub_core::view's JSON). What each row and tile says is tested in Rust; this checks the
// wiring: the page head, where a row opens, the reads.
const vrun = (text, tone = "plain") => ({ text: shown("note", text), tone });
const vsum = (keys, n, states = [{ name: "all", n }]) => ({ q: "", state: "", sort: "", dir: "desc", total: n, shown: n, states, facets: [],
  columns: keys.map((key) => ({ key, sort: null, next_sort: key, next_dir: "desc" })) });
const vtable = (pre, id, name, keys, rows, o = {}) => ({ kind: "table", pre, id, hint: "search", head: { name: shown("title", name), count: String(rows.length), tone: o.tone || "plain" },
  cols: keys.map((key) => ({ key, name: key })), rows, view: vsum(keys, rows.length, o.states), ...(o.empty ? { empty: shown("note", o.empty) } : {}) });
const LAD_KEYS = ["project", "type", "stage", "next", "met", "failing", "filed"];
const ladRow = (key, fail) => ({ key, cells: [{ v: key.split("/")[1], href: `#projects/${encodeURIComponent(key + "/stage")}` }, { v: "game" }, { v: "dev" }, { v: "alpha" }, { v: "3/5" },
  { v: String(fail), tone: fail ? "bad" : "plain", more: fail ? [vrun("4 todo", "dim")] : [] }, { v: "2/1" }] });
const ladder = (o = {}) => ({ failing: o.failing ?? 1, page: [{ id: "stages", parts: [
  { kind: "tiles", tiles: [{ label: shown("name", "GATE"), value: shown("name", "warn"), hue: "c-other", tone: "warn", sub: [vrun("report only until 2026-11-19 (in 6 days)", "dim")] }] },
  { kind: "line", runs: [vrun("Read from", "dim"), vrun("stages.md")] },
  vtable("l", "p-lad", "Projects by stage", LAD_KEYS, o.rows || [ladRow("bnb/busy", 2), ladRow("personal/odd", 0)], { tone: (o.failing ?? 1) ? "bad" : "plain", states: [{ name: "all", n: 2 }, { name: "failing", n: 1 }] }),
] }] });
const reqs = () => ({ page: [{ id: "requirements", parts: [
  vtable("r", "p-req", "Requirements", ["stage", "applies", "requirement", "check", "by"],
    [{ cells: [{ v: "dev" }, { v: "base" }, { v: "CI runs on <every> PR" }, { v: "test", tip: "`ci-green`" }, { v: "fix-ci" }] }]),
] }] });
const drawLadder = async (l) => {
  ctx.answers = { "/api/stages": l, "/api/stages/requirements": reqs(), "/api/projects": list() };
  vm.runInContext(`pCount.ladder = null; st.tab = "projects"; st.arg = "ladder"; st.views.projects = ""; pst.open = null; ladst.data = null; reqst.data = null; queryStale("/api/stages"); queryStale("/api/stages/requirements"); renderProjects(); pRead();`, ctx);
  await settle(); await settle();
  return { stages: box("p-lstages").innerHTML, reqs: box("p-lreqs").innerHTML };
};
// A click on the row `key` inside the box `id` (projects.js's click handler).
const clickRow = (id, key) => {
  const tr = { id: "", dataset: { key }, closest: (sel) => (sel.includes(" tr[data-key]") ? tr : sel === `#${id}` ? {} : null) };
  for (const f of box("projects").on.click) f({ type: "click", target: tr, preventDefault() {} });
};

test("Ladder: the page head over hub-core's tiles, Projects by stage and the Requirements, the strip counting what fails", async () => {
  const { stages, reqs: r } = await drawLadder(ladder());
  assert.match(stages, /^<div id="p-lad-head"><div class="kb-phead"><h2 class="sec">Ladder<\/h2><\/div>/, "the page head, then hub-core's parts");
  assert.match(stages, /<span class="tl">GATE<\/span><span class="tv">warn<\/span>/, "the gate is a state tile");
  assert.match(stages, /Read from.*stages\.md/s);
  assert.match(stages, /<h3 class="sec bad">Projects by stage <span class="n">2<\/span>/, "a failing project reddens the head");
  assert.match(stages, /<tr class="click" data-key="bnb\/busy"><td><a href="#projects\/bnb%2Fbusy%2Fstage">busy<\/a><\/td>/, "a project opens its Stage page");
  assert.match(box("p-strip").innerHTML, /data-itab="ladder" class="on"[^>]*>Ladder <span class="muted">1<\/span>/);
  assert.match(r, /Requirements <span class="n">1<\/span>/);
  assert.match(r, /CI runs on &lt;every&gt; PR/);
  // NEGATIVE CONTROL: nothing failing, a plain head and a zero on the strip.
  const calm = await drawLadder(ladder({ failing: 0, rows: [ladRow("bnb/busy", 0)] }));
  assert.match(calm.stages, /<h3 class="sec">Projects by stage/);
  assert.match(box("p-strip").innerHTML, /data-itab="ladder" class="on"[^>]*>Ladder <span class="muted">0<\/span>/);
});

test("Ladder: a project row opens its Stage page; a new stages.json re-reads both tables only while they show", async () => {
  await drawLadder(ladder());
  ctx.sent = [];
  vm.runInContext(`TABS.projects.onEvent({ kind: "stages" });`, ctx);
  await settle(); await settle();
  assert.deepEqual(ctx.sent.map((s) => s.u).sort(), ["/api/stages", "/api/stages/requirements"]);
  ctx.answers["/api/projects/busy/page"] = "not read here";
  clickRow("p-lstages", "bnb/busy");
  assert.equal(vm.runInContext(`st.arg`, ctx), "bnb/busy/stage");
  ctx.sent = [];
  vm.runInContext(`TABS.projects.onEvent({ kind: "stages" });`, ctx);
  await settle();
  assert.ok(!ctx.sent.some((s) => s.u.startsWith("/api/stages")), "hidden, the ladder is not read");
  vm.runInContext(`pGo(null);`, ctx);
});

// A display::Shown as the page sends it.
const sh = (text) => ({ role: "note", text });
// hub_core::departments for one product, as /api/projects/{key}/departments sends it.
const dept = (id, title, o = {}) => ({ id, title: sh(title), question: shown("sub", `Is ${title} in hand?`), cell: "off", due_at: null, required: false, needs: [], numbers: [], numbers_says: sh("no kb_project_number series for it"), pipes: [], checks: [], grafana: null, outbound: [], outbound_says: sh(""), ...o });
const depts = () => ({
  says: "",
  product: {
    profile: "bnb", name: "demo", stage: "beta", type: "game", stage_rank: 3,
    depts: [dept("analytics", "Analytics"), dept("marketing", "Marketing", {
        cell: "amber", needs: [{ level: "warn", says: sh("post \"devlog\" on reddit has waited 9 days on your review (ask Ab12Cd)") }],
        outbound: [{ id: "261115-aaaaaa", channel: "reddit", kind: "post", title: shown("title", "devlog"), state: "review", verdict: "", reviewed_by: "", url: "", created: 1794700000, sent: null, results: sh("") },
          { id: "261114-bbbbbb", channel: "bluesky", kind: "mockup", title: shown("title", "clip"), state: "sent", verdict: "hand", reviewed_by: "human", url: "https://bsky.app/x", created: 1794600000, sent: 1794650000, results: sh("9 wishlist adds 7d, so far to 2026-11-16") }],
      }),
      dept("legal", "Legal", {
        cell: "red", required: true, due_at: "beta",
        needs: [{ level: "bad", says: sh("privacy policy: no privacyUrl in game.json") }],
        checks: [{ item: shown("name", "privacy policy"), state: "gap", level: "bad", says: sh("no privacyUrl in game.json"), evidence: "game.json" },
          { item: shown("name", "support URL"), state: "ok", level: "ok", says: sh("answers 200"), evidence: "https://example.com/support" }],
        numbers: [{ metric: "reviews", value: 3, says: sh("3 store reviews") }], grafana: "https://grafana.example/d/kb-project?var-project=demo",
        pipes: [{ source: "store-reviews", kind: "runner", record: "~/.agent/state/store-reviews", shared: true, found: "missing", last: null, last_says: sh("never ran"), verdict: "", level: "warn" }],
      }),
      dept("support", "Support"), dept("money", "Money")],
  },
  // Product::open_needs: each department's needs that are not ok.
  dept_needs: { marketing: 1, legal: 1 },
  dept_total: 2,
  // Product::need_groups over the depts above: red first.
  need_groups: [
    { kind: "dept:legal", says: shown("note", "Legal: 1"), items: [shown("note", "privacy policy: no privacyUrl in game.json")] },
    { kind: "dept:marketing", says: shown("note", "Marketing: 1"), items: [shown("note", "post \"devlog\" on reddit has waited 9 days on your review (ask Ab12Cd)")] },
  ],
});
const DEPT_API = "/api/projects/bnb%2Fdemo/departments";

test("a project's page has the work tabs, then one Departments tab with a chip per department its card names, their needs on Overview, and Legal says what is missing", async () => {
  // A list read an earlier test left in flight lands first, so it cannot replace this card.
  await settle(); await settle();
  ctx.answers = { "/api/projects/demo/page": { ...page, need_count: 7 }, [DEPT_API]: depts() };
  draw(list([card({ dept_tabs: ["analytics", "marketing", "legal", "support", "money"] })]), "bnb/demo");
  await settle(); await settle();
  const { head, pane } = read();
  assert.match(head, /data-ptab="overview"[^>]*>Overview <span class="pill warn">7<\/span><\/button><button[^>]*data-ptab="sprint"[^>]*>Sprint<\/button><button[^>]*data-ptab="rows"[^>]*>Board[^<]*(<span[^>]*>[^<]*<\/span>)?<\/button><button[^>]*data-ptab="deliverables".*data-ptab="stage".*data-ptab="activity"[^>]*>Activity<\/button><button[^>]*data-ptab="knowledge"[^>]*>Knowledge<\/button><button[^>]*data-ptab="departments"[^>]*>Departments <span class="pill warn">2<\/span><\/button><\/div>$/, "Overview, the work tabs, then one Departments tab counting the departments' needs");
  assert.doesNotMatch(head, /data-ptab="(product|engineering|ops|design|analytics|marketing|legal|support|money)"|isep/, "a department is a chip, not a tab");
  const over = pinOf(pane, "overview");
  assert.match(over, /id="sec-p-needs">Needs you <span class="n">7<\/span>/, "the page's 5 needs and the departments' 2");
  assert.match(over, /<b>Legal: 1<\/b> <a href="#" data-pgo="departments\/legal">open Legal<\/a>.*<b>Marketing: 1<\/b> <a href="#" data-pgo="departments\/marketing">open Marketing<\/a>/s, "each department with needs is a fold linking to its tab, red first");
  assert.doesNotMatch(over, /departments (not read|: reading)/, "a read product leaves no note");
  const dp = pinOf(pane, "departments");
  assert.match(dp, /^<div data-pin="departments" hidden><h2 class="sec" id="sec-p-departments">Departments <span class="n">2<\/span><\/h2><div class="dchips"><div class="seg fseg istrip kb-scroll" role="tablist"><button role="tab" data-pdept="analytics" class="on"[^>]*>Analytics<\/button><button[^>]*data-pdept="marketing"[^>]*>Marketing <span class="pill warn">1<\/span><\/button><button[^>]*data-pdept="legal"[^>]*>Legal <span class="pill warn">1<\/span><\/button><button[^>]*data-pdept="support"[^>]*>Support<\/button><button[^>]*data-pdept="money"[^>]*>Money<\/button><\/div><\/div>/, "one chip per department the card names, the first open");
  const chip = (id) => dp.match(new RegExp(`<div data-pdp="${id}"[^>]*>.*?(?=<div data-pdp="|$)`, "s"))[0];
  const legal = chip("legal");
  assert.match(legal, /^<div data-pdp="legal" hidden><div class="muted qstats">Is Legal in hand\?<\/div>/);
  assert.match(legal, /<h2 class="sec bad" id="sec-p-legal-needs">Needs you <span class="n">1<\/span><\/h2><div class="kb-card"><div class="bad">privacy policy: no privacyUrl in game.json<\/div>/);
  assert.match(legal, /id="sec-p-legal-checks">Checklist <span class="n">1 of 2<\/span><\/h2><div data-plist="checks"><\/div>/, "the checklist is the shared table's");
  assert.match(legal, /id="sec-p-legal-numbers">Numbers <span class="n">1<\/span><\/h2><div class="kb-card"><div class="kb-tiles roomy"><div class="kb-tile"[^>]*><span class="tl">reviews<\/span><span class="tv">3 store reviews<\/span><\/div><\/div><div class="cline">.*trends in Grafana/s, "each number a tile, its metric the label");
  assert.match(legal, /id="sec-p-legal-pipes">Pipelines <span class="n">1<\/span><\/h2><div data-plist="pipes"><\/div>/, "the pipelines are the shared table's");
  assert.match(chip("analytics"), /^<div data-pdp="analytics"><div class="muted qstats">.*<div class="kb-card muted">Nothing\.<\/div>.*no kb_project_number series for it.*No pipeline in departments.tsv feeds Analytics\./s, "an empty department says so, section by section");
  const mk = chip("marketing");
  assert.match(mk, /id="sec-p-marketing-needs">Needs you <span class="n">1<\/span><\/h2><div class="kb-card"><div class="[^"]*warn[^"]*">post &quot;devlog&quot; on reddit has waited 9 days on your review/, "a stale review is an amber need");
  assert.match(mk, /id="sec-p-marketing-outbound">Outbound <span class="n">1 sent in 30d<\/span><\/h2><div data-plist="outbound"><\/div>/, "the ledger lists its items");
  const mkDept = depts().product.depts.find((d) => d.id === "marketing"), lgDept = depts().product.depts.find((d) => d.id === "legal");
  const DL = "/api/projects/bnb%2Fdemo/lists/";
  Object.assign(ctx.answers, {
    [DL + "outbound?dept=marketing"]: plist(["when", "channel", "kind", "item", "review", "state", "result"], mkDept.outbound),
    [DL + "checks?dept=legal"]: plist(["item", "state", "says", "evidence"], lgDept.checks),
    [DL + "pipes?dept=legal"]: plist(["source", "kind", "for", "last", "verdict", "record"], lgDept.pipes),
  });
  ctx.sent = [];
  vm.runInContext(`pInner("departments/legal")`, ctx);
  await settle(); await settle();
  assert.ok(ctx.sent.some((s) => s.u === DL + "checks?dept=legal"), "a department's list is read for the chip that shows");
  assert.match(box("p-l-checks").innerHTML, /<td><span class="cchip state bad">Gap<\/span><\/td>.*<a class="tl" href="https:\/\/example.com\/support" target="_blank"/s, "a required gap is red, a probed URL its evidence");
  assert.match(box("p-l-pipes").innerHTML, /every product.*<td class="warn">never ran<\/td>/s, "a shared pipeline missing here is amber");
  vm.runInContext(`pInner("departments/marketing")`, ctx);
  await settle(); await settle();
  assert.match(box("p-l-outbound").innerHTML, /<td>reddit<\/td><td>post<\/td><td class="wrap">devlog <span class="muted">261115-aaaaaa<\/span><\/td><td>-<\/td><td><span class="cchip state warn">Review<\/span><\/td><td>-<\/td>.*<a class="tl" href="https:\/\/bsky.app\/x"[^>]*>clip<\/a>.*<td>hand by human<\/td><td><span class="cchip state ok">Sent<\/span><\/td><td>9 wishlist adds 7d, so far to 2026-11-16<\/td>/s, "open items and sends, a send linked to its post and its numbers");
  assert.match(mk, /sec-p-marketing-needs.*sec-p-marketing-outbound.*sec-p-marketing-numbers/s, "Outbound sits under Needs you");
  // The retired inner id lands on Deliverables, in the URL too.
  vm.runInContext(`pInner("build")`, ctx);
  assert.equal(vm.runInContext(`pst.inner + "|" + st.arg`, ctx), "deliverables|bnb/demo/deliverables");
  assert.deepEqual(JSON.parse(vm.runInContext(`JSON.stringify(pSplit("bnb/demo/build"))`, ctx)), { key: "bnb/demo", inner: "deliverables", dept: "", sprint: "" });
  // A chip is in the URL; an old department id lands on Departments under that chip, a chip the card lacks on its first.
  vm.runInContext(`pInner("departments/legal")`, ctx);
  assert.equal(vm.runInContext(`pst.inner + "|" + pst.dept + "|" + st.arg`, ctx), "departments|legal|bnb/demo/departments/legal");
  vm.runInContext(`pInner("marketing")`, ctx);
  assert.equal(vm.runInContext(`pst.inner + "|" + pst.dept`, ctx), "departments|marketing");
  vm.runInContext(`pInner("departments/design")`, ctx);
  assert.equal(vm.runInContext(`pst.dept`, ctx), "analytics", "design is not this card's: its first chip");
  for (const [arg, want] of [["bnb/demo/departments/legal", { key: "bnb/demo", inner: "departments", dept: "legal", sprint: "" }], ["bnb/demo/legal", { key: "bnb/demo", inner: "departments", dept: "legal", sprint: "" }], ["bnb/demo/departments", { key: "bnb/demo", inner: "departments", dept: "", sprint: "" }]]) {
    assert.deepEqual(JSON.parse(vm.runInContext(`JSON.stringify(pSplit(${JSON.stringify(arg)}))`, ctx)), want, arg);
  }
  vm.runInContext(`pGo(null);`, ctx);
});

test("an infra project gets the engineering and ops chips only, and a chip it lacks lands on its first", async () => {
  await settle(); await settle();
  const infra = card({ dept_tabs: ["engineering", "ops"] });
  // The departments read within the stale time are memory's: this card's answer is a new read.
  vm.runInContext(`QUERY.delete(${JSON.stringify(DEPT_API)})`, ctx);
  ctx.answers = {
    "/api/projects/demo/page": page, "/api/projects": list([infra]),
    [DEPT_API]: { says: "", product: { profile: "bnb", name: "demo", stage: "beta", type: "infra", stage_rank: 3, depts: [dept("engineering", "Engineering"), dept("ops", "Ops")] } },
  };
  ctx.sent = [];
  draw(list([infra]), "bnb/demo");
  await settle(); await settle();
  const { head, pane } = read();
  assert.match(head, /data-ptab="departments"/);
  const depts = pinOf(pane, "departments");
  assert.match(depts, /data-pdept="engineering"[^>]*>Engineering<\/button><button[^>]*data-pdept="ops"[^>]*>Ops<\/button><\/div>/);
  assert.doesNotMatch(depts, /data-pdept="(product|design|analytics|marketing|legal|support|money)"/);
  assert.match(depts, /<div data-pdp="engineering"><div class="muted qstats">Is Engineering in hand\?/);
  vm.runInContext(`pInner("legal")`, ctx);
  assert.equal(vm.runInContext(`pst.inner + "|" + pst.dept + "|" + st.arg`, ctx), "departments|engineering|bnb/demo/departments/engineering");
  vm.runInContext(`pGo(null);`, ctx);
});

test("a project with no type has no department tabs and reads no departments", async () => {
  await settle(); await settle();
  ctx.answers = { "/api/projects/demo/page": page, "/api/projects": list([card()]) };
  ctx.sent = [];
  draw(list([card()]), "bnb/demo");
  await settle();
  const { head } = read();
  assert.doesNotMatch(head, /data-ptab="(departments|product|engineering|ops|design|analytics|marketing|legal|support|money)"|isep/);
  vm.runInContext(`pInner("legal")`, ctx);
  assert.equal(vm.runInContext(`pst.inner + "|" + st.arg`, ctx), "overview|bnb/demo", "an untyped project has no Departments: Overview");
  assert.ok(!ctx.sent.some((s) => s.u.includes("/departments")), "an untyped project reads no departments");
  assert.doesNotMatch(pinOf(read().pane, "overview"), /departments/, "nor waits on them");
  vm.runInContext(`pGo(null);`, ctx);
});

test("a typed project's Overview says when its departments are not read, so a failed read is not a clean list", async () => {
  await settle(); await settle();
  const typed = card({ dept_tabs: ["legal"] });
  vm.runInContext(`QUERY.delete(${JSON.stringify(DEPT_API)})`, ctx);
  ctx.answers = { "/api/projects/demo/page": page, "/api/projects": list([typed]), [DEPT_API]: new TypeError("NetworkError when attempting to fetch resource.") };
  draw(list([typed]), "bnb/demo");
  await settle(); await settle();
  assert.match(pinOf(read().pane, "overview"), /<div class="muted">departments not read: agent-web did not answer \/api\/projects\/bnb%2Fdemo\/departments \(NetworkError[^<]*<\/div><\/div>/, "the note closes Needs you");
  vm.runInContext(`pGo(null);`, ctx);
});

test("the list's project names are links to their pages, and a click on one is left to the link", () => {
  const t = listTable([card()], 1, { links: [{ project: "#projects/bnb%2Fdemo" }] });
  const { cards } = draw(list([card()], { table: t }));
  assert.match(cards, /<tr class="jr" tabindex="0" data-open="bnb\/demo"><td><a class="tl" href="#projects\/bnb%2Fdemo">demo<\/a><\/td>/);
  const a = { id: "", dataset: {}, closest: (sel) => (sel === "a" ? {} : sel === "[data-open]" ? { dataset: { open: "bnb/demo" } } : null) };
  for (const f of box("projects").on.click) f({ type: "click", target: a, preventDefault() {} });
  assert.equal(vm.runInContext(`pst.open`, ctx), null, "the href navigates; the row's own open does not run too");
});

// hub_core::departments::page's Coverage, as /api/coverage sends it.
const COV_KEYS = ["project", "type", "stage", "product", "engineering", "ops", "design", "analytics", "marketing", "legal", "support", "money"];
const coverage = () => ({ page: [{ id: "coverage", parts: [
  { ...vtable("c", "p-cv", "Coverage", COV_KEYS, [
    { key: "bnb/demo", cells: [{ v: "demo", href: "#projects/bnb%2Fdemo" }, { v: "game" }, { v: "beta" }, ...Array(6).fill({ v: "off", tone: "dim" }),
      { v: "red", tone: "bad", href: "#projects/bnb%2Fdemo%2Fdepartments%2Flegal" }, { v: "amber", tone: "warn" }, { v: "ok", tone: "ok" }] },
  ], { tone: "bad" }), cols: COV_KEYS.map((key, i) => ({ key, name: key, ...(i > 2 ? { pill: true } : {}) })), head: { name: shown("title", "Coverage"), count: "1", tone: "bad", says: shown("note", "1 red cell | 1 amber cell | 6 off cells") } },
] }] });

test("Coverage, under the Ladder's tables, is hub-core's grid: a cell its department's word linked to that tab, a row opening the product", async () => {
  ctx.answers = { "/api/coverage": coverage(), "/api/stages": ladder(), "/api/stages/requirements": reqs(), "/api/projects": list() };
  ctx.sent = [];
  // The Ladder tests above read Coverage too: mark that kept read stale so this show reads again.
  vm.runInContext(`st.tab = "projects"; st.arg = "ladder"; st.views.projects = ""; pst.open = null; covst.data = null; queryStale("/api/coverage"); renderProjects(); pRead();`, ctx);
  await settle(); await settle();
  const cov = box("p-cov").innerHTML;
  assert.ok(ctx.sent.some((s) => s.u === "/api/coverage"), "Coverage reads only while the Ladder shows");
  assert.match(cov, /Coverage <span class="n">1<\/span>/, "a section head under the Ladder's page head, not a page head of its own");
  assert.match(cov, /1 red cell \| 1 amber cell \| 6 off cells/);
  assert.match(cov, /<tr class="click" data-key="bnb\/demo"><td><a href="#projects\/bnb%2Fdemo">demo<\/a><\/td>/);
  assert.match(cov, /<a class="tl" href="#projects\/bnb%2Fdemo%2Fdepartments%2Flegal"><span class="cchip state bad">Red<\/span><\/a>/, "a department cell is its state pill, linked to its tab");
  assert.doesNotMatch(box("p-strip").innerHTML, /data-itab="coverage"/, "no inner tab of its own: one home, the Ladder");
  ctx.answers["/api/projects/demo/page"] = "not read here";
  clickRow("p-cov", "bnb/demo");
  assert.equal(vm.runInContext(`st.arg`, ctx), "bnb/demo", "a Coverage row opens the product's page");
  vm.runInContext(`pGo(null);`, ctx);
  // NEGATIVE CONTROL: on another inner tab Coverage is not read.
  ctx.sent = [];
  vm.runInContext(`st.arg = ""; renderProjects(); pRead();`, ctx);
  await settle();
  assert.ok(!ctx.sent.some((s) => s.u.startsWith("/api/coverage")));
});

test("Releases lists the line's versions newest first, the apps with a line, and folds the legacy shut", async () => {
  const ver = (version, line_text, o = {}) => ({ version, status: "released", level: "ok", line_text: shown("sub", line_text), done: 2, total: 4, progress_text: shown("sub", "2 of 4 rows"), cut_text: shown("sub", `${version}-web 11-19`), href: `#releases/versions/demo%2F${version.slice(1)}`, ...o });
  const app = (name, line) => ({ app: name, status_text: shown("chip", "live"), level: "ok", live_text: shown("sub", "prod 11-19"), released_text: shown("note", "v0.6.0"), line_text: shown("sub", line), href: `#releases/apps/${name}` });
  const release_tab = {
    versions: [ver("v0.6.0", "on the line"), ver("v0.5.9", "cut outside the release flow", { level: "warn", status: "unreleased" })],
    apps: [app("demo-web", "from v0.5.0")],
    legacy_versions: [ver("v0.1.0", "before the line", { level: "neutral", status: "legacy" })],
    legacy_apps: [app("demo-<old>", "no line")],
    line_text: shown("sub", "line from v0.5.0"), legacy_says: shown("note", "1 version, 1 app from before the release line"),
    elsewhere: [{ text: shown("note", "demo-cli releases under tools"), href: "#projects/tools/releases" }], errors: ["release-state: stale"],
  };
  const counts = { error: null, apps: [{ app: "demo-web", flags: 13, text: shown("note", "13 flags") }, { app: "demo-<old>", flags: 0, text: shown("note", "no flags") }] };
  const VC = ["version", "status", "line", "rows", "cut"], AC = ["app", "status", "deployed", "released", "line", "flags"], PL = "/api/projects/demo/lists/";
  ctx.answers = { "/api/projects/demo/page": { ...page, release_tab }, "/api/projects": list(), "/api/settings/apps/counts?project=demo": counts,
    [PL + "versions"]: plist(VC, release_tab.versions), [PL + "apps"]: plist(AC, release_tab.apps),
    [PL + "legacy-versions"]: plist(VC, release_tab.legacy_versions), [PL + "legacy-apps"]: plist(AC, release_tab.legacy_apps) };
  await drawn(list(), "bnb/demo");
  ctx.sent = [];
  vm.runInContext(`pInner("releases")`, ctx);
  await settle();
  assert.equal(ctx.sent.filter((s) => s.u.startsWith("/api/settings/apps/counts")).length, 1, "the flag counts are read once the tab shows");
  assert.equal(vm.runInContext(`st.arg`, ctx), "bnb/demo/releases", "Releases has its own link");
  const rel = pinOf(read().pane, "releases");
  assert.match(rel, /id="sec-p-versions">Versions <span class="n">2<\/span><\/h2><div class="kb-card err">release-state: stale<\/div><div class="cline muted">line from v0\.5\.0<\/div><div class="cline"><a href="#projects\/tools\/releases">demo-cli releases under tools<\/a><\/div>/);
  assert.match(rel, /id="sec-p-versions".*<div data-plist="versions"><\/div>.*id="sec-p-apps".*<div data-plist="apps"><\/div>/s, "the line's versions and apps are the shared table's");
  const vers = box("p-l-versions").innerHTML, apps = box("p-l-apps").innerHTML, legV = box("p-l-legacy-versions").innerHTML, legA = box("p-l-legacy-apps").innerHTML;
  assert.match(vers, /<td><a href="#releases\/versions\/demo%2F0\.6\.0">v0\.6\.0<\/a><\/td><td><span class="cchip state ok">Released<\/span><\/td><td class="muted">on the line<\/td>.*<td><a href="#releases\/versions\/demo%2F0\.5\.9">v0\.5\.9<\/a><\/td><td><span class="cchip state warn">Unreleased<\/span><\/td><td class="muted">cut outside the release flow<\/td>/s, "newest first, an outside cut warned");
  assert.match(rel, /id="sec-p-apps">Apps <span class="n">1<\/span><\/h2>/);
  assert.match(apps, /<a href="#releases\/apps\/demo-web">demo-web<\/a>.*from v0\.5\.0/s);
  assert.match(rel, /id="sec-p-legacy">Legacy <span class="n">2<\/span><\/h2><div class="kb-card"><details class="cfold" data-k="pg:legacy"><summary><span class="muted">1 version, 1 app from before the release line<\/span><\/summary>/);
  assert.doesNotMatch(rel, /<details[^>]* open/, "the fold starts shut");
  const fold = rel.slice(rel.indexOf('data-k="pg:legacy"'));
  assert.match(fold, /<div data-plist="legacy-versions"><\/div><div data-plist="legacy-apps"><\/div>/, "the legacy lists sit inside the fold");
  assert.match(legV, /v0\.1\.0.*<td class="muted">before the line<\/td>/s);
  assert.match(legA, /demo-&lt;old&gt;/, "a legacy app is escaped");
  // NEGATIVE CONTROL: a legacy version is never in the line's table.
  assert.doesNotMatch(vers, /v0\.1\.0/);
  assert.match(apps, /data-tbl="ya"/, "the apps' view keys are the ya prefix");
  assert.match(apps, /from v0\.5\.0<\/td><td><a href="#releases\/apps\/demo-web">13 flags<\/a><\/td>/, "an app's flag count links to its page");
  assert.match(legA, /no line<\/td><td class="muted"><a href="#releases\/apps\/demo-&lt;old&gt;">no flags<\/a><\/td>/, "an app with none is a muted count, still a link");
  // NEGATIVE CONTROL: a failed counts read says not read with its reason, never a zero.
  ctx.answers["/api/settings/apps/counts?project=demo"] = "no token";
  vm.runInContext(`delete pst.flags.demo; pFlags("demo")`, ctx);
  await settle(); await settle();
  const down = box("p-l-apps").innerHTML;
  assert.match(down, /<td class="muted" title="[^"]*no token[^"]*">not read<\/td>/);
  assert.doesNotMatch(down, /flags<\/a>/);
});

// A version's wave is the Board's selection (select.js) with that version open: `tasks` become its
// page, and wave() is the selection as a drawn page of them finds it.
function onWave(tasks) {
  ctx.waveTasks = tasks;
  vm.runInContext(`st.views.projects = "q=version%3A%3Dv0.2.0";
    bst.feed = { ...bst.feed, rows: waveTasks, table: { ...bst.feed.table, picks: { sums: [], rows: waveTasks.map((r) => ({ key: r.id })) } } };
    renderBoard();
    var wave = () => pickView("board-body", "", { sums: [], rows: bst.feed.rows.map((r) => [r.id]) });`, ctx);
}
const waveSize = (scope = "board|bnb/demo/v0.2.0") => vm.runInContext(`PICKED.get(${JSON.stringify(scope)})?.rows.size || 0`, ctx);
const waveAll = () => vm.runInContext("pickPage(wave(), true)", ctx);
const waveBar = () => vm.runInContext("pickBar(wave())", ctx);
const waveSend = () => vm.runInContext("pickActs(wave())[0].run()", ctx);

test("compose a version wave with two new tasks, then dispatch exactly those tasks to AI", async () => {
  await drawn(list(), "bnb/demo");
  vm.runInContext(`st.views.projects = "q=version%3A%3Dv0.2.0"; renderBoard();`, ctx);
  assert.equal(vm.runInContext("bst.draft.to", ctx), "v0.2.0");
  assert.match(box("b-new-body").innerHTML, /id="b-to"[^>]*value="v0.2.0"/);
  const was = ctx.fetch, tasks = [], posts = [];
  ctx.fetch = async (u, o) => {
    if (!o?.body) return was(u, o);
    const b = JSON.parse(o.body); posts.push(b);
    if (b.verb === "add") tasks.push({ ...rows[0], ...b, id: `dm-${tasks.length + 1}`, sheet: "demo.md", version: b.to, state: "open", raw: `- [ ] ${b.text} #${b.to}`, title: shown("title", b.text) });
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({ ok: true, out: "queued" }) };
  };
  try {
    for (const text of ["feat(ui): menu", "test(ui): menu check"]) {
      for (const [id, value] of Object.entries({ "b-text": text, "b-proj": "bnb/demo", "b-owner": "human", "b-prio": "normal", "b-to": "v0.2.0" })) box(id).value = value;
      await vm.runInContext("bAdd()", ctx);
    }
    onWave([...tasks, { ...tasks[0], id: "dm-9", raw: "- [ ] left out" }]);
    vm.runInContext("pickTick(wave(), 0, true); pickTick(wave(), 1, true);", ctx);
    assert.match(waveBar(), /<b>2 selected<\/b>/);
    assert.match(waveBar(), /data-pact="0"[^>]*>Dispatch to AI</);
    await waveSend();
    assert.deepEqual(posts.map((p) => p.verb), ["add", "add", "start", "start"]);
    assert.deepEqual(posts.slice(0, 2).map((p) => [p.owner, p.to]), [["human", "v0.2.0"], ["human", "v0.2.0"]]);
    assert.deepEqual(posts.slice(2).map((p) => [p.profile, p.project, p.owner, p.raw]), tasks.map((r) => ["bnb", "demo", "human", r.raw]));
    assert.equal(waveSize(), 0);
    assert.match(read().rows, /Queued 2 tasks for AI in v0.2.0/);
  } finally { ctx.fetch = was; }
});

test("a wave keeps unsent tasks after a refusal and retries only those exact lines", async () => {
  await drawn(list(), "bnb/demo");
  onWave([1, 2, 3].map((i) => ({ ...rows[0], id: `dm-${i}`, version: "v0.2.0", raw: `- [ ] task ${i}` })));
  waveAll();
  const was = ctx.fetch, posts = [];
  let refuse = true;
  ctx.fetch = async (u, o) => {
    if (!o?.body) return was(u, o);
    const b = JSON.parse(o.body); posts.push(b.raw);
    return b.raw === "- [ ] task 2" && refuse
      ? { ok: false, status: 409, statusText: "Conflict", headers: { get: () => "text/plain" }, text: async () => "task changed; read again" }
      : { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({ ok: true }) };
  };
  try {
    await waveSend();
    assert.deepEqual(posts, ["- [ ] task 1", "- [ ] task 2"]);
    assert.equal(waveSize(), 2);
    assert.match(read().rows, /task changed; read again/);
    refuse = false;
    await waveSend();
    assert.deepEqual(posts, ["- [ ] task 1", "- [ ] task 2", "- [ ] task 2", "- [ ] task 3"]);
  } finally { ctx.fetch = was; }
});

test("wave selection stays within one version and project and survives another page", async () => {
  await drawn(list(), "bnb/demo");
  const task = { ...rows[0], id: "dm-8", version: "v0.2.0" };
  onWave([task]);
  waveAll();
  onWave([{ ...task, id: "dm-9" }]);
  vm.runInContext(`st.views.projects += "&pg=2"; renderBoard();`, ctx);
  assert.match(waveBar(), /<b>1 selected<\/b> <span class="muted">1 not shown here/);
  vm.runInContext(`st.views.projects = "q=version%3A%3Dv0.3.0"; renderBoard();`, ctx);
  assert.equal(waveBar(), "", "another version has its own selection");
  assert.equal(vm.runInContext("bst.draft.to", ctx), "v0.3.0");
});

test("Dispatch to AI sends only the selected tasks that can start, and the others stay selected", async () => {
  await drawn(list(), "bnb/demo");
  const task = { ...rows[0], version: "v0.2.0" };
  onWave([{ ...task, id: "dm-1", state: "done" }, { ...task, id: "dm-2", type: "epic" }, { ...task, id: "dm-3", actions: [] }]);
  waveAll();
  assert.match(waveBar(), /data-pact="0"[^>]* disabled>Dispatch 0 to AI</);
  ctx.sent = [];
  await waveSend();
  assert.equal(ctx.sent.filter((x) => x.body).length, 0);
  assert.equal(waveSize(), 3);
  vm.runInContext("pickPage(wave(), false)", ctx);
});

test("a row a write took off the page is never ticked by its place", async () => {
  await drawn(list(), "bnb/demo");
  const task = { ...rows[0], version: "v0.2.0" };
  onWave([{ ...task, id: "dm-1" }, { ...task, id: "dm-2" }]);
  vm.runInContext("var drawnWave = { sums: [], rows: [['dm-1'], ['dm-2']] }; bst.feed.rows = bst.feed.rows.slice(1); pickTick(pickView('board-body', '', drawnWave), 0, true);", ctx);
  assert.equal(waveSize(), 0);
});

test("the open version links to wave composition; queued and closed windows do not", () => {
  const d = { page: { version: "v0.2.0", state: "open", head: [], errors: [] }, area_table: sprSum(["group"], 0, "group"), area_heads: { group: "AREA" }, table: { total: 0 }, areas: [] };
  ctx.wavePage = d;
  const html = vm.runInContext(`pst.open = "bnb/demo"; spgHead(wavePage)`, ctx);
  assert.match(html, /href="#projects\/bnb%2Fdemo%2Frows\?q=version%3A%3Dv0.2.0">Compose wave<\/a>/);
  for (const state of ["queued", "closed"]) {
    d.page.state = state;
    assert.doesNotMatch(vm.runInContext("spgHead(wavePage)", ctx), /Compose wave/);
  }
});

test("a selected task that left the board can be cleared without dispatching it", async () => {
  await drawn(list(), "bnb/demo");
  onWave([{ ...rows[0], id: "dm-8", version: "v0.2.0" }]);
  waveAll();
  onWave([]);
  ctx.sent = [];
  // The emptied table's bar: the click finds its table as the page would (phone/picks.mjs clicks it).
  const gone = vm.runInContext(`pickBar(pickView("board-body", "", null))`, ctx);
  assert.match(gone, /1 selected.*1 not shown here.*data-pclear/s);
  assert.doesNotMatch(gone, /data-ppage/);
  ctx.PICK_BAR = { pickOf: { closest: (q) => (q === ".tbl-body" ? { id: "board-body", querySelectorAll: () => [] } : null), parentElement: { closest: () => null }, dataset: { pnone: "" } } };
  const at = ctx.location;
  ctx.location = { hash: "#projects" };
  try {
    vm.runInContext(`pickEvent({ type: "click", stopPropagation() {}, target: { closest: (q) => (q === ".tpickbar" ? PICK_BAR : q === "button" ? { dataset: { pclear: "" } } : null) } })`, ctx);
  } finally { ctx.location = at; }
  assert.equal(waveSize(), 0);
  assert.equal(ctx.sent.filter((x) => x.body).length, 0);
});

test("dispatch cannot run twice while pending, and navigation hides the previous wave", async () => {
  await drawn(list(), "bnb/demo");
  const task = { ...rows[0], id: "dm-8", version: "v0.2.0" };
  onWave([task, { ...task, id: "dm-9", raw: "- [ ] second task" }]);
  waveAll();
  const was = ctx.fetch;
  let answer, posts = 0;
  ctx.fetch = (u, o) => o?.body ? (posts++, new Promise((resolve) => { answer = resolve; })) : was(u, o);
  try {
    const pending = waveSend();
    await waveSend();
    assert.equal(posts, 1);
    answer({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({ ok: true }) });
    await settle();
    await waveSend();
    assert.equal(posts, 2, "the next task holds the same pending control");
    assert.match(waveBar(), /data-pact="0"[^>]* disabled/);
    vm.runInContext("pickTick(wave(), 1, false)", ctx);
    assert.equal(waveSize(), 1, "no row is ticked or let go while it sends");
    vm.runInContext(`pst.open = "personal/garden"; renderBoard();`, ctx);
    assert.equal(waveBar(), "");
    answer({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({ ok: true }) });
    await pending;
    assert.equal(posts, 2);
    assert.equal(waveSize(), 0);
    assert.doesNotMatch(vm.runInContext("bst.msg", ctx), /Queued/, "said only where it was sent from");
  } finally { ctx.fetch = was; }
});

test("an opened project's head shows its state pill and its merged PRs by hour, none of another project's", async () => {
  const merges = (o) => ({ ...page, merges_today: o });
  const open = async (m) => {
    ctx.answers = { "/api/projects/demo/page": merges(m), "/api/projects/demo/lists/systems": plist(P_SYS_COLS, page.systems) };
    draw(list([card({ state: "at risk", state_level: "warn" })]), "bnb/demo");
    await settle();
    return read().head;
  };
  // hub_core::boards::project_hours as sent: the grid's hours, this project's counts in them.
  let head = await open({ hours: [16, 17, 18], counts: [2, 0, 1], total: 3 });
  assert.match(head, /<span class="cchip state warn">At risk<\/span>/, "the state pill");
  assert.match(head, /<span class="tl">merged today<\/span><span class="tv">3<\/span>/, "the day's merges are a tile");
  assert.match(head, /data-key="h16" data-tip="16:00 2 merged"/);
  assert.match(head, /data-key="h17" data-tip="17:00 0 merged"/);
  assert.match(head, /data-key="h18" data-tip="18:00 1 merged"/);
  assert.match(head, /data-key="h9" data-tip="09:00 0 merged"/, "an hour outside the span is a zero column");
  // A project that merged nothing today says 0, and draws no strip.
  head = await open({ hours: [], counts: [], total: 0 });
  assert.match(head, /<span class="tl">merged today<\/span><span class="tv">0<\/span>/);
  assert.doesNotMatch(head, /data-key="h16"/);
  // NEGATIVE CONTROL: no day record for today reads as not read, never as nothing merged.
  head = await open(null);
  assert.match(head, /<span class="tl">merged today<\/span><span class="tv">not read<\/span>/);
  assert.doesNotMatch(head, /data-key="h16"/);
});

// The project's Changelog tab (changelog.js, the drawing the app page shares): any version of any
// project, read once the tab shows.
const CL = "/api/releases/changelog?project=demo";
const changelog = (o) => ({ project: "demo", tag: "v0.2.0", prev: "v0.1.0", source: "board rows", range: "v0.1.x..v0.2.0", text: "Fixes\n- fix the <menu> (#9)", tags: ["v0.2.0", "v0.1.0"], ...o });
const clAsked = () => ctx.sent.map((s) => s.u).filter((u) => u.startsWith("/api/releases/changelog"));
async function changelogTab(first) {
  ctx.answers = { "/api/projects/demo/page": page, "/api/projects": list(), [CL]: first };
  vm.runInContext(`QUERY.delete("/api/releases/changelog")`, ctx);
  await drawn(list(), "bnb/demo");
  ctx.sent = [];
  vm.runInContext(`pInner("changelog")`, ctx);
  await settle();
  return pinOf(read().pane, "changelog");
}
const pickVersion = async (v) => {
  const select = { dataset: { project: "demo" }, value: v };
  for (const f of box("projects").on.change) f({ type: "change", target: { closest: (s) => (s === "select.rel-tag" ? select : null), dataset: {} } });
  await settle();
  return pinOf(read().pane, "changelog");
};

test("the Changelog tab reads the newest version once it shows, and the picker reads another", async () => {
  const cl = await changelogTab(changelog());
  assert.deepEqual(clAsked(), [CL], "read when shown, the newest first");
  assert.equal(vm.runInContext(`st.arg`, ctx), "bnb/demo/changelog", "it has its own link");
  assert.match(cl, /id="sec-p-changelog">Changelog <span class="n">2<\/span>/);
  assert.match(cl, /<option selected>v0\.2\.0<\/option><option>v0\.1\.0<\/option><\/select> <span class="muted">v0\.1\.x\.\.v0\.2\.0, from board rows<\/span>/);
  assert.match(cl, /fix the &lt;menu&gt;/);
  ctx.answers[CL + "&tag=v0.1.0"] = changelog({ tag: "v0.1.0", prev: null, range: "v0.1.0", text: "" });
  const old = await pickVersion("v0.1.0");
  assert.deepEqual(clAsked(), [CL, CL + "&tag=v0.1.0"]);
  assert.match(old, /<option selected>v0\.1\.0<\/option>/);
  assert.match(old, /No merged PRs in v0\.1\.0\./);
  assert.doesNotMatch(old, /fix the/);
});

test("a changelog the collector refused is said on the tab, and a refused pick keeps the picker", async () => {
  assert.match(await changelogTab("release-state: demo has no release tags and no shipped board version"), /class="warn">[^<]*no shipped board version/, "an empty project is told so");
  await changelogTab(changelog());
  ctx.answers[CL + "&tag=v0.1.0"] = "release-state: gone";
  const cl = await pickVersion("v0.1.0");
  assert.match(cl, /class="warn">[^<]*release-state: gone/);
  assert.match(cl, /<select class="rel-tag"[^>]*>.*<option>v0\.1\.0<\/option>/);
  assert.doesNotMatch(cl, /fix the/);
});

test("a changelog already held draws when the tab opens, and a refused one is read again", async () => {
  await changelogTab(changelog());
  vm.runInContext(`pInner("overview"); clOpen(pst.cl, null); clOpen(pst.cl, "demo"); renderProjects()`, ctx);
  assert.match(pinOf(read().pane, "changelog"), /reading\.\.\./, "nothing held by the page yet");
  ctx.sent.length = 0;
  vm.runInContext(`pInner("changelog")`, ctx);
  assert.match(pinOf(read().pane, "changelog"), /fix the &lt;menu&gt;/, "drawn at once from the held answer");
  assert.deepEqual(clAsked(), [], "a fresh answer is not read again");
  ctx.answers[CL + "&tag=v0.1.0"] = "release-state: gone";
  await pickVersion("v0.1.0");
  ctx.answers[CL + "&tag=v0.1.0"] = changelog({ tag: "v0.1.0", text: "- back" });
  assert.match(await pickVersion("v0.1.0"), /back/, "the same pick again retries");
});

test("a release re-reads the shown changelog", async () => {
  await changelogTab(changelog());
  ctx.answers[CL] = changelog({ tag: "v0.3.0", tags: ["v0.3.0", "v0.2.0"], text: "- newest" });
  ctx.sent.length = 0;
  vm.runInContext(`projQ.onEvent({ kind: "releases" })`, ctx);
  await vm.runInContext(`projQ.settle()`, ctx);
  assert.deepEqual(clAsked(), [CL]);
});

test("the server's fresh changelog is read once it is ready", async () => {
  await changelogTab(changelog());
  ctx.answers[CL] = changelog({ tag: "v0.3.0", tags: ["v0.3.0", "v0.2.0"], text: "- newest" });
  ctx.sent.length = 0;
  vm.runInContext(`queryReady("changelog")`, ctx);
  await vm.runInContext(`projQ.settle()`, ctx);
  assert.deepEqual(clAsked(), [CL]);
});

// hub_core::task_page::TaskPage as sent: a row with a session and a PR.
const taskPage = () => ({
  id: "ar-1", link: "#projects/rows/ar-1", title: shown("title", "fix the <menu>"), state: "on a PR", since: "2h", needs: shown("note", "CI green"),
  eta: shown("note", "~1h"), errors: [],
  sections: [
    { title: "Row", parts: [{ label: "Priority", text: shown("note", "high"), link: null, warn: false }, { label: "Size", text: shown("note", "m"), link: null, warn: false }] },
    { title: "Work", parts: [{ label: "Session", text: shown("note", "s-1"), link: "#sessions/sessions/s-1", warn: false }] },
    { title: "PRs, CI", parts: [{ label: "PR", text: shown("note", "o/r#7"), link: "https://github.com/o/r/pull/7", warn: false }, { label: "CI", text: shown("note", "red"), link: "#infra/runs?bq=pr:=o/r%237", warn: true }] },
  ],
});

test("a row's address shows its task page in place of the list, and leaving it shows the list again", async () => {
  ctx.answers["/api/task/page?k=ar-1"] = taskPage();
  ctx.sent.length = 0;
  vm.runInContext(`pst.open = null; st.tab = "projects"; st.arg = "list"; st.page = "rows/ar-1"; renderProjects(); pRead()`, ctx);
  await vm.runInContext(`taskQ.settle()`, ctx);
  vm.runInContext(`renderProjects()`, ctx);
  const h = box("p-task").innerHTML;
  assert.equal(box("p-task").hidden, false);
  assert.equal(box("p-cards").hidden, true);
  assert.ok(!ctx.sent.some((r) => r.u.startsWith("/api/projects")), "the list is not read under a task's page");
  assert.match(h, /<h2 class="sec">fix the &lt;menu&gt;<\/h2>/, "the shared header escapes the title");
  assert.match(h, /<b>ar-1<\/b>/, "line one names the row");
  assert.match(h, /on a PR/);
  assert.match(h, /lands<\/span> ~1h/);
  assert.match(h, /href="https:\/\/github.com\/o\/r\/pull\/7"/, "line one links the PR");
  assert.match(h, /needs: CI green \| priority high \| size m/, "line two");
  assert.match(h, /Transcript/);
  assert.match(h, /Screen/);
  assert.match(h, /Newest run's log/);
  assert.ok(!ctx.sent.some((r) => /\/api\/(transcript|screen|builds)/.test(r.u)), "the heavy parts read only when opened");
  vm.runInContext(`st.page = ""; renderProjects()`, ctx);
  assert.equal(box("p-task").hidden, true);
});

test("an opened transcript fold reads the session's newest events once", async () => {
  ctx.answers["/api/transcript?t=s-1&limit=60"] = { start: 0, events: [] };
  ctx.sent.length = 0;
  vm.runInContext(`st.tab = "projects"; st.arg = "list"; st.page = "rows/ar-1"; taskRender()`, ctx);
  await vm.runInContext(`taskOpen("tx:s-1")`, ctx);
  await vm.runInContext(`taskOpen("tx:s-1")`, ctx);
  assert.deepEqual(ctx.sent.map((r) => r.u).filter((u) => u.startsWith("/api/transcript")), ["/api/transcript?t=s-1&limit=60"]);
  assert.match(vm.runInContext(`tkst.heavy["tx:s-1"].html`, ctx), /tkconvo/);
  vm.runInContext(`st.page = ""`, ctx);
});

test("a failed heavy read is not read again by the redraw's toggle, only after the fold is shut", async () => {
  ctx.answers["/api/transcript?t=s-2&limit=60"] = "gone";
  ctx.sent.length = 0;
  vm.runInContext(`st.tab = "projects"; st.arg = "list"; st.page = "rows/ar-1"`, ctx);
  const toggle = (open) => box("p-task").on.toggle[0]({ target: { open, dataset: { k: "tx:s-2" }, matches: () => true } });
  const asked = () => ctx.sent.filter((r) => r.u.startsWith("/api/transcript?t=s-2")).length;
  await vm.runInContext(`taskOpen("tx:s-2")`, ctx);
  toggle(true); await settle();
  assert.equal(asked(), 1, "the redrawn open fold does not read again");
  toggle(false); toggle(true); await settle();
  assert.equal(asked(), 2, "shut and opened again, it retries");
  vm.runInContext(`st.page = ""`, ctx);
});

test("a read heavy fold is read fresh once it is shut and opened again", async () => {
  ctx.answers["/api/transcript?t=s-3&limit=60"] = { start: 0, events: [] };
  ctx.sent.length = 0;
  vm.runInContext(`st.tab = "projects"; st.arg = "list"; st.page = "rows/ar-1"`, ctx);
  const toggle = (open) => box("p-task").on.toggle[0]({ target: { open, dataset: { k: "tx:s-3" }, matches: () => true } });
  const asked = () => ctx.sent.filter((r) => r.u.startsWith("/api/transcript?t=s-3")).length;
  await vm.runInContext(`taskOpen("tx:s-3")`, ctx);
  toggle(true); await settle();
  assert.equal(asked(), 1, "the redrawn open fold keeps its answer");
  toggle(false); toggle(true); await settle();
  assert.equal(asked(), 2, "shut and opened again, it reads fresh");
  vm.runInContext(`st.page = ""`, ctx);
});

test("a heavy read that fails after the page moved to another task does not land on that task", async () => {
  ctx.answers["/api/task/page?k=ar-2"] = { ...taskPage(), id: "ar-2" };
  ctx.answers["/api/transcript?t=s-4&limit=60"] = "gone";
  vm.runInContext(`st.tab = "projects"; st.arg = "list"; st.page = "rows/ar-1"; taskRender()`, ctx);
  const read = vm.runInContext(`taskOpen("tx:s-4")`, ctx);
  vm.runInContext(`st.page = "rows/ar-2"; taskRender()`, ctx);
  await read;
  assert.equal(vm.runInContext(`tkst.heavy["tx:s-4"]`, ctx), undefined, "ar-2's folds hold nothing of ar-1's read");
  vm.runInContext(`st.page = ""`, ctx);
});

test("a fold shut while its read runs keeps nothing of it, so the next open reads fresh", async () => {
  ctx.answers["/api/transcript?t=s-5&limit=60"] = { start: 0, events: [] };
  ctx.sent.length = 0;
  vm.runInContext(`st.tab = "projects"; st.arg = "list"; st.page = "rows/ar-1"; taskRender()`, ctx);
  const toggle = (open) => box("p-task").on.toggle[0]({ target: { open, dataset: { k: "tx:s-5" }, matches: () => true } });
  const read = vm.runInContext(`taskOpen("tx:s-5")`, ctx);
  toggle(false);
  await read;
  assert.equal(vm.runInContext(`tkst.heavy["tx:s-5"]`, ctx), undefined, "the late read did not land in the shut fold");
  toggle(true); await settle();
  assert.equal(ctx.sent.filter((r) => r.u.startsWith("/api/transcript?t=s-5")).length, 2, "the reopen read again");
  vm.runInContext(`st.page = ""`, ctx);
});

test("leaving a task's page and opening the same task again reads its folds fresh", async () => {
  ctx.answers["/api/transcript?t=s-6&limit=60"] = { start: 0, events: [] };
  vm.runInContext(`st.tab = "projects"; st.arg = "list"; st.page = "rows/ar-1"; taskRender()`, ctx);
  await vm.runInContext(`tkst.open["tx:s-6"] = true; taskOpen("tx:s-6")`, ctx);
  vm.runInContext(`st.page = ""; renderProjects(); st.page = "rows/ar-1"; taskRender()`, ctx);
  assert.equal(vm.runInContext(`tkst.heavy["tx:s-6"]`, ctx), undefined, "no old read");
  assert.equal(vm.runInContext(`tkst.open["tx:s-6"]`, ctx), undefined, "no old open fold");
  vm.runInContext(`st.page = ""`, ctx);
});

test("a task transcript's step opens with its result after a session page cleared the step maps", async () => {
  ctx.answers["/api/transcript?t=s-7&limit=60"] = { start: 0, events: [
    { kind: "tool_use", id: "tu-1", name: "Bash", text: shown("note", "ls") },
    { kind: "tool_result", id: "tu-1", text: shown("note", "file-a") },
  ] };
  vm.runInContext(`st.tab = "projects"; st.arg = "list"; st.page = "rows/ar-1"; taskRender()`, ctx);
  await vm.runInContext(`taskOpen("tx:s-7")`, ctx);
  vm.runInContext(`convoReset()`, ctx);
  let added = "";
  const row = { dataset: { sid: "tu-1" }, querySelector: () => null, insertAdjacentHTML: (_, h) => { added = h; } };
  const btn = { closest: (sel) => (sel === "[data-step]" ? btn : sel === ".st" ? row : sel === "details" ? { dataset: { k: "tx:s-7" } } : null) };
  box("p-task").on.click[0]({ target: btn });
  assert.match(added, /file-a/);
  vm.runInContext(`st.page = ""`, ctx);
});

const actionRow = () => ({ profile: "bnb", project: "demo", owner: "agent", id: "ar-1", sheet: "agent/sheet.md", raw: "- [ ] fix(ui): the menu #owner/agent", text: "the menu", priority: "high" });
const closedRow = () => ({ ...actionRow(), state: "done", raw: "- [x] fix(ui): the menu #owner/agent" });
// Every verb hub-core `Row::actions` gives an open human row with an id.
const ALL_ACTIONS = ["start", "done", "promote", "demote", "move", "edit", "prio", "tag", "lane", "drop"];
async function taskWithActions(actions, row = actionRow()) {
  ctx.answers = { "/api/task/page?k=ar-1": { ...taskPage(), row, actions }, "/api/action/board-write": { output: "written" } };
  ctx.sent = [];
  vm.runInContext(`QUERY.delete("/api/task/page"); st.tab = "projects"; st.arg = "list"; st.page = "rows/ar-1"; taskLeave(); taskRender(); taskQ.read()`, ctx);
  await vm.runInContext(`taskQ.settle()`, ctx);
  vm.runInContext(`taskRender()`, ctx);
}
function taskClick(verb) {
  const button = { dataset: { taskAction: verb, pending: "task-test:" + verb } };
  box("p-task").on.click[0]({ target: { closest: (sel) => sel === "[data-task-action]" ? button : null } });
}

test("task header actions follow the row policy, including held, closed and missing rows", async () => {
  for (const actions of [["start", "done", "drop", "prio", "edit", "bogus"], ["done", "drop", "prio"], ["reopen"], ALL_ACTIONS, []]) {
    await taskWithActions(actions);
    const html = box("p-task").innerHTML;
    for (const verb of [...ALL_ACTIONS, "reopen"]) {
      assert.equal(html.includes(`data-task-action="${verb}"`), actions.includes(verb), verb);
    }
    assert.doesNotMatch(html, /data-task-action="bogus"/, "a verb this page has no button for draws none");
  }
  await taskWithActions(["start"], null);
  assert.doesNotMatch(box("p-task").innerHTML, /data-task-action/);
  taskClick("start");
  assert.equal(ctx.sent.filter((s) => s.body).length, 0);
});

test("task Start writes the exact page row and refreshes it without a Board feed", async () => {
  await taskWithActions(["start", "done", "drop", "prio"]);
  vm.runInContext(`bst.feed = null`, ctx);
  ctx.answers["/api/task/page?k=ar-1"] = { ...ctx.answers["/api/task/page?k=ar-1"], actions: ["done", "drop", "prio"] };
  taskClick("start");
  await settle();
  await vm.runInContext(`taskQ.settle()`, ctx);
  assert.deepEqual(lastWrite(), { verb: "start", profile: "bnb", project: "demo", owner: "agent", raw: actionRow().raw });
  assert.match(box("p-task").innerHTML, /Queued: it starts when you are away/);
  assert.doesNotMatch(box("p-task").innerHTML, /data-task-action="start"/);
  assert.ok(ctx.sent.filter((s) => s.u === "/api/task/page?k=ar-1").length >= 2);
});

test("task dialogs reuse Board validation, exact targeting and outcome messages", async () => {
  for (const [verb, kind, fields, extra] of [
    ["done", "done", { how: "proof", in: "pr:7" }, { proof: "pr:7" }],
    ["drop", "drop", { how: "why", in: "superseded" }, { why: "superseded" }],
    ["reopen", "reopen", { in: "PR reverted" }, { id: "ar-1", why: "PR reverted" }],
    ["prio", "priority", { prio: "low" }, { priority: "low" }],
  ]) {
    await taskWithActions([verb]);
    taskClick(verb);
    assert.equal(vm.runInContext(`bst.form.kind`, ctx), kind);
    assert.match(box(`b-${kind}-body`).innerHTML, /the menu/);
    submit(`b-${kind}`, fields);
    await settle();
    await vm.runInContext(`taskQ.settle()`, ctx);
    assert.deepEqual(lastWrite(), { verb: kind, ...extra, profile: "bnb", project: "demo", owner: "agent", raw: actionRow().raw });
    assert.equal(vm.runInContext(`tkst.bad`, ctx), false);
  }
});

test("a refused task dialog keeps its input and refreshes the stale page", async () => {
  await taskWithActions(["done"]);
  ctx.answers["/api/action/board-write"] = "no exact row matches";
  taskClick("done");
  submit("b-done", { how: "proof", in: "pr:7" });
  await settle();
  await vm.runInContext(`taskQ.settle()`, ctx);
  assert.match(box("b-done-msg").textContent, /no exact row matches/);
  assert.equal(box("b-done-in").value, "pr:7");
  assert.equal(vm.runInContext(`bst.form.kind`, ctx), "done");
  assert.ok(ctx.sent.filter((s) => s.u === "/api/task/page?k=ar-1").length >= 2);
});

test("a refused task edit keeps its dialog open with what was typed; a done one closes it", async () => {
  await taskWithActions(["reopen"], closedRow());
  taskClick("reopen");
  const drawnBody = box("b-reopen-body").innerHTML;
  const was = ctx.fetch;
  ctx.fetch = async (u, o) => (o && o.method === "POST"
    ? { ok: false, status: 400, statusText: "Bad Request", headers: { get: () => "text/plain" }, text: async () => "no closed row dm-7" }
    : was(u, o));
  try {
    submit("b-reopen", { in: "the PR was reverted" });
    await settle(); await settle();
    vm.runInContext(`taskRender()`, ctx);
    assert.match(box("b-reopen-msg").textContent, /no closed row dm-7/, "the refusal is said in the dialog");
    assert.equal(box("b-reopen-body").innerHTML, drawnBody, "a re-read never draws the dialog's fields again");
    assert.equal(box("b-reopen-in").value, "the PR was reverted", "the words typed stay");
    assert.equal(vm.runInContext("bst.form && bst.form.kind", ctx), "reopen", "the dialog stays open");
  } finally { ctx.fetch = was; }
  // A missing why is said in the dialog and writes nothing.
  ctx.sent = [];
  submit("b-reopen", { in: " " });
  await settle();
  assert.match(box("b-reopen-msg").textContent, /Say what made the close false/);
  assert.ok(!ctx.sent.some((x) => x.body), "nothing is written");
  // NEGATIVE CONTROL: a write that went through closes it.
  submit("b-reopen", { in: "the PR was reverted" });
  await settle(); await settle();
  assert.equal(vm.runInContext("bst.form", ctx), null);
  assert.doesNotMatch(box("p-task").innerHTML, /data-form/, "no form is on the page");
});

// ui.md rule 7: a create or edit form is a dialog. Each of the head's actions that asks for words
// opens Board's own (b-<kind>), with the row's text in it; nothing is typed on the page.
test("the task head's done, drop, move, edit, priority and tags open Board's dialog with the row's text", async () => {
  await taskWithActions(ALL_ACTIONS);
  vm.runInContext(`bst.feed = null; QUERY.delete("/api/board"); globalThis.boardKept = { rows: [] }; queryEntry("/api/board").path = "/api/board?q=menu&scope=bnb%2Fdemo"; queryEntry("/api/board").data = boardKept`, ctx);
  for (const [verb, dlg, field] of [["done", "b-done", "b-done-in"], ["drop", "b-drop", "b-drop-in"], ["move", "b-move", "b-move-dest"],
    ["edit", "b-edit", "b-edit-in"], ["prio", "b-priority", "b-priority-prio"], ["tag", "b-tag", "b-tag-in"]]) {
    vm.runInContext(`bst.form = null`, ctx);
    box(`${dlg}-body`).innerHTML = "";
    taskClick(verb);
    await settle(); await settle();
    assert.doesNotMatch(box("p-task").innerHTML, /data-form(input|go|prio|kind)=|data-edithow=|data-movedest=/, `${verb}: no form on the page`);
    assert.match(box(`${dlg}-body`).innerHTML, new RegExp(`id="${field}"`), `${verb}: the dialog holds its fields`);
    assert.match(box(`${dlg}-body`).innerHTML, /the menu/, `${verb}: the dialog names the row`);
  }
  // A move lists the board feed's other projects, read for the page with no Board open.
  assert.ok(ctx.sent.some((s) => s.u === "/api/board?scope=bnb%2Fdemo"), "the move read the board feed");
  assert.match(box("b-move-body").innerHTML, /<option value="garden">garden<\/option>/);
  assert.doesNotMatch(box("b-move-body").innerHTML, /<option value="demo">/, "never the row's own project");
  assert.equal(vm.runInContext(`queryPeek("/api/board").data === boardKept && queryPeek("/api/board").path`, ctx), "/api/board?q=menu&scope=bnb%2Fdemo", "Board's kept view is not replaced by the move's read");
});

test("a move whose project read fails says so on the page and opens no dialog", async () => {
  await taskWithActions(["move"]);
  const was = ctx.fetch;
  ctx.fetch = async (u, o) => (u.startsWith("/api/board") ? { ok: false, status: 502, statusText: "Bad Gateway", headers: { get: () => "text/plain" }, text: async () => "notes projects failed" } : was(u, o));
  try {
    vm.runInContext(`bst.form = null`, ctx);
    taskClick("move");
    await settle(); await settle();
    assert.equal(vm.runInContext("bst.form", ctx), null);
    assert.equal(vm.runInContext("tkst.bad", ctx), true);
    assert.match(box("p-task").innerHTML, /Projects to move to not read: /);
  } finally { ctx.fetch = was; }
});

test("a refusal that comes back after its dialog was closed is said on the page, and the close kept the write", async () => {
  await taskWithActions(["reopen"], closedRow());
  taskClick("reopen");
  const was = ctx.fetch;
  let answer, posts = 0;
  ctx.fetch = (u, o) => (o && o.method === "POST" ? (posts++, new Promise((res) => { answer = res; })) : was(u, o));
  try {
    box("b-reopen-msg").textContent = "";
    submit("b-reopen", { in: "the PR was reverted" });
    await settle();
    for (const f of box("b-reopen").on.close || []) f({ type: "close" });
    assert.equal(vm.runInContext("bst.form", ctx), null, "Esc closed the dialog");
    assert.equal(posts, 1, "the write was sent and is still in flight");
    answer({ ok: false, status: 400, statusText: "Bad Request", headers: { get: () => "text/plain" }, text: async () => "no closed row ar-1" });
    await settle(); await settle();
    assert.equal(vm.runInContext("tkst.bad", ctx), true);
    assert.match(vm.runInContext("tkst.msg", ctx), /no closed row ar-1/, "the refusal is said on the page");
    assert.doesNotMatch(box("b-reopen-msg").textContent, /no closed row/, "not into the closed dialog");
  } finally { ctx.fetch = was; }
});

// nc-160: an open human row goes to the AI lane by its id, not started.
test("a human row with an id goes to the AI lane by its id, and a row without the lane action has no such button", async () => {
  const human = { ...actionRow(), owner: "human", id: "ar-1" };
  await taskWithActions(ALL_ACTIONS, human);
  assert.match(box("p-task").innerHTML, /data-task-action="lane" title="onto the agent board, not started"[^>]*>To AI lane<\/button>/);
  taskClick("lane");
  await settle();
  await vm.runInContext(`taskQ.settle()`, ctx);
  assert.deepEqual(lastWrite(), { verb: "lane", id: "ar-1", profile: "bnb", project: "demo", owner: "human", raw: human.raw });
  assert.match(vm.runInContext("tkst.msg", ctx), /ar-1 is on the AI lane, not started/);
  await taskWithActions(ALL_ACTIONS.filter((a) => a !== "lane"));
  assert.doesNotMatch(box("p-task").innerHTML, /data-task-action="lane"/, "NEGATIVE CONTROL: no lane action from hub-core, no button");
});

test("Sooner and Later write at once and say which way the row went", async () => {
  for (const [verb, said] of [["promote", /One release sooner/], ["demote", /One release later/]]) {
    await taskWithActions([verb]);
    taskClick(verb);
    await settle();
    await vm.runInContext(`taskQ.settle()`, ctx);
    assert.deepEqual(lastWrite(), { verb, profile: "bnb", project: "demo", owner: "agent", raw: actionRow().raw });
    assert.match(vm.runInContext("tkst.msg", ctx), said);
  }
});

test("an edit sends new text or words to add, and a detail line alone when the text is unchanged", async () => {
  const target = { profile: "bnb", project: "demo", owner: "agent", raw: actionRow().raw };
  await taskWithActions(["edit"]);
  taskClick("edit");
  assert.match(box("b-edit-body").innerHTML, /id="b-edit-how">.*Add to the end.*id="b-edit-detail"/s);
  submit("b-edit", { how: "append", in: "today", detail: "see pr:4" });
  await settle(); await settle();
  assert.deepEqual(lastWrite(), { verb: "edit", append: "today", detail: "see pr:4", ...target });
  await taskWithActions(["edit"]);
  taskClick("edit");
  submit("b-edit", { how: "text", in: actionRow().text, detail: "why: x" });
  await settle(); await settle();
  assert.deepEqual(lastWrite(), { verb: "edit", text: "", detail: "why: x", ...target });
});
