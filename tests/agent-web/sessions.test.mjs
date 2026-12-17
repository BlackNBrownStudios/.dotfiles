// Unit tests for the Sessions page (.local/src/agent-web/static/sessions.js, with the folds in
// watch.js and shepherd.js), run by `node --test` from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context; only
// the DOM is a stub.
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
const box = (id) => (boxes[id] ||= Object.assign(el(), { innerHTML: "", scrollTop: 0, hidden: false, textContent: "", querySelectorAll: () => [] }));
const doc = { getElementById: box, addEventListener() {}, createElement: el, body: el(), querySelector: el, querySelectorAll: () => [] };
// The split pane's media query (sessions.js SPLIT): narrow unless a test widens it.
const mq = { matches: false, addEventListener() {} };
// The phone width (ui.js PHONE_WIDTH) is its own query: narrow unless a test shrinks it.
const mqPhone = { matches: false, addEventListener() {} };
const store = new Map();
const ctx = vm.createContext({
  console,
  matchMedia: (q) => (/max-width/.test(q) ? mqPhone : mq),
  URLSearchParams,
  document: doc,
  window: { addEventListener() {} },
  location: { hash: "", pathname: "/" },
  history: { replaceState() {} },
  fetch: async () => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => [] }),
  localStorage: { getItem: (k) => (store.has(k) ? store.get(k) : null), setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k) },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "waiting.js", "watch.js", "actions.js", "shepherd.js", "sessions.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });

const agent = (target, o) => ({ target, session: target + "-id", status: "idle", summary: { text: "" }, project: "dotfiles", ...o });
const state = (target, bucket, o) => ({ target, session_id: target + "-id", bucket, topic: `task of ${target}`, idle_min: 5, ...o });

// st, wst and shst are top-level consts of the page's scripts: the vm sees them, ctx does not.
// The vm's arrays are another realm's: compare their JSON.
const plain = (v) => JSON.parse(JSON.stringify(v));
const note = (text) => ({ role: "note", text });
const run = (code, d) => { ctx.__d = d; return vm.runInContext(code, ctx); };
run(`var __api = api`);
// A write goes out through mutate's reach, never api: the tests' api stub answers it as the server
// would (a throw is a 400 with its words), so one stub plays the server for reads and writes.
run(`reach = ((low) => async (p, o) => {
  if (!o || !o.method || o.method === "GET") return low(p, o);
  try { const v = await api(p, o); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => v }; }
  catch (e) { return { ok: false, status: 400, statusText: "", headers: { get: () => "text/plain" }, text: async () => e.message }; }
})(reach)`);

const row = (key, o) => ({ key, bucket: "WORKING", project: "dotfiles", activity: { role: "note", text: "" }, task: { role: "name", text: `task of ${key}` }, item: "", target: key, session_id: key + "-id", pr: null, pr_state: "", ci: "", phases_done: null, phases_total: null, idle_min: 3, ended: "", finished: null, cost_usd: null, account: "a", harness: "claude", source: "live", unlinked: false, ...o });
const ROWS = [
  row("hub/b:1", { bucket: "NEEDS", pr: "12", pr_state: "open", ci: "PASS", phases_done: 2, phases_total: 4, cost_usd: 1.2, runs_on: "local", agent: { target: "hub/b:1", session: "hub/b:1-id", attached: false, parked: true } }),
  row("lab/x:1", { bucket: "STALLED", idle_min: 1980, runs_on: "razer-laptop" }),
  row("ucp-394", { bucket: "DONE", target: "", session_id: "s9", item: "ucp-394", pr: "1915", pr_state: "merged", ended: "ended", idle_min: null, source: "queue", harness: "codex", close: "now" }),
];
const TABLE = { q: "", state: "", shown: 3, total: 3, facets: [{ key: "project", clear: "", on: [], values: [{ q: "project:dotfiles", value: "dotfiles", n: 3, pct: 50, on: false }] }],
  states: [{ name: "live", n: 2 }, { name: "running", n: 0 }, { name: "needs you", n: 1, tone: "bad" }, { name: "stalled", n: 1, tone: "warn" }, { name: "ended today", n: 1, tone: "ok", means: note("ended today") }, { name: "all", n: 3 }],
  columns: ["bucket", "project", "task", "by", "pr", "phases", "idle", "ctx", "acct", "harness", "close", "item", "source", "session", "machine"].map((key) => ({ key, sort: "", next_sort: key, next_dir: "asc" })) };
const CAP = { parts: [{ name: { role: "chip", text: "LIVE" }, value: { role: "chip", text: "38" }, sub: { role: "sub", text: "14 hand, 18 dispatched (0/40 run units, 3 per pass), 6 other" }, text: { role: "note", text: "38 live: 14 hand, 18 dispatched (0/40 run units, 3 per pass), 6 other" }, warn: false, action: null, confirm: { role: "note", text: "" } },
  { name: { role: "chip", text: "DISPATCH" }, value: { role: "chip", text: "on" }, sub: { role: "sub", text: "next 13:01" }, text: { role: "note", text: "dispatch on, next 13:01" }, warn: false, action: null, confirm: { role: "note", text: "" } },
  { name: { role: "chip", text: "SHEPHERD" }, value: { role: "chip", text: "stopped" }, sub: { role: "sub", text: "" }, text: { role: "note", text: "shepherd timer stopped" }, warn: true, action: "runners-reload", confirm: { role: "note", text: "Reload the runners?" } }], live: 38, unlinked: 21, errors: ["fleet-dispatch headroom: exit 1"] };
// GET /api/action's rows the tests press (hub-core action_table::table, serialized).
const ROWS_ACT = [
  { name: "runners-reload", label: "Reload", describe: "re-arm the timers", danger: false, confirm: "once", on: "runners", params: [] },
  { name: "runner-stop", label: "Stop", describe: "stop this runner's pass", danger: true, confirm: "twice", on: "runner", params: [{ name: "target", kind: "word", required: true }] },
  { name: "shepherd-skip", label: "Skip", describe: "leave this due line", danger: false, confirm: "once", on: "due", params: [{ name: "line", kind: "text", required: true }, { name: "why", kind: "text", required: true }] },
];

function setup() {
  mq.matches = false;
  run("QUERY.clear()"); // each test reads afresh, as on a new page
  run(`st.tab = "sessions"; st.sel = null; st.view = "page"; st.views = {}; st.arg = ""; api = __api; AB.rows = __d.act; AB.armed = {}; AB.msg = {}; AB.vals = {};
    st.agents = __d.agents; wst.data = __d.watch; shst.data = __d.shep; sst.data = __d.table; sst.cap = __d.cap; sst.snap = null; sst.snapErr = null;`, {
    act: ROWS_ACT,
    table: { rows: ROWS, errors: [], table: TABLE },
    cap: CAP,
    agents: [agent("hub/a:1"), agent("hub/b:1", { parked: true }), agent("hub/shep:1"), agent("hub/c:1")],
    watch: { state: { sessions: [state("hub/a:1", "WORKING", { pr: "12", ci: "PASS", eta: "14:05" }), state("hub/b:1", "NEEDS"), state("lab/x:1", "STALLED")] }, transitions: [],
      lanes: { t0: 0, until: 86400000, lanes: [{ target: "a:1", gone: false, segs: [{ a: 0, b: 86400000, key: "WORKING", span: "00:00-00:00" }] }, { target: "old:2", gone: true, segs: [] }] } },
    shep: { target: "hub/shep:1", status: "idle", pass: { flags: [], why: note(""), now: note("pass 0123abcd running, 4m:"), attach: "tmux attach -t sh", last: note("no verdict on record"), totals: note("last 24h: 1 passes, 0 nudges, 0 escalations, 0 skips; 2 due, 0 skipped, 0 paged") }, ledger: { due: [{}, {}] }, rundowns: [] },
  });
  // The page already holds these answers (query.js), so a show reads only what is stale or missing.
  run(`querySet("/api/watch", wst.data); querySet("/api/sessions/capacity", sst.cap); querySet(sst.path(), sst.data)`);
}

