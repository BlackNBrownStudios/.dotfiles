// Unit tests for row selection on the shared table (.local/src/agent-web/static/select.js), run by
// `node --test` from tests/unit/agent_web_queue.bats: what is ticked, what its figures add up to and
// what the bar says. The boxes and the bar on a real page are phone/picks.mjs's.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);
const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" || k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const ctx = vm.createContext({
  console,
  document: { getElementById: el, addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null },
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: { pathname: "/", hash: "" },
  history: { replaceState() {} },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "select.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const same = (src, want) => assert.deepEqual(JSON.parse(run(`JSON.stringify(${src})`)), want);

const SUMS = [["cost", "Cost", "usd"], ["tokens", "Tokens", "tokens"]];
// A page of a table with no tab spec: `rows` is [key, figures] in the order they are drawn.
const page = (name, rows, sums = SUMS) => { ctx.P = { sums, rows }; return run(`var ${name} = pickView("${name}-body", "", P)`); };
const words = (html) => html.replace(/<[^>]*>/g, " ").replace(/\s+/g, " ").trim();

test("a tick is kept by the row's key across pages, and the bar says how many are not shown", () => {
  page("a", [["x", [1.5, 1000]], ["y", [2, null]]]);
  run("pickTick(a, 0, true); pickTick(a, 1, true)");
  assert.match(words(run("pickBar(a)")), /^2 selected Cost \$3\.50 Tokens 1k \(1 of 2 rows\)/);
  page("a", [["z", [4, 5]], ["x", [1.5, 1000]]]);
  assert.match(words(run("pickBar(a)")), /^2 selected 1 not shown here /);
  run("pickTick(a, 1, false)");
  same("[...a.set.rows.keys()]", ["y"]);
});

test("a ticked row read again counts its newest figures, and its row stays as it was ticked", () => {
  run(`PICK_TABS.set("b-body", { rows: () => B, table: () => ({ picks: { rows: B.map((r) => ({ key: r.id })) } }) })`);
  ctx.B = [{ id: "x", text: "old" }];
  page("b", [["x", [1, 1]]]);
  run("pickTick(b, 0, true)");
  ctx.B = [{ id: "x", text: "new" }];
  page("b", [["x", [9, 1]]]);
  run("pickFresh(b)");
  same("[...b.set.rows.values()]", [{ n: { cost: 9, tokens: 1 }, row: { id: "x", text: "old" } }]);
});

test("a figure no ticked row has is left out, and nothing ticked draws no bar", () => {
  page("c", [["x", [null, 7]]]);
  assert.equal(run("pickBar(c)"), "");
  run("pickTick(c, 0, true)");
  same("pickSums(c.set)", [{ label: "Tokens", sum: run("kfmt(7)"), of: "" }]);
});

test("each unit is written as the tables write it", () => {
  same("Object.entries({ usd: 120.4, tokens: 1500, count: 0.1 + 0.2, ms: 250, secs: 90, mins: 75, bytes: 3 * 2 ** 30 }).map(([u, n]) => PICK_UNITS[u](n))",
    ["$120", run("kfmt(1500)"), "0.3", "250ms", run("durSecs(90)"), run("dur(75)"), "3.0G"]);
});

test("a memory subtotal scales as its cells do (hub_core::host_now::bytes)", () => {
  same("[12, 300 * 2 ** 20, 1.7 * 2 ** 30, 25 * 2 ** 30].map(PICK_UNITS.bytes)", ["12B", "300M", "1.7G", "25G"]);
});

test("the client knows every unit hub-core sends", () => {
  const rs = readFileSync(new URL("../../hub-core/src/table/picks.rs", dir), "utf8");
  const units = rs.match(/pub enum Sum \{([^}]*)\}/)[1].replace(/\/\/.*$/gm, "").match(/\b[A-Z]\w*/g).map((u) => u.toLowerCase());
  assert.ok(units.length > 3, "the enum was read");
  same("Object.keys(PICK_UNITS).sort()", units.sort());
});

test("the page's box ticks every row that can be, and an off row is never ticked", () => {
  run(`PICK_TABS.set("d-body", { rows: () => D, off: (r) => (r.held ? "Held" : ""), keep: (r) => r.id !== "x", table: () => ({ picks: { rows: D.map((r) => ({ key: r.id })) } }) })`);
  ctx.D = [{ id: "x" }, { id: "y", held: true }, { id: "z" }];
  page("d", [["x"], ["y"], ["z"]], []);
  run("pickTick(d, 1, true); pickPage(d, true)");
  same("[...d.set.rows.keys()]", ["x", "z"]);
  assert.doesNotMatch(run("pickBar(d)"), /data-ppage/, "the whole page is ticked, so the bar does not offer it");
  run(`pickPrune("d-body")`);
  same("[...d.set.rows.keys()]", ["z"]);
  run("pickPage(d, false)");
  same("[...d.set.rows.keys()]", []);
});

test("a tab's actions get the ticked rows, and a running write holds the boxes", () => {
  run(`PICK_TABS.set("e-body", { lock: "e", rows: () => E, acts: (set) => [{ id: "e:go", label: \`Send \${set.size}\`, off: "", run() {} }], table: () => ({ picks: { rows: E.map((r) => ({ key: r.id })) } }) })`);
  ctx.E = [{ id: "x" }, { id: "y" }];
  page("e", [["x"], ["y"]], []);
  run("pickTick(e, 0, true)");
  assert.match(words(run("pickBar(e)")), /^1 selected Send 1 Select page Clear$/);
  run(`MUTATE_PENDING.add("e"); pickTick(e, 1, true); pickTick(e, 0, false)`);
  same("[...e.set.rows.keys()]", ["x"]);
  run(`MUTATE_PENDING.delete("e")`);
});

test("one table's two lists keep their own selections", () => {
  run(`var where = "one"; PICK_TABS.set("f-body", { scope: () => where })`);
  page("f", [["x"]], []);
  run(`pickTick(f, 0, true); where = "two"`);
  page("f", [["x"]], []);
  assert.equal(run("f.set.rows.size"), 0);
  run(`where = "one"`);
  page("f", [["x"]], []);
  assert.equal(run("f.set.rows.size"), 1);
});

test("the head row carries a row's figures only for the columns that are drawn", () => {
  ctx.T = { picks: { sums: [{ key: "cost", label: "Cost", unit: "usd" }, { key: "tokens", label: "Tokens", unit: "tokens" }], rows: [{ key: "x", n: [1, 2] }] } };
  const html = run(`tblPicks(T, { tokens: ["Tokens", ""] })`);
  const got = JSON.parse(html.match(/data-picks="([^"]*)"/)[1].replaceAll("&quot;", '"'));
  assert.deepEqual(got.sums.map((s) => s[0]), ["tokens"]);
  assert.deepEqual(got.rows, [["x", [2]]]);
  assert.equal(run("tblPicks({ picks: { sums: [], rows: [] } }, {})"), "");
});
