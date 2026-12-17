// Unit tests for the Overview tab (.local/src/agent-web/static/overview.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. The read itself is hub_core::vitals, tested in Rust;
// this checks how /api/vitals', /api/overview's and /api/directory's answers are drawn and that the tab reads only while it shows,
// on the Overview and on the Agents and Ops roots, which draw their own section of the same read.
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
const ROOTS = new Set(["kblab", "agents", "ops"]);
const doc = { getElementById: (id) => (ROOTS.has(id) ? box : el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [] };
const reads = [];
let vitalsNow = null;
let secsNow = null;
let dirNow = null;
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  history: { replaceState() {} },
  location: { hash: "", pathname: "/", search: "" },
  fetch: async (path) => { reads.push(path); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/vitals" ? vitalsNow : path === "/api/overview" ? secsNow : path.startsWith("/api/directory") ? dirNow : {}) }; },
});
const page = readFileSync(new URL("../src/index.html", dir), "utf8");
const scripts = new Set(["kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "app.js", "table.js", "cards.js", "overview.js"]);
for (const f of [...page.matchAll(/static\/([a-z-]+\.js)/g)].map((m) => m[1]).filter((f) => scripts.has(f))) vm.runInContext(readFileSync(new URL(f === "kb-ui.js" ? "../../web-kit/kb-ui.js" : f, dir), "utf8"), ctx);
const run = (src) => vm.runInContext(src, ctx);
const settled = () => new Promise((r) => setImmediate(r));

// A vitals row as hub_core::vitals sends it: a named question and its clauses as notes.
const row = (question, tone, parts) => ({ question: { role: "title", text: question }, tone, parts: parts.map((text) => ({ role: "note", text })) });
const vitals = (o = {}) => ({ head: { role: "sub", text: "1 of 2 off target" }, line: { role: "note", text: "1 of 2 off target: Outcome" }, all_ok: false, rows: [
  row("Cost", "ok", ["$12.54 per merged item"]),
  row("Outcome", "warn", ["Oldest request 340h, limit 72h", "12 unverified, limit 0"]),
], ...o });
const answer = (v, o = {}) => ({ vitals: v, grafana: "", ...o });
// hub_core::cards::Card as served: its words fields each a Shown, whatever plain words a test gives.
const shown = (role, x) => (x == null || typeof x === "object" ? x : { role, text: x });
const typedCard = (c) => ({ ...c, big: shown("note", c.big), counted: shown("note", c.counted), error: shown("note", c.error),
  parts: c.parts.map((p) => ({ ...p, label: shown("name", p.label), value: shown("note", p.value) })),
  lists: c.lists.map((l) => ({ ...l, head: shown("name", l.head), rows: l.rows.map((f) => ({ ...f, text: shown("name", f.text), sub: shown("sub", f.sub) })) })) });
const card = (tab, title, o = {}) => typedCard({ tab, title, big: "7", unit: "running", tone: "ok", bar: [], parts: [], lists: [], counted: "what was counted", error: null, link: "#" + tab, ...o });
const sections = () => [
  { site: "work", title: "Work", cards: [card("home", "Needs you", { tone: "warn", big: "2", unit: "asks" }), card("projects", "Projects")] },
  { site: "agents", title: "Agents", cards: [card("sessions", "Sessions"), card("flow", "Queue")] },
  { site: "ops", title: "Ops", cards: [card("infra", "Health", { tone: "bad", big: "1", unit: "down" }), card("alerts", "Alerts")] },
];
// /api/directory as hub_core::sites::DirHost rows under hub_core::table's summary (one `all` chip,
// the section facet, each system's link).
const dirAnswer = (rows, o = {}) => {
  const counts = [...new Set(rows.map((r) => r.section.text))].map((v) => ({ value: v, n: rows.filter((r) => r.section.text === v).length, pct: 0, on: false, q: `section:${v}` }));
  const col = (key, role = "") => ({ key, sort: null, next_sort: key, next_dir: "desc", role });
  return { rows, skipped: [], unlisted: [], table: { q: "", state: "", sort: "", dir: "desc", total: rows.length, shown: rows.length,
    states: [{ name: "all", n: rows.length }], columns: [col("system", "lead"), col("section", "glance"), col("host")],
    facets: [{ key: "section", on: [], clear: "", values: counts }], links: rows.map((r) => ({ system: r.url })) }, ...o };
};
// A display::Shown name, as DirHost's name and section and the skipped and unlisted lists send one.
const nm = (text) => ({ role: "title", text });
const directory = () => dirAnswer([
  { name: nm("Jellyfin"), section: nm("Media"), host: "jf.example", url: "https://jf.example" },
  { name: nm("Photos"), section: nm("Media"), host: "ph.example", url: "https://ph.example" },
  { name: nm("Grafana"), section: nm("Ops"), host: "g.example", url: "https://g.example" },
]);
const draw = async (d, secs = sections(), dir = dirAnswer([])) => {
  vitalsNow = d; secsNow = secs; dirNow = dir; reads.length = 0;
  run("st.tab = 'kblab'; queryStale(() => true)");
  run("TABS.kblab").show();
  await settled(); await settled();
  return box.innerHTML;
};
// A site root, as draw() opens the Overview.
const drawRoot = async (id, d, secs = sections()) => {
  vitalsNow = d; secsNow = secs; reads.length = 0;
  run(`st.tab = '${id}'; queryStale(() => true)`);
  run(`TABS.${id}`).show();
  await settled(); await settled();
  return box.innerHTML;
};

test("the Overview is Work, Agents and Ops, each heading opening its first tab and each card its tab", async () => {
  const h = await draw(answer(vitals()));
  assert.ok(reads.includes("/api/overview") && reads.includes("/api/vitals"), reads.join(" "));
  assert.doesNotMatch(h, /Work -&gt;<\/a>/, "no strip: the switcher and the headings open each site");
  assert.match(h, /<a class="seclink" href="#agents"><h2 class="sec" id="sec-agents">Agents<\/h2><\/a>/);
  assert.match(h, /<a class="seclink" href="#infra"><h2 class="sec bad" id="sec-ops">Ops<\/h2><\/a>/, "a red card marks its section");
  assert.match(h, /<a class="kt" href="#sessions"/);
  assert.match(h, /<a class="kt" href="#infra"/);
  assert.match(h, /<a class="seclink" href="#home"><h2 class="sec warn" id="sec-work">Work<\/h2><\/a>/);
  assert.match(h, /<a class="kt" href="#projects"/);
  assert.ok(h.indexOf("sec-work") < h.indexOf("sec-agents") && h.indexOf("sec-agents") < h.indexOf("sec-ops"), "Work, then Agents, then Ops");
  assert.doesNotMatch(h, /Money|money/);
});

test("the Overview's vitals are one line under the Agents heading, linking to the Agents root", async () => {
  const h = await draw(answer(vitals()));
  assert.match(h, /id="sec-agents">.*<div class="cline warn"><a href="#agents\/vitals">vitals: 1 of 2 off target -&gt;<\/a><\/div>.*id="sec-ops"/);
  assert.doesNotMatch(h, /sec-vitals|cline vital/, "the rows are the root's");
  assert.match(await draw(answer(vitals({ head: { role: "sub", text: "2 of 2 on target" }, all_ok: true }))), /<div class="cline"><a href="#agents\/vitals">vitals: 2 of 2 on target -&gt;/, "on target is not amber");
});

test("the Agents root draws the vitals whole, the off rows open, then only its own cards", async () => {
  const h = await drawRoot("agents", answer(vitals()));
  assert.deepEqual([...reads].sort(), ["/api/overview", "/api/vitals"], "a root reads only what it draws");
  assert.match(h, />Agents</);
  assert.ok(h.indexOf("sec-vitals") < h.indexOf('data-card="sessions"'), "the vitals lead");
  assert.match(h, /<a class="kt" href="#sessions"/);
  assert.doesNotMatch(h, /href="#infra"|href="#projects"|sec-work|sec-ops/, "another site's cards stay on the Overview");
  assert.match(h, /<details class="cfold" data-k="vitals" id="sec-vitals" open><summary><span class="warn">vitals: 1 of 2 off target<\/span><\/summary>/);
  assert.match(h, /<div class="cline vital"><b>Cost<\/b> \$12.54 per merged item<\/div>/);
  assert.match(h, /<div class="cline vital warn"><b>Outcome<\/b> Oldest request 340h, limit 72h; 12 unverified, limit 0<\/div>/);
});

test("an unread vital is dim, so it never looks like a healthy row", async () => {
  const rows = [row("Cost", "neutral", ["? per merged item"])];
  assert.match(await drawRoot("agents", answer(vitals({ rows }))), /<div class="cline vital muted"><b>Cost<\/b> \? per merged item<\/div>/);
});

test("vitals all on target are one green line, and the trend is one click away", async () => {
  const h = await drawRoot("agents", answer(vitals({ head: { role: "sub", text: "2 of 2 on target" }, all_ok: true })));
  assert.match(h, /<div class="cline" id="sec-vitals">vitals: 2 of 2 on target<\/div>/);
  assert.doesNotMatch(h, /cline vital/, "green is one line (dashboards rule 4)");
  assert.match(await drawRoot("agents", answer(vitals(), { grafana: "https://g" })), /<\/details><div class="cline"> <a class="glink" href="https:\/\/g\/d\/kb-agents-overview"/, "the trend link sits beside the fold, never in its summary");
});

test("no vitals read is said, never drawn as green", async () => {
  assert.match(await drawRoot("agents", answer(null)), /<div class="cline warn" id="sec-vitals">vitals: Prometheus answered, but no vitals could be read from it\./);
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
  assert.match(box.innerHTML, /id="sec-agents">.*<div class="cline warn"><a href="#agents\/vitals">vitals: prometheus: timeout -&gt;/);
  run("ovst.err = null; drawOverview()");
  assert.match(box.innerHTML, /<div class="cline warn"><a href="#agents\/vitals">vitals: reading\.\.\. -&gt;/);
  run(`ovst.data = ${JSON.stringify(answer(vitals()))}; ovst.secs = null; ovst.secsErr = 'boom'; drawOverview()`);
  assert.match(box.innerHTML, /href="#agents\/vitals".*boom/, "the vitals stay up when the sections fail");
  run("ovst.data = null; ovst.err = 'prometheus: timeout'; st.tab = 'agents'; drawSite('agents')");
  assert.match(box.innerHTML, /<div class="cline warn" id="sec-vitals">vitals: prometheus: timeout<\/div>/, "and on the root");
});

test("the Ops root draws only its cards, no vitals, keeping the last read under a failed one", async () => {
  const h = await drawRoot("ops", answer(vitals()));
  assert.deepEqual(reads, ["/api/overview"], "Ops has no vitals to read");
  assert.match(h, />Ops</);
  assert.match(h, /<a class="kt" href="#infra".*<a class="kt" href="#alerts"/);
  assert.doesNotMatch(h, /vitals|href="#sessions"/);
  run("ovst.secsErr = 'boom'; drawSite('ops')");
  assert.match(box.innerHTML, /boom, showing the last read.*href="#infra"/);
  run("ovst.secs = null; ovst.secsErr = null; drawSite('ops')");
  assert.match(box.innerHTML, /Reading\.\.\./);
  assert.match(await drawRoot("ops", answer(vitals()), [{ site: "ops", title: "Ops", cards: [] }]), /<div class="empty">no data<\/div>/);
});

test("the Ops root lists Infra above Alerts, each under its own heading, red first", async () => {
  const ops = { site: "ops", title: "Ops", cards: [card("alerts", "Alerts", { tone: "bad" }), card("health", "Health"), card("ci", "CI", { tone: "bad" }), card("releases", "Releases")],
    groups: [{ title: "Infra", cards: ["ci", "health"] }, { title: "Alerts", cards: ["alerts"] }, { title: "Delivery", cards: ["releases"] }] };
  const h = await drawRoot("ops", answer(vitals()), [ops]);
  const at = (t) => h.indexOf(`>${t}</h2>`);
  assert.ok(at("Infra") > 0 && at("Infra") < at("Alerts") && at("Alerts") < at("Delivery"), "Infra, Alerts, then Delivery");
  assert.ok(h.indexOf('href="#ci"') < h.indexOf('href="#health"'), "the red card leads its heading");
  assert.ok(h.indexOf('href="#health"') < at("Alerts") && at("Alerts") < h.indexOf('href="#alerts"'), "each card under its heading");
  assert.match(h, /<h2 class="sec bad" id="sec-ops-infra">Infra<\/h2>/, "a red card marks its heading");
});

test("the Directory comes last: one table of every system, its section a facet, each opening in a new tab", async () => {
  const h = await draw(answer(vitals()), sections(), directory());
  assert.ok(reads.includes("/api/directory"), reads.join(" "));
  assert.ok(h.indexOf("sec-ops") < h.indexOf("sec-directory"), "after the cards");
  assert.match(h, /<h2 class="sec" id="sec-directory">Directory <span class="n">3<\/span><\/h2>/);
  assert.equal(h.match(/<table class="tbl/g).length, 1, "one table, not one per section");
  assert.doesNotMatch(h, /<h3 class="sec">/, "no heading per section");
  assert.match(h, /<td><a class="tl" href="https:\/\/jf.example" target="_blank" rel="noopener">Jellyfin<\/a><\/td><td class="muted">Media<\/td><td class="muted">jf.example<\/td>/);
  assert.match(h, /<th data-role="lead" data-label="system">/, "a phone keeps the name as each row's lead");
  assert.match(h, /data-fkey="section"/, "the section facet");
  assert.match(h, /<input id="dir-q" data-tsearch/, "the search box");
});

test("the Directory reads under the URL's view, so a section pick is a link", async () => {
  run("st.views.kblab = 'q=section%3AMedia'");
  try { await draw(answer(vitals()), sections(), directory()); } finally { run("st.views.kblab = ''"); }
  assert.ok(reads.includes("/api/directory?q=section%3AMedia"), reads.join(" "));
});

test("a host left out of the Directory is named, and an empty list says no data", async () => {
  const h = await draw(answer(vitals()), sections(), { ...directory(), skipped: [nm("Status")] });
  assert.match(h, /<h2 class="sec warn" id="sec-directory">/);
  assert.match(h, /Left out, no URL to open: Status/);
  assert.match(await draw(answer(vitals())), /id="sec-directory">Directory <span class="n">0<\/span><\/h2><\/div>.*<div class="empty">no data<\/div>/);
});

test("a hub-core site with no host in the list is named as not read", async () => {
  const h = await draw(answer(vitals()), sections(), { ...directory(), unlisted: [nm("Ops")] });
  assert.match(h, /<h2 class="sec warn" id="sec-directory">/);
  assert.match(h, /No host in the site list, [^:]+: Ops/);
});

test("a failed Directory read says why and keeps the last list", async () => {
  await draw(answer(vitals()), sections(), directory());
  run("dirT.err = 'This agent-web has no site list set, so there is no Directory.'; drawOverview()");
  assert.match(box.innerHTML, /no site list set, so there is no Directory\., showing the last read/);
  assert.match(box.innerHTML, /Jellyfin/);
  run("dirT.data = null; drawOverview()");
  assert.doesNotMatch(box.innerHTML, /Jellyfin|showing the last read/);
});