test("the header is hub-core's parts as typed tiles: a stopped timer is amber with a Reload, and nothing runs until confirmed", async () => {
  setup();
  run("sst.render()");
  let html = boxes["ov-sessions"].innerHTML;
  assert.match(html, /<div class="kb-tiles roomy stats">/);
  assert.match(html, /<div class="kb-tile" style="--c:var\(--b-working\)"><span class="tl">LIVE<\/span><span class="tv">38<\/span><span class="ts1">14 hand, 18 dispatched \(0\/40 run units, 3 per pass\), 6 other<\/span><\/div>/);
  assert.match(html, /<span class="tl">DISPATCH<\/span><span class="tv">on<\/span><span class="ts1">next 13:01<\/span>/);
  assert.doesNotMatch(html, / \| /, "no run-on line of parts");
  assert.match(html, /<div class="kb-tile" style="--c:var\(--b-stalled\)"><span class="tl">SHEPHERD<\/span><span class="tv">stopped<\/span><span class="ts1"> <span class="abar" data-abar="cap:2"><button class="btn sm" data-abn="runners-reload"[^>]*>Reload<\/button>/);
  assert.equal(html.match(/data-abn/g).length, 1, "a running timer has no button");
  assert.match(html, /21 of 38 live sessions have no queue item <button class="btn sm" data-unlinked>Show/);
  assert.match(html, /fleet-dispatch headroom: exit 1/, "what could not be read says so");
  const sent = [];
  run(`var __sent = __d; api = async (p, o) => { __sent.push([p, o && o.body]); return p.startsWith("/api/action/") ? { output: "" } : __api(p, o); }`, sent);
  ctx.CSS = { escape: (x) => x };
  try {
    run(`abPress("cap:2", { abn: "runners-reload" })`);
    run("sst.render()");
    html = boxes["ov-sessions"].innerHTML;
    assert.match(html, /Reload the runners\? <button class="btn sm" data-abgo data-pending="ab:[^"]*">Yes, reload<\/button>/, "the part's own confirm words");
    assert.doesNotMatch(html, /data-abn=/);
    assert.deepEqual(sent.filter(([p]) => p.startsWith("/api/action")), [], "arming runs nothing");
    await run(`abPress("cap:2", { abgo: "" })`);
    await new Promise((r) => setImmediate(r));
    assert.deepEqual(plain(sent).filter(([p]) => p.startsWith("/api/action/")), [["/api/action/runners-reload", JSON.stringify({ confirm: true })]]);
  } finally { delete ctx.CSS; }
});

