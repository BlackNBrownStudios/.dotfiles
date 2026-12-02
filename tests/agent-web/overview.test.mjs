// Unit tests for the Overview tab (.local/src/agent-web/static/overview.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. The read itself is hub_core::vitals, tested in Rust;
// this checks how /api/vitals' answer is drawn and that the tab reads only while it shows.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const box = Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const doc = { getElementById: (id) => (id === "kblab" ? box : el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [] };
const reads = [];
let vitalsNow = null;
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  history: { replaceState() {} },
  location: { hash: "", pathname: "/", search: "" },
  fetch: async (path) => { reads.push(path); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/vitals" ? vitalsNow : {}) }; },
});
const page = readFileSync(new URL("../src/index.html", dir), "utf8");
const scripts = new Set(["kb-ui.js", "ui.js", "actbar.js", "md.js", "app.js", "overview.js"]);
for (const f of [...page.matchAll(/static\/([a-z-]+\.js)/g)].map((m) => m[1]).filter((f) => scripts.has(f))) vm.runInContext(readFileSync(new URL(f === "kb-ui.js" ? "../../web-kit/kb-ui.js" : f, dir), "utf8"), ctx);
const run = (src) => vm.runInContext(src, ctx);
const settled = () => new Promise((r) => setImmediate(r));

const vitals = (o = {}) => ({ head: "1 of 2 off target", line: "1 of 2 off target: Outcome", all_ok: false, rows: [
  { question: "Cost", tone: "ok", parts: ["$12.54 per merged item"] },
  { question: "Outcome", tone: "warn", parts: ["Oldest request 340h, limit 72h", "12 unverified, limit 0"] },
], ...o });
const answer = (v, o = {}) => ({ vitals: v, grafana: "", ...o });
const draw = async (d) => {
  vitalsNow = d; reads.length = 0;
  run("st.tab = 'kblab'");
  run("TABS.kblab").show();
  await settled(); await settled();
  return box.innerHTML;
};

test("Vitals draws a row per question, the off ones marked", async () => {
  const h = await draw(answer(vitals()));
  assert.ok(reads.includes("/api/vitals"), reads.join(" "));
  assert.match(h, /<h2 class="sec warn" id="sec-vitals">Vitals<\/h2><div class="cline warn">1 of 2 off target<\/div>/);
  assert.match(h, /<div class="cline vital"><b>Cost<\/b> \$12.54 per merged item<\/div>/);
  assert.match(h, /<div class="cline vital warn"><b>Outcome<\/b> Oldest request 340h, limit 72h; 12 unverified, limit 0<\/div>/);
});

test("an unread vital is dim, so it never looks like a healthy row", async () => {
  const rows = [{ question: "Cost", tone: "neutral", parts: ["? per merged item"] }];
  assert.match(await draw(answer(vitals({ rows }))), /<div class="cline vital muted"><b>Cost<\/b> \? per merged item<\/div>/);
});

test("Vitals folds to its head when all are on target, and the trend is one click away", async () => {
  const h = await draw(answer(vitals({ head: "2 of 2 on target", all_ok: true })));
  assert.match(h, /<h2 class="sec" id="sec-vitals">Vitals<\/h2><div class="cline">2 of 2 on target<\/div>/);
  assert.doesNotMatch(h, /cline vital/, "green is one line (dashboards rule 4)");
  assert.match(await draw(answer(vitals(), { grafana: "https://g" })), /1 of 2 off target <a class="glink" href="https:\/\/g\/d\/kb-agents-overview"/);
});

test("no vitals read is said, never drawn as a green or empty page", async () => {
  assert.match(await draw(answer(null)), /id="sec-vitals">Vitals<\/h2><div class="cline warn">Prometheus answered, but no vitals could be read from it\./);
});

test("a failed read says so before any answer, and an unanswered one says it is reading", async () => {
  vitalsNow = null;
  run("ovst.data = null; ovst.err = 'boom'; st.tab = 'kblab'; drawOverview()");
  assert.match(box.innerHTML, /boom/);
  run("ovst.data = null; ovst.err = null; drawOverview()");
  assert.match(box.innerHTML, /Reading\.\.\./);
});
