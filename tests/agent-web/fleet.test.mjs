// Unit tests for Sessions' Runners inner tab (.local/src/agent-web/static/fleet.js), the table of
// agentctl runners and each runner's page, run by `node --test` from tests/unit/agent_web_queue.bats.
// The page's real scripts load into one vm context, as the browser loads them; only the DOM is a
// stub. The registry itself is hub_core::fleet, tested in Rust; this checks what a row draws, where
// it opens, and that the retired `#fleet` links land here.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
// Sessions' #scroll holds the three inner tabs; every click handler on it hears a click, as in
// the browser. `box` is the Runners inner tab's own block (#ov-runners).
const scrollClicks = [];
const scroll = Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [], addEventListener: (ev, f) => { if (ev === "click") scrollClicks.push(f); } });
const click = (e) => { for (const f of scrollClicks) f(e); };
const box = Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [], addEventListener() {} });
const logClicks = [];
const logClick = (e) => logClicks.forEach((f) => f(e));
const logBox = Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [], addEventListener: (ev, f) => { if (ev === "click") logClicks.push(f); } });
// Log's dispatch list is its own table beside the answer judge's (#log-dispatch).
const dispClicks = [];
const dispClick = (e) => dispClicks.forEach((f) => f(e));
const dispBox = Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [], addEventListener: (ev, f) => { if (ev === "click") dispClicks.push(f); } });
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const parts = { "runners-body": part(), "runners-tiles": part(), "runners-facets": part(), "runners-head": part() };
const doc = { getElementById: (id) => (id === "ov-runners" ? box : id === "scroll" ? scroll : id === "log-verdicts" ? logBox : id === "log-dispatch" ? dispBox : parts[id] || el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el() };
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  matchMedia: () => ({ matches: false, addEventListener() {} }),
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: { pathname: "/", hash: "" },
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async () => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({}) }),
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "log.js", "infra.js", "ci.js", "actions.js", "board.js", "jobs.js", "watch.js", "shepherd.js", "sessions.js", "fleet.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });

const shown = (role, text) => ({ role, text });
const call = (id, o = {}) => ({ id, at: 1793942659, ms: 3222, ok: true, model: "claude-sonnet-5-5", cost: 0.0871, tokens: 30457, link: `https://lf/project/P/sessions/${id}`, ...o });
const worker = (name, registry) => ({
  name, lane: "observe", description: shown("note", ""), schedule: "", enabled: true, state: "idle", running_since: null, usual_s: null, overdue: false, last: null,
  runs_24h: 0, failed_24h: 0, why: null, next: null, score: null, detail: "",
  registry: {
    kind: "call", trigger: shown("sub", "called by its caller"), role: "distill", role_desc: shown("note", "reads and returns data"),
    caps: shown("note", "write no, task no, bash no, mcp none"), model: "claude-sonnet-5-5", effect: "acts",
    prompt: "/home/k/.config/agent-ask/policy.md",
    calls: { n_24h: 14, errors_24h: 1, cost_24h: 0.12, tokens_24h: 864905, p95_ms: 7100, prompt_sha: "3fa1c2d", recent: [call("s1"), call("s2", { ok: false, link: "" })] },
    eval: null,
    ...registry,
  },
});
const judge = { agree: 0, disagree: 0, deferred: 0, pending: 0, unscored: 0, precision: null, kappa: null, prompt: "3fa1c2d",
  week: { live_pct: 25, coverage: 40, precision: 91 },
  verdicts: [
    { id: "a", project: "ucp", question: shown("note", "land it?"), type: "ship_deploy", rule: "ship_deploy", said: "answered", judge: shown("note", "a"), reason: shown("note", "merged, not live"), evidence: shown("note", "merged"), you: shown("note", "kept"), score: "right", at: 1793942659 },
    { id: "b", project: "trader", question: shown("note", "which login?"), type: "human_fact", rule: "knowledge", said: "passed", judge: shown("note", ""), reason: shown("note", "only you know"), evidence: shown("note", "your login"), you: shown("note", "pending"), score: "pending", at: 1793942600 },
    { id: "c", project: "ucp", question: shown("note", "quarantine it?"), type: "ci_capacity_ops", rule: "ci_capacity_ops", said: "would answer", judge: shown("note", "a"), reason: shown("note", "rule says so"), evidence: shown("note", ""), you: shown("note", "b"), score: "wrong", at: 1793942500 },
  ],
  // hub_core::fleet::Judge::view's summary, counted over every verdict, not only the three sent.
  table: { q: "", state: "", sort: "", dir: "desc", total: 120, shown: 120, facets: [], legend: shown("note", "passed: it left the ask to you"),
    states: [{ name: "all", n: 120 }, { name: "answered", n: 40 }, { name: "would answer", n: 50 }, { name: "passed", n: 30 }, { name: "wrong", n: 7, tone: "bad" }],
    columns: ["when", "project", "type", "said", "question", "why", "you"].map((key) => ({ key, sort: null, next_sort: key, next_dir: "desc", role: key === "question" ? "lead" : ["said", "why", "you"].includes(key) ? "glance" : "" })) },
  cells: [
    { type: "ship_deploy", level: "repo", verdicts: 4, scored: 3, pending: 1, precision: 66.7, precision_lo: 20.8, precision_hi: 93.9, live: true, audited: 3, level_raised_pct: 25 },
    { type: "", level: "", verdicts: 2, scored: 0, pending: 2, precision: null, precision_lo: null, precision_hi: null, live: false, audited: 0, level_raised_pct: 0 },
  ] };
// hub_core::fleet::Dispatch::view's summary over the dispatch verdicts, `shown` of `total` kept.
const dispatchTable = (total, shown, pager) => ({ q: "", state: "", sort: "", dir: "desc", total, shown, facets: [], pager,
  states: [{ name: "all", n: total }, { name: "dispatch", n: 2 }, { name: "skip", n: total - 2 }],
  columns: ["when", "project", "owner", "row", "verdict", "tier", "defined", "reason"].map((key) => ({ key, sort: null, next_sort: key, next_dir: "desc", role: key === "row" ? "lead" : ["when", "verdict", "reason"].includes(key) ? "glance" : "" })) });