test("a dangerous row asks twice, and a bar posts only its row's params with what the reader typed", async () => {
  setup();
  const sent = [];
  run(`var __sent = __d; api = async (p, o) => { __sent.push([p, o && o.body]); return { output: "ok" }; }`, sent);
  ctx.CSS = { escape: (x) => x };
  try {
    run(`actBar("runner:x", ["runner-stop", "runners-reload"], { target: "x" })`);
    run(`abPress("runner:x", { abn: "runner-stop" }); abPress("runner:x", { abgo: "" })`);
    assert.equal(run(`AB.armed["runner:x"].twice`), true, "the first Yes only asks again");
    assert.match(run(`abInner("runner:x")`), /^<span class="capask">Sure\? Stop\? This will stop this runner&#39;s pass\. <button class="btn sm danger" data-abgo/);
    assert.equal(sent.length, 0);
    run(`abPress("runner:x", { abgo: "" })`);
    await new Promise((r) => setImmediate(r));
    run(`abPress("runner:x", { abn: "runners-reload" }); abPress("runner:x", { abgo: "" })`);
    await new Promise((r) => setImmediate(r));
    run(`actBar("due:l", ["shepherd-skip"], { line: "stalled: lab/x:1" })`);
    run(`abPress("due:l", { abn: "shepherd-skip" })`);
    assert.match(run(`abInner("due:l")`), /<input class="abin" data-abin="why" value="" placeholder="why \(required\)" aria-label="why \(required\)">/, "a param the record does not give is an input");
    run(`AB.vals["due:l"] = { why: "waits on CI" }; abPress("due:l", { abgo: "" })`);
    await new Promise((r) => setImmediate(r));
    assert.deepEqual(plain(sent), [
      ["/api/action/runner-stop", JSON.stringify({ confirm: true, target: "x" })],
      ["/api/action/runners-reload", JSON.stringify({ confirm: true })],
      ["/api/action/shepherd-skip", JSON.stringify({ confirm: true, line: "stalled: lab/x:1", why: "waits on CI" })],
    ]);
    assert.match(run(`abInner("due:l")`), /Skip: done\.\nok/);
  } finally { delete ctx.CSS; }
});

test("an open session's rows run on /api/action with the table's confirm and only the params each declares", async () => {
  // actbar.js reads the rows once at load; let that read land first, or its empty answer replaces these rows.
  for (let i = 0; i < 20 && run("AB.loading"); i++) await new Promise((r) => setImmediate(r));
  setup();
  const on = (name, label, confirm, danger, more = []) => ({ name, label, describe: `${name} it`, danger, confirm, on: "session", params: [{ name: "target", kind: "target", required: true }, ...more] });
  run(`AB.rows = AB.rows.concat(__d)`, [on("park", "Park", "once", false), on("stop", "Stop session", "twice", true), on("approve-plan", "Approve plan", "once", false),
    on("move", "Move", "once", false, [{ name: "account", kind: "word", required: true }])]);
  const sent = [];
  run(`var __sent = __d; api = async (p, o) => { if (p.startsWith("/api/action/")) __sent.push([p, o && o.body]); return p === "/api/action" ? AB.rows : p === "/api/agents" ? [] : { output: "" }; }`, sent);
  ctx.CSS = { escape: (x) => x };
  try {
    run(`st.accounts = ["a", "bnb"]; st.sel = __d; renderActs()`, { target: "lab/x:1", account: "a", actions: ["park", "stop", "approve-plan", "move"] });
    const key = "session:lab/x:1", press = (d) => run(`abPress(__d.k, __d.d)`, { k: key, d });
    const acts = () => boxes.acts.innerHTML;
    assert.match(acts(), /^<details class="pfold" data-pf="acts" open><summary>Actions<\/summary><div class="actrow"><span class="abar" data-abar="session:lab\/x:1"><button class="btn sm" data-abn="park"/, "the session's rows are one action bar in one fold");
    press({ abn: "park" });
    assert.equal(sent.length, 0, "a once row arms");
    assert.match(acts(), /^<div class="actrow"><span class="abar" data-abar="session:lab\/x:1"><span class="capask">Park\? This will park it\./, "the press redraws the part: an armed confirm is never folded away");
    press({ abgo: "" });
    await new Promise((r) => setImmediate(r));
    assert.match(acts(), /^<div class="actrow">.*<div class="msg">Park \(lab\/x:1\): done\./s, "a result stays outside the fold");
    press({ abn: "stop" }); press({ abgo: "" });
    assert.equal(sent.length, 1, "a twice row's first Yes only asks again");
    press({ abgo: "" });
    await new Promise((r) => setImmediate(r));
    press({ abn: "approve-plan" });
    await new Promise((r) => setImmediate(r));
    assert.equal(sent.length, 2, "approve-plan arms its confirm, so one click approves no plan");
    assert.match(acts(), /Approve plan\? This will approve-plan it\./);
    press({ abgo: "" });
    await new Promise((r) => setImmediate(r));
    press({ abn: "move" });
    assert.match(run(`abInner(__d)`, key), /<select class="abin" data-abin="account" aria-label="account \(required\)"><option value="">account \(required\)<\/option><option>bnb<\/option><\/select>/, "a move picks from the other accounts");
    run(`AB.vals[__d] = { account: "bnb" }`, key);
    press({ abgo: "" });
    await new Promise((r) => setImmediate(r));
    const body = (o) => JSON.stringify({ confirm: true, target: "lab/x:1", ...o });
    assert.deepEqual(plain(sent), [["/api/action/park", body()], ["/api/action/stop", body()], ["/api/action/approve-plan", body()], ["/api/action/move", body({ account: "bnb" })]]);

    // Move is offered only when there is another account to move to.
    run(`delete AB.msg[__d]; st.accounts = ["a"]; renderActs()`, key);
    assert.match(acts(), /data-abn="park"/);
    assert.doesNotMatch(acts(), /data-abn="move"/, "no other account: no Move");
    // NEGATIVE CONTROL: with another account, the same session offers Move.
    run(`st.accounts = ["a", "bnb"]; renderActs()`);
    assert.match(acts(), /data-abn="move"/);

    // A session none of whose rows are read draws no empty Actions fold.
    run(`st.sel = __d; renderActs()`, { target: "lab/y:1", account: "a", parked: true, actions: ["unpark"] });
    assert.equal(acts(), "");
    assert.equal(boxes.acts.hidden, true);
  } finally { delete ctx.CSS; run(`st.sel = null`); }
});

test("a redraw while a move's account select has focus keeps the focus and sets no caret", () => {
  setup();
  const key = "session:lab/x:1";
  let focused = 0;
  // A select has no selectionStart and no setSelectionRange (a plain object, not the stub proxy).
  const select = { dataset: { abin: "account" }, closest: () => ({ dataset: { abar: key } }), focus() { focused++; } };
  const q0 = doc.querySelector;
  ctx.CSS = { escape: (x) => x };
  doc.activeElement = select;
  doc.querySelector = () => select;
  try {
    let drawn = 0;
    ctx.__draw = () => { drawn++; };
    vm.runInContext("abKeep(__draw)", ctx);
    assert.equal(drawn, 1);
    assert.equal(focused, 1, "the select has the focus again");
    // NEGATIVE CONTROL: a text input gets its caret back.
    let caret = null;
    const input = { ...select, selectionStart: 3, setSelectionRange(a) { caret = a; } };
    doc.activeElement = input; doc.querySelector = () => input;
    vm.runInContext("abKeep(__draw)", ctx);
    assert.equal(caret, 3);
  } finally { delete doc.activeElement; doc.querySelector = q0; delete ctx.CSS; delete ctx.__draw; }
});

test("a due line's Skip bar is keyed by the line's key, so a check that moves its minutes keeps the confirm and the why typed", () => {
  setup();
  const due = (line) => ({ key: "nudge STALLED: hub/a:1 idle Nm", role: "shepherd", first_seen: 0, line, unhandled: false });
  const at = (h) => (h.match(/data-abar="([^"]*)"/) || [])[1];
  const first = at(run(`dueRow(${JSON.stringify(due("nudge STALLED: hub/a:1 idle 40m"))})`));
  const next = at(run(`dueRow(${JSON.stringify(due("nudge STALLED: hub/a:1 idle 41m"))})`));
  assert.equal(first, "due:nudge STALLED: hub/a:1 idle Nm");
  assert.equal(next, first, "the same due line keeps its bar");
  assert.match(run(`dueRow(${JSON.stringify(due("nudge STALLED: hub/a:1 idle 41m"))})`), /idle 41m/, "the line drawn is the current one");
  // Two lines can fold to one key: each keeps a bar of its own, the first under the plain key.
  const two = [due("nudge STALLED: hub/a:1 idle 40m"), due("nudge STALLED: hub/a:1 idle 7m")];
  const bars = JSON.parse(JSON.stringify(run(`(${JSON.stringify(two)}).map(dueRow)`).map(at)));
  assert.deepEqual(bars, ["due:nudge STALLED: hub/a:1 idle Nm", "due:nudge STALLED: hub/a:1 idle Nm#2"]);
});

test("the table is the server's rows in its order, with the overview tiles and the facet", () => {
  setup();
  run("sst.render()");
  const html = boxes["ov-sessions"].innerHTML;
  const order = ["hub/b:1", "lab/x:1", "ucp-394"].map((k) => html.indexOf(`data-key="${k}"`));
  assert.ok(order.every((i) => i >= 0), html);
  assert.deepEqual([...order].sort((a, b) => a - b), order);
  assert.match(html, /<button class="kb-tile" data-tone="ok" data-ts="ended today" title="ended today"><span class="tl">ended today<\/span><span class="tv">1<\/span>/);
  assert.doesNotMatch(html, /data-ts="live"|sessions-chips|class="seg fseg"/, "the tiles are the chips, so the small chip row is gone");
  assert.match(html, /<button class="kb-tile on[^"]*"(?: data-tone="\w+")? data-ts=""[^>]*><span class="tl">live<\/span>/, "live, the opening view, is the lit first tile");
  assert.match(html, /<button class="kb-tile" data-ts="all"/, "the ended rows are one tile away, under all");
  assert.ok(html.indexOf("stiles") < html.indexOf("tqbar"), "the overview row sits on the search bar");
  assert.match(html, /<input type="checkbox" data-tq data-fv="dotfiles" value="project:dotfiles"> <span>dotfiles<\/span> <span class="n">3 \(50%\)<\/span>/);
  assert.match(html, /#12 open <b class="ci pass">PASS<\/b>/);
  assert.match(html, /<td class="n">2\/4<\/td><td class="n">3m<\/td><td class="n">-<\/td><td>a<\/td>/);
  assert.doesNotMatch(html, /\$1\.20|title="sort by cost"/, "the per-session cost is Costs Spend's, not a column here");
  assert.match(html, /title="sort by harness">harness<\/button>/, "the harness is a column");
  assert.match(html, /title="sort by close">close<\/button>/, "the close verdict is a column");
  assert.match(html, /<td>a<\/td><td>codex<\/td><td>now<\/td><td class="muted">-<\/td><\/tr>/, "each row names its harness after its account, then its close verdict, and a queue row no machine");
  assert.match(html, /title="sort by machine">machine<\/button>/, "the machine is a column (ar-3321)");
  assert.match(html, /<td class="muted">razer-laptop<\/td><\/tr>/, "a worker's session names its machine");
  assert.doesNotMatch(html, /data-tsort="(item|source)"/, "item and source are search keys, not columns");
});

test("a row says what the columns do not: parked, no session here, and where an ended row came from", () => {
  setup();
  run("sst.render()");
  const html = boxes["ov-sessions"].innerHTML;
  assert.match(html, /<div class="c2" title="task of hub\/b:1"><span class="pill parked">parked<\/span> task of hub\/b:1<\/div>/);
  assert.match(html, /<span class="pill">no session<\/span> task of lab\/x:1/);
  assert.match(html, /<span class="pill" title="where this row came from">queue<\/span> task of ucp-394/);
  assert.match(html, /<td class="n">ended<\/td>/);
});

const PAGE = { name: "ucp-394", session_id: "s9", target: "", bucket: "DONE", task: { role: "name", text: "the <task>" }, idle: { role: "sub", text: "ended" }, errors: [{ role: "note", text: "notes board: exit 1" }], outcome: "card of s9",
  parts: [{ label: "Queue item", text: { role: "note", text: "ucp-394 (done, high)" }, link: "#queue", warn: false }, { label: "PR", text: { role: "note", text: "#1915 merged" }, link: "https://github.com/o/r/pull/1915", warn: false }, { label: "Asks", text: { role: "note", text: "1 open: ship?" }, link: null, warn: true }] };

test("the overview has no spend tile (Costs owns it), and the tile in force clears the filter", () => {
  setup();
  run(`sst.data = { ...sst.data, table: { ...sst.data.table, state: "stalled", shown: 1 } }`);
  run("sst.render()");
  const html = boxes["ov-sessions"].innerHTML;
  assert.doesNotMatch(html, /SPEND/);
  assert.match(html, /<button class="kb-tile on" data-tone="warn" data-ts="">/);
});

test("an opened session starts on its conversation, not its Details page", () => {
  setup();
  run(`__load = load; load = () => {}; select({ target: "hub/a:1", session: "hub/a:1-id", status: "idle", actions: [] })`);
  assert.equal(run("st.view"), "transcript");
  run(`load = __load`);
});

test("a fleet worker's session opens on its screen, with no conversation to read, and its row names the machine", () => {
  setup();
  run(`__load = load; load = () => {}; select({ target: "razer-laptop@lab/x:1", session: "w-id", status: "busy", host: "razer-laptop", actions: [] })`);
  assert.equal(run("st.view"), "screen");
  assert.equal(run(`$("v-transcript").disabled`), true, "its transcript is on that machine");
  assert.equal(run(`$("compose").hidden`), false, "it has a pane to type into");
  assert.match(run(`sideRow(__d)`, row("razer-laptop@lab/x:1", { agent: { target: "razer-laptop@lab/x:1", session: "w-id", host: "razer-laptop" } })), /dotfiles @razer-laptop/, "the machine is the agent's host, joined by the server");
  assert.doesNotMatch(run(`sideRow(__d)`, row("lab/x:1", { agent: { target: "lab/x:1", session: "l-id" } })), /@/, "a local row names no machine");
  run(`load = __load`);
});

test("from 900px an open session lists the table's rows beside it, the open one marked; narrower, none", async () => {
  setup();
  mq.matches = true;
  await new Promise(setImmediate); // an earlier test's read in flight lands first, so it cannot fire a read in this one
  run(`__load = load; load = () => {}; __asked = []; api = async (u) => { __asked.push(u); return { rows: [], table: TABLE }; }`);
  await run(`openSession("hub/b:1-id")`);
  const html = boxes.side.innerHTML;
  assert.equal((html.match(/class="srow/g) || []).length, 3, "every row of the table's page");
  assert.match(html, /<button class="srow on" data-key="hub\/b:1">/, "the open session is marked");
  assert.match(html, /data-ts=/, "the state chips filter it");
  assert.deepEqual(plain(run("__asked")), [], "a read table that holds the open session is not read again to draw it");
  await new Promise(setImmediate);
  run(`__asked.length = 0`);
  run(`sst.data = null`);
  run(`sessQ.onEvent({ kind: "queue" })`);
  await new Promise(setImmediate);
  assert.match(run("__asked.join()"), /^\/api\/sessions\/table/, "an open session keeps the list fresh");
  mq.matches = false;
  run(`sst.data = __d; renderSide()`, { rows: ROWS, errors: [], table: TABLE });
  assert.equal(boxes.side.innerHTML, "", "under 900px nothing is drawn");
  run(`load = __load; api = __api`);
});

test("every row is a link to its page, keeping the table's view for Back", () => {
  setup();
  run(`location.hash = ""; sessionClick(sst.data.rows[0])`);
  assert.equal(run("location.hash"), "#sessions/sessions/hub%2Fb%3A1-id", "a session on a pane, by its session id");
  run(`st.views.sessions = "q=pr%3Aopen"; sessionClick(sst.data.rows[2])`);
  assert.equal(run("location.hash"), "#sessions/sessions/s9?q=pr%3Aopen", "an ended one, by its session id");
  run(`st.views.sessions = "q=pr%3Aopen&rq=dispatch&vs=failed"; sessionClick(sst.data.rows[2])`);
  assert.equal(run("location.hash"), "#sessions/sessions/s9?q=pr%3Aopen", "the Sessions view only, not Runners' r or the verdicts' v keys");
  run(`st.views.sessions = ""; sessionClick({ ...sst.data.rows[2], session_id: "" })`);
  assert.equal(run("location.hash"), "#sessions/sessions/ucp-394", "no session id, by its row key");
});

test("a transcript that answers after the view moved back to the page does not cover it", async () => {
  run("QUERY.clear()");
  await run(`(async () => {
    let answer; api = () => new Promise((r) => { answer = r; });
    st.sel = { target: "hub/a:1" }; st.view = "transcript"; $("scroll").innerHTML = "the page";
    const loading = load();
    for (let i = 0; !answer && i < 20; i++) await null; // query() asks api() a few ticks in
    st.view = "page"; answer({ start: 0, end: 1, events: [] });
    await loading;
  })()`);
  assert.equal(run(`$("scroll").innerHTML`), "the page");
  assert.equal(run("st.end"), null);
});

test("the URL opens the session on a pane on its page, and one with no pane has nothing to type into", async () => {
  setup();
  run(`__opened = []; __select = select; select = (a) => { __opened.push(a); }; api = async () => PAGE_STUB;`);
  ctx.PAGE_STUB = PAGE;
  await run(`openSession("hub/a:1-id")`);
  assert.equal(run("__opened[0].target"), "hub/a:1");
  assert.equal(run("!!__opened[0].paneless"), false);
  await run(`openSession("s9")`);
  assert.equal(run("__opened[1].paneless"), true);
  assert.equal(run("__opened[1].paneless"), true, "no pane keeps the compose box and Screen off");
  run(`select = __select`);
});

test("a page draws hub-core's parts: links, amber, errors, the open outcome card, and no card while it lives", async () => {
  setup();
  ctx.PAGE_STUB = PAGE;
  run(`api = async () => PAGE_STUB; st.sel = { target: "s9", session: "s9", paneless: true, actions: [] }; wst.open = {}`);
  await run(`loadPage()`);
  const html = boxes.scroll.innerHTML;
  assert.match(html, /<a href="#queue">ucp-394 \(done, high\)<\/a>/);
  assert.match(html, /<a href="https:\/\/github.com\/o\/r\/pull\/1915" target="_blank" rel="noopener">/);
  assert.match(html, /pgv capwarn">1 open: ship\?/);
  assert.match(html, /the &lt;task&gt;/, "text is escaped");
  assert.match(html, /card err">notes board: exit 1/);
  assert.match(html, /data-k="page-outcome" open.*card of s9/s);
  assert.doesNotMatch(html, /data-transcript/, "the conversation is the default view, so Details has no Load row");
  assert.doesNotMatch(html, /page-state/, "a session out of the state document has no state fold");
  assert.equal(run("st.sel.name"), "ucp-394");
  assert.equal(run("st.sel.summary.text"), "the <task>");
  ctx.PAGE_STUB = { ...PAGE, session_id: "hub/a:1-id", target: "hub/a:1", outcome: "" };
  run(`st.sel = { target: "hub/a:1", session: "hub/a:1-id", actions: [] }`);
  await run(`loadPage()`);
  assert.match(boxes.scroll.innerHTML, /after it ends/);
  assert.doesNotMatch(boxes.scroll.innerHTML, /page-outcome/);
  assert.match(boxes.scroll.innerHTML, /data-k="page-state" open/);
});

test("a page that cannot be read says why, and one for a session left since is not drawn", async () => {
  setup();
  run(`api = async () => { throw new Error("no such session"); }; st.sel = { target: "gone", session: "gone", actions: [] }`);
  await run(`loadPage()`);
  assert.match(boxes.scroll.innerHTML, /no such session/);
  boxes.scroll.innerHTML = "kept";
  ctx.PAGE_STUB = PAGE;
  // The page of the session opened since is read too and fails: only the first one's answer is the page.
  run(`api = async (u) => { if (!u.endsWith("t=a")) throw new Error("not this one"); st.sel = { target: "other", session: "other", actions: [] }; return PAGE_STUB; }; st.sel = { target: "a", session: "a", actions: [] }`);
  await run(`loadPage()`);
  await new Promise(setImmediate);
  assert.doesNotMatch(boxes.scroll.innerHTML, /ucp-394 \(done/, "the first session's page does not land on the second");
});

test("a page refreshes with the feed, the transcript is not read for it, and the table stays unread", async () => {
  setup();
  ctx.PAGE_STUB = PAGE;
  run(`__asked = []; api = async (u) => { __asked.push(u); return u === "/api/watch" ? wst.data : PAGE_STUB; }; st.sel = { target: "s9", session: "s9", actions: [] }`);
  run(`sessQ.onEvent({ kind: "watch" })`);
  await new Promise(setImmediate);
  assert.deepEqual(plain(run("__asked")).sort(), ["/api/sessions/page?t=s9", "/api/watch"], "the feed and the page, no table");
  run(`st.view = "transcript"; __asked.length = 0; sessQ.onEvent({ kind: "watch" })`);
  await new Promise(setImmediate);
  assert.deepEqual(plain(run("__asked")), ["/api/watch"], "on the transcript the page is not read");
});

test("the table and the side list draw the page the server sends, with its pager and no more button", () => {
  setup();
  run(`sst.data.rows = Array.from({ length: 7 }, (_, i) => ({ ...sst.data.rows[0], key: "k" + i })); sst.data.table = { ...sst.data.table, shown: 32, pager: { page: 2, pages: 2, per: 25 } }`);
  run("sst.render()");
  const h = boxes["ov-sessions"].innerHTML;
  assert.equal((h.match(/<tr class="click"/g) || []).length, 7, "every row sent is drawn");
  assert.match(h, /<span class="muted" aria-live="polite">rows 26-32 of 32<\/span>/);
  assert.doesNotMatch(h, /data-all|\+\d+ more/);
  mq.matches = true;
  run(`st.sel = { target: "k0" }; renderSide()`);
  assert.equal((boxes.side.innerHTML.match(/class="srow/g) || []).length, 7);
  assert.match(boxes.side.innerHTML, /class="tpager"/, "the side list pages with the table");
  mq.matches = false;
  run("st.sel = null");
});

test("a session opened off the side list's page reads the page holding it; a page asked for wins", async () => {
  setup();
  mq.matches = true;
  run(`__load = load; load = () => {}; __asked = []; api = async (u) => { __asked.push(u); return { rows: [], table: TABLE }; }`);
  await run(`openSession("far")`);
  await new Promise(setImmediate);
  assert.match(run("__asked.join()"), /^\/api\/sessions\/table\?sel=far$/, run("__asked.join()"));
  run(`__asked.length = 0; st.views.sessions = "pg=3"; sst.refresh()`);
  await new Promise(setImmediate);
  assert.equal(run("__asked.join()"), "/api/sessions/table?pg=3");
  mq.matches = false;
  run(`load = __load; st.sel = null; st.views = {}`);
});

test("under 900px an open session opens the list as a drawer, read only while open, and a row tap switches and closes it", async () => {
  setup();
  await new Promise(setImmediate);
  run(`__load = load; load = () => {}; __asked = []; api = async (u) => { __asked.push(u); return { rows: [], table: TABLE }; }`);
  run(`st.tab = "sessions"; st.arg = "sessions"; st.page = "sessions/k0"; st.sel = { target: "hub/b:1", session: "hub/b:1-id" }; sst.data = __d`, { rows: ROWS, errors: [], table: TABLE });
  run("renderSide()");
  assert.equal(boxes.side.innerHTML, "", "closed: nothing drawn");
  run(`sessQ.onEvent({ kind: "queue" })`);
  await new Promise(setImmediate);
  assert.doesNotMatch(run("__asked.join()"), /sessions\/table/, "closed: the table is not read");
  run("__asked.length = 0");
  run("sideDrawer(true)");
  assert.equal(run("side.drawer"), true);
  assert.equal((boxes.side.innerHTML.match(/class="srow/g) || []).length, 3, "open: the table's rows, compact");
  await new Promise(setImmediate);
  assert.match(run("__asked.join()"), /^\/api\/sessions\/table\?sel=hub%2Fb%3A1-id/, "opening reads the page holding the open session, so the rows are live");
  run("__asked.length = 0");
  run(`sessQ.onEvent({ kind: "queue" })`);
  await new Promise(setImmediate);
  assert.match(run("__asked.join()"), /sessions\/table/, "open: an event reads the table again");
  run(`sideDrawer(false)`);
  assert.equal(run("side.drawer"), false);
  assert.equal(boxes.side.innerHTML, "", "closed again: nothing drawn");
  run(`sideDrawer(true); st.sel = null; renderSide()`);
  assert.equal(run("side.drawer"), false, "leaving the session closes it");
  mq.matches = true;
  run(`st.sel = { target: "k0" }; sideDrawer(true)`);
  assert.equal(run("side.drawer"), false, "from 900px the split pane stands and no drawer opens");
  mq.matches = false;
  run(`load = __load; api = __api; st.sel = null; st.tab = ""; st.arg = ""; st.page = ""`);
});

test("on a phone the Sessions tab draws the compact rows in place of the table, 900px and up the table", () => {
  setup();
  const body = () => run("sessionsBody(sst.data)");
  assert.match(body(), /<tr class="click"/, "wide: the table");
  mqPhone.matches = true;
  const h = body();
  assert.equal((h.match(/class="srow/g) || []).length, 3, "phone: one compact row each");
  assert.doesNotMatch(h, /<table|<tr/, "phone: no wide table");
  mqPhone.matches = false;
});

const VOCAB = ["NEEDS", "STALLED", "DONE", "LANDED", "CHAT", "WORKING", "PARKED"];

test("the bucket order and colours come from the published vocabulary, not a list in the page", () => {
  run(`BUCKETS = []`);
  assert.equal(run(`bucketColor("WORKING")`), "var(--b-chat)", "no vocabulary yet: nothing is named here");
  run(`setBuckets(__d)`, VOCAB);
  assert.equal(run(`bucketColor("WORKING")`), "var(--b-working)");
  setup();
  run(`BUCKETS = []; setBuckets(sst.data.buckets)`);
  assert.equal(run(`BUCKETS.length`), 0, "a table body with no buckets leaves the order alone");
  run(`setBuckets(__d)`, VOCAB);
});

test("a freqtrade_trading_attempt-agent-1 session reads trader in the table", () => {
  setup();
  run(`sst.data.rows = [__d]`, row("lab/freqtrade_trading_attempt-agent-1:1", { project: "trader" }));
  run("sst.render()");
  assert.match(boxes["ov-sessions"].innerHTML, /trader/);
  assert.doesNotMatch(boxes["ov-sessions"].innerHTML, /freqtrade_trading_attempt-agent-1<\/td>/);
});

test("PARKED and CHAT have a colour of their own; a retired bucket takes CHAT's grey", () => {
  run(`setBuckets(__d)`, VOCAB);
  assert.equal(run(`bucketColor("PARKED")`), "var(--b-parked)");
  assert.equal(run(`bucketColor("UNCLEAR")`), "var(--b-chat)");
  const css = readFileSync(new URL("app.css", dir), "utf8");
  // Defined once, from a kit token: tokens.css gives the token its dark value (look.test.mjs checks the kit side).
  for (const t of ["--b-parked", "--b-chat"]) {
    assert.equal(css.split(t + ":").length, 2, `${t} is set once, so it cannot drift between themes`);
    assert.match(css, new RegExp(`${t}: [^;]*var\\(--c-other\\)`), `${t} comes from the kit's --c-other`);
  }
});

test("under the table the last day starts shut with its lane count; the shepherd is its own inner tab, the changes and the rundowns are Log's", () => {
  setup();
  run("sst.render()");
  const html = boxes["ov-sessions"].innerHTML;
  assert.match(html, /<details class="ovsec" data-k="lanes"><summary><h2 class="sec">Last 24h <span class="n">\d+<\/span><\/h2><\/summary>/);
  for (const k of ["shep", "changes", "rundowns"]) assert.doesNotMatch(html, new RegExp(`data-k="${k}"`));
  run(`wst.open.lanes = true; sst.render()`);
  assert.match(boxes["ov-sessions"].innerHTML, /<details class="ovsec" data-k="lanes" open>/, "a fold the reader opened stays open");
  run(`wst.open.lanes = false`);
});

test("the swimlanes are drawn as the server sent them: its window, its lanes, its ended count", () => {
  setup();
  run("sst.render()");
  const html = boxes["ov-sessions"].innerHTML;
  assert.match(html, /<span class="n">1<\/span>/, "the shut fold counts the kept lanes: the ended one is hidden");
  run(`wst.open.lanes = true; sst.render()`);
  const open = boxes["ov-sessions"].innerHTML;
  assert.match(open, /ended sessions \(1\)/);
  assert.match(open, /<title>WORKING 00:00-00:00<\/title>/, "a segment's title is the server's");
  assert.doesNotMatch(open, /old:2/);
  run(`wst.ended = true; sst.render()`);
  assert.match(boxes["ov-sessions"].innerHTML, /old:2/);
  run(`wst.ended = false; wst.open.lanes = false`);
});

test("the Shepherd inner tab draws its chat, pass and due lines only while it shows", () => {
  setup();
  box("ov-shepherd").innerHTML = "";
  run("renderShepherd()");
  assert.equal(boxes["ov-shepherd"].innerHTML, "", "the control: the Sessions inner tab shows, so the shepherd paints nothing");
  run(`st.arg = "shepherd"; renderShepherd()`);
  const html = boxes["ov-shepherd"].innerHTML;
  assert.match(html, /data-chat>Chat: open hub\/shep:1/);
  assert.match(html, /Skipped on purpose, in Actions/);
  assert.doesNotMatch(html, /<details class="ovsec"/, "the tab is the section, not a fold");
  assert.match(html, /<div class="rd-body">pass 0123abcd running, 4m: <code>tmux attach -t sh<\/code><\/div>/, "the pass card is the words hub-core sent");
  assert.match(html, /<div class="rd-body muted">last 24h: 1 passes/);
  run(`shst.data = Object.assign({}, shst.data, { pass: null, pass_error: "exit 1" }); renderShepherd()`);
  assert.match(boxes["ov-shepherd"].innerHTML, /fleet-shepherd stats gave nothing: exit 1\./, "a failed read is named, never a page of zeros");
  run(`shst.data = Object.assign({}, shst.data, { pass: { flags: [{ role: "note", text: "stuck" }, { role: "note", text: "2 unhandled, 3 checks in a row" }], why: { role: "note", text: "no pass for 3h" }, now: { role: "note", text: "no pass on record" }, attach: "", last: { role: "note", text: "no verdict on record" }, totals: { role: "note", text: "t" } }, pass_error: null }); renderShepherd()`);
  assert.match(boxes["ov-shepherd"].innerHTML, /<div class="pills"><span class="pill ask">stuck<\/span><span class="pill ask">2 unhandled, 3 checks in a row<\/span><\/div><div class="rd-body">no pass for 3h<\/div>/);
});

test("each inner tab reads only its own feed while shown", async () => {
  setup();
  run(`__asked = []; api = async (u) => { __asked.push(u); return u.startsWith("/api/shepherd") ? shst.data : u.startsWith("/api/watch") ? wst.data : u.startsWith("/api/sessions/capacity") ? sst.cap : sst.data; }`);
  run(`st.arg = "shepherd"; TABS.sessions.inner("shepherd")`);
  await new Promise(setImmediate);
  assert.equal(run("__asked.join()"), "/api/shepherd");
  // A queue event while Shepherd shows reads no table; it marks the table to read when it shows.
  run(`__asked.length = 0; st.tab = "sessions"; sessQ.onEvent({ kind: "queue" })`);
  await new Promise(setImmediate);
  assert.doesNotMatch(run("__asked.join()"), /\/api\/sessions\/table/, "off its inner tab the table is not read");
  run(`__asked.length = 0; st.arg = "sessions"; TABS.sessions.inner("sessions")`);
  await new Promise(setImmediate);
  const read = run("__asked.join()");
  assert.match(read, /\/api\/sessions\/table/, "the control: the Sessions inner tab reads its stale table");
  assert.doesNotMatch(read, /\/api\/(shepherd|fleet)/);
  run(`__asked.length = 0; TABS.sessions.inner("sessions")`);
  await new Promise(setImmediate);
  assert.doesNotMatch(run("__asked.join()"), /\/api\/sessions\/table/, "shown again with nothing new, it is not read again");
  run(`api = __api`);
});

test("STARTED BY says who started a row: dispatch, resume, by hand", () => {
  setup();
  run(`sst.data.rows = [{ ...sst.data.rows[0], by: "dispatch" }, { ...sst.data.rows[1], by: "hand" }, sst.data.rows[2]]`);
  run("sst.render()");
  const html = boxes["ov-sessions"].innerHTML;
  assert.match(html, /title="sort by started by">started by<\/button>/);
  assert.match(html, /<td class="muted">dispatch<\/td>/);
  assert.match(html, /<td class="muted">hand<\/td>/);
});

test("CTX meters a known window and says - for an unknown one, never 0%", () => {
  setup();
  run(`sst.data.rows = [{ ...sst.data.rows[0], context_tokens: 150000, context_window: 200000, context_pct: 75 }, { ...sst.data.rows[1], context_tokens: 150000, context_window: null, context_pct: null }, sst.data.rows[2]]`);
  run("sst.render()");
  const html = boxes["ov-sessions"].innerHTML;
  assert.match(html, /title="sort by ctx">ctx<\/button>/);
  assert.match(html, /<td class="n" title="150k of 200k tokens"><span class="meter"><span style="width:75\.0%;[^"]*"><\/span><\/span> 75%<\/td>/);
  const stalled = html.split('<tr class="click"')[2];
  assert.match(stalled, /<td class="n">1d9h<\/td><td class="n">-<\/td>/, "the unknown window's ctx cell reads -");
  assert.doesNotMatch(stalled, /%</);
});

test("Log's ranked sessions are a shared table: the week worst first under tblHead, and an open row shows its card", () => {
  setup();
  run(`st.tab = "log"; st.arg = "ranked"; st.views = {}; rkt.data = null; ost.open = null; ost.cards = {}`);
  run("sst.render()");
  assert.doesNotMatch(boxes["ov-sessions"].innerHTML, /data-k="ranked"/, "the ranking is Log's, not the Sessions overview's");
  run("rkt.render()");
  assert.doesNotMatch(boxes["log-ranked"].innerHTML, /by friction/, "no prose head: the summary is the title");
  assert.match(boxes["log-ranked"].innerHTML, /Loading\./, "nothing is read until the section opens");
  const cols = ["friction", "session", "project", "wall", "cost", "prs", "why"].map((key) => ({ key, sort: "", next_sort: key, next_dir: "desc" }));
  run(`rkt.data = __d; ost.open = __d.rows[0].session_id; ost.cards[ost.open] = __d.card;`, { card: "fix the gate (6f296b73)\n  Time      work 2h05",
    table: { q: "", state: "all", shown: 2, total: 2, columns: cols, facets: [], states: [{ name: "all", n: 2 }] },
    rows: [
      { session_id: "6f296b73-b7a5", project: "dotfiles", title: { role: "name", text: "fix the gate" }, friction: 11, why: { role: "note", text: "9 nudges" }, cost_usd: 41.2, duration_s: 22200, prs_merged: 24, prs_open: 0, prs_closed_unmerged: 1 },
      { session_id: "aa11bb22-cc", project: "hub", title: { role: "title", text: "t" }, friction: 1, why: { role: "note", text: "1 denied" }, cost_usd: null, duration_s: null, prs_merged: 0, prs_open: 0, prs_closed_unmerged: 0 },
    ] });
  run("rkt.render()");
  const html = boxes["log-ranked"].innerHTML;
  assert.match(html, /title="sort by friction"/, "the headers are the served summary's, sortable");
  assert.match(html, /<tr class="click" data-sid="6f296b73-b7a5"><td class="n">11<\/td><td>fix the gate <span class="muted">6f296b73<\/span>/);
  assert.match(html, /<td class="n">6h10m<\/td><td class="n">\$41\.20<\/td><td class="n">24\/25<\/td>/);
  assert.match(html, /<pre class="joblog">fix the gate \(6f296b73\)\n  Time/);
  assert.equal(html.match(/joblog/g).length, 1, "only the open row shows a card");
});

test("an open session's facts are one line linking to the page, which shows the card itself", () => {
  setup();
  run("st.sel = st.agents[0]");
  ctx.renderFacts();
  assert.equal(boxes.facts.hidden, true, "the page has its own fold");
  run(`st.view = "transcript"`);
  ctx.renderFacts();
  assert.equal(boxes.facts.hidden, false);
  assert.match(boxes.facts.innerHTML, /Working.*PR #12.*<button class="btn sm" data-page>Session page<\/button>/);
  assert.doesNotMatch(boxes.facts.innerHTML, /wcard/, "the card is the page's: the facts line links to it");
  run("st.sel = st.agents[3]");
  ctx.renderFacts();
  assert.equal(boxes.facts.hidden, true);
});

test("Log's Rundowns draw the page the server sent under its pager, every card shut until opened, and ask for the URL's page", async () => {
  const shst = vm.runInContext("shst", ctx), per = 30;
  Object.assign(shst, { data: null, err: null });
  run('st.tab = "log"; st.arg = homeOf("log", "rundowns")[0]; st.views.log = "rdpg=2"');
  ctx.renderLogRundowns();
  assert.match(boxes["log-rundowns"].innerHTML, /Loading/, "the first render, before any data, says Loading");
  const rundowns = Array.from({ length: 3 }, (_, i) => ({ file: `r${per + i}.md`, title: { role: "title", text: `rundown-${per + i}` }, stamp: "2026-11-12 12:00 UTC", body: "a long sum-up" }));
  const fetch0 = ctx.fetch, asked = [];
  ctx.fetch = async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({ rundowns, rundowns_table: { shown: per + 3, pager: { page: 2, pages: 2, per } }, stats: null, ledger: { due: [] } }) }; };
  await run("refreshShepherd()");
  ctx.fetch = fetch0;
  assert.deepEqual(asked, ["/api/shepherd?rdpg=2"]);
  run('st.tab = "log"');
  ctx.renderLogRundowns();
  const h = boxes["log-rundowns"].innerHTML;
  assert.equal((h.match(/<details class="kb-card rd"/g) || []).length, 3, "every card the server sent");
  assert.doesNotMatch(h, /<details class="kb-card rd" open/, "the newest starts shut too (dashboards rule 4)");
  assert.match(h, /33 newest/);
  assert.match(h, /data-tbl="rd"[\s\S]*class="tpager"[\s\S]*rows 31-33 of 33/);
  assert.doesNotMatch(h, /data-all|older</);
  Object.assign(shst, { data: null });
  run('st.tab = "sessions"; st.arg = ""; st.views.log = ""');
});

test("a session opened here that wrote since carries the accent dot; the one in view and one never opened have none", () => {
  setup();
  const rowOf = (key) => boxes["ov-sessions"].innerHTML.split('<tr class="click"').find((r) => r.includes(`data-key="${key}"`));
  // The row's own agent is what the server joined to it; the open session is the sidebar's.
  const b = `sst.data.rows.find((r) => r.key === "hub/b:1").agent`, sel = `st.agents.find((a) => a.target === "hub/b:1")`;
  run("sst.render()");
  assert.doesNotMatch(boxes["ov-sessions"].innerHTML, /newdot/, "nothing opened here, no dots");
  run(`markSeen("hub/b:1-id"); ${b}.wrote = Date.now() / 1000 - 60; sst.render()`);
  assert.doesNotMatch(rowOf("hub/b:1"), /newdot/, "written before it was last seen");
  assert.match(store.get("agent-web:seen"), /"hub\/b:1-id":\d+/, "kept in this browser");
  run(`seen["hub/b:1-id"] -= 5; noteWrite("hub/b:1-id")`);
  assert.match(rowOf("hub/b:1"), /<td><span class="newdot" title="new output since you last opened it"><\/span><span class="chip sm"/, "the stream's write draws it");
  run(`noteWrite("lab/x:1-id"); sst.render()`);
  assert.doesNotMatch(rowOf("lab/x:1"), /newdot/, "a session never opened here has none");
  // Back from a hidden tab the stream's writes were dropped: the agents read's mtime carries it.
  run(`wroteAt["hub/b:1-id"] = 0; seen["hub/b:1-id"] = Date.now() - 100000; ${b}.wrote = Date.now() / 1000 - 50; sst.render()`);
  assert.match(rowOf("hub/b:1"), /newdot/);
  run(`st.sel = ${sel}`);
  assert.equal(run(`hasNew(st.sel)`), false, "the session in view never has one");
  run(`noteWrite("hub/b:1-id"); st.sel = null; sst.render()`);
  assert.doesNotMatch(rowOf("hub/b:1"), /newdot/, "seen while in view, so no dot after leaving");
  // Left open behind another tab it is not in view: its writes are new.
  run(`st.sel = ${sel}; st.tab = "home"; seen["hub/b:1-id"] -= 5; noteWrite("hub/b:1-id")`);
  assert.equal(run(`hasNew(st.sel)`), true, "open behind Home, its output is unseen");
  // Another browser tab's mark is kept, not overwritten.
  store.set("agent-web:seen", JSON.stringify({ ...JSON.parse(store.get("agent-web:seen")), other: Date.now() }));
  run(`markSeen("hub/b:1-id")`);
  assert.ok(JSON.parse(store.get("agent-web:seen")).other, "the other tab's mark survives");
});

// The session and fleet rows the page draws (hub_core::action_table, GET /api/action), as served.
const ACT_ROWS = [
  ["label-add", "Add label", "no", false, [["target", true], ["label", true]]],
  ["label-clear", "Clear label", "no", false, [["target", true], ["label", true]]],
  ["mark", "Mark nudged", "once", false, [["target", true], ["fact", true]]],
  ["escalate", "Mark paged", "once", false, [["target", true], ["fact", true]]],
  ["park-cancel-ci", "Park, cancel CI", "once", false, [["target", true]]],
  ["resume", "Resume", "once", false, [["session_id", true]]],
  ["spin-down", "Spin down", "twice", true, [["reason", false]]],
  ["spin-up", "Spin up", "once", false, []],
].map(([name, label, confirm, danger, params]) => ({ name, label, describe: `do ${name}`, confirm, danger, on: name.startsWith("spin") ? "fleet" : "session", params: params.map(([n, required]) => ({ name: n, kind: "word", required })) }));
const tick = () => new Promise(setImmediate);

test("a live session's Labels and ledger fold carries its labels, a mark and page on the fact read, and a park that cancels CI; an ended one resumes", async () => {
  setup();
  ctx.PAGE_STUB = { ...PAGE, session_id: "hub/a:1-id", target: "hub/a:1", live: true, fact: "WORKING idle 3m", labels: ["manual"] };
  run(`AB.rows = __d; api = async () => PAGE_STUB; st.sel = { target: "hub/a:1", session: "hub/a:1-id", actions: [] }; wst.open = {}`, ACT_ROWS);
  await run(`loadPage()`);
  let html = boxes.scroll.innerHTML;
  assert.match(html, /data-k="page-acts".*Labels and ledger/s);
  assert.match(html, /<span class="chip">manual <span class="abar" data-abar="page:hub\/a:1-id:label:manual"><button class="btn sm" data-abn="label-clear"[^>]*>x<\/button>/);
  assert.match(html, /data-abar="page:hub\/a:1-id:labels"><button class="btn sm" data-abn="label-add"/);
  assert.match(html, /WORKING idle 3m<\/span> <span class="abar" data-abar="page:hub\/a:1-id:ledger"><button class="btn sm" data-abn="mark"[^>]*>Mark nudged<\/button> <button class="btn sm" data-abn="escalate"[^>]*>Mark paged<\/button> <button class="btn sm" data-abn="park-cancel-ci"/);
  assert.doesNotMatch(html, /data-abn="resume"/, "a live session has nothing to resume");
  ctx.PAGE_STUB = { ...PAGE, live: false };
  run(`st.sel = { target: "s9", session: "s9", paneless: true, actions: [] }`);
  await run(`loadPage()`);
  html = boxes.scroll.innerHTML;
  assert.match(html, /data-abar="page:s9:resume"><button class="btn sm" data-abn="resume"/);
  assert.doesNotMatch(html, /data-abn="(mark|label-add|park-cancel-ci)"/);
});

test("Mark nudged asks once and posts the fact it was drawn on, a refusal stays on that session's bar, and Add label arms for the label typed", async () => {
  setup();
  ctx.CSS = { escape: (x) => x };
  try {
    ctx.PAGE_STUB = { ...PAGE, session_id: "hub/a:1-id", target: "hub/a:1", live: true, fact: "STALLED idle 40m", labels: [] };
    run(`__posted = []; AB.rows = __d; wst.open = {}; st.sel = { target: "hub/a:1", session: "hub/a:1-id", actions: [] };
      api = async (u, o) => { if (o && o.method === "POST") { __posted.push([u, JSON.parse(o.body)]); if (u.endsWith("/mark")) throw new Error("hub/a:1's fact is now \\"WORKING\\", not \\"STALLED idle 40m\\"; re-read the page"); return { output: "" }; } return PAGE_STUB; }`, ACT_ROWS);
    await run(`loadPage()`);
    const ledger = "page:hub/a:1-id:ledger", labels = "page:hub/a:1-id:labels";
    run(`abPress(__d, { abn: "mark" })`, ledger);
    assert.equal(run("__posted.length"), 0, "one press only arms it");
    assert.match(run(`abInner(__d)`, ledger), /Mark nudged\? This will do mark\./);
    run(`abPress(__d, { abgo: "" })`, ledger);
    await tick();
    await tick();
    assert.deepEqual(plain(run("__posted")), [["/api/action/mark", { confirm: true, target: "hub/a:1", fact: "STALLED idle 40m" }]]);
    assert.match(boxes.scroll.innerHTML, /Mark nudged \(hub\/a:1\) failed\. Could not send to action \(HTTP 400\): hub\/a:1&#39;s fact is now &quot;WORKING&quot;/, "the refusal stays on the page read again");
    run(`abPress(__d, { abn: "label-add" })`, labels);
    assert.equal(run("__posted.length"), 1, "a row that needs a typed param arms, though it asks no confirm");
    assert.match(run(`abInner(__d)`, labels), /<input class="abin" data-abin="label" value="" placeholder="label \(required\)" aria-label="label \(required\)">/);
    run(`AB.vals[__d] = { label: "manual" }; abPress(__d, { abgo: "" })`, labels);
    await tick();
    assert.deepEqual(plain(run("__posted"))[1], ["/api/action/label-add", { confirm: true, target: "hub/a:1", label: "manual" }]);
    ctx.PAGE_STUB = { ...PAGE, live: false };
    run(`st.sel = { target: "s9", session: "s9", paneless: true, actions: [] }`);
    await run(`loadPage()`);
    assert.doesNotMatch(boxes.scroll.innerHTML, /Mark nudged \(hub\/a:1\) failed/, "another session's page starts with nothing said");
  } finally { delete ctx.CSS; }
});

test("the header says whether the fleet is spun down; Spin down asks twice and posts the reason typed, Spin up once", async () => {
  setup();
  ctx.CSS = { escape: (x) => x };
  try {
    run(`__posted = []; AB.rows = __d; sst.snap = { down: false, text: { role: "note", text: "up" } };
      api = async (u, o) => { if (o && o.method === "POST") { __posted.push([u, JSON.parse(o.body)]); return { action: "fleet.spun-down", output: "dispatch held" }; } return u.includes("snapshot") ? { down: true, text: { role: "note", text: "down since 10:00" } } : __d2; }`, ACT_ROWS);
    ctx.__d2 = CAP;
    run("sst.render()");
    let html = boxes["ov-sessions"].innerHTML;
    assert.match(html, /title="up">Fleet up<\/span> <span class="abar" data-abar="fleet"><button class="btn sm danger" data-abn="spin-down"/);
    assert.doesNotMatch(html, /data-abn="spin-up"/);
    run(`abPress("fleet", { abn: "spin-down" })`);
    assert.match(run(`abInner("fleet")`), /<input class="abin" data-abin="reason" value="" placeholder="reason \(optional\)" aria-label="reason \(optional\)">/);
    run(`AB.vals.fleet = { reason: "kernel upgrade" }; abPress("fleet", { abgo: "" })`);
    assert.equal(run("__posted.length"), 0, "a twice row asks again");
    assert.match(run(`abInner("fleet")`), /Sure\? Spin down\? This will do spin-down\./);
    run(`abPress("fleet", { abgo: "" })`);
    await tick();
    await tick();
    assert.deepEqual(plain(run("__posted")), [["/api/action/spin-down", { confirm: true, reason: "kernel upgrade" }]]);
    html = boxes["ov-sessions"].innerHTML;
    assert.match(html, /Spin down: done\.\ndispatch held/);
    assert.match(html, /title="down since 10:00">Spun down for a reboot<\/span>/, "the header reads the status again");
    assert.match(html, /data-abn="spin-up"/);
  } finally { delete ctx.CSS; }
});
