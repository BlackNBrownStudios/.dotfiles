// Infra and its inner tabs on static/query.js (tabkit.mjs): a show draws what this browser kept at
// once and reads /api/infra plus only the open inner tab's own source, never all five (the slow
// /api/tests held every inner tab's draw before), and a show again within the stale time reads nothing.
import assert from "node:assert/strict";
import test from "node:test";
import { keptAndOnce, page } from "./tabkit.mjs";

// A kept Infra answer whose failure panel only it draws.
const kept = { "/api/infra": { ok: false, error: { role: "note", text: "KEPT-INFRA" } } };
// An empty table, as each of the inner tabs' own reads answers it.
const none = { at: 0, rows: [], errors: [], table: { q: "", state: "", sort: "", dir: "", total: 0, shown: 0, states: [{ name: "all", n: 0 }], facets: [], columns: [] } };
const fresh = { "/api/infra": { ok: false, error: { role: "note", text: "fresh" } }, "/api/builds": none, "/api/pipelines": { ...none, page: [{ id: "pipelines", parts: [{ kind: "table", pre: "l", id: "pip", cols: [], rows: [], view: none.table }] }] }, "/api/tests": none, "/api/jobs": none };

for (const [arg, reads] of [
  ["machines", ["/api/infra"]],
  ["runners", ["/api/infra"]],
  ["providers", ["/api/infra"]],
  ["runs", ["/api/infra", "/api/builds"]],
  ["pipelines", ["/api/infra", "/api/pipelines"]],
  ["tests", ["/api/infra", "/api/tests"]],
  ["jobs", ["/api/infra", "/api/jobs"]],
]) {
  test(`infra/${arg} draws the kept Infra answer at once and reads ${reads.join(" and ")} once`, async () => {
    await keptAndOnce({ tab: "infra", arg, kept, shows: "infra-main", want: "KEPT-INFRA", reads, fresh });
  });
}

test("moving between Infra's inner tabs reads only the one shown's source, once", async () => {
  const p = page({ kept });
  await p.show("infra", "machines");
  await p.answer(fresh);
  let from = p.sent.length;
  await p.show("infra", "tests");
  assert.deepEqual(p.reads(from).map((x) => x.split("?")[0]), ["/api/tests"]);
  await p.answer(fresh);
  from = p.sent.length;
  await p.show("infra", "runs");
  assert.deepEqual(p.reads(from).map((x) => x.split("?")[0]), ["/api/builds"]);
  await p.answer(fresh);
  from = p.sent.length;
  await p.show("infra", "tests");
  assert.deepEqual(p.reads(from), [], "Tests read within the stale time: nothing again");
});

test("a failed Infra refresh shows above what was read, never a blank", async () => {
  const p = page({ kept });
  await p.show("infra", "machines");
  await p.answer({ "/api/infra": { ok: false, error: { role: "note", text: "READ-ONCE" } } });
  assert.match(p.el("infra-main").innerHTML, /READ-ONCE/);
  p.run("TABS.infra.refresh()");
  await p.answer({ "/api/infra": 502 });
  const html = p.el("infra-main").innerHTML;
  assert.match(html, /READ-ONCE/, "the last answer stays up");
  assert.match(html, /Last read kept[^]*HTTP 502[^]*READ-ONCE/, "the failure says so above it");
});

test("a table's refresh while its read is out (a write's) reads once more after it lands, the tab shown or not", async () => {
  const p = page({ kept });
  await p.show("infra", "jobs");
  // Away from Infra (no show of its own re-reads it): the refresh alone must.
  p.run("st.tab = 'home'");
  const from = p.sent.length;
  const done = p.run("jst.refresh()");
  assert.deepEqual(p.reads(from), [], "the read out is shared");
  await p.answer(fresh);
  assert.deepEqual(p.reads(from).map((x) => x.split("?")[0]), ["/api/jobs"], "the read that began before the write is read again");
  await p.answer(fresh);
  await done;
  assert.deepEqual(p.waiting(), []);
});
