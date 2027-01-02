// Unit tests for Log's Work table (.local/src/agent-web/static/work.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the browser
// loads them; only the DOM is a stub. What the list joins, what a window keeps and each cell's
// words are hub_core::worklog, tested in Rust; this checks the page draws the section the server
// describes and that the day and the view travel in Log's URL query to /api/tasks/work.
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
const parts = { "work-head": part(), "work-facets": part(), "work-tiles": part(), "work-body": part(), "work-tail": part() };
const doc = { getElementById: (id) => (id === "log-work" ? box : parts[id] || el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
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
  fetch: async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" }; },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "select.js", "log.js", "page.js", "triage.js", "queue.js", "work.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const wrk = run("wrk");

const col = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
const table = { q: "", state: "", sort: "", dir: "", total: 3, shown: 2, states: [], columns: ["type", "title", "project", "pr", "status", "plan", "cost", "finished"].map(col), facets: [] };
// A display::Shown, a cell, a line and the section as hub_core::worklog::page sends them.
const sh = (text) => ({ role: "note", text });
const NAMES = { type: "kind", title: "what", status: "state", finished: "when" };
const COLS = table.columns.map(({ key }) => ({ key, name: NAMES[key] || key, ...(["cost", "finished"].includes(key) ? { num: true } : {}), ...(key === "title" ? { flex: 20 } : {}) }));
const row = (o = {}) => ({ cells: [{ v: "fix", tone: "dim" }, { v: o.title || "fix <it>" }, { v: "notes" }, o.pr || { v: "notes#7", href: "https://x/7" }, o.state || { v: "done", tone: "ok" }, { v: "", tone: "dim" }, { v: "$1.50" }, { v: o.at || "09:30", tone: "dim", tip: sh("2026-11-05T09:30") }] });
const answer = (rows, o = {}) => ({ table: o.table || table, page: [{ id: "work", parts: [...(o.errors || []).map((e) => ({ kind: "line", runs: [{ text: sh(`unread: ${e}`), tone: "warn" }] })),
  { kind: "table", pre: "", id: "work", hint: "search, or project:notes status:failed type:fix", view: o.table || table, cols: COLS, rows, empty: sh(o.empty || "No work matches.") }] }] });
const data = answer([row(), row({ state: { v: "failed", tone: "bad" }, at: "01-03 08:05", pr: { v: "no proof", tone: "warn", tip: sh("finished ok with no PR and no report") } })]);

const target = (attrs) => ({ dataset: attrs, closest: (sel) => { const k = /^\[data-(.*)\]$/.exec(sel)?.[1].replace(/-(.)/g, (m, c) => c.toUpperCase()); return k in attrs ? { dataset: attrs } : null; } });
const click = (attrs, extra = {}) => on.click.forEach((f) => f({ target: Object.assign(target({ tbl: "w", ...attrs }), extra), type: "click" }));
const settle = () => new Promise((r) => setImmediate(r));
const fresh = (d = data) => { Object.assign(wrk, { data: d, err: null }); asked = []; body = d; run("st.tab = 'log'; st.views.log = ''; lst.hist = []"); };

test("a row draws the cells the server describes, its links off the site, and escapes the text", () => {
  fresh();
  run("wrk.render()");
  const h = box.innerHTML;
  assert.match(h, /<td class="ok">done<\/td>/);
  assert.match(h, /<td class="bad">failed<\/td>/);
  assert.match(h, /<td class="n muted" title="2026-11-05T09:30">09:30<\/td>/);
  assert.match(h, /<td class="warn" title="finished ok with no PR and no report">no proof<\/td>/);
  assert.match(h, /<td class="wrap">fix &lt;it&gt;<\/td>/, "the title wraps");
  assert.match(h, /<a href="https:\/\/x\/7" target="_blank" rel="noopener">notes#7<\/a>/);
  assert.match(h, /<div class="kb-phead"><h2 class="sec" id="sec-work">Work <span class="n">2 of 3<\/span><\/h2>/);
});

test("an unread source is a line above the rows, and an empty window says so", () => {
  fresh(answer([row()], { errors: ["board: unreadable"] }));
  run("wrk.render()");
  assert.match(box.innerHTML, /class="warn">unread: board: unreadable/);
  fresh(answer([], { table: { ...table, total: 0, shown: 0 }, empty: "Nothing in this window." }));
  run("wrk.render()");
  assert.match(box.innerHTML, /Nothing in this window\./);
});

test("a day window goes into the URL and the API query; the plain window leaves them bare", async () => {
  fresh();
  click({ twin: "day", tval: "30d" });
  await settle();
  assert.equal(run("st.views.log"), "wday=30d");
  assert.match(asked.at(-1), /\/api\/tasks\/work\?wday=30d$/);
  assert.match(box.innerHTML, /class="on" data-twin="day" data-tval="30d"/);
  click({ twin: "day", tval: "" });
  await settle();
  assert.equal(run("st.views.log"), "");
  assert.match(asked.at(-1), /\/api\/tasks\/work$/);
});

test("a query keeps its own prefix beside the day, and there are no state chips", async () => {
  fresh();
  run("st.views.log = 'wday=today'");
  assert.deepEqual(data.table.states, []);
  run("wrk.render()");
  assert.doesNotMatch(box.innerHTML, /data-ts=/);
  run("st.views.log = 'wday=today&wq=status%3Afailed'; wrk.read = ''; LOG_PARTS[LOG_PARTS.length - 1].show()");
  await settle();
  assert.match(asked.at(-1), /^\/api\/tasks\/work\?/);
  assert.match(asked.at(-1), /wday=today/);
  assert.match(asked.at(-1), /wq=status%3Afailed/);
});

test("the server's page is drawn whole under its pager, and a page pick asks for that page", async () => {
  const rows = Array.from({ length: 41 }, (_, i) => row({ title: `item-${i}` }));
  fresh(answer(rows, { table: { ...table, shown: 90, pager: { page: 1, pages: 3, per: 41 } } }));
  run("wrk.render()");
  assert.match(box.innerHTML, /item-40</, "every row the server sent");
  assert.match(box.innerHTML, /class="tpager"/);
  assert.doesNotMatch(box.innerHTML, /data-all/);
  click({ tpg: "2" });
  await settle();
  assert.equal(run("st.views.log"), "wpg=2");
  assert.match(asked.at(-1), /wpg=2/);
});

test("a view changed by a link or Back reads its own page again", async () => {
  fresh();
  wrk.read = "";
  run("st.views.log = 'wq=status%3Afailed&wpg=2'; LOG_PARTS[LOG_PARTS.length - 1].show()");
  await settle();
  assert.match(asked.at(-1), /wq=status%3Afailed/);
  assert.match(asked.at(-1), /wpg=2/);
});

test("stepping to a day writes wday, and stepping back to today writes the today window", async () => {
  fresh();
  run("goDay('2026-11-03')");
  await settle();
  assert.equal(run("st.views.log"), "wday=2026-11-03");
  run("goDay(null)");
  await settle();
  assert.equal(run("st.views.log"), "wday=today");
});
