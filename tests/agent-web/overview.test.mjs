// Unit tests for the Overview tab (.local/src/agent-web/static/overview.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. The read itself is hub_core::vitals, tested in Rust;
// this checks how /api/vitals' and /api/money's answers are drawn and that the tab reads only while it shows.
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
let moneyNow = null;
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  history: { replaceState() {} },
  location: { hash: "", pathname: "/", search: "" },
  fetch: async (path) => { reads.push(path); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/vitals" ? vitalsNow : path === "/api/money" ? moneyNow : {}) }; },
});
const page = readFileSync(new URL("../src/index.html", dir), "utf8");
const scripts = new Set(["kb-ui.js", "ui.js", "actbar.js", "md.js", "app.js", "cards.js", "overview.js"]);
for (const f of [...page.matchAll(/static\/([a-z-]+\.js)/g)].map((m) => m[1]).filter((f) => scripts.has(f))) vm.runInContext(readFileSync(new URL(f === "kb-ui.js" ? "../../web-kit/kb-ui.js" : f, dir), "utf8"), ctx);
const run = (src) => vm.runInContext(src, ctx);
const settled = () => new Promise((r) => setImmediate(r));

const vitals = (o = {}) => ({ head: "1 of 2 off target", line: "1 of 2 off target: Outcome", all_ok: false, rows: [
  { question: "Cost", tone: "ok", parts: ["$12.54 per merged item"] },
  { question: "Outcome", tone: "warn", parts: ["Oldest request 340h, limit 72h", "12 unverified, limit 0"] },
], ...o });
const answer = (v, o = {}) => ({ vitals: v, grafana: "", ...o });
const card = (o = {}) => ({ tab: "money", title: "Money", big: "+$1.20", unit: "made yesterday", tone: "ok", bar: [], parts: [
  { label: "Stores", value: "+$0.00", tone: "ok" }, { label: "Trader", value: "+$1.20", tone: "ok" },
], lists: [{ head: "Yesterday", rows: [{ text: "Alpaca (paper): made $1.20 yesterday.", sub: "", tone: "ok", link: null }] }], counted: "what was made", error: null, link: "#daily", ...o });
const draw = async (d, m = card()) => {
  vitalsNow = d; moneyNow = m; reads.length = 0;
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

test("Money draws its card under the vitals, from its own read", async () => {
  const h = await draw(answer(vitals()));
  assert.ok(reads.includes("/api/money"), reads.join(" "));
  assert.match(h, /id="sec-money">Money<\/h2><div class="kgrid"><section class="kcard" data-card="money">/);
  assert.match(h, /\+\$1\.20<span class="ku">made yesterday<\/span>/);
  assert.match(h, /Alpaca \(paper\): made \$1\.20 yesterday\./);
  assert.ok(h.indexOf("sec-vitals") < h.indexOf("sec-money"), "Vitals lead");
});

test("a Money that no source answered says NO DATA and why, never a $0 card", async () => {
  const h = await draw(answer(vitals()), card({ big: "NO DATA", unit: "", tone: "neutral", parts: [], lists: [], error: "store-sales: not found; Alpaca (paper): no data" }));
  assert.match(h, /NO DATA/);
  assert.match(h, /store-sales: not found/);
  assert.doesNotMatch(h, /\$0\.00/);
});
