// Unit tests for the Schedules tab (.local/src/agent-web/static/schedules.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. What a query keeps and how it sorts is
// hub_core::table, and what the page says is hub_core::schedules::page, both tested in Rust; this
// checks that the tab draws that description and turns each click into the view keys it sends back.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : (() => el())),
  set: (t, k, v) => { t[k] = v; return true; },
});
const on = {};
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const box = Object.assign(part(), { addEventListener: (ev, f) => { (on[ev] ||= []).push(f); } });
const fire = (ev, e) => (on[ev] || []).forEach((f) => f(e));
const parts = { "sched-head": part(), "sched-facets": part(), "sched-tiles": part(), "sched-body": part() };
const doc = { getElementById: (id) => (id === "schedules" ? box : parts[id] || el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
const asked = [];
let body = {};
const loc = { pathname: "/", hash: "" };
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: loc,
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" }; },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "select.js", "log.js", "infra.js", "actions.js", "jobs.js", "ci.js", "page.js", "schedules.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const schst = run("schst");

const col = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
const KEYS = ["kind", "name", "state", "schedule", "next", "last", "took", "passed", "failed", "streak", "triage"];
const table = {
  q: "", state: "failing", sort: "", dir: "", total: 3, shown: 2,
  states: [{ name: "all", n: 3 }, { name: "failing", n: 2 }, { name: "ok", n: 1 }],
  columns: [...KEYS, "result", "repo"].map(col),
  facets: [{ key: "kind", on: [], clear: "", values: [{ value: "ci", n: 2, pct: 50, on: false, q: "kind:ci" }] }],
};
// A display::Shown as the page sends it, a cell, a run and a line as hub_core::view sends them.
const sh = (text) => ({ role: "note", text });
const cell = (v, o = {}) => ({ v, ...o });
const r = (text, tone = "plain", href = "") => ({ text: sh(text), tone, href });
const line = (...runs) => ({ kind: "line", runs });
const field = (label, ...runs) => ({ kind: "field", label, runs });
const cols = KEYS.map((key) => ({ key, name: key, num: ["next", "last", "took", "passed", "failed"].includes(key), cap: 0, drop: 0 }));
const row = (name, o = {}) => ({ cells: [cell("ci"), cell(name), cell("failing", { tone: "bad", tip: sh("red since 11-01") }), cell("02:00 daily"), cell("-"), cell("11-06"), cell("42m"), cell("-"), cell("11-06"), cell("red 6", { tone: "bad" }), cell("queued nightly-triage-1", { tone: "dim" })], go: { key: "open", pick: `ci|${name}`, how: "flip" }, ...o });
const ran = (n) => field("Run", r("11-06 02:00", "dim"), r("failure", "bad"), r("in 42m: PlayMode 2", "dim"), r("Open run", "plain", `https://ci/${n}`));
// A figure tile as hub_core::view::Tile::figure serializes it: a tone only when judged.
const fig = (label, value, tone) => ({ label: sh(label), value: sh(value), hue: "c-other", ...(tone ? { tone } : {}), sub: [] });
const TILES = { kind: "tiles", tiles: [fig("scheduled", "4"), fig("failing", "2", "bad"), fig("stale", "0"), fig("never ran", "0"), fig("off", "0"), fig("no purpose", "1", "warn")] };
const page = (open) => [
  { id: "table", parts: [TILES, line(r("CI read 4m ago", "dim")), {
    kind: "table", pre: "", id: "sched", hint: "search, or kind:ci state:failing -name:dream", view: table, cols, empty: sh("Nothing is scheduled."),
    rows: [row("playground / Tests", open ? { kind: "sel" } : {}), row("journal-sync", { cells: row("journal-sync").cells.map((c, i) => (i === 1 ? cell("journal-sync", { tone: "warn", tip: sh("this schedule does not say why it exists") }) : c)) }),
      row("dream", { go: { key: "runner", pick: "dream", how: "set" } })],
  }] },
  ...(open ? [{ id: "detail", head: { name: sh("playground / Tests"), says: sh("failing since 11-01, triage queued"), tone: "plain" }, parts: [
    field("Why it exists", r("the only full run of every class on main")), field("Inside", r("Plan -> PlayMode 1..8")),
    field("After", r("Sentinel playground-nightly (pages urgent); triage agent fix-ci")), ran(0), ran(1),
    { kind: "fold", fold: { key: "sched-runs", phone_shut: false }, name: sh("+2 older"), parts: [ran(2), ran(3)] },
  ] }] : []),
];
const data = (open = "") => ({ at: 1793942700, table, page: page(open) });

const target = (attrs) => ({ dataset: attrs, closest: (sel) => (sel === "[data-vk]" && "vk" in attrs) || (sel === "[data-tsort]" && "tsort" in attrs) || (sel === "[data-ts]" && "ts" in attrs) ? { dataset: attrs } : null });
const show = (open = "") => { run("st.tab = 'schedules'"); Object.assign(schst, { data: data(open), err: null }); run("schst.render()"); };
const tick = () => new Promise((r) => setImmediate(r));

test("the table draws its head, hub-core's columns and cells, and a missing purpose", () => {
  show();
  const h = box.innerHTML;
  assert.match(h, /<div class="kb-phead"><h2 class="sec" id="sec-schedules">Schedules <span class="n">\d+(?: of \d+)?<\/span><\/h2>/, "the head is its title and the view's count");
  assert.match(h, /<div class="kb-tiles roomy"><div class="kb-tile" style="--c:[^"]*"><span class="tl">scheduled<\/span><span class="tv">4<\/span><\/div><div class="kb-tile" data-tone="bad"><span class="tl">failing<\/span><span class="tv">2<\/span>/, "each state's count is a tile, failing red");
  assert.match(h, /<div class="cline"><span class="muted">CI read 4m ago<\/span><\/div>/, "when CI was read is a caption");
  assert.match(h, /<div id="sched-tail">.*<div class="muted fold">Read \d\d:\d\d\.<\/div><\/div>/);
  for (const c of KEYS) assert.match(h, new RegExp(`data-tsort="${c}"`));
  for (const c of ["result", "repo"]) assert.doesNotMatch(h, new RegExp(`data-tsort="${c}"`), `${c} sorts and filters without a column`);
  assert.match(h, /<td class="bad" title="red since 11-01">failing<\/td>/, "a failing row says so in red, why on hover");
  assert.match(h, /<td class="warn" title="this schedule does not say why it exists">journal-sync<\/td>/, "a missing purpose is amber");
  assert.match(h, /<td class="n">42m<\/td>/, "how long the last run took");
  assert.match(h, /id="sched-q"/);
  assert.doesNotMatch(h, /Why it exists/, "no row is open");
});

test("a row's click opens it through the URL, and its detail draws the description", async () => {
  show();
  run("st.views.schedules = ''");
  body = data("ci|playground / Tests");
  asked.length = 0;
  fire("click", { type: "click", target: target({ vk: "open", vv: "ci|playground / Tests", vhow: "flip" }) });
  await tick();
  assert.match(asked.at(-1), /^\/api\/schedules\?open=ci%7Cplayground\+%2F\+Tests$/);
  assert.match(run("st.views.schedules"), /open=/, "the URL keeps the open row, so it is a link");
  const h = box.innerHTML;
  assert.match(h, /failing since 11-01, triage queued/);
  assert.match(h, /<b>Why it exists<\/b> the only full run/);
  assert.match(h, /<b>Inside<\/b> Plan -&gt; PlayMode 1..8/);
  assert.match(h, /<b>After<\/b> Sentinel playground-nightly \(pages urgent\); triage agent/);
  assert.match(h, /<span class="bad">failure<\/span>/, "a failed run's result is red");
  assert.match(h, /\+2 older/);
  assert.equal((h.match(/Open run/g) || []).length, 4);
  fire("click", { type: "click", target: target({ vk: "open", vv: "ci|playground / Tests", vhow: "flip" }) });
  await tick();
  assert.doesNotMatch(run("st.views.schedules"), /open=ci/, "a second click closes it");
});

test("an agentctl row goes to its runner's page on Sessions' Runners", () => {
  show();
  loc.hash = "";
  asked.length = 0;
  fire("click", { type: "click", target: target({ vk: "runner", vv: "dream", vhow: "set" }) });
  assert.equal(loc.hash, "#sessions/runners/dream");
  assert.equal(asked.length, 0, "it reads nothing");
});

test("a header click and a chip go to the server as view keys", async () => {
  show();
  run("st.views.schedules = ''");
  body = data();
  asked.length = 0;
  fire("click", { type: "click", target: target({ tsort: "streak", tdir: "asc" }) });
  await tick();
  assert.match(asked.at(-1), /^\/api\/schedules\?sort=streak&dir=asc$/);
  fire("click", { type: "click", target: target({ ts: "failing" }) });
  await tick();
  assert.match(asked.at(-1), /s=failing/);
  assert.match(run("st.views.schedules"), /s=failing/, "the URL keeps the view, so it is a link");
});

test("a repaint leaves the search box in use", () => {
  show();
  parts["sched-body"].innerHTML = "";
  doc.activeElement = { id: "sched-q", dataset: {} };
  box.innerHTML = "untouched";
  run("schst.render()");
  assert.equal(box.innerHTML, "untouched");
  assert.match(parts["sched-body"].innerHTML, /playground \/ Tests/);
  doc.activeElement = null;
});

test("a past time reads as HH:MM today, its weekday this week, and MM-DD past that", () => {
  const now = Date.now() / 1e3;
  assert.match(run(`when(${now})`), /^\d\d:\d\d$/);
  assert.match(run(`when(${now - 3 * 86400})`), /^[A-Z][a-z]{2} \d\d:\d\d$/);
  assert.match(run(`when(${now - 40 * 86400})`), /^\d\d-\d\d \d\d:\d\d$/, "a weekday would name the wrong week");
});
