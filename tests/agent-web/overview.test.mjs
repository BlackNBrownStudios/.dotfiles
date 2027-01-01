// Unit tests for the Overview tab (.local/src/agent-web/static/opening.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. The read itself is hub_core::vitals, tested in Rust;
// this checks how /api/vitals', /api/opening's and /api/directory's answers are drawn and that the tab reads only while it shows.
// Agents keeps the same vitals before its cards; Overview keeps every site and the Directory.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";
import { typedCard } from "./cardshape.mjs";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const box = Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const boxes = {kblab: box, agents: Object.assign(el(), {innerHTML: "", scrollTop: 0, querySelectorAll: () => []}), ops: Object.assign(el(), {innerHTML: "", scrollTop: 0, querySelectorAll: () => []})};
const doc = { getElementById: (id) => (boxes[id] || el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [] };
const reads = [];
let vitalsNow = null;
let secsNow = null;
let dirNow = null;
const STRIP = ["Health", "Providers", "Inbox", "Needs you", "Projects", "Up next", "Running", "CI", "Done today"].map((label, i) => ({label: {text: label}, value: {text: String(i)}, sub: [], hue: "c-other", tone: i === 0 ? "bad" : "ok", href: "#" + (i === 0 ? "infra" : "flow")}));
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  history: { replaceState() {} },
  location: { hash: "", pathname: "/", search: "" },
  fetch: async (path) => { reads.push(path); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/vitals" ? vitalsNow : path.startsWith("/api/opening") ? { strip: STRIP, sections: secsNow } : path.startsWith("/api/directory") ? dirNow : {}) }; },
});
const page = readFileSync(new URL("../src/index.html", dir), "utf8");
const scripts = new Set(["kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "app.js", "table.js", "select.js", "cards.js", "opening.js", "page.js"]);
for (const f of [...page.matchAll(/static\/([a-z-]+\.js)/g)].map((m) => m[1]).filter((f) => scripts.has(f))) vm.runInContext(readFileSync(new URL(f === "kb-ui.js" ? "../../web-kit/kb-ui.js" : f, dir), "utf8"), ctx);
const run = (src) => vm.runInContext(src, ctx);
const settled = () => new Promise((r) => setImmediate(r));

// A vital as hub_core::vitals tiles it: the question, the number that set its level, its words.
const vtile = (label, value, tone, note) => ({ label: { role: "title", text: label }, value: { role: "note", text: value }, hue: "c-other", ...(tone ? { tone } : {}), sub: [{ text: { role: "note", text: note }, tone: "dim" }] });
const vitals = (o = {}) => ({ head: { role: "sub", text: "1 of 2 off target" }, all_ok: false, tiles: [
  vtile("Cost", "$12.54", "ok", "per merged item"),
  vtile("Outcome", "340h", "warn", "oldest request, limit 72h; 12 unverified, limit 0"),
], ...o });
const answer = (v, o = {}) => ({ vitals: v, grafana: "", ...o });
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
test("the Overview is Work, Agents and Ops, each heading opening its first tab and each card its tab", async () => {
  const h = await draw(answer(vitals()));
  assert.ok(reads.includes("/api/opening?site=kblab") && reads.includes("/api/vitals"), reads.join(" "));
  assert.doesNotMatch(h, /Work -&gt;<\/a>/, "no strip: the switcher and the headings open each site");
  assert.match(h, /<a class="seclink" href="#agents"><h2 class="sec" id="sec-agents">Agents<\/h2><\/a>/, "Agents opens on Home");
  assert.match(h, /<a class="seclink" href="#ops"><h2 class="sec bad" id="sec-ops">Ops<\/h2><\/a>/, "Ops opens on Home; a red card marks its section");
  assert.match(h, /<a class="kt" href="#sessions"/);
  assert.match(h, /<a class="kt" href="#infra"/);
  assert.match(h, /<a class="seclink" href="#home"><h2 class="sec warn" id="sec-work">Work<\/h2><\/a>/);
  assert.match(h, /<a class="kt" href="#projects"/);
  assert.ok(h.indexOf("sec-work") < h.indexOf("sec-agents") && h.indexOf("sec-agents") < h.indexOf("sec-ops"), "Work, then Agents, then Ops");
  assert.doesNotMatch(h, /Money|money/);
});

const drawCard = (tab, title, o) => { ctx.input = card(tab, title, o); return run("cardHtml(input)"); };

test("a card's title opens its tab with what it counted, over its number, bar and counts", () => {
  const h = drawCard("board", "Board", { big: "3", unit: "live", bar: [{ tone: "ok", n: 2 }, { tone: "bad", n: 1 }], parts: [{ label: "Working", value: "2", tone: "ok" }] });
  assert.match(h, /^<section class="kcard" data-card="board"><a class="kt" href="#board" title="what was counted">Board/);
  assert.match(h, /<div class="kbig ok">3<span class="ku">live<\/span><\/div>/);
  assert.match(h, /<div class="kbar"[^>]*><i class="ok" style="flex:2"><\/i><i class="bad" style="flex:1"><\/i><\/div>/);
  assert.match(h, /<a class="kp" href="#board"><span>Working<\/span><b class="ok">2<\/b><\/a>/);
});

test("a look-first row opens its record, and is pilled only when it is not ok", () => {
  const rows = [{ text: "trader-x", sub: "stalled 3h", tone: "bad", link: "#sessions/trader-x" }, { text: "binks", sub: "", tone: "ok", link: null }];
  const h = drawCard("sessions", "Sessions", { lists: [{ head: "Where to look first", rows }] });
  assert.match(h, /<div class="kl"><div class="kfh">Where to look first<\/div><a class="kf" href="#sessions\/trader-x"><span><b>trader-x<\/b><small>stalled 3h<\/small><\/span><em class="bad">broken<\/em><\/a>/);
  assert.match(h, /<a class="kf" href="#sessions"><span><b>binks<\/b><\/span><\/a>/, "no record: the row opens the tab, and an ok row has no pill");
});

test("a card hub_core::cards::Card::drawn capped ends in +N more, opening its tab; one not capped has none", () => {
  const lists = [{ head: "Running", rows: [{ text: "r1", sub: "", tone: "bad", link: null }] }];
  assert.match(drawCard("queue", "Queue", { lists, more: 4 }), /<a class="kmore" href="#queue">\+4 more -&gt;<\/a><\/section>$/);
  assert.doesNotMatch(drawCard("sessions", "Sessions", { lists, more: 0 }), /kmore/);
});

test("a card whose read failed says NO DATA and why, never an all-clear", () => {
  const h = drawCard("alerts", "Alerts", { big: "-", unit: "no data", tone: "neutral", error: "Prometheus: down" });
  assert.match(h, /<div class="kbig ">-<span class="ku">no data<\/span><\/div><div class="kbar" title="no data"><i><\/i><\/div><div class="err">Prometheus: down<\/div>/);
  assert.doesNotMatch(h, /kbig ok/);
});

test("the vitals lead the Agents section, a tile a question, before its cards", async () => {
  const h = await draw(answer(vitals()));
  const a = h.indexOf('id="sec-agents"');
  assert.ok(a < h.indexOf("sec-vitals") && h.indexOf("sec-vitals") < h.indexOf('data-card="sessions"') && h.indexOf('data-card="sessions"') < h.indexOf('id="sec-ops"'), "under Agents, before its cards");
  assert.match(h, /<h3 class="sec warn" id="sec-vitals">Vitals <span class="n">1 of 2 off target<\/span><\/h3><div class="kb-tiles roomy">/);
  assert.match(h, /<div class="kb-tile"[^>]* data-tone="ok"><span class="tl">Cost<\/span><span class="tv">\$12.54<\/span>/);
  assert.match(h, /<div class="kb-tile"[^>]* data-tone="warn"><span class="tl">Outcome<\/span><span class="tv">340h<\/span><span class="ts1">.*oldest request, limit 72h; 12 unverified, limit 0/);
  // NEGATIVE CONTROL: no figure in small text, and no link to the retired Agents root's vitals.
  assert.doesNotMatch(h, /cline vital|data-k="vitals"|#agents\/vitals/);
});

test("an unread vital is a grey tile saying no data, so it never looks like a healthy one", async () => {
  const h = await draw(answer(vitals({ tiles: [vtile("Cost", "no data", "", "per merged item")] })));
  assert.match(h, /<div class="kb-tile" style="--c:var\(--c-other\)"><span class="tl">Cost<\/span><span class="tv">no data<\/span>/);
});

test("vitals all on target keep their tiles under a plain head, and the trend is one click away", async () => {
  const h = await draw(answer(vitals({ head: { role: "sub", text: "2 of 2 on target" }, all_ok: true })));
  assert.match(h, /<h3 class="sec" id="sec-vitals">Vitals <span class="n">2 of 2 on target<\/span><\/h3><div class="kb-tiles roomy">/);
  assert.match(await draw(answer(vitals(), { grafana: "https://g" })), /<div class="cline"><a class="glink" href="https:\/\/g\/d\/kb-agents-overview"/);
});

test("no vitals read is said, never drawn as green", async () => {
  assert.match(await draw(answer(null)), /id="sec-agents">.*<div class="err" id="sec-vitals">vitals: Prometheus answered, but no vitals could be read from it\./);
});

test("a section with no card says no data, never an empty grid", async () => {
  assert.match(await draw(answer(vitals()), [{ site: "ops", title: "Ops", cards: [] }]), /id="sec-ops">.*<div class="empty">no data<\/div>/);
});

test("a failed read says so, keeps the last sections, and an unanswered one says it is reading", async () => {
  await draw(answer(vitals()));
  run('openingStates.kblab.pageErr = "boom"; drawOpening("kblab")');
  assert.match(box.innerHTML, /boom, showing the last read/);
  assert.match(box.innerHTML, /sec-agents/);
  run('openingStates.kblab.page = null; openingStates.kblab.pageErr = null; drawOpening("kblab")');
  assert.match(box.innerHTML, /Reading\.\.\./);
});

test("a card not read marks its section amber, never as healthy as a green one", async () => {
  const secs = [{ site: "ops", title: "Ops", cards: [card("alerts", "Alerts", { tone: undefined, big: "NO DATA", error: "alertmanager: timeout" })] }];
  assert.match(await draw(answer(vitals()), secs), /<h2 class="sec warn" id="sec-ops">/);
});

test("a failed vitals read says so under Agents, and the vitals show with the sections unread", async () => {
  await draw(answer(vitals()));
  run('openingStates.kblab.data = null; openingStates.kblab.err = "prometheus: timeout"; drawOpening("kblab")');
  assert.match(box.innerHTML, /id="sec-agents">.*<div class="err" id="sec-vitals">vitals: prometheus: timeout<\/div>/);
  run('openingStates.kblab.err = null; drawOpening("kblab")');
  assert.match(box.innerHTML, /<div class="empty" id="sec-vitals">Reading the vitals\.\.\.<\/div>/);
  run(`openingStates.kblab.data = ${JSON.stringify(answer(vitals()))}; openingStates.kblab.page = null; openingStates.kblab.pageErr = 'boom'; drawOpening("kblab")`);
  assert.match(box.innerHTML, /id="sec-vitals".*boom/, "the vitals stay up when the sections fail");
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
  assert.match(h, /<div class="warn err">Left out, no URL to open: Status<\/div>/);
  assert.match(await draw(answer(vitals())), /id="sec-directory">Directory <span class="n">0<\/span><\/h2><\/div>.*<div class="empty">no data<\/div>/);
});

test("a hub-core site with no host in the list is named as not read", async () => {
  const h = await draw(answer(vitals()), sections(), { ...directory(), unlisted: [nm("Ops")] });
  assert.match(h, /<h2 class="sec warn" id="sec-directory">/);
  assert.match(h, /<div class="warn err">No host in the site list, [^:]+: Ops<\/div>/);
});

test("a failed Directory read says why and keeps the last list", async () => {
  await draw(answer(vitals()), sections(), directory());
  run('dirT.err = "This agent-web has no site list set, so there is no Directory."; drawOpening("kblab")');
  assert.match(box.innerHTML, /no site list set, so there is no Directory\., showing the last read/);
  assert.match(box.innerHTML, /Jellyfin/);
  run('dirT.data = null; drawOpening("kblab")');
  assert.doesNotMatch(box.innerHTML, /Jellyfin|showing the last read/);
});

for (const site of ["kblab", "agents", "ops"]) test(`${site} Home leads with nine linked figures from the opening answer`, async () => {
  vitalsNow = answer(vitals()); secsNow = sections().filter((s) => site === "kblab" || s.site === site); dirNow = dirAnswer([]); reads.length = 0;
  run(`st.tab = "${site}"; queryStale(() => true)`);
  await run(`TABS.${site}.show()`);
  const h = boxes[site].innerHTML;
  assert.match(h, /Home/);
  assert.equal(h.includes('id="sec-directory"'), site === "kblab");
  assert.equal(h.includes('id="sec-vitals"'), site !== "ops");
  assert.ok(h.indexOf('class="kb-tiles kb-opening"') < h.indexOf('class="kgrid"'));
  if (site === "agents") assert.ok(h.indexOf('id="sec-vitals"') < h.indexOf('class="kgrid"'));
  const strip = h.slice(h.indexOf("kb-opening"), h.indexOf("</div>", h.indexOf("kb-opening")));
  assert.equal((strip.match(/class="kb-tile"/g) || []).length, 9);
  assert.match(h, /data-tone="bad"/);
  assert.match(h, /href="#infra"/);
  assert.deepEqual([...strip.matchAll(/class="tl">([^<]*)/g)].map((m) => m[1]), STRIP.map((t) => t.label.text));
  assert.ok(reads.includes(`/api/opening?site=${site}`));
  assert.equal(reads.some((p) => p.startsWith("/api/directory")), site === "kblab");
  assert.equal(reads.includes("/api/vitals"), site !== "ops");
});


test("a Providers ready event refreshes the cold opening figure", async () => {
  STRIP[1].value.text = "-";
  vitalsNow = answer(vitals()); secsNow = sections().filter((s) => s.site === "ops");
  run('st.tab = "ops"; queryStale(() => true)');
  await run('TABS.ops.show()');
  assert.equal(run('openingStates.ops.page.strip[1].value.text'), "-");
  STRIP[1].value.text = "2";
  reads.length = 0;
  run('queryReady("providers")');
  await settled(); await settled();
  assert.ok(reads.includes("/api/opening?site=ops"), reads.join(" "));
  assert.equal(run('openingStates.ops.page.strip[1].value.text'), "2");
});


test("a failed opening read keeps only that site's previous page", () => {
  run('openingStates.agents.page = null; openingTake("agents", {key: "/api/opening", path: "/api/opening?site=ops", errPath: "/api/opening?site=agents", data: {strip: [], sections: [{site: "ops", cards: []}]}, err: "failed"})');
  assert.equal(run('openingStates.agents.page'), null);
  assert.equal(run('openingStates.agents.pageErr'), "failed");
});
