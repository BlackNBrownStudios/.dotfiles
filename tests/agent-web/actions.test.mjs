// Unit tests for Log's Actions table (.local/src/agent-web/static/actions.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. What a query keeps and how it sorts is
// hub_core::table, tested in Rust; this checks the page draws the server's rows and summary, and
// that the view and the window travel in Log's URL query to the API.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const on = {};
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const box = Object.assign(part(), { addEventListener: (ev, f) => { (on[ev] ??= []).push(f); } });
const parts = { "actions-head": part(), "actions-facets": part(), "actions-tiles": part(), "actions-body": part() };
const doc = { getElementById: (id) => (id === "actions" ? box : parts[id] || el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
let asked = [];
let body = {};
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: { pathname: "/", hash: "" },
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  // The tab-open counter's hit (tabs-app.test.mjs counts those) is no read of Actions'.
  fetch: async (url) => { if (!url.startsWith("/api/tab-hit?")) asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body }; },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "log.js", "page.js", "actions.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const ast = run("ast");

const col = (key, sort = null, next = [key, "desc"]) => ({ key, sort, next_sort: next[0], next_dir: next[1] });
// The shape hub_core::table::Summary serializes to, for `actor:shepherd`, newest first.
const table = {
  q: "actor:shepherd", state: "", sort: "", dir: "", total: 3, shown: 2,
  states: [{ name: "all", n: 2 }, { name: "loud", n: 0 }, { name: "failed", n: 1 }],
  columns: ["when", "actor", "verb", "prio", "source", "text"].map((k) => col(k)),
  facets: [{ key: "actor", on: ["shepherd"], clear: "", values: [{ value: "shepherd", n: 2, pct: 50, on: true, q: "" }, { value: "notify", n: 1, pct: 50, on: false, q: "actor:shepherd actor:notify" }] }],
};
// A display::Shown, a cell, a line and the section as hub_core::actions::page sends them.
const sh = (text) => ({ role: "note", text });
const COLS = ["when", "actor", "verb", "prio", "source", "text"].map((key) => ({ key, name: key, num: key === "when", ...(key === "text" ? { flex: 20 } : {}) }));
const act = (i, o = {}) => ({ cells: [{ v: "08:0" + (i % 10), tone: "dim" }, { v: o.actor || "shepherd" }, { v: o.verb || "nudge", tone: "head" }, { v: o.prio || "" }, { v: "shepherd", tone: "dim" }, { v: o.text || `agent-${i} <stalled>`, ...(o.href ? { href: o.href } : {}) }] });
const sec = (rows, o = {}) => [{ id: "actions", parts: [...(o.errors || []).map((e) => ({ kind: "line", runs: [{ text: sh(`unread: ${e}`), tone: "warn" }] })),
  { kind: "table", pre: "", id: "actions", hint: "search, or actor:shepherd verb:nudge -actor:dispatch", view: o.table || table, cols: COLS, rows, empty: sh(o.empty || "No action matches.") }] }];
const answer = (rows, o = {}) => ({ page: sec(rows, o), counts: {}, table: o.table || table });
const data = answer([act(1), act(2, { verb: "failed", prio: "high" })]);

const target = (attrs) => ({ dataset: attrs, closest: (sel) => { const k = /^\[data-(.*)\]$/.exec(sel)?.[1].replace(/-(.)/g, (m, c) => c.toUpperCase()); return k in attrs ? { dataset: attrs } : null; } });
const click = (attrs) => on.click.forEach((f) => f({ target: target(attrs), type: "click" }));
const settle = () => new Promise((r) => setImmediate(r));
const fresh = () => { Object.assign(ast, { data, err: null, read: null, all: false }); asked = []; body = data; run("st.tab = 'log'; st.arg = 'actions'; st.views.log = ''; lst.hist = []"); };

test("the table draws the server's rows, chips and dropdowns with no day headings", () => {
  fresh();
  run("ast.render()");
  const h = box.innerHTML;
  assert.equal((h.replace(/<dialog[^]*?<\/dialog>/g, "").match(/<h2/g) || []).length, 1, "one head, no day headings (the Filters sheet's title is the kit's)");
  assert.match(h, /^<div id="actions-head"><div class="kb-phead"><h2 class="sec">Actions <span class="n">2 of 3<\/span><\/h2><\/div>/, "the page head counts the rows shown of the total");
  assert.doesNotMatch(h, /class="bhead"/);
  assert.match(h, /class="on" data-twin="hours" data-tval="">24h<\/button>/, "the window is the lit button");
  assert.match(h, /data-tsort="when"/, "every column header sorts");
  assert.match(h, /value="actor:shepherd"/, "the query sits in the search box");
  assert.match(h, /data-fv="notify" value="actor:shepherd actor:notify"> <span>notify<\/span> <span class="n">1 \(50%\)<\/span>/, "the actors are a checklist, a tick adding to the pick");
  assert.match(h, /data-ts="failed"><span class="tl">failed<\/span><span class="tv">1</, "the state tiles carry the server's counts");
  assert.match(h, />failed<\/td><td>high<\/td>/);
  assert.match(h, /agent-1 &lt;stalled&gt;/, "a row's text is escaped");
  assert.doesNotMatch(h, /frow|flist/);
});

test("a chip, a header and a window each go into the URL and the API query", async () => {
  fresh();
  click({ ts: "failed" });
  await settle();
  assert.equal(run("st.views.log"), "s=failed");
  assert.match(asked.at(-1), /\/api\/actions\?s=failed&hours=24$/);
  click({ tsort: "when", tdir: "asc" });
  await settle();
  assert.equal(run("st.views.log"), "s=failed&sort=when&dir=asc");
  click({ twin: "hours", tval: "72" });
  await settle();
  assert.equal(run("st.views.log"), "s=failed&sort=when&dir=asc&hours=72");
  assert.match(asked.at(-1), /hours=72$/);
  assert.match(box.innerHTML, /class="on" data-twin="hours" data-tval="72"/);
  click({ twin: "hours", tval: "" });
  await settle();
  assert.equal(run("st.views.log"), "s=failed&sort=when&dir=asc", "the default window leaves the URL bare");
});

test("another tab's link lands on the filtered view", async () => {
  fresh();
  run("st.tab = 'sessions'; showActions('shepherd', 'skip')");
  await settle();
  assert.equal(run("st.tab"), "log");
  assert.equal(run("st.arg"), "actions", "it opens the Actions inner tab, not the last one shown");
  assert.equal(run("st.views.log"), "q=actor%3Ashepherd+verb%3Askip");
  assert.match(asked.at(-1), /q=actor%3Ashepherd\+verb%3Askip&hours=24$/);
});

test("a link keeps the window and drops the rest of the view", () => {
  fresh();
  run("st.views.log = 's=loud&sort=when&hours=72'; showActions('dispatch')");
  assert.equal(run("st.views.log"), "hours=72&q=actor%3Adispatch");
});

test("a window that is not one of the buttons reads as the default", () => {
  fresh();
  for (const h of ["5", "-3", "100000", "x"]) {
    run(`st.views.log = 'hours=${h}'`);
    assert.equal(run("actionHours()"), 24);
  }
  run("st.views.log = 'hours=168'");
  assert.equal(run("actionHours()"), 168);
});

test("only the Actions table's own keys reach its read, since Work shares Log's query", () => {
  fresh();
  run("st.views.log = 'wday=today&wq=project%3Anotes&ws=done'");
  assert.equal(ast.path(), "/api/actions?hours=24");
  run("st.views.log = 'wday=today&s=loud&hours=72'");
  assert.equal(ast.path(), "/api/actions?s=loud&hours=72");
});

test("the server's page is drawn whole under its pager, and a page pick asks for that page", async () => {
  fresh();
  const many = Array.from({ length: run("LOG_ROWS") + 3 }, (_, i) => act(i));
  const paged = { ...table, shown: many.length + 7, pager: { page: 1, pages: 2, per: many.length } };
  ast.data = answer(many, { table: paged });
  run("ast.render()");
  assert.match(box.innerHTML, new RegExp(`agent-${many.length - 1} `), "every row the server sent");
  assert.match(box.innerHTML, /class="tpager"/);
  assert.doesNotMatch(box.innerHTML, /data-all|>\+\d+ older/);
  click({ tpg: "2" });
  await settle();
  assert.equal(run("st.views.log"), "pg=2");
  assert.match(asked.at(-1), /^\/api\/actions\?pg=2&hours=24$/);
});

test("a refresh keeps the search box the human is typing in", () => {
  fresh();
  run("ast.render()");
  const painted = box.innerHTML;
  doc.activeElement = { id: "actions-q", dataset: {} };
  run("ast.render()");
  doc.activeElement = null;
  assert.equal(box.innerHTML, painted, "the bar stays");
  assert.match(parts["actions-body"].innerHTML, /agent-1/, "the rows around it repaint");
  assert.match(parts["actions-tiles"].innerHTML, /data-ts="failed"/);
});

test("an empty answer says which kind of empty it is", () => {
  fresh();
  ast.data = answer([], { table: { ...table, shown: 0 } });
  run("ast.render()");
  assert.match(box.innerHTML, /No row on all matches/, "a view that hides every row offers them back");
  ast.data = answer([], { table: { ...table, shown: 0, total: 0 }, empty: "Nothing recorded in the last 24h." });
  run("ast.render()");
  assert.match(box.innerHTML, /Nothing recorded in the last 24h/);
});

test("a ledger that could not be read is named above the table", () => {
  fresh();
  ast.data = answer([act(1)], { errors: ["dispatch.log: denied"] });
  run("ast.render()");
  assert.match(box.innerHTML, /unread: dispatch\.log: denied/);
});

test("a failed read says so over the rows it could not replace", () => {
  fresh();
  ast.err = "502";
  run("ast.render()");
  assert.match(box.innerHTML, /<div id="actions-stale"><div class="kb-card err">Last read kept, not read again: 502<\/div><\/div>/);
  assert.equal(box.innerHTML.match(/502/g).length, 1, "said once, above the rows, never again in the head");
  assert.match(box.innerHTML, /agent-1/);
});

test("a triaged trip's cell reads trigger -> triage and opens its fix", () => {
  fresh();
  const trip = act(3, { actor: "sentinel", verb: "tripped", text: "nightly is red -> triage: route agent nightly-fix, PR o/r#7", href: "https://github.com/o/r/pull/7" });
  ast.data = answer([trip]);
  run("ast.render()");
  assert.match(box.innerHTML, /<td class="wrap"><a href=/, "the text column wraps, as the column taking the room left");
  assert.match(box.innerHTML, /<a href="https:\/\/github.com\/o\/r\/pull\/7" target="_blank" rel="noopener">nightly is red -&gt; triage: route agent nightly-fix, PR o\/r#7<\/a>/);
});

// actbar.js AB.bars holds one entry per bar ever drawn (a due line, an opened item), so a page left
// open for days grows it. A page switch drops an idle bar no longer on the page, on the second
// switch that finds it gone: a bar drawn into a paint not yet applied (a held paint) survives one.
test("a page switch drops an idle action bar that is neither drawn nor in a held paint, and keeps a live, drawn or held one", () => {
  const was = doc.querySelectorAll;
  doc.querySelectorAll = (sel) => (sel === "[data-abar]" ? [{ dataset: { abar: "drawn" } }] : []);
  try {
    run(`AB.rows = [{ name: "x", label: "X", describe: "x", params: [{ name: "why", required: true }], confirm: "yes" }];
      AB.bars = {}; AB.armed = {}; AB.vals = {}; AB.msg = {};
      ["gone", "armed", "typed", "drawn", "held"].forEach((k) => actBar(k, ["x"]));
      AB.armed.armed = { name: "x", twice: false }; AB.vals.typed = { why: "a" };
      PAINT_HELD.set({}, { html: '<div>' + actBar("held", ["x"]) + '</div>', open: null })`);
    run("const rows = AB.rows; AB.rows = null; setTab('log', 'actions'); AB.rows = rows");
    assert.ok(run("'gone' in AB.bars"), "before the rows are read nothing is dropped: a drawn part may hold no bar yet");
    run("setTab('log', 'actions')");
    assert.equal(run("Object.keys(AB.bars).sort().join()"), "armed,drawn,held,typed", "a switch drops the idle one");
    // A bar a select is holding the paint of is shown when the select lets go, however many switches later.
    run("setTab('log', 'actions'); setTab('log', 'actions')");
    assert.ok(run("'held' in AB.bars"), "a held paint's bar keeps its entry");
  } finally { doc.querySelectorAll = was; run("PAINT_HELD.clear(); AB.rows = null; AB.bars = {}; AB.armed = {}; AB.vals = {}"); }
});
