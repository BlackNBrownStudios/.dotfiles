// Unit tests for the Costs tab (.local/src/agent-web/static/page.js and costs.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context; only the DOM
// is a stub. What each section says, which rows a table keeps and their order is
// hub_core::costs::page, tested in Rust and drawn by the hub TUI too; this checks page.js draws the
// description it is sent, part by part, and costs.js asks for the view clicked.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

// A display::Shown as the page sends it.
const sh = (text) => ({ role: "note", text });

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const on = {};
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const box = Object.assign(part(), { addEventListener: (ev, f) => { (on[ev] ||= []).push(f); } });
const fire = (ev, e) => (on[ev] || []).forEach((f) => f(e));
// An element a section table's repaint looks up: its body is there once the tab is drawn.
const doc = { getElementById: (id) => (id === "costs" ? box : el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
let asked = [];
let body = {};
// A search waits for typing to pause (TBL_SEARCH_MS); `typed()` is that pause.
const timers = [];
const typed = () => { for (const f of timers.splice(0)) f?.(); };
const ctx = vm.createContext({
  console,
  setTimeout: (f) => timers.push(f),
  clearTimeout: (i) => { timers[i - 1] = null; },
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: { pathname: "/", hash: "" },
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body }; },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "select.js", "log.js", "infra.js", "actions.js", "jobs.js", "ci.js", "page.js", "costs.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const cost = run("cost");
const tick = () => new Promise((r) => setImmediate(r));

// hub_core::view as serialized.
const runOf = (text, tone = "plain", href) => ({ text: sh(text), tone, ...(href ? { href } : {}) });
const line = (...runs) => ({ kind: "line", runs });
const col = (key, sort = null, next = [key, "desc"]) => ({ key, sort, next_sort: next[0], next_dir: next[1] });
// A section table's summary as hub_core::table sends it: every row shown, no state but all.
const view = (n, keys, o = {}) => ({ q: "", state: "", sort: "", dir: "", total: n, shown: n, states: [{ name: "all", n }], columns: keys.map((k) => col(k)), facets: [], ...o });
const cols = (keys, nums = []) => keys.map((key) => ({ key, name: key, ...(nums.includes(key) ? { num: true } : {}) }));
const cells = (...vs) => vs.map((v) => (typeof v === "string" ? { v } : v));
const sw = (label, key, picks, on) => ({ kind: "switch", label, key, hotkey: "", opts: picks.map((p) => ({ pick: p, name: sh(p), on: p === on })) });
const head = (name, o = {}) => ({ name: sh(name), tone: "plain", ...o });

// The main table: the model cut over 7d, its rows and the summary its bar draws from.
const MAIN = ["model", "harness", "cost", "landed"];
const mainTable = () => ({
  kind: "table", pre: "", id: "costs-table", hint: "search the cut", view: view(2, MAIN, { sort: "cost", dir: "asc", columns: MAIN.map((k) => (k === "cost" ? col(k, "asc", ["", "desc"]) : col(k))) }),
  cols: cols(MAIN, ["cost", "landed"]),
  rows: [{ cells: cells("gpt-5-codex", "codex", "$4.00", "0.50") }, { cells: cells("opus-5-5", "claude", "$36", "0.88") }],
});
// A page as hub_core::costs::page describes it, a section per layout id the read has.
const page = (o = {}) => [
  { id: "totals", parts: [
    { kind: "tiles", tiles: [
      { label: sh("FLEET 24H"), value: sh("about $849"), hue: "c2", sub: [] },
      { label: sh("LAZER DIRECT"), value: sh("$1.25"), hue: "c3", sub: [runOf("+1 unpriced", "warn")] },
    ] },
    line(runOf("as of:", "dim"), runOf("token snapshot 10:00", "dim"), runOf("calls no data", "warn"), runOf("trends in Grafana", "plain", "https://grafana.example/d/kb-agents-overview")),
  ] },
  { id: "sessions", head: head("Spend table", { count: "2", says: sh("2026-11-07") }), parts: [
    sw("group", "g", ["who", "project"], "who"),
    { kind: "table", pre: "gr", id: "costs-grp", hint: "", view: view(3, ["name", "cost"]), cols: cols(["name", "cost"], ["cost"]), rows: [
      { kind: "total", go: { key: "gv", pick: "", how: "set" }, cells: cells("total", "$30") },
      { kind: "sel", go: { key: "gv", pick: "runner", how: "flip" }, opens: true, cells: cells("runner", "$20") },
      { depth: 1, go: { key: "sid", pick: "s1", how: "flip" }, cells: cells("dream", "$20") },
    ] },
  ] },
  { id: "spend", head: head("Spend", { says: sh("Nov $65/day"), fold: { key: "spend" } }), parts: [
    { kind: "chart", id: "costs-days", go: "day", seek: "sessions", name: sh("$/day, last 30 days"), height: 160, sel: "2026-11-09", every: 7,
      bars: [{ key: "2026-11-08", bar_label: "11-08", tip: sh("2026-11-08: no figure"), none: true, segs: [] }, { key: "2026-11-09", bar_label: "11-09", tip: sh("2026-11-09: $100"), segs: [{ v: 60, hue: "c1" }, { v: 40, hue: "c4" }] }],
      legend: [{ name: sh("billed"), hue: "c1" }, { name: sh("estimated from tokens"), hue: "c4" }] },
    { kind: "fold", fold: { key: "costs-per" }, name: sh("Year, month and day rows"), parts: [
      { kind: "table", pre: "h", id: "costs-per", hint: "", cols: cols(["period", "total"], ["total"]), rows: [{ cells: cells("2026-11", "$130") }] },
    ] },
  ] },
  { id: "table", parts: [sw("window", "w", ["24h", "7d", "30d"], "7d"), sw("by", "by", ["model", "runner"], "model"), mainTable(), line(runOf("2 of 2 rows, $40", "dim"))] },
  { id: "sections", head: head("Sections", { count: "1", fold: { key: "sections" } }), parts: [
    { kind: "table", pre: "s", id: "costs-sec", hint: "search sections", view: view(1, ["section", "prs"]), cols: cols(["section", "prs"], ["prs"]), rows: [{ cells: cells("All PRs", "598") }] },
  ] },
  { id: "burn", head: head("Burn", { tone: "bad", says: sh("4.5 pts/h vs 1.4 sustainable, 3.3x"), fold: { key: "burn" } }), parts: [
    { kind: "table", pre: "a", id: "costs-burn", hint: "", view: view(1, ["source", "bar"]), cols: cols(["source", "bar"]), rows: [{ cells: cells("main", { v: "33%", tone: "warn", meter: { frac: 0.33, mark: 0.12 } }) }] },
  ] },
  { id: "tokens", head: head("Where the tokens go", { says: sh("week to 2026-11-05"), fold: { key: "tokens", hotkey: "u" } }), parts: [
    sw("window", "tw", ["day", "7d"], "7d"),
    { kind: "table", pre: "t", id: "costs-tok", hint: "", view: view(2, ["tool", "share"]), cols: cols(["tool", "share"], ["share"]), rows: [
      { go: { key: "tok", pick: "Bash", how: "join" }, opens: false, cells: cells("Bash", "82%") },
      { cells: cells("WebSearch", "3%") },
    ] },
  ] },
  { id: "budget", head: head("Budget", { tone: "warn", says: sh("stale, as of 11-01"), fold: { key: "budget", phone_shut: true } }), parts: [
    { kind: "table", pre: "b", id: "costs-bill", hint: "search bills", view: view(0, ["bill"]), cols: cols(["bill"]), rows: [], empty: sh("no bill read") },
  ] },
  ...(o.more || []),
];
const answer = (o = {}) => ({ at: 1794000000, table: mainTable().view, errors: [], amber: [], page: page(o) });
const show = (d) => { run("st.tab = 'costs'"); Object.assign(cost, { data: d, err: null }); run("cost.render()"); return box.innerHTML; };
// The HTML from one section's id to the next section's.
const sec = (h, id) => { const at = h.indexOf(`id="sec-${id}"`); assert.ok(at >= 0, `no sec-${id}`); const next = h.indexOf('id="sec-', at + 1); return h.slice(at, next < 0 ? undefined : next); };
// A click target: its data attributes, and what each selector page.js and table.js ask for finds.
const target = (attrs, found = {}) => ({ dataset: attrs, closest: (s) => (s in found ? found[s] : s === "[data-vk]" && "vk" in attrs ? { dataset: attrs } : null) });

test("each part kind draws: tiles with their warning, a line with a link, a switch, rows, a chart, a fold", () => {
  run("st.arg = ''; st.section = null; cost.open = {}");
  const h = show(answer());
  const tot = sec(h, "totals");
  assert.match(tot, /FLEET 24H/);
  assert.match(tot, /about \$849/);
  assert.match(tot, /<span class="warn">\+1 unpriced<\/span>/, "a tile's warning is amber");
  assert.match(tot, /<span class="muted">as of:<\/span> <span class="muted">token snapshot 10:00<\/span> <span class="warn">calls no data<\/span>/, "runs a space apart, each in its tone");
  assert.match(tot, /<a href="https:\/\/grafana.example\/d\/kb-agents-overview" target="_blank" rel="noopener">trends in Grafana<\/a>/);
  const s = sec(h, "sessions");
  assert.match(s, /<button class="on" data-vk="g" data-vv="who">who<\/button><button class="" data-vk="g" data-vv="project">project<\/button>/);
  assert.match(s, /<tr data-vk="gv" data-vv="" data-vhow="set" class="allrow click">/, "the total row is bold and goes back");
  assert.match(s, /<tr data-vk="gv" data-vv="runner" data-vhow="flip" class="sel click"><td[^>]*><span class="muted">-<\/span> runner/, "the open group is marked open");
  assert.match(s, /padding-left:1.5em/, "a session sits under its group");
  const sp = sec(h, "spend");
  assert.match(sp, /<h3>\$\/day, last 30 days /);
  assert.match(sp, /data-vchart="day" data-vseek="sessions"/, "a bar sets the day and scrolls up to the spend table");
  assert.match(sp, /Year, month and day rows/);
  assert.match(sp, /2026-11/);
  const b = sec(h, "burn");
  assert.match(b, /class="n warn"|class="warn"/, "a cell keeps its tone");
  assert.match(sec(h, "budget"), /no bill read/, "an empty table says why");
});

test("the main table draws the server's columns, order and sort under the tab's own bar", () => {
  const h = show(answer());
  assert.match(h, /gpt-5-codex/);
  assert.ok(h.indexOf("gpt-5-codex") < h.indexOf("opus-5-5"), "the server's order");
  assert.ok(h.indexOf('data-vk="by"') < h.indexOf("gpt-5-codex"), "the switches sit over the table");
  assert.ok(h.indexOf("gpt-5-codex") < h.indexOf("2 of 2 rows"), "the line under the rows follows them");
  assert.match(h, /placeholder="search the cut"/, "the main bar searches the cut");
});

test("a line of dim runs is a caption; one with a plain figure is body text", () => {
  const a = answer();
  a.page.push({ id: "budget", parts: [line(runOf("By group ", "dim"), runOf("ai $980 so far, $1,370 by month end"))] });
  const h = show(a);
  assert.match(h, /<div class="cline"><span class="muted">2 of 2 rows/, "the dim line under the table stays a caption");
  assert.match(h, /<div class="cline cbody"><span class="muted">By group <\/span> ai \$980/, "a line with a figure is body text");
});

test("a head says its count and verdict in its tone; a section that folds keeps the reader's fold", () => {
  run("cost.open = {}");
  let h = show(answer());
  assert.match(h, /Spend table/);
  assert.match(sec(h, "burn"), /<div class="cline cbody">4.5 pts\/h vs 1.4 sustainable, 3.3x<\/div>/);
  assert.match(sec(h, "budget"), /<div class="cline cbody">stale, as of 11-01<\/div>/);
  assert.match(sec(h, "spend"), /<div class="cline muted">Nov \$65\/day<\/div>/, "a plain verdict is dim");
  run("cost.open = { burn: false }");
  h = show(answer());
  assert.doesNotMatch(sec(h, "burn"), / open[ >]/, "a fold the reader shut stays shut");
  assert.match(sec(h, "spend"), / open[ >]/, "the control: one the reader left is open");
});

test("a click becomes the view keys in the URL and the request", async () => {
  asked = [];
  body = answer();
  run("st.tab = 'costs'; st.views.costs = 'q=harness%3Acodex&sort=cost&dir=asc'");
  fire("click", { type: "click", target: target({ vk: "w", vv: "24h" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?q=harness%3Acodex&sort=cost&dir=asc&w=24h", "a window keeps the query and sort");
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&sort=cost&dir=asc&w=24h");
  fire("click", { type: "click", target: target({ vk: "by", vv: "runner" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?q=harness%3Acodex&w=24h&by=runner", "a new cut drops the old cut's sort");
  fire("click", { type: "click", target: target({ tsort: "cost", tdir: "asc" }, { "[data-tsort]": { dataset: { tsort: "cost", tdir: "asc" } } }) });
  await tick();
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&sort=cost&dir=asc&w=24h&by=runner");
  fire("input", { type: "input", target: { ...target({ tsearch: "" }), value: "-model:opus" } });
  typed();
  await tick();
  assert.match(asked.at(-1), /^\/api\/costs\?q=-model%3Aopus&/);
});

test("a row that flips sets its key and a second click clears it; a row that joins adds and drops its path", async () => {
  body = answer();
  run("st.tab = 'costs'; st.views.costs = 'g=who'");
  fire("click", { type: "click", target: target({ vk: "gv", vv: "runner", vhow: "flip" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?g=who&gv=runner");
  fire("click", { type: "click", target: target({ vk: "sid", vv: "s1", vhow: "flip" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?g=who&gv=runner&sid=s1");
  fire("click", { type: "click", target: target({ vk: "gv", vv: "runner", vhow: "flip" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?g=who", "the open group closes, and its session with it");
  fire("click", { type: "click", target: target({ vk: "tok", vv: "Bash", vhow: "join" }) });
  await tick();
  fire("click", { type: "click", target: target({ vk: "tok", vv: "Other/Edit", vhow: "join" }) });
  await tick();
  assert.equal(new URLSearchParams(ctx.history.url.split("?")[1]).get("tok"), "Bash,Other/Edit");
  fire("click", { type: "click", target: target({ vk: "tok", vv: "Bash", vhow: "join" }) });
  await tick();
  assert.equal(new URLSearchParams(ctx.history.url.split("?")[1]).get("tok"), "Other/Edit", "a second click closes the row, the rest kept");
  fire("click", { type: "click", target: target({ vk: "g", vv: "project" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?g=project&tok=Other%2FEdit", "a new grouping drops the open group");
});

test("a chart bar sets the chart's key and seeks its section; a link click is the link's", async () => {
  body = answer();
  run("st.tab = 'costs'; st.views.costs = ''; st.section = null");
  const chart = { dataset: { vchart: "day", vseek: "sessions" } };
  const bar = { dataset: { key: "2026-11-08" }, closest: (s) => (s === "[data-vchart]" ? chart : null) };
  fire("click", { type: "click", target: target({}, { "[data-vchart] [data-key]": bar }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?day=2026-11-08");
  asked = [];
  fire("click", { type: "click", target: target({ vk: "w", vv: "30d" }, { "a[href]": {} }) });
  await tick();
  assert.equal(asked.length, 0, "a click inside a link changes no view");
});

test("a failed read says why instead of drawing an empty table", () => {
  run("st.tab = 'costs'");
  Object.assign(cost, { data: null, err: "502 bad gateway" });
  run("cost.render()");
  assert.match(box.innerHTML, /<div class="kb-card err">502 bad gateway<\/div>/);
});

test("a section table with a search has its own bar under its prefix, and a sortable one its head", () => {
  const h = show(answer());
  assert.match(sec(h, "sections"), /data-tbl="s"/);
  assert.match(sec(h, "sections"), /id="costs-sec-q"/, "its own search box");
  assert.match(sec(h, "burn"), /<div data-tbl="a"><div id="costs-burn-body">/, "no search: the head alone, still sortable");
  assert.doesNotMatch(sec(h, "spend"), /data-tbl="h"/, "a table with no view is a fixed list");
});

test("a poll while a section table's search has focus repaints only that table, so the typing stays", () => {
  show(answer());
  box.innerHTML = "whole tab";
  doc.activeElement = { id: "costs-sec-q" };
  run("cost.render()");
  assert.equal(box.innerHTML, "whole tab", "the tab is not redrawn around the search box");
  // negative control: with focus elsewhere the poll redraws the tab
  doc.activeElement = null;
  run("cost.render()");
  assert.match(box.innerHTML, /id="sec-sections"/);
});

test("a new token snapshot re-reads Costs while it is shown, and not from another tab", async () => {
  asked = [];
  run("st.tab = 'fleet'");
  run("TABS.costs").onEvent({ kind: "costs" });
  await tick();
  assert.equal(asked.length, 0, "the control: not shown, not read");
  run("st.tab = 'costs'");
  run("TABS.costs").onEvent({ kind: "fleet" });
  await tick();
  assert.equal(asked.length, 0, "another tab's event is not Costs'");
  run("TABS.costs").onEvent({ kind: "costs" });
  await tick();
  assert.equal(asked.length, 1);
  assert.match(asked[0], /^\/api\/costs/);
});

test("a Fleet link to a moved section opens Costs at that section", () => {
  const r = ctx.route("#fleet/tokens");
  assert.equal(r.tab, "costs");
  assert.equal(r.section, "tokens");
  assert.equal(ctx.route("#fleet/LANGFUSE").section, "langfuse");
  assert.deepEqual([ctx.route("#fleet/accounts").tab, ctx.route("#fleet/accounts").section], ["costs", "burn"]);
  const runner = ctx.route("#fleet/inbox-triage");
  assert.deepEqual([runner.tab, runner.arg, runner.page, runner.section], ["sessions", "runners", "runners/inbox-triage", undefined], "the control: a runner page opens on Sessions' Runners");
});

// Inner tabs: the five behaviours of fleet-platform's device-tabs.test.ts, over hub_core::layout's groups.
const innerOn = (arg) => { run(`st.arg = ${JSON.stringify(arg)}; st.section = null`); return show(answer()); };
const shown = (h, id) => !new RegExp(`data-in="${id}" hidden`).test(h) && new RegExp(`data-in="${id}"`).test(h);

test("a URL that names an inner tab opens it, and the others stay hidden", () => {
  assert.equal(ctx.route("#costs/tokens").arg, "tokens");
  const h = innerOn("tokens");
  assert.ok(shown(h, "tokens") && !shown(h, "spend") && !shown(h, "limits"));
  assert.match(h, /data-itab="tokens" class="on" aria-selected="true"/);
  assert.match(h, /data-itab="spend" class="" aria-selected="false"/);
});

test("a missing or unknown inner tab opens Spend, and the fleet figure shows on no other inner tab", () => {
  for (const hash of ["#costs", "#costs/nonsense"]) assert.equal(ctx.route(hash).arg, "", hash);
  const fleet = ctx.route("#costs/fleet");
  assert.deepEqual([fleet.arg, fleet.section], ["", undefined], "the retired fleet link opens Spend, which holds the table now");
  const h = innerOn("");
  assert.ok(shown(h, "spend") && !shown(h, "limits") && !shown(h, "tokens"));
  const groupOf = (needle) => { const at = h.indexOf(needle); return h.slice(h.lastIndexOf("data-in=", at), at).match(/data-in="([a-z]+)"/)[1]; };
  assert.equal(groupOf("FLEET 24H"), "spend", "the tile is in Spend's group");
  assert.equal(groupOf('id="sec-sessions"'), "spend", "the spend table is in Spend's group");
  assert.equal(groupOf("gpt-5-codex"), "spend", "the main table is in Spend's group");
  // the control: Limits hides Spend's group, and with it every fleet figure
  const lim = innerOn("limits");
  assert.ok(shown(lim, "limits") && !shown(lim, "spend"));
});

test("the strip is the first element of the page, on every inner tab", () => {
  for (const arg of ["", "spend", "tokens"]) assert.match(innerOn(arg), /^<div id="costs-head"><div class="seg fseg istrip kb-scroll" role="tablist">/, arg || "first");
});

test("an old section link opens the inner tab that holds the section, and still scrolls to it", () => {
  const burn = ctx.route("#costs/burn");
  assert.deepEqual([burn.arg, burn.section], ["limits", "burn"]);
  // an inner id that is also a section id (tokens) is the inner tab holding it, with no scroll
  const tok = ctx.route("#costs/TOKENS");
  assert.deepEqual([tok.arg, tok.section], ["tokens", undefined]);
  // the inner tab's old name opens it, at its first section
  const old = ctx.route("#costs/models");
  assert.deepEqual([old.tab, old.arg, old.section], ["costs", "tokens", "tokens"]);
  const moved = ctx.route("#fleet/tokens");
  assert.deepEqual([moved.tab, moved.arg, moved.section], ["costs", "tokens", "tokens"]);
  assert.equal(ctx.route("#fleet/accounts").arg, "limits");
  // an inner id that is also a section id (spend) is the inner tab holding it
  assert.equal(ctx.route("#costs/spend").arg, "spend");
});

test("a count shows beside an inner tab only when above zero", () => {
  const strip = (amber) => { run("st.arg = ''"); return run(`innerStrip("costs", ${JSON.stringify(amber)})`); };
  assert.doesNotMatch(strip([]), /pill/);
  assert.doesNotMatch(run(`innerStrip("costs")`), /pill/);
  const h = strip(["burn", "tokens", "langfuse"]);
  assert.match(h, />Limits <span class="pill warn">1<\/span>/);
  assert.match(h, />Tokens <span class="pill warn">2<\/span>/);
  assert.doesNotMatch(h, />Spend <span/);
});

test("a link can name an inner tab and a section on another one, and the page switches", () => {
  innerOn("limits");
  run("st.tab = 'costs'; st.section = 'langfuse'");
  run("seekSection()");
  assert.equal(run("st.arg"), "tokens", "a section on a hidden inner tab opens its tab first");
  run("st.section = null; st.arg = ''");
});

test("switching an inner tab flips the groups in place, with no repaint", () => {
  const mk = (id) => ({ dataset: { in: id }, hidden: id !== "limits" });
  const groups = ["limits", "spend", "tokens"].map(mk);
  const btn = (id) => ({ dataset: { itab: id }, classList: { toggle() {} }, setAttribute() {}, tabIndex: 0 });
  const board = { querySelectorAll: (q) => (q === "[data-in]" ? groups : q === "[data-itab]" ? ["limits", "spend", "tokens"].map(btn) : []) };
  const prev = doc.getElementById;
  doc.getElementById = (id) => (id === "costs" ? Object.assign(box, board) : prev(id));
  run("st.tab = 'costs'");
  run("innerGo('costs', 'tokens')");
  doc.getElementById = prev;
  assert.deepEqual(groups.map((g) => g.hidden), [true, true, false]);
  assert.equal(run("st.arg"), "tokens");
});

test("a tab button brings back the inner tab that tab last showed; a link without one opens the first", () => {
  run("lastInner.costs = 'tokens'");
  run("setTab('costs')");
  assert.equal(run("st.arg"), "tokens");
  run("setTab('costs', '')");
  assert.equal(run("st.arg"), "", "a link to #costs names no inner tab");
  run("setTab('costs')");
  assert.equal(run("st.arg"), "", "and that is what the button brings back");
  run("setTab('fleet')");
  assert.equal(run("st.arg"), "", "a tab with no inner tabs keeps no memory");
});

test("every Costs section is drawn in the layout's order, so each inner tab's group reads top to bottom", () => {
  run("st.arg = ''; st.section = null; cost.open = {}");
  const h = show(answer());
  const order = JSON.parse(run("JSON.stringify(INNER_TABS.costs.tabs.flatMap((t) => t[2]))"));
  const drawn = order.filter((id) => h.includes(`id="sec-${id}"`));
  assert.ok(drawn.length >= 6, `most sections drawn: ${drawn}`);
  const at = drawn.map((id) => h.indexOf(`id="sec-${id}"`));
  assert.deepEqual(at, [...at].sort((a, b) => a - b), `DOM order ${drawn} at ${at}`);
});

test("Costs no longer holds the pace config table, the schedule or the form: those are Settings'", () => {
  const h = show(answer());
  assert.doesNotMatch(h, /sec-pace|Pace config|pace-set|data-pace-end|pace-value|data-sk=/);
  assert.equal(run("typeof paceAct"), "undefined");
  assert.deepEqual(JSON.parse(run("JSON.stringify(INNER_TABS.costs.tabs.find((t) => t[0] === 'limits')[2])")), ["burn", "consumers", "cpu"]);
});