const data = {
  at: 1793942659, errors: [], judge,
  dispatch: { counts_24h: {}, counts_7d: {}, log_24h: {}, recent: [], partial: false, table: dispatchTable(0, 0) },
  workers: [
    worker("ask-judge", {
      eval: {
        prompt_sha: "3fa1c2d", live: ["ship_deploy"], total: {},
        rules: [
          { rule: "ship_deploy", verdicts: 9, errors: 0, scored: 6, precision: 100, false_defer_pct: null, live: true },
          { rule: "taste", verdicts: 31, errors: 0, scored: 28, precision: null, false_defer_pct: 18, live: false },
        ],
      },
    }),
    worker("dream", { kind: "oneshot", trigger: shown("sub", "*-*-* 03:00:00"), calls: { n_24h: 0, errors_24h: 0, cost_24h: null, tokens_24h: 0, p95_ms: null, prompt_sha: "", recent: [] } }),
  ],
};


// A click on a verdict tile, inside the verdicts' block (data-tbl="v").
// A verdict tile: on Log under #log-verdicts, on a runner page inside #ov-runners.
const verdictTile = (ts) => ({ type: "click", target: { dataset: {}, closest: (sel) => (sel === "#ov-runners" ? {} : sel === "[data-tbl]" ? { dataset: { tbl: "v" } } : sel === "[data-ts]" ? { dataset: { ts } } : null) } });

test("Log lists every answer verdict with why and what you did, under tiles the server counted, and a tile is a view key", async () => {
  const s = vm.runInContext("st", ctx);
  Object.assign(s, { tab: "log", arg: "judges" });
  s.views.log = "";
  const vs = vm.runInContext("vst", ctx);
  vs.data = { ...data, judge: { ...judge, table: { ...judge.table, pager: { page: 1, pages: 40, per: 3 } } } };
  vs.render();
  const h = logBox.innerHTML;
  assert.match(h, /7d: 25% answered, 40% would answer, 91% right/);
  assert.match(h, /<b>knowledge<\/b> &quot;your login&quot; only you know/);
  assert.match(h, /<td>ship_deploy<\/td>/);
  assert.match(h, /class="cchip bad">b</);
  // The tiles are the server's counts over all 120 verdicts, and the head says the count.
  assert.match(h, /<div data-tbl="v"><div id="verd-tiles"><div class="kb-tiles stiles kb-scroll">/);
  assert.match(h, /<button class="kb-tile" data-tone="bad" data-ts="wrong"><span class="tl">wrong<\/span><span class="tv">7<\/span><\/button>/);
  assert.match(h, /data-ts="would answer"><span class="tl">would answer<\/span><span class="tv">50<\/span>/);
  assert.match(h, /Answer judge <span class="n">120<\/span><\/h3>/);
  assert.match(h, /<input id="verd-q" data-tsearch/);
  assert.match(h, /class="tpager"[\s\S]*rows 1-3 of 120/, "the rows the server left out are on its other pages");
  assert.doesNotMatch(h, /data-said|class="seg fseg"/, "no client chips");
  const asked = [];
  const was = ctx.fetch;
  ctx.fetch = async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => data }; };
  logClick(verdictTile("passed"));
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(asked, ["/api/fleet?vs=passed"]);
  assert.match(s.views.log, /vs=passed/);
  ctx.fetch = was;
  s.views.log = "";
  Object.assign(s, { tab: "sessions", arg: "runners" });
});

// A page pick in one of Log's verdict lists: the pager button inside that list's block.
const pagePick = (tbl, pg) => ({ type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-tbl]" ? { dataset: { tbl } } : sel === "[data-tpg]" ? { dataset: { tpg: pg } } : null) } });

test("Log's verdict lists draw the server's pages under their pagers, clamp long text, and each page pick reads only its own list", async () => {
  const s = vm.runInContext("st", ctx), vs = vm.runInContext("vst", ctx), per = 20;
  Object.assign(s, { tab: "log", arg: "judges" });
  s.views.log = "";
  const verdicts = Array.from({ length: per }, (_, i) => ({ ...judge.verdicts[0], id: `v${i}`, question: shown("note", `question-${i}?`) }));
  const recent = Array.from({ length: per }, (_, i) => ({ ts: 1793942659, project: "p", key: `row-${i}`, verdict: "skip", reason: shown("note", "tier 3"), tier: 3, clear: false }));
  vs.data = { ...data, judge: { ...judge, verdicts, table: { ...judge.table, shown: per + 4, pager: { page: 1, pages: 2, per } } },
    dispatch: { ...data.dispatch, recent, table: dispatchTable(per + 2, per + 2, { page: 1, pages: 2, per }) } };
  vs.render();
  vm.runInContext("dspT", ctx).render();
  const h = logBox.innerHTML, dh = dispBox.innerHTML;
  assert.match(dh, /Dispatch judge <span class="n">22<\/span>/);
  assert.match(dh, new RegExp(`<div data-tbl="d">[\\s\\S]*row-${per - 1}<[\\s\\S]*class="tpager"[\\s\\S]*rows 1-20 of 22`), "the dispatch list draws its page under its pager");
  assert.match(dh, /<input id="disp-q" data-tsearch/, "the dispatch list has its own search");
  assert.match(h, /<div data-tbl="v">[\s\S]*class="tpager"[\s\S]*rows 1-20 of 24/, "the answer judge's pager");
  assert.doesNotMatch(h, /data-all|>\+\d+ older</);
  assert.match(h, /<td class="wrap"><div class="c2" title="question-0\?">question-0\?<\/div><\/td>/, "a long question clamps to two lines");
  const asked = [], was = ctx.fetch;
  ctx.fetch = async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => vs.data }; };
  dispClick(pagePick("d", "2"));
  await new Promise((r) => setImmediate(r));
  assert.equal(s.views.log, "dpg=2");
  assert.deepEqual(asked, ["/api/fleet?dpg=2"], "the dispatch page, and the answer judge on its first");
  logClick(pagePick("v", "2"));
  await new Promise((r) => setImmediate(r));
  assert.deepEqual(asked.slice(1), ["/api/fleet?vpg=2&dpg=2"], "the answer page keeps the dispatch page");
  ctx.fetch = was;
  vs.data = data;
  s.views.log = "";
  Object.assign(s, { tab: "sessions", arg: "runners" });
});

