// Unit tests for the intake trace under Flow's intake panel (.local/src/agent-web/static/intake.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. What the record's events group into is
// hub_core::intake_trace, tested in Rust; this checks the page draws the server's rows, the trail
// of steps and the refusal's reason, and that the window travels in Flow's URL query to the API.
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
const parts = { "intake-head": part(), "intake-facets": part(), "intake-tiles": part(), "intake-body": part() };
const doc = { getElementById: (id) => (id === "q-intake" || id === "flow" ? box : parts[id] || el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
let asked = [];
let body = {};
// The rail with its intake entry picked, so the trace under that panel shows (queue.js's qIntakeShown).
const RAIL = { line: { nodes: [], links: [{ key: "intake" }], order: ["intake"] } };
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: { pathname: "/", hash: "" },
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url) => { asked.push(url); const b = url.startsWith("/api/flow") ? RAIL : body; return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => b, text: async () => "" }; },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "log.js", "infra.js", "ci.js", "actions.js", "flow.js", "jobs.js", "waiting.js", "triage.js", "settings-live.js", "settings.js", "flow-intake.js", "flow-dispatch.js", "flow-factory.js", "page.js", "queue.js", "intake.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const intakeTab = run("intakeTab");

const col = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
const table = { q: "", state: "", sort: "", dir: "", total: 2, shown: 2, states: [{ name: "all", n: 2 }, { name: "refused", n: 1 }], columns: ["when", "state", "reached", "project", "line"].map(col), facets: [] };
const note = (text) => ({ role: "note", text });
const step = (o = {}) => ({ phase: "inbox", at: 1764500000, word: note("captured from outbox"), tone: undefined, by: "x", n: 1, last: 1764500000, ...o });
const refused = {
  id: "fix <it>", line: note("fix <it>"), project: "demo", state: "refused", reached: "gate", when: 1764500600,
  stopped: note("turned away by the daily cap: demo has taken its 10 new agent rows for today"),
  steps: [step({ phase: "gate", word: note("turned away by the daily cap"), tone: "bad", why: note("demo has taken its 10 new agent rows for today"), n: 3, last: 1764500600 })],
};
const landed = {
  id: "de-1", line: note("fix the door"), project: "demo", state: "landed", reached: "pr", when: 1764501000,
  steps: [step(), step({ phase: "row", word: note("row de-1 opened"), link: "#tasks?q=id:=de-1" }), step({ phase: "pr", word: note("merged o/r#9"), tone: "ok", link: "#infra/runs?bq=pr:=o%2Fr%239" })],
};
const data = { rows: [refused, landed], errors: [], days: 2, table };

const target = (attrs) => ({ dataset: attrs, closest: (sel) => { const k = /^\[data-(.*)\]$/.exec(sel)?.[1].replace(/-(.)/g, (m, c) => c.toUpperCase()); return k in attrs ? { dataset: attrs } : null; } });
const click = (attrs) => on.click.forEach((f) => f({ target: target({ tbl: "it", ...attrs }), type: "click" }));
const settle = () => new Promise((r) => setImmediate(r));
const fresh = (d = data) => { Object.assign(intakeTab, { data: d, err: null }); asked = []; body = d; run("st.tab = 'flow'; st.arg = ''; st.views.flow = ''; qfl.node = 'intake'; qfl.data = " + JSON.stringify(RAIL)); };

test("a refused line shows its reason and a repeated step shows its count, escaped", () => {
  fresh();
  run("intakeTab.render()");
  const h = box.innerHTML;
  assert.match(h, /--c:var\(--b-needs\)">refused<\/span>/);
  assert.match(h, /stopped: turned away by the daily cap: demo has taken its 10 new agent rows for today/);
  assert.match(h, /gate: turned away by the daily cap x3/);
  assert.match(h, /fix &lt;it&gt;/);
  assert.doesNotMatch(h, /fix <it>/);
});

test("a step names the record it links to, in the order the line took them", () => {
  fresh();
  run("intakeTab.render()");
  const h = box.innerHTML;
  const at = (s) => h.indexOf(s);
  assert.ok(at("inbox: captured from outbox") < at("row: row de-1 opened") && at("row: row de-1 opened") < at("pr: merged o/r#9"));
  assert.match(h, /<a href="#tasks\?q=id:=de-1"><span class="chip sm"/);
  assert.match(h, /--c:var\(--b-done\)" title="[^"]*">pr: merged o\/r#9/);
});

test("an unread record is an error card, and an empty window says so", () => {
  fresh({ ...data, errors: ["notes log --days 2 --json: boom"] });
  run("intakeTab.render()");
  assert.match(box.innerHTML, /card err">unread: notes log --days 2 --json: boom/);
  fresh({ ...data, rows: [], table: { ...table, total: 0, shown: 0 } });
  run("intakeTab.render()");
  assert.match(box.innerHTML, /No line came in during the window\./);
  fresh({ ...data, rows: [], table: { ...table, total: 2, shown: 0 } });
  run("intakeTab.render()");
  assert.match(box.innerHTML, /No line matches\./);
});

test("the window goes into the URL and the API query under the table's own prefix", async () => {
  fresh();
  click({ twin: "days", tval: "7" });
  await settle();
  assert.equal(run("st.views.flow"), "itdays=7");
  assert.ok(asked.some((u) => /\/api\/log\/intake\?itdays=7$/.test(u)), asked.join(" "));
  click({ twin: "days", tval: "" });
  await settle();
  assert.equal(run("st.views.flow"), "");
  assert.ok(asked.some((u) => /\/api\/log\/intake$/.test(u)), asked.join(" "));
});

test("a state chip keeps its own prefix beside the window", async () => {
  fresh();
  run("st.views.flow = 'itdays=7'");
  click({ ts: "refused" });
  await settle();
  assert.equal(run("st.views.flow"), "itdays=7&its=refused");
  assert.ok(asked.some((u) => /\/api\/log\/intake\?.*its=refused/.test(u)), asked.join(" "));
});
