// Unit tests for Log's Work table (.local/src/agent-web/static/work.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the browser
// loads them; only the DOM is a stub. What the list joins and what a window keeps is
// hub_core::tasks and agent-web's worklog.rs, tested in Rust; this checks the page draws the
// server's tasks rows and that the day and the view travel in Log's URL query to /api/tasks/work.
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
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "log.js", "triage.js", "page.js", "queue.js", "work.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const wrk = run("wrk");

const col = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
const table = { q: "", state: "", sort: "", dir: "", total: 3, shown: 2, states: [], columns: ["type", "title", "project", "pr", "status", "plan", "cost", "finished"].map(col), facets: [] };
const today = new Date(Date.now() - new Date().getTimezoneOffset() * 60e3).toISOString().slice(0, 10);
const row = (o = {}) => ({ status: "ok", at: `${today}T09:30`, project: "notes", title: { role: "title", text: "fix <it>" }, type: "fix", pr_label: "notes#7", pr_url: "https://x/7", cost: 1.5, id: "a", unproven: false, ...o });
const data = { rows: [row(), row({ status: "failed", at: "2026-01-03T08:05", pr_label: null, pr_url: null, cost: null })], errors: [], today, table };

const target = (attrs) => ({ dataset: attrs, closest: (sel) => { const k = /^\[data-(.*)\]$/.exec(sel)?.[1].replace(/-(.)/g, (m, c) => c.toUpperCase()); return k in attrs ? { dataset: attrs } : null; } });
const click = (attrs, extra = {}) => on.click.forEach((f) => f({ target: Object.assign(target({ tbl: "w", ...attrs }), extra), type: "click" }));
const settle = () => new Promise((r) => setImmediate(r));
const fresh = (d = data) => { Object.assign(wrk, { data: d, err: null }); asked = []; body = d; run("st.tab = 'log'; st.views.log = ''; lst.hist = []"); };

test("a row reads type, the work, project, PR, status, plan, cost and time, and escapes the text", () => {
  fresh();
  run("wrk.render()");
  const h = box.innerHTML;
  assert.match(h, /--c:var\(--b-done\)">done<\/span>/, "a status of ok reads as done");
  assert.match(h, /--c:var\(--b-needs\)">failed<\/span>/);
  assert.match(h, /title="[^"]*T09:30">09:30<\/td>/, "today's time is its clock");
  assert.match(h, />01-03 08:05<\/td>/, "an older one keeps its date");
  assert.match(h, /fix &lt;it&gt;/);
  assert.match(h, /<a href="https:\/\/x\/7"[^>]*>notes#7<\/a>/);
  assert.match(h, /<div class="kb-phead"><h2 class="sec" id="sec-work">Work <span class="n">2 of 3<\/span><\/h2>/);
  assert.doesNotMatch(h, /Not started yet|stage:backlog/, "no caption under the table: the backlog is the Tasks tab's");
});

test("an unread source is an error card above the rows, and an empty window says so", () => {
  fresh({ ...data, errors: [{ role: "note", text: "board: unreadable" }] });
  run("wrk.render()");
  assert.match(box.innerHTML, /card err">unread: board: unreadable/);
  fresh({ ...data, rows: [], table: { ...table, total: 0, shown: 0 } });
  run("wrk.render()");
  assert.match(box.innerHTML, /Nothing in this window\./);
  fresh({ ...data, rows: [], table: { ...table, total: 3, shown: 0 } });
  run("wrk.render()");
  assert.match(box.innerHTML, /No work matches\./);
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
  const rows = Array.from({ length: 41 }, (_, i) => row({ title: { role: "title", text: `item-${i}` } }));
  fresh({ ...data, rows, table: { ...table, shown: 90, pager: { page: 1, pages: 3, per: 41 } } });
  run("wrk.render()");
  assert.match(box.innerHTML, /item-40</, "every row the server sent");
  assert.match(box.innerHTML, /class="tpager"/);
  assert.doesNotMatch(box.innerHTML, /data-all/);
  click({ tpg: "2" });
  await settle();
  assert.equal(run("st.views.log"), "wpg=2");
  assert.match(asked.at(-1), /wpg=2/);
});

test("today is the server's, so a phone in another timezone reads the same clock", () => {
  fresh({ ...data, today: "2026-01-03" });
  run("wrk.render()");
  assert.match(box.innerHTML, />08:05<\/td>/);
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