// The table: hub_core::fleet::who's rows, and the Summary hub_core::table sends beside them.
const st = vm.runInContext("st", ctx);
// The Runners inner tab shown, its table and no runner page.
const onRunners = () => { st.tab = "sessions"; st.arg = "runners"; st.page = ""; st.sel = null; };
const wrow = (o) => ({ tier: 2, kind: "observe", who: "ask-judge", state: "idle", since: 1793942000, for: shown("note", "Answers asks it can"), doing: shown("note", "next 14:00"), under: shown("sub", "called by dream"), ...o });
const COLS = ["kind", "who", "state", "cost", "since", "for", "doing", "under"];
const table = (o = {}) => ({
  q: "", state: "", sort: "", dir: "desc", total: 3, shown: 3,
  states: [{ name: "all", n: 3 }, { name: "lead", n: 1 }, { name: "observe", n: 2 }, { name: "failed", n: 1 }],
  columns: COLS.map((key) => ({ key, sort: null, next_sort: key, next_dir: "desc" })),
  facets: [{ key: "kind", on: [], clear: "", values: [{ value: "lead", n: 1, pct: 50, on: false, q: "kind:lead" }] }],
  ...o,
});
const people = [
  wrow({ tier: 1, kind: "lead", who: "fleet-dispatch", for: shown("note", "Starts a one-shot session per small agent row"), under: shown("sub", "2 sessions") }),
  wrow({ state: "failed", cost_24h: 4.5, doing: shown("note", "no gateway route (2 failed 24h)") }),
  wrow({ who: "inbox-triage", for: shown("note", "files the inbox"), under: shown("sub", "") }),
];
// What hub_core::links sends beside those rows (`Who::link`); the page builds no `#...` itself.
const links = [
  { who: "#sessions/runners/fleet-dispatch" },
  { who: "#sessions/runners/ask-judge" },
  { who: "#sessions/runners/inbox-triage" },
];
const fleetData = { ...data, who: people, legend: [shown("note", "lead runs or watches the sessions"), shown("note", "observe reports")], table: table({ links }), hidden: 0 };

