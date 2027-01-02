// Unit tests for Sessions' Runners inner tab (.local/src/agent-web/static/fleet.js), the table of
// agentctl runners and each runner's page, run by `node --test` from tests/unit/agent_web_queue.bats.
// The page's real scripts load into one vm context, as the browser loads them; only the DOM is a
// stub. Both pages are hub_core::fleet::page's sections, tested in Rust (what each row and section
// says); this checks the wiring: where a row opens, the bars and their keys, the run log, the action
// bar, the reads, and that the retired `#fleet` links land here.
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
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const parts = { "runners-body": part(), "runners-tiles": part(), "runners-facets": part(), "runners-head": part() };
const doc = { getElementById: (id) => (id === "ov-runners" ? box : id === "scroll" ? scroll : parts[id] || el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el() };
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
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "select.js", "page.js", "log.js", "infra.js", "ci.js", "actions.js", "board.js", "jobs.js", "watch.js", "shepherd.js", "lanes.js", "sessions.js", "fleet.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });

// hub_core::view's JSON, as hub_core::fleet::page sends it (serde: a part's kind tags it flat).
const shown = (role, text) => ({ role, text });
const run = (text, tone = "plain", href) => ({ text: shown("note", text), tone, ...(href ? { href } : {}) });
const line = (text, tone = "plain", href) => ({ kind: "line", runs: [run(text, tone, href)] });
const cell = (v, o = {}) => ({ v, ...o });
const col = ([key, name, o = {}]) => ({ key, name, ...o });
// A table::Summary over `n` rows, sorted on nothing, its columns those keys.
const summary = (keys, n, o = {}) => ({ q: "", state: "", sort: "", dir: "desc", total: n, shown: n, states: [{ name: "all", n }], facets: [],
  columns: keys.map((key) => ({ key, sort: null, next_sort: key, next_dir: "desc" })), ...o });
const tablePart = (pre, id, cols, rows, o = {}) => ({ kind: "table", pre, id, hint: "search", cols: cols.map(col), rows, view: summary(cols.map((c) => c[0]), rows.length), ...o });

const st = vm.runInContext("st", ctx);
// The Runners inner tab shown, its table and no runner page.
const onRunners = () => { st.tab = "sessions"; st.arg = "runners"; st.page = ""; st.sel = null; };

// The list: page::runners_page's one section, its reload, the legend under a fold, then the table.
const RCOLS = [["kind", "kind"], ["who", "who", { lead: true }], ["state", "state", { pill: true }], ["cost", "cost 24h", { num: true }], ["since", "since", { num: true }],
  ["for", "for"], ["doing", "doing now", { flex: true }], ["under", "under it"]];
const wrow = (who, o = {}) => ({ key: who, cells: [cell(o.kind || "observe", { tone: "dim" }), cell(who, o.href === null ? {} : { href: `#sessions/runners/${who}` }),
  cell(o.state || "idle", { tone: o.tone || "plain" }), o.cost ? cell(o.cost, { href: "#costs" }) : cell("-"), cell("11m"),
  cell(o.for || "Answers asks it can"), cell(o.doing || "next 14:00"), cell(o.under || "", { tone: "dim" })] });
const people = [
  wrow("fleet-dispatch", { kind: "lead", for: "Starts a one-shot session per small agent row", under: "2 sessions" }),
  wrow("ask-judge", { state: "failed", tone: "bad", cost: "$4.50", doing: "no gateway route (2 failed 24h)" }),
  wrow("inbox-triage", { for: "files the inbox" }),
];
const RUNNERS_VIEW = { states: [{ name: "all", n: 3 }, { name: "lead", n: 1 }, { name: "observe", n: 2 }, { name: "failed", n: 1 }],
  facets: [{ key: "kind", on: [], clear: "", values: [{ value: "lead", n: 1, pct: 50, on: false, q: "kind:lead" }] }] };
const runnersPage = (o = {}) => {
  const rows = o.rows || people;
  const lead = o.lead || [{ kind: "fold", fold: { key: "kinds" }, name: shown("note", "What each kind means"), parts: [line("lead runs or watches the sessions", "dim"), line("observe reports", "dim")] }];
  const table = tablePart("r", "runners", RCOLS, rows, {
    hint: "search, or kind:lead state:failed -who:shepherd",
    head: { name: shown("title", "Runners"), count: String(rows.length), tone: "plain", says: shown("note", "$4.50 in 24h") },
    view: summary(RCOLS.map((c) => c[0]), rows.length, { ...RUNNERS_VIEW, ...o.view }),
    empty: shown("note", "No runner without a timer in ~/.config/agentctl/agents; scheduled ones are on Schedules."),
  });
  return { page: [{ id: "runners", parts: [{ kind: "ctl", ctl: "runners-reload", target: "" }, ...lead, table] }] };
};
const fleetData = runnersPage();

test("a runner row carries its key and its WHO links its page; a state is its pill and the cost links Costs", () => {
  onRunners();
  const f = vm.runInContext("fst", ctx);
  f.data = fleetData;
  ctx.renderRunners();
  const h = box.innerHTML;
  assert.match(h, /<tr class="click" data-key="fleet-dispatch"><td class="muted">lead<\/td>/);
  assert.match(h, /href="#sessions\/runners\/ask-judge">ask-judge<\/a>/);
  assert.match(h, /<td><span class="cchip state bad">Failed<\/span><\/td><td class="n"><a[^>]* href="#costs">\$4\.50<\/a><\/td>/);
  assert.match(h, /id="runners-q" data-tsearch/, "the bar is the shared one");
  assert.equal((h.match(/data-tsort=/g) || []).length, RCOLS.length, "every hub-core column has its header");
  assert.match(h, /data-fv="lead" value="kind:lead">/, "kind's dropdown");
  assert.match(h, /Runners <span class="n">3<\/span>/, "the head counts the runners");
  // A row the server sent no link for draws its text.
  f.data = runnersPage({ rows: [wrow("fleet-dispatch", { href: null })] });
  ctx.renderRunners();
  assert.match(box.innerHTML, /<td>fleet-dispatch<\/td>/);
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

test("the lines over the table are hub-core's: the legend, a read's error and the unled sessions", () => {
  onRunners();
  const f = vm.runInContext("fst", ctx);
  f.data = fleetData;
  doc.activeElement = null;
  ctx.renderRunners();
  // The legend is reference text, shut under its fold until opened.
  assert.match(box.innerHTML, /<details class="cfold"[^>]*><summary>What each kind means<\/summary>.*<div class="cline"><span class="muted">lead runs or watches the sessions<\/span><\/div>/s);
  assert.doesNotMatch(box.innerHTML, /<details class="cfold"[^>]* open[^>]*><summary>What each kind means/);
  assert.doesNotMatch(box.innerHTML, /sessions no lead oversees/);
  f.data = runnersPage({ lead: [line("agents dir unreadable", "warn"), { kind: "line", runs: [run("2 sessions no lead oversees", "warn", "#sessions/sessions")] }] });
  ctx.renderRunners();
  assert.match(box.innerHTML, /agents dir unreadable/);
  assert.match(box.innerHTML, /href="#sessions\/sessions"[^>]*>2 sessions no lead oversees<\/a>/);
});

test("a click on a runner row opens the page its WHO links; a link, or a row outside Runners, does not", () => {
  onRunners();
  vm.runInContext("fst", ctx).data = fleetData;
  ctx.renderRunners();
  const row = (href) => ({ querySelector: (sel) => (sel === 'a[href*="runners/"]' ? { getAttribute: () => href } : null) });
  const target = (hits, inRunners = true) => ({ closest: (sel) => (sel === "#ov-runners" ? (inRunners ? box : null) : hits[sel] || null), dataset: {} });
  click({ target: target({ "tr[data-key]": row("#sessions/runners/x") }) });
  assert.equal(ctx.location.hash, "#sessions/runners/x");
  ctx.location.hash = "";
  click({ target: target({ "a, button, select, input": {}, "tr[data-key]": row("#sessions/runners/y") }) });
  assert.equal(ctx.location.hash, "", "a link is the browser's");
  click({ target: target({ "tr[data-key]": row("#sessions/runners/z") }, false) });
  assert.equal(ctx.location.hash, "", "another inner tab's row is its own");
});

test("typing repaints the rows and leaves the search box in place", () => {
  onRunners();
  const f = vm.runInContext("fst", ctx);
  f.data = fleetData;
  ctx.renderRunners();
  const before = box.innerHTML;
  doc.activeElement = { id: "runners-q" };
  ctx.renderRunners();
  assert.equal(box.innerHTML, before, "the page around the box is not rebuilt");
  assert.match(parts["runners-body"].innerHTML, /inbox-triage/);
  doc.activeElement = null;
});

test("a search with no hit says so, and an unconfigured fleet says where runners are", () => {
  onRunners();
  const f = vm.runInContext("fst", ctx);
  f.data = runnersPage({ rows: [], view: { total: 3, q: "nope" } });
  ctx.renderRunners();
  assert.match(box.innerHTML, /No row on all matches &quot;nope&quot;\./);
  f.data = runnersPage({ rows: [] });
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

// The runner page, `#sessions/runners/<name>`: fleet.rs `runner_json`, hub-core's sections beside
// the runs the page shows and their log titles, fetched only when it opens.
const job = (o) => ({ source: "agentctl", job: "inbox-triage", state: "done", runs: 1, detail: shown("note", ""), ...o });
const runs = [
  job({ ok: false, result: "FAILED", started: 1793941000, finished: 1793941060, secs: 60, log: { kind: "runner", invocation: "1a2b3c4d", out: [0, 120], err: [0, 0] } }),
  job({ ok: true, result: "WORKED", started: 1793930000, finished: 1793930030, secs: 30 }),
];
const runRow = (j) => ({ key: `agentctl|inbox-triage|${j.started}`, cells: [cell("10:30"), cell(`${j.secs}s`), cell(j.result, { tone: j.ok ? "ok" : "bad" }), cell("inv", { tone: "dim" })] });
const RUN_COLS = [["started", "started", { num: true }], ["took", "took", { num: true }], ["result", "result", { pill: true }], ["detail", "detail", { flex: true }]];
const ACT_COLS = [["when", "when"], ["outcome", "outcome", { pill: true }], ["text", "text"]];
const runnerPage = (name, o = {}) => ({
  name,
  page: [
    { id: "runner", head: { name: shown("title", name), tone: "plain", says: shown("note", "observe") }, parts: [
      { kind: "keys", keys: "[ ] runner  Esc all runners" },
      line("files the inbox", "dim"),
      { kind: "ctl", ctl: o.call ? "runners-reload" : "runner-verbs", target: name },
      { kind: "tiles", tiles: [{ label: shown("note", "RUNS 14D"), value: shown("note", "2"), hue: "ink", sub: [run("1 failed", "bad")] }] },
      line("status: 3 filed; retry 14:20"),
    ] },
    { id: "runs", head: { name: shown("title", "Runs"), count: "2", tone: "warn", says: shown("note", "14 days of runs.jsonl") },
      parts: o.runs === false ? [line("no run in 14 days", "dim")] : [tablePart("ur", "runner-ur", RUN_COLS, runs.map(runRow))] },
    { id: "status", head: { name: shown("title", "Status and activity"), tone: "plain" },
      parts: [tablePart("ua", "runner-ua", ACT_COLS, [{ cells: [cell("09:00"), cell("WORKED", { tone: "ok" }), cell("3 filed")] }])] },
    ...(o.extra || []),
    { id: "conf", head: { name: shown("title", "Conf"), tone: "plain" }, parts: [
      { kind: "fold", fold: { key: "conf" }, name: shown("note", "1 settings"), parts: [{ kind: "table", pre: "", id: "", hint: "", cols: [col(["key", "key"]), col(["value", "value"])], rows: [{ cells: [cell("API_TOKEN"), cell("(set)")] }] }] },
    ] },
  ],
  runs: o.runs === false ? [] : runs,
  titles: o.runs === false ? [] : ["FAILED 10:30", "WORKED 07:33"],
});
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
  assert.match(box.innerHTML, /href="#sessions\/runners\/ask-judge">ask-judge<\/a>/);
  assert.deepEqual(asked.filter((u) => u.includes("/runner")), [], "the table never reads a runner page");
});

test("a runner page carries its action bar: a runner's Run now, Stop and Restart, and Reload; a called one only Reload", async () => {
  const p = (name, label, danger = false) => ({ name, label, describe: name, danger, confirm: danger ? "twice" : "once", on: "runner", params: [] });
  vm.runInContext(`AB.rows = ${JSON.stringify([p("runner-run", "Run now"), p("runner-stop", "Stop", true), p("runner-restart", "Restart"), p("runners-reload", "Reload")])}`, ctx);
  try {
    let h = await openPage("inbox-triage", { "inbox-triage": runnerPage("inbox-triage") });
    assert.match(h, /<span class="abar" data-abar="runner:inbox-triage"><button class="btn sm" data-abn="runner-run"[^>]*>Run now<\/button> <button class="btn sm danger" data-abn="runner-stop"[^>]*>Stop<\/button> <button class="btn sm" data-abn="runner-restart"[^>]*>Restart<\/button> <button class="btn sm" data-abn="runners-reload"[^>]*>Reload<\/button><\/span>/);
    h = await openPage("ask-judge", { "ask-judge": runnerPage("ask-judge", { call: true }) });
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

test("a runner page draws hub-core's sections in order, each list under its own bar, the conf folded", async () => {
  const h = await openPage("inbox-triage", { "inbox-triage": runnerPage("inbox-triage") });
  assert.deepEqual(asked.filter((u) => u.includes("/runner")), ["/api/fleet/runner?name=inbox-triage"]);
  assert.match(h, /inbox-triage/);
  assert.match(h, /<span class="tl">RUNS 14D<\/span><span class="tv">2<\/span>/);
  assert.match(h, /status: 3 filed; retry 14:20/);
  for (const pre of ["ur", "ua"]) assert.match(h, new RegExp(`<div data-tbl="${pre}">`), pre);
  assert.match(h, /<tr class="click" data-key="agentctl\|inbox-triage\|1793941000">.*<span class="cchip state bad">FAILED<\/span>/);
  assert.match(h, /<span class="cchip state ok">WORKED<\/span>/, "an activity outcome is a green pill");
  assert.match(h, /<details class="cfold" data-k="conf"><summary>1 settings<\/summary>/, "the conf is folded shut");
  assert.ok(h.indexOf("RUNS 14D") < h.indexOf('data-tbl="ur"') && h.indexOf('data-tbl="ur"') < h.indexOf('data-tbl="ua"') && h.indexOf('data-tbl="ua"') < h.indexOf("API_TOKEN"));
  assert.doesNotMatch(h, /\[ \] runner/, "the keys are the terminal's");
});

test("a click on a run opens its log under the runs, read by the run's byte range, and marks its row", async () => {
  await openPage("inbox-triage", { "inbox-triage": runnerPage("inbox-triage") });
  const rows = [{}, {}];
  const row = (i) => Object.assign(rows[i], { closest: (sel) => (sel === '[data-tbl="ur"]' ? {} : null), parentElement: { querySelectorAll: () => rows } });
  click({ target: { closest: (sel) => (sel === "#ov-runners" ? box : sel === "tr[data-key]" ? row(0) : null), dataset: {} } });
  await flush();
  const h = box.innerHTML;
  assert.match(h, /<h3 class="sub">Log <span class="muted">FAILED 10:30<\/span><\/h3><pre class="panel joblog">run log text<\/pre>/);
  assert.ok(h.indexOf("joblog") < h.indexOf('data-tbl="ua"'), "the log sits under the runs");
  assert.match(h, /<tr class="sel click" data-key="agentctl\|inbox-triage\|1793941000">/);
  assert.ok(asked.some((u) => u.startsWith("/api/jobs/log?ref=") && decodeURIComponent(u).includes('"out":[0,120]')), "the log is the run's byte range");
});

test("a runner page's lists send their own view keys with the read; Runners' and the Sessions table's do not", async () => {
  await openPage("inbox-triage", { "inbox-triage": runnerPage("inbox-triage") });
  st.views.sessions = "q=mine&rq=x&uaq=outcome:FAILED&ucs=error";
  asked = [];
  vm.runInContext("refreshRunner()", ctx);
  await flush();
  assert.deepEqual(asked.filter((u) => u.startsWith("/api/fleet")), ["/api/fleet/runner?name=inbox-triage&uaq=outcome%3AFAILED&ucs=error"]);
  st.views.sessions = "";
});

test("a judge's verdicts are a table under the v keys: a chip re-reads the page with its state", async () => {
  const verdicts = tablePart("v", "runner-v", [["when", "when"], ["question", "question", { flex: 20, clamp: true }]], [{ cells: [cell("09:00"), cell("land it?")] }], {
    hint: "search", view: summary(["when", "question"], 120, { states: [{ name: "all", n: 120 }, { name: "wrong", n: 7, tone: "bad" }] }),
  });
  const judge = runnerPage("ask-judge", { extra: [{ id: "judge", head: { name: shown("title", "Answer judge"), tone: "plain" }, parts: [verdicts] }] });
  const h = await openPage("ask-judge", { "ask-judge": judge });
  assert.match(h, /<div data-tbl="v">.*data-ts="wrong"/s);
  // A clamped column wraps at two lines, the whole on hover (hub_core::view::Col::clamped).
  assert.match(h, /<td class="wrap"><div class="c2" title="land it\?">land it\?<\/div><\/td>/);
  asked = [];
  const t = { dataset: {}, closest: (sel) => (sel === "#ov-runners" ? box : sel === "[data-tbl]" ? { dataset: { tbl: "v" } } : sel === "[data-ts]" ? { dataset: { ts: "wrong" } } : null) };
  click({ type: "click", target: t });
  await flush();
  assert.deepEqual(asked.filter((u) => u.startsWith("/api/fleet")), ["/api/fleet/runner?name=ask-judge&vs=wrong"]);
  st.views.sessions = "";
  ctx.setTab("sessions", "runners", ""); // leaving the page forgets what it opened
});

test("a runner with no runs says so, and an unknown runner shows the server's words", async () => {
  const h = await openPage("quiet", { quiet: runnerPage("quiet", { runs: false }) });
  assert.match(h, /no run in 14 days/);
  assert.doesNotMatch(h, /kb-card err|data-tbl="ur"/);
  const miss = await openPage("nope", {});
  assert.match(miss, /<div class="kb-card err">Could not read fleet \(HTTP 404\): no runner named nope/);
});
