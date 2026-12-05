// Unit tests for the Overview tab (.local/src/agent-web/static/overview.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. The read itself is hub_core::vitals, tested in Rust;
// this checks how /api/vitals' and /api/overview's answers are drawn and that the tab reads only while it shows.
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
let secsNow = null;
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  history: { replaceState() {} },
  location: { hash: "", pathname: "/", search: "" },
  fetch: async (path) => { reads.push(path); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/vitals" ? vitalsNow : path === "/api/overview" ? secsNow : {}) }; },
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
const card = (tab, title, o = {}) => ({ tab, title, big: "7", unit: "running", tone: "ok", bar: [], parts: [], lists: [], counted: "what was counted", error: null, link: "#" + tab, ...o });
const sections = () => [
  { site: "work", title: "Work", cards: [card("home", "Needs you", { tone: "warn", big: "2", unit: "asks" }), card("projects", "Projects")] },
  { site: "agents", title: "Agents", cards: [card("sessions", "Sessions"), card("flow", "Queue")] },
  { site: "ops", title: "Ops", cards: [card("infra", "Health", { tone: "bad", big: "1", unit: "down" }), card("alerts", "Alerts")] },
];
const draw = async (d, secs = sections()) => {
  vitalsNow = d; secsNow = secs; reads.length = 0;
  run("st.tab = 'kblab'");
  run("TABS.kblab").show();
  await settled(); await settled();
  return box.innerHTML;
};

test("the Overview is a strip to each site, then Work, Agents and Ops, each card linking to its tab", async () => {
  const h = await draw(answer(vitals()));
  assert.ok(reads.includes("/api/overview") && reads.includes("/api/vitals"), reads.join(" "));
  assert.match(h, /<a href="#home">Work -&gt;<\/a>.*<a href="#flow">Agents -&gt;<\/a>.*<a href="#alerts">Ops -&gt;<\/a>/);
  assert.match(h, /<a class="seclink" href="#flow"><h2 class="sec" id="sec-agents">Agents<\/h2><\/a>/);
  assert.match(h, /<a class="seclink" href="#alerts"><h2 class="sec bad" id="sec-ops">Ops<\/h2><\/a>/, "a red card marks its section");
  assert.match(h, /<a class="kt" href="#sessions"/);
  assert.match(h, /<a class="kt" href="#infra"/);
  assert.match(h, /<a class="seclink" href="#home"><h2 class="sec warn" id="sec-work">Work<\/h2><\/a>/);
  assert.match(h, /<a class="kt" href="#projects"/);
  assert.ok(h.indexOf("sec-work") < h.indexOf("sec-agents") && h.indexOf("sec-agents") < h.indexOf("sec-ops"), "Work, then Agents, then Ops");
  assert.doesNotMatch(h, /Money|money/);
});

test("the vitals are one line under the Agents heading, the off rows open under it", async () => {
  const h = await draw(answer(vitals()));
  assert.ok(h.indexOf("sec-agents") < h.indexOf("sec-vitals") && h.indexOf("sec-vitals") < h.indexOf("sec-ops"));
  assert.match(h, /<details class="cfold" data-k="vitals" id="sec-vitals" open><summary><span class="warn">vitals: 1 of 2 off target<\/span><\/summary>/);
  assert.match(h, /<div class="cline vital"><b>Cost<\/b> \$12.54 per merged item<\/div>/);
  assert.match(h, /<div class="cline vital warn"><b>Outcome<\/b> Oldest request 340h, limit 72h; 12 unverified, limit 0<\/div>/);
});

test("an unread vital is dim, so it never looks like a healthy row", async () => {
  const rows = [{ question: "Cost", tone: "neutral", parts: ["? per merged item"] }];
  assert.match(await draw(answer(vitals({ rows }))), /<div class="cline vital muted"><b>Cost<\/b> \? per merged item<\/div>/);
});

test("vitals all on target are one green line, and the trend is one click away", async () => {
  const h = await draw(answer(vitals({ head: "2 of 2 on target", all_ok: true })));
  assert.match(h, /<div class="cline" id="sec-vitals">vitals: 2 of 2 on target<\/div>/);
  assert.doesNotMatch(h, /cline vital/, "green is one line (dashboards rule 4)");
  assert.match(await draw(answer(vitals(), { grafana: "https://g" })), /<\/details><div class="cline"> <a class="glink" href="https:\/\/g\/d\/kb-agents-overview"/, "the trend link sits beside the fold, never in its summary");
});

test("no vitals read is said, never drawn as green", async () => {
  assert.match(await draw(answer(null)), /<div class="cline warn" id="sec-vitals">vitals: Prometheus answered, but no vitals could be read from it\./);
});

test("a section with no card says no data, never an empty grid", async () => {
  assert.match(await draw(answer(vitals()), [{ site: "ops", title: "Ops", cards: [] }]), /id="sec-ops">.*<div class="empty">no data<\/div>/);
});

test("a failed read says so, keeps the last sections, and an unanswered one says it is reading", async () => {
  await draw(answer(vitals()));
  run("ovst.secsErr = 'boom'; drawOverview()");
  assert.match(box.innerHTML, /boom, showing the last read/);
  assert.match(box.innerHTML, /sec-agents/);
  run("ovst.secs = null; ovst.secsErr = null; drawOverview()");
  assert.match(box.innerHTML, /Reading\.\.\./);
});

test("a card not read marks its section amber, never as healthy as a green one", async () => {
  const secs = [{ site: "ops", title: "Ops", cards: [card("alerts", "Alerts", { tone: undefined, big: "NO DATA", error: "alertmanager: timeout" })] }];
  assert.match(await draw(answer(vitals()), secs), /<h2 class="sec warn" id="sec-ops">/);
});

test("a failed vitals read says so under Agents, and the vitals show with the sections unread", async () => {
  await draw(answer(vitals()));
  run("ovst.data = null; ovst.err = 'prometheus: timeout'; drawOverview()");
  assert.match(box.innerHTML, /id="sec-agents">.*<div class="cline warn" id="sec-vitals">vitals: prometheus: timeout<\/div>/);
  run("ovst.err = null; drawOverview()");
  assert.match(box.innerHTML, /<div class="cline muted" id="sec-vitals">vitals: reading\.\.\.<\/div>/);
  run(`ovst.data = ${JSON.stringify(answer(vitals()))}; ovst.secs = null; ovst.secsErr = 'boom'; drawOverview()`);
  assert.match(box.innerHTML, /id="sec-vitals".*boom/, "the vitals stay up when the sections fail");
});