test("a runner row opens its page on Sessions' Runners, and a lead counts the sessions it oversees", () => {
  onRunners();
  const f = vm.runInContext("fst", ctx);
  f.data = fleetData;
  ctx.renderRunners();
  const h = box.innerHTML;
  assert.match(h, /<tr class="wr" data-href="#sessions\/runners\/fleet-dispatch"><td class="muted">lead<\/td>/);
  assert.match(h, /<a class="tl" href="#sessions\/runners\/ask-judge">ask-judge<\/a>/);
  assert.match(h, /<td><span class="cchip state bad">Failed<\/span><\/td>/);
  assert.match(h, /<td class="muted"><div class="c12" title="2 sessions">2 sessions<\/div><\/td>/);
  assert.doesNotMatch(h, /data-fold|#sessions\/lab/, "no fold and no session rows: the sessions are the Sessions inner tab's");
  // A row the server sent no link for draws its text and opens nothing.
  f.data = { ...fleetData, table: table() };
  ctx.renderRunners();
  assert.match(box.innerHTML, /<tr class="wr" data-href=""><td class="muted">lead<\/td><td>fleet-dispatch<\/td>/);
});

test("the Runners table is drawn only while its inner tab shows", () => {
  const f = vm.runInContext("fst", ctx);
  f.data = fleetData;
  box.innerHTML = "";
  st.tab = "sessions"; st.arg = "sessions"; st.page = ""; st.sel = null;
  ctx.renderRunners();
  assert.equal(box.innerHTML, "", "the Sessions inner tab shows");
  onRunners();
  st.sel = { target: "a" };
  ctx.renderRunners();
  assert.equal(box.innerHTML, "", "a session's record is open");
  onRunners();
  ctx.renderRunners();
  assert.match(box.innerHTML, /fleet-dispatch/, "the control: Runners shows");
});

test("a held runner reads red and the held chip counts it", () => {
  onRunners();
  const held = wrow({ state: "held", doing: shown("note", "budget: over its daily budget: $5.03 of $5") });
  vm.runInContext("fst", ctx).data = { ...fleetData, who: [held], table: table({ states: [{ name: "all", n: 1 }, { name: "held", n: 1 }] }) };
  ctx.renderRunners();
  const h = box.innerHTML;
  assert.match(h, /<td><span class="cchip state bad">Held<\/span><\/td>/);
  assert.match(h, /data-ts="held"><span class="tl">held<\/span><span class="tv">1</);
});

test("the header draws every hub-core column and the bar is the shared one, under the r prefix", () => {
  onRunners();
  vm.runInContext("fst", ctx).data = fleetData;
  ctx.renderRunners();
  const h = box.innerHTML;
  assert.equal((h.match(/data-tsort=/g) || []).length, COLS.length);
  assert.doesNotMatch(h, /\$ 24h/, "a runner's spend is on Costs");
  assert.doesNotMatch(h, /class="bhead"/, "no prose head: the bar and the table count the rows");
  assert.match(h, /id="runners-q" data-tsearch/);
  assert.match(h, /<tr class="tfilters" data-phone="filters"><th><details class="tfacet" data-fkey="kind"[^>]*>/, "kind's dropdown sits under its header");
  assert.match(h, /data-fv="lead" value="kind:lead"> <span>lead<\/span> <span class="n">1 \(50%\)<\/span>/);
});

test("KIND and FOR say what each row is and why it is deployed, under the lanes.tsv legend", () => {
  onRunners();
  vm.runInContext("fst", ctx).data = fleetData;
  doc.activeElement = null;
  ctx.renderRunners();
  const h = box.innerHTML;
  assert.match(h, /<div class="muted legend">lead runs or watches the sessions \| observe reports<\/div>/);
  assert.match(h, /<td class="muted">observe<\/td><td><a class="tl" href="#sessions\/runners\/ask-judge">ask-judge<\/a>/);
  assert.match(h, /<td><div class="c12" title="Starts a one-shot session per small agent row">Starts a one-shot session per small agent row<\/div><\/td>/);
  assert.match(h, /<td><div class="c12" title="no gateway route \(2 failed 24h\)">no gateway route \(2 failed 24h\)<\/div><\/td>/);
  for (const k of ["lead", "observe"]) assert.match(h, new RegExp(`data-ts="${k}"><span class="tl">${k}</span><span class="tv">`));
  vm.runInContext("fst", ctx).data = { ...fleetData, legend: [] };
  ctx.renderRunners();
  assert.match(box.innerHTML, /<div class="muted legend">-<\/div>/, "no lanes.tsv reads as -");
  assert.doesNotMatch(box.innerHTML, /cline warn/, "every session has a lead: no line");
  vm.runInContext("fst", ctx).data = { ...fleetData, unled: shown("note", "2 sessions no lead oversees") };
  ctx.renderRunners();
  assert.match(box.innerHTML, /<div class="cline warn"><a class="tl" href="#sessions\/sessions">2 sessions no lead oversees<\/a><\/div>/, "the sessions no lead takes, a line over the table");
});

test("a click on a runner row sets the hash; a link, or a row outside Runners, does not", () => {
  onRunners();
  vm.runInContext("fst", ctx).data = fleetData;
  ctx.renderRunners();
  const target = (hits, inRunners = true) => ({ closest: (sel) => (sel === "#ov-runners" ? (inRunners ? box : null) : hits[sel] || null), dataset: {} });
  click({ target: target({ "tr.wr": { dataset: { href: "#sessions/runners/x" } } }) });
  assert.equal(ctx.location.hash, "#sessions/runners/x");
  ctx.location.hash = "";
  click({ target: target({ "a, button, select, input": {}, "tr.wr": { dataset: { href: "#sessions/runners/y" } } }) });
  assert.equal(ctx.location.hash, "", "a link is the browser's");
  click({ target: target({ "tr.wr": { dataset: { href: "#sessions/runners/z" } } }, false) });
  assert.equal(ctx.location.hash, "", "another inner tab's row is its own");
});

test("typing repaints the rows and leaves the search box in place", () => {
  onRunners();
  const f = vm.runInContext("fst", ctx);
  f.data = fleetData;
  ctx.fetch = async () => answer(fleetData);
  ctx.renderRunners();
  const before = box.innerHTML;
  doc.activeElement = { id: "runners-q" };
  ctx.renderRunners();
  assert.equal(box.innerHTML, before, "the page around the box is not rebuilt");
  assert.match(parts["runners-body"].innerHTML, /inbox-triage/);
  doc.activeElement = null;
});

test("the tab is the one table: the accounts, tokens and Langfuse are Costs'", () => {
  onRunners();
  const f = vm.runInContext("fst", ctx);
  f.data = { ...fleetData, tokens: { date: "2026-11-05" } };
  doc.activeElement = null;
  ctx.renderRunners();
  assert.match(box.innerHTML, /inbox-triage/, "the control: the table drew");
  for (const id of ["sec-accounts", "sec-tokens", "sec-langfuse"]) assert.doesNotMatch(box.innerHTML, new RegExp(`id="${id}"`));
  assert.doesNotMatch(box.innerHTML, /Claude accounts|Where the tokens go|What Langfuse sees/);
});

test("a search with no hit says so, and an unconfigured fleet says where runners are", () => {
  onRunners();
  const f = vm.runInContext("fst", ctx);
  f.data = { ...fleetData, who: [], table: table({ total: 3, shown: 0 }) };
  ctx.renderRunners();
  assert.match(box.innerHTML, /No runner matches\./);
  f.data = { ...fleetData, who: [], table: table({ total: 0, shown: 0 }) };
  ctx.renderRunners();
  assert.match(box.innerHTML, /No runner without a timer in ~\/\.config\/agentctl\/agents/);
  f.data = fleetData;
});

// The retired Fleet tab's links (hub_core::layout RETIRED and MOVED, links::RETIRED_TAB_PAGES).
test("#fleet lands on Sessions' Runners, and #fleet/<runner> on that runner's page", () => {
  const r = (h) => JSON.parse(vm.runInContext(`JSON.stringify(route(${JSON.stringify(h)}))`, ctx));
  const bare = r("#fleet");
  assert.deepEqual([bare.tab, bare.arg, bare.page], ["sessions", "runners", undefined]);
  const page = r("#fleet/inbox-triage");
  assert.deepEqual([page.tab, page.arg, page.page], ["sessions", "runners", "runners/inbox-triage"]);
  assert.equal(r("#fleet/a%20b").page, "runners/a b", "the name is decoded once");
  assert.deepEqual(r("#sessions/runners/inbox-triage"), { ...page, name: "sessions" }, "the alias is the new link");
  // The old view keys move under the Runners table's prefix; a key that is not a table's stays.
  const view = new URLSearchParams(r("#fleet?s=failed&q=kind:lead&x=1").query);
  assert.deepEqual([view.get("rs"), view.get("rq"), view.get("s"), view.get("q"), view.get("x")], ["failed", "kind:lead", null, null, "1"]);
  // A Fleet section that moved before keeps its MOVED target.
  assert.deepEqual([r("#fleet/tokens").tab, r("#fleet/tokens").section], ["costs", "tokens"]);
  // Its query is the moved section's own view, never rewritten to the Runners prefix.
  const tq = new URLSearchParams(r("#fleet/tokens?q=foo&s=x").query);
  assert.deepEqual([r("#fleet/tokens?q=foo").tab, tq.get("q"), tq.get("s"), tq.get("rq")], ["costs", "foo", "x", null]);
  const rp = new URLSearchParams(r("#fleet/inbox-triage?q=foo").query);
  assert.deepEqual([rp.get("rq"), rp.get("q")], ["foo", null], "a runner page's view still takes the prefix");
  assert.deepEqual([r("#fleet/workers").tab, r("#fleet/workers").arg], ["sessions", "runners"]);
  // `#fleet/<word>` is always that runner's page, even one named like a Sessions inner tab (rule 8;
  // the hub's `hub tab 'fleet shepherd'` is tabreq.rs's test of the same).
  for (const name of ["shepherd", "runners", "sessions"]) assert.deepEqual([r(`#fleet/${name}`).arg, r(`#fleet/${name}`).page], ["runners", `runners/${name}`], name);
  // A record is under its page word, so an id named like an inner tab still opens its record.
  assert.deepEqual([r("#sessions/runners/shepherd").arg, r("#sessions/runners/shepherd").page], ["runners", "runners/shepherd"]);
  assert.deepEqual([r("#sessions/sessions/shepherd").arg, r("#sessions/sessions/shepherd").page], ["sessions", "sessions/shepherd"]);
  assert.deepEqual([r("#sessions/sessions/lab%2Fa%3A1").arg, r("#sessions/sessions/lab%2Fa%3A1").page], ["sessions", "sessions/lab/a:1"]);
  // A link from before the page word: a Sessions arg that is no inner tab is a session's id.
  assert.deepEqual([r("#sessions/lab%2Fdotfiles-agent-11%3A1").arg, r("#sessions/lab%2Fdotfiles-agent-11%3A1").page], ["sessions", "sessions/lab/dotfiles-agent-11:1"]);
  // Negative control: the bare inner name on the live tab is its inner tab.
  assert.deepEqual([r("#sessions/shepherd").arg, r("#sessions/shepherd").page], ["shepherd", undefined]);
});

// The runner page, `#sessions/runners/<name>`: hub_core::fleet::runner's JSON, fetched only when it opens.
const totals = (o) => ({ calls: 0, errors: 0, tokens: 0, cost: null, p50_ms: null, ...o });
// Each list's columns as hub-core's Row gives them (the runs a subset of Job's; assets.rs checks both).
const LIST_COLS = {
  runs: ["started", "took", "result", "detail"], activity: ["when", "outcome", "text"], recent_calls: ["when", "took", "model", "cost", "tokens", "ok", "trace"],
  rules: ["rule", "calls", "scored", "precision", "false_defer", "live"], cells: ["type", "level", "verdicts", "scored", "precision", "pending", "live", "audited", "raised"],
  steps: ["when", "action", "project", "id", "line", "why", "lane", "by"],
};
// One list as agent-web infra.rs `paged` sends it: page 1 of `shown` rows, its summary counting all.
const listTable = (rows, cols, shown) => {
  const per = shown && rows.length > shown ? shown : 0;
  return { rows: per ? rows.slice(0, per) : rows, table: { q: "", state: "", sort: "", dir: "desc", total: rows.length, shown: rows.length, facets: [], states: [{ name: "all", n: rows.length }],
    columns: cols.map((key) => ({ key, sort: null, next_sort: key, next_dir: "desc" })), ...(per ? { pager: { page: 1, pages: Math.ceil(rows.length / per), per } } : {}) } };
};
// The runner's record as agent-web fleet.rs `page` sends it: each list moved out of the record into
// `tables` (RUNNER_TABLES), the rest as hub-core reads it.
const served = (p) => {
  const { runs = [], activity = [], ...out } = p;
  const { recent = [], ...calls } = p.calls;
  const lists = { runs, activity, recent_calls: recent, rules: p.registry.eval?.rules || [], cells: p.extras.judge?.cells || [], steps: p.extras.steps || [] };
  if (p.registry.eval) { const { rules, ...e } = p.registry.eval; out.registry = { ...p.registry, eval: e }; }
  out.extras = p.extras;
  if (p.extras.judge) { const { cells, ...j } = p.extras.judge; out.extras = { ...out.extras, judge: j }; }
  if (p.extras.steps) { const { steps, ...x } = out.extras; out.extras = x; }
  out.tables = Object.fromEntries(Object.entries(lists).map(([k, rows]) => [k, listTable(rows, LIST_COLS[k], p.shown)]));
  return { ...out, calls };
};
const rawRunner = (name, o = {}) => ({
  at: 1793942659, name, errors: [], lane: "observe", description: shown("note", "files the inbox"), enabled: true, state: "idle", running_since: null,
  next: 1793946000, registry: worker(name, { kind: "persistent", trigger: shown("sub", "always on") }).registry,
  conf: [{ key: "KIND", value: "persistent" }, { key: "DETAIL", value: "ingest" }, { key: "API_TOKEN", value: "(set)" }],
  status: { state: "idle", detail: "3 filed; retry 14:20", next: "1793946000", updated: "1793942000" },
  activity: [{ word: "WORKED", ok: true, at: 1793942000, text: shown("note", "3 filed") }],
  runs: [
    { source: "agentctl", name, state: "done", ok: false, result: "FAILED", started: 1793941000, finished: 1793941060, secs: 60, detail: "inv 1a2b3c4d", runs: 1,
      log: { kind: "runner", invocation: "1a2b3c4d", out: [0, 120], err: [0, 0] } },
    { source: "agentctl", name, state: "done", ok: true, result: "WORKED", started: 1793930000, finished: 1793930030, secs: 30, detail: "inv 9f8e7d6c", runs: 1 },
  ],
  runs_total: 2, failed_total: 1,
  days: Array.from({ length: 14 }, (_, i) => ({ day: `11-${String(i + 1).padStart(2, "0")}`, runs: i === 13 ? 2 : 0, failed: i === 13 ? 1 : 0 })),
  calls: { day: totals({ calls: 4, errors: 1, tokens: 12000, cost: 0.42, p50_ms: 2100 }), week: totals({ calls: 30, tokens: 90000, cost: 3.1, p50_ms: 2400 }), partial: true, recent: [call("s9")] },
  extras: { kind: "ingest", counts_7d: { filed: 5, routed: 2 }, partial: false, steps: [{ ts: "2026-11-06T10:00:00Z", action: "filed", from: "inbox", to: "board", lane: "", text: { role: "note", text: "fix the thing" }, id: "ar-9", why: { role: "note", text: "model: names the hub" }, row: { role: "title", text: "fix the thing on the hub" }, by: "inbox-triage" }] },
  ...o,
});
const runnerPage = (name, o = {}) => served(rawRunner(name, o));
const answer = (body, status = 200) => ({ ok: status < 400, status, statusText: "", headers: { get: () => (status < 400 ? "application/json" : "text/plain") }, json: async () => body, text: async () => (typeof body === "string" ? body : JSON.stringify(body)) });
const flush = () => new Promise((r) => setImmediate(r));
let asked = [];
const serve = (pages) => { asked = []; vm.runInContext("QUERY.clear()", ctx); // each test reads afresh, as on a new page
  ctx.fetch = async (url) => { asked.push(url); const m = url.match(/^\/api\/fleet\/runner\?name=([^&]*)/); if (m) { const p = pages[decodeURIComponent(m[1])]; return p ? answer(p) : answer(`no runner named ${decodeURIComponent(m[1])}`, 404); } if (url.startsWith("/api/jobs/log?ref=")) return answer("run log text"); return answer(url === "/api/fleet" ? fleetData : {}); }; };
const openPage = async (name, pages) => { serve(pages); ctx.setTab("sessions", "runners", "", "runners/" + name); await flush(); return box.innerHTML; };

test("the Runners table is read only on its inner tab, and a runner page only when opened", async () => {
  serve({});
  ctx.setTab("sessions", "sessions", "");
  await flush();
  assert.deepEqual(asked.filter((u) => u.startsWith("/api/fleet")), [], "the Sessions inner tab reads no runner");
  ctx.setTab("sessions", "runners", "");
  await flush();
  assert.deepEqual(asked.filter((u) => u.startsWith("/api/fleet")), ["/api/fleet"]);
  assert.match(box.innerHTML, /<a class="tl" href="#sessions\/runners\/ask-judge">ask-judge<\/a>/);
  assert.deepEqual(asked.filter((u) => u.includes("/runner")), [], "the table never reads a runner page");
});

test("a runner page carries its action bar: a runner's Run now, Stop and Restart, and Reload; a called one only Reload", async () => {
  const p = (name, label, danger = false) => ({ name, label, describe: name, danger, confirm: danger ? "twice" : "once", on: "runner", params: [] });
  vm.runInContext(`AB.rows = ${JSON.stringify([p("runner-run", "Run now"), p("runner-stop", "Stop", true), p("runner-restart", "Restart"), p("runners-reload", "Reload")])}`, ctx);
  try {
    let h = await openPage("inbox-triage", { "inbox-triage": runnerPage("inbox-triage") });
    assert.match(h, /<span class="abar" data-abar="runner:inbox-triage"><button class="btn sm" data-abn="runner-run"[^>]*>Run now<\/button> <button class="btn sm danger" data-abn="runner-stop"[^>]*>Stop<\/button> <button class="btn sm" data-abn="runner-restart"[^>]*>Restart<\/button> <button class="btn sm" data-abn="runners-reload"[^>]*>Reload<\/button><\/span>/);
    const called = runnerPage("ask-judge", { registry: { ...runnerPage("ask-judge").registry, kind: "call" } });
    h = await openPage("ask-judge", { "ask-judge": called });
    assert.match(h, /data-abar="runner:ask-judge"><button class="btn sm" data-abn="runners-reload"[^>]*>Reload<\/button><\/span>/, "a KIND=call runner has no pass to start");
  } finally { vm.runInContext("AB.rows = null", ctx); }
});

test("the Runners timer ticks only while Runners shows: another inner tab clears it unread", async () => {
  serve({});
  const ticks = [];
  let cleared = 0;
  Object.assign(ctx, { setInterval: (f) => { ticks.push(f); return ticks.length; }, clearInterval: () => { cleared++; } });
  ctx.setTab("sessions", "runners", "");
  await flush();
  assert.equal(ticks.length, 1, "Runners starts its timer");
  ticks[0]();
  await flush();
  assert.equal(asked.filter((u) => u === "/api/fleet").length, 2, "a tick on Runners reads the table");
  ctx.setTab("sessions", "shepherd", "");
  await flush();
  asked.length = 0;
  ctx.document.hidden = true;
  ticks[0]();
  ctx.document.hidden = false;
  assert.deepEqual([cleared, asked.filter((u) => u.startsWith("/api/fleet")).length, vm.runInContext("behind", ctx)], [1, 0, false], "off Runners the tick clears, reads nothing, marks nothing behind");
  Object.assign(ctx, { setInterval: () => 0, clearInterval() {} });
});

test("a runner page's All runners link carries the Runners view only", async () => {
  serve({ "inbox-triage": runnerPage("inbox-triage") });
  ctx.setTab("sessions", "runners", "q=mine&rq=dispatch&vs=failed", "runners/inbox-triage");
  await flush();
  const h = box.innerHTML;
  st.views.sessions = "";
  assert.match(h, /href="#sessions\/runners\?rq=dispatch">All runners<\/a>/, "not the Sessions table's q or the verdicts' v keys");
});

test("a runner page draws its runs, status next, activity, 24h and 7d calls, extras and conf", async () => {
  const h = await openPage("inbox-triage", { "inbox-triage": runnerPage("inbox-triage") });
  assert.deepEqual(asked.filter((u) => u.includes("/runner")), ["/api/fleet/runner?name=inbox-triage"]);
  assert.match(h, /<span class="tl">runs 14d<\/span><span class="tv">2<\/span><span class="ts1">1 failed<\/span>/);
  assert.match(h, /status: 3 filed; retry 14:20/);
  assert.match(h, /<td><span class="cchip state bad">FAILED<\/span><\/td>/, "a run's RESULT is the Jobs pill (jobs.js resultCell, ui.md rule 4)");
  assert.match(h, /<td>7d<\/td><td class="n">30\+<\/td>/, "a partial week is a floor");
  assert.match(h, /Calls<\/h2><div class="cline warn">7d is a floor: the week starts past the tail read<\/div>/, "the floor is said once, under the head");
  assert.match(h, /<span class="tl">filed<\/span><span class="tv">5<\/span>/);
  assert.match(h, /<td>filed <span class="muted">ar-9<\/span><\/td><td class="muted">inbox -&gt; board<\/td>/, "an intake step names its id and route");
  assert.match(h, /fix the thing<div class="muted">=&gt; fix the thing on the hub<\/div><\/td><td class="wrap muted">model: names the hub<\/td><td class="muted">inbox-triage<\/td>/, "and the row it became, why and its writer");
  assert.match(h, /<td>API_TOKEN<\/td><td class="wrap muted">\(set\)<\/td>/);
  assert.match(h, /href="#sessions\/runners">All runners<\/a>/);
  // Each head is its title and a count; a failed run or call tones it, and what fed the
  // section (runs.jsonl, calls.jsonl, the conf's path) is no longer said.
  assert.match(h, /<h2 class="sec warn">Runs <span class="n">2<\/span><\/h2>/);
  assert.match(h, /<h2 class="sec">Status and activity<\/h2>/);
  assert.match(h, /<h2 class="sec warn">Calls<\/h2>/);
  assert.match(h, /<h2 class="sec">Intake<\/h2>/);
  assert.match(h, /<h2 class="sec">Conf<\/h2>/);
  assert.doesNotMatch(h, /runs\.jsonl|calls\.jsonl|agentctl\/agents\//);
  assert.match(h, /<h2 class="sec">Registry<\/h2><div class="panel"><div><b>[^<]*<\/b>.* trigger always on<\/div>/, "the trigger is a fact in the registry's box");
  click({ target: { closest: (sel) => (sel === "#ov-runners" ? box : sel === "tr.rr" ? { dataset: { i: "0" } } : null), dataset: {} } });
  await flush();
  assert.match(box.innerHTML, /<pre class="panel joblog">run log text<\/pre>/);
  assert.ok(asked.some((u) => u.startsWith("/api/jobs/log?ref=") && decodeURIComponent(u).includes('"out":[0,120]')), "the log is the run's byte range");
});

test("a runner page's lists are tables paged by the server, each under its own keys; only the conf has a +N more", async () => {
  const base = rawRunner("inbox-triage");
  const act = (i) => ({ word: "WORKED", ok: true, at: 1793942000 - i, text: shown("note", `line ${i}`) });
  const page = runnerPage("inbox-triage", { shown: 1, activity: [0, 1, 2].map(act) });
  const h = await openPage("inbox-triage", { "inbox-triage": page });
  assert.match(h, /line 0/);
  assert.match(h, /<span class="cchip state ok">WORKED<\/span>/, "an activity outcome is a green pill");
  assert.doesNotMatch(h, /line 1/, "the activity stops at the server's page");
  for (const pre of ["ur", "ua", "uc", "us"]) assert.match(h, new RegExp(`<div data-tbl="${pre}">`), pre);
  assert.match(h, /rows 1-1 of 3<\/span><\/nav>/, "a list longer than its page carries a pager");
  assert.deepEqual(h.match(/data-more="[^"]*"/g), ['data-more="conf"'], "the conf alone is cut in place");
  assert.match(h, /data-more="conf">\+2 more</);
  click({ target: { closest: (sel) => (sel === "#ov-runners" ? box : sel === "[data-more]" ? { dataset: { more: "conf" } } : null), dataset: {} } });
  assert.match(box.innerHTML, /<td>API_TOKEN<\/td>/, "+N more draws the rest with no read");
  assert.deepEqual(asked.filter((u) => u.includes("/runner")), ["/api/fleet/runner?name=inbox-triage"]);
  // A list's view is its own keys on the Sessions URL, sent with the read; Runners' and the Sessions
  // table's keys are not.
  st.views.sessions = "q=mine&rq=x&uaq=outcome:FAILED&ucs=error";
  asked = [];
  vm.runInContext("refreshRunner()", ctx);
  await flush();
  assert.deepEqual(asked, ["/api/fleet/runner?name=inbox-triage&uaq=outcome%3AFAILED&ucs=error"]);
  st.views.sessions = "";
  // A judge's per-rule eval is a table too, folded under its registry.
  const evald = runnerPage("ask-judge", { shown: 1, registry: data.workers[0].registry, extras: { kind: "none" } });
  const e = await openPage("ask-judge", { "ask-judge": evald });
  assert.match(e, /<summary>Per rule, under its current prompt<\/summary>.*<div data-tbl="ue">.*<td>ship_deploy<\/td>/s);
  assert.doesNotMatch(e, /<td>taste<\/td>/);
  const v = (key) => ({ ts: 1793942000, project: "dotfiles", key, verdict: "skip", tier: 2, clear: true, reason: shown("note", "r") });
  const disp = { counts_24h: {}, counts_7d: {}, log_24h: {}, partial: false, recent: [v("row one")], table: dispatchTable(2, 2) }; // the server cut the page to `shown`
  const d = await openPage("dispatch-judge", { "dispatch-judge": runnerPage("dispatch-judge", { shown: 1, extras: { kind: "dispatch-verdicts", dispatch: disp } }) });
  assert.match(d, /row one/);
  assert.doesNotMatch(d, /row two/);
  // A list Log also holds ends in a link to it there, in place of a +N more.
  assert.match(d, /<a href="#log\/verdicts">all on Log<\/a>/);
  assert.doesNotMatch(d, /data-more="dispatch"/);
  const step = base.extras.steps[0];
  const steps = await openPage("inbox-triage", { "inbox-triage": runnerPage("inbox-triage", { shown: 1, extras: { ...base.extras, steps: [step, { ...step, text: "the second step" }] } }) });
  assert.doesNotMatch(steps, /the second step/, "the intake steps stop at the server's page");
  assert.match(steps, /rows 1-1 of 2<\/span><\/nav>/);
  assert.match(steps, /<div data-tbl="us">/);
  assert.match(steps, /<a href="#log\/actions\?q=source:ingest&amp;hours=168">all on Log<\/a>/);
  assert.doesNotMatch(steps, /data-more="steps"/);
  // Negative control: a page whose lists fit draws every row, no pager and no +N more.
  const all = await openPage("inbox-triage", { "inbox-triage": runnerPage("inbox-triage", { activity: [0, 1, 2].map(act) }) });
  assert.match(all, /line 2/);
  assert.doesNotMatch(all, /data-more=|class="tpager"/);
});

test("the sentinel page counts its watches, a tripped one a warn line linking to Alerts' Watches, never the watch table", async () => {
  const w = (name, state) => ({ name, state, severity: "normal", since: null, lastrun: null, lasttrip: null, place: "", what: "", action: "", evidence: "" });
  // `tripped` is hub-core's figure: the page prints it and counts no state itself, so a figure of 2
  // over one TRIP row reads 2 (the negative control for a page that recounts).
  const h = await openPage("sentinel", { sentinel: runnerPage("sentinel", { extras: { kind: "sentinel-watches", watches: [w("a", "TRIP"), w("b", "OK"), w("c", "ERROR")], tripped: 2 } }) });
  assert.match(h, /<h2 class="sec warn">Watches <span class="n">3<\/span><\/h2><div class="cline warn"><a href="#alerts\/watches">2 tripped<\/a><\/div>/);
  assert.doesNotMatch(h, /<th>watch<\/th>/);
  const quiet = await openPage("sentinel", { sentinel: runnerPage("sentinel", { extras: { kind: "sentinel-watches", watches: [w("b", "OK")], tripped: 0 } }) });
  assert.match(quiet, /<h2 class="sec">Watches <span class="n">1<\/span><\/h2>/);
  assert.doesNotMatch(quiet, /Watches <span class="n">1<\/span><\/h2><div class="cline warn">/, "no warn line while nothing is tripped");
  // A payload without the figure reads ?, never a quiet 0.
  const old = await openPage("sentinel", { sentinel: runnerPage("sentinel", { extras: { kind: "sentinel-watches", watches: [w("a", "TRIP")] } }) });
  assert.match(old, /<a href="#alerts\/watches">\? tripped<\/a>/);
});

test("a runner with no runs says no run in 14 days, not an error", async () => {
  const h = await openPage("quiet", { quiet: runnerPage("quiet", { runs: [], runs_total: 0, failed_total: 0, days: [], status: {}, activity: [], extras: { kind: "none" } }) });
  assert.match(h, /<div class="empty">no run in 14 days<\/div>/);
  assert.doesNotMatch(h, /kb-card err/);
  assert.match(h, /No status file\./);
});

test("an unknown runner shows the server's words, and a judge page carries the moved judge section", async () => {
  const miss = await openPage("nope", {});
  assert.match(miss, /<div class="kb-card err">Could not read fleet \(HTTP 404\): no runner named nope/);
  const disp = { counts_24h: { dispatch: 2, skip: 5 }, counts_7d: { dispatch: 9, skip: 30 }, log_24h: { started: 2, reaped: 1, filled: 4 }, partial: false,
    recent: [{ ts: 1793942000, project: "dotfiles", owner: "human", key: "fix the thing", verdict: "skip", tier: 2, clear: true, reason: shown("note", "clear and small") },
      { ts: 1793941000, project: "dotfiles", key: "an old record", verdict: "dispatch", tier: 2, clear: true, reason: shown("note", "before owner") }], table: dispatchTable(2, 2) };
  const h = await openPage("dispatch-judge", { "dispatch-judge": runnerPage("dispatch-judge", { extras: { kind: "dispatch-verdicts", dispatch: disp } }) });
  assert.match(h, /<h2 class="sec">Dispatch judge<\/h2>/);
  assert.match(h, /<span class="tl">started<\/span><span class="tv">2<\/span>/);
  assert.match(h, /<span class="tl">filled<\/span><span class="tv">4<\/span>/);
  assert.match(h, /clear and small/);
  // A human-owned skip shows its owner; a record with no owner reads "-".
  assert.match(h, /<td>human<\/td><td>fix the thing<\/td><td><span class="chip sm"[^>]*>skip<\/span><\/td><td class="n">2<\/td>/);
  assert.match(h, /<td>-<\/td><td>an old record<\/td><td><span class="chip sm"[^>]*>dispatch<\/span><\/td><td class="n">2<\/td>/);
  const j = await openPage("ask-judge", { "ask-judge": runnerPage("ask-judge", { extras: { kind: "ask-judge", judge } }) });
  assert.match(j, /<h2 class="sec">Answer judge<\/h2>/);
  assert.match(j, /<span class="tl">agree<\/span>/);
  assert.match(j, /land it\?/);
  // Its verdicts are the same table: tiles counted on the server, a tile a `v` key on Fleet's URL.
  assert.match(j, /<div data-tbl="v"><div class="kb-tiles stiles kb-scroll">.*data-ts="passed"><span class="tl">passed<\/span><span class="tv">30<\/span>/);
  // The server sent the first page; the rest are Log's, under the same answer filter.
  assert.match(j, /<\/div><div class="muted more"><a href="#log\/verdicts">all 120 on Log<\/a><\/div>/);
  assert.doesNotMatch(j, /data-more="verdicts"| older<\/div>/, "no cut list and no +N older under the verdicts");
  st.views.sessions = "vs=wrong";
  ctx.renderRunners();
  assert.match(box.innerHTML, /<a href="#log\/verdicts\?vs=wrong">all 120 on Log<\/a>/);
  st.views.sessions = "";
  asked = [];
  click(verdictTile("wrong"));
  await flush();
  assert.deepEqual(asked, ["/api/fleet/runner?name=ask-judge&vs=wrong"]);
  st.views.sessions = "";
  ctx.setTab("sessions", "runners", ""); // leaving the page forgets what it opened
  // One row per type and level, judge-eval's numbers, between the tiles and the verdict list.
  assert.match(j, /<td>ship_deploy<\/td><td>repo<\/td><td class="n">4<\/td><td class="n">3<\/td><td class="n">66.7% <span class="muted">\[20.8-93.9\]<\/span><\/td><td class="n">1<\/td><td class="">yes<\/td><td class="n">3<\/td><td class="n">25%<\/td>/);
  assert.match(j, /<td>\(no type\)<\/td><td>-<\/td>/);
  assert.ok(j.indexOf("AGREE") < j.indexOf("By type and level") && j.indexOf("By type and level") < j.indexOf("land it?"));
  const none = await openPage("ask-judge", { "ask-judge": runnerPage("ask-judge", { extras: { kind: "ask-judge", judge: { ...judge, cells: [] } } }) });
  assert.match(none, /No verdicts under prompt 3fa1c2d\./);
  ctx.setTab("sessions", "runners", "");
});

test("a judge has no tile on the Runners table, and Log's verdict headers link to the runner whose DETAIL= draws it", () => {
  const fs = vm.runInContext("fst", ctx);
  // The links follow the confs: a renamed runner moves the link, no name is hard-coded.
  const judges = { ...fleetData, workers: [{ ...data.workers[0], detail: "ask-judge" }, { ...worker("dispatch-judge"), detail: "dispatch-verdicts" }] };
  onRunners();
  fs.data = judges;
  ctx.renderRunners();
  assert.doesNotMatch(box.innerHTML, /<div class="kb-tile"/, "the judges' tiles moved to their pages");
  st.tab = "log";
  st.arg = "judges";
  const vs = vm.runInContext("vst", ctx);
  vs.data = judges;
  vs.render();
  const ds = vm.runInContext("dspT", ctx);
  ds.render();
  assert.match(dispBox.innerHTML, /<a href="#sessions\/runners\/dispatch-judge">Dispatch judge<\/a>/);
  assert.match(logBox.innerHTML, /<a href="#sessions\/runners\/ask-judge">Answer judge<\/a>/);
  // Negative control: no conf names the block, so the header is plain, not a dead link.
  vs.data = fleetData;
  vs.render();
  ds.render();
  assert.match(dispBox.innerHTML, /<h3 class="sub">Dispatch judge <span/);
  onRunners();
});

test("COST 24H is a runner's dollars linking to Costs, and none is a dash, never $0", () => {
  onRunners();
  vm.runInContext("fst", ctx).data = fleetData;
  ctx.renderRunners();
  const h = box.innerHTML;
  assert.match(h, />cost 24h<\/button><\/th>/);
  assert.match(h, /<td><span class="cchip state bad">Failed<\/span><\/td><td class="n"><a href="#costs">\$4\.50<\/a><\/td>/);
  assert.match(h, /<td><span class="cchip state">Idle<\/span><\/td><td class="n">-<\/td>/, "a runner with no spend reads -");
  vm.runInContext("fst", ctx).data = { ...fleetData, who: fleetData.who.map((r) => ({ ...r, cost_estimated: r.cost_24h != null })) };
  ctx.renderRunners();
  assert.match(box.innerHTML, /<a href="#costs">~\$4\.50<\/a>/, "an estimated figure is marked on the screen");
  assert.doesNotMatch(h, /\$0\.00/);
});
