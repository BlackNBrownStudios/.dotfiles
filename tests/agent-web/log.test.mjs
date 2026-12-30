// Unit tests for the Log tab (.local/src/agent-web/static/log.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. The grid and the project order are
// hub_core::boards::log_view, tested in Rust; this checks how they are drawn.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? (t.dataset = {}) : k === "style" ? {} : k === "querySelectorAll" ? () => [] : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const box = Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
// Changes' box keeps its click listener, so a test can press the switch.
const clicks = {};
const boxes = { "log-day": box, "log-changes": Object.assign(el(), { innerHTML: "", addEventListener: (k, f) => (clicks.changes = f) }) };
const doc = { getElementById: (id) => (boxes[id] ||= el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el() };
// Every URL the page asked for, so a test can say which inner tab read.
const fetched = [];
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  fetch: async (u) => (fetched.push(String(u)), { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (String(u).startsWith("/api/log/changes") ? { page: [] } : []) }),
});
// watch.js loads before log.js in the page; its target helper is all the Sessions table uses.
vm.runInContext('const shortTarget = (t) => String(t).split("/").pop();', ctx);
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "log.js", "page.js", "work.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });

const pr = (repo, project, number, at, o = {}) => ({ repo, project, number, title: `t${number}`, url: `https://x/${number}`, merged_at: at, area: "hub", group: "web", ...o });
// Six projects merged, so two of them share Other; dotfiles has ten rows, so two fold.
const merged = [
  ...Array.from({ length: 10 }, (_, i) => pr(".dotfiles", "dotfiles", 700 + i, `2026-11-05T09:${String(i).padStart(2, "0")}:00Z`)),
  pr("unity-core-playground", "unity-core-playground", 50, "2026-11-05T10:00:00Z"),
  pr("unity-core-playground", "unity-core-playground", 51, "2026-11-05T10:05:00Z"),
  pr("freqtrade_trading_attempt", "trader", 9, "2026-11-05T10:10:00Z"),
  pr(".dotfiles-private", "dotfiles-private", 3, "2026-11-05T11:00:00Z"),
  pr("unity-core", "unity-core", 4, "2026-11-05T11:00:00Z"),
  pr("home-config", "home-config", 5, "2026-11-05T11:30:00Z"),
];
const hourOf = (iso) => new Date(iso).getHours();
function grid(prs) {
  const hours = [...new Set(prs.map((m) => hourOf(m.merged_at)))].sort((a, b) => a - b);
  const by = {};
  for (const m of prs) (by[m.project] ||= hours.map(() => 0))[hours.indexOf(hourOf(m.merged_at))]++;
  const rows = Object.entries(by).map(([project, counts]) => ({ project, counts, total: counts.reduce((a, b) => a + b, 0) }))
    .sort((a, b) => b.total - a.total || a.project.localeCompare(b.project));
  return { hours, rows, total: hours.map((_, i) => rows.reduce((a, r) => a + r.counts[i], 0)) };
}
const rec = (o = {}) => {
  const g = grid(merged);
  return { date: "2026-11-05", live: true, merged, open: [{ ...pr("bnb-platform", "bnb-platform", 77, null), created_at: "2026-11-05T08:00:00Z", ci: "SUCCESS" }],
    counts: { merged: merged.length, repos: new Set(merged.map((m) => m.repo)).size, open: 1, nightly: 0, asks: 0 },
    usage: [], waiting: {}, hours: g, projects: [...g.rows.map((r) => r.project), "bnb-platform"], ...o };
};
// The sessions table the server serves apart from the record (hub_core::log_bench): the rows and the summary a read leaves in logBench.
const BENCH_KEYS = ["name", "phase", "prs", "working", "waiting", "stalled", "reds", "ctx", "session", "cost"];
const benchData = (rows) => ({
  rows,
  table: {
    q: "", state: "", sort: "", dir: "", total: rows.length, shown: rows.length, states: [{ name: "all", n: rows.length }, { name: "stalled", n: 0 }], facets: [],
    columns: BENCH_KEYS.map((key) => ({ key, sort: "", next_sort: key, next_dir: "desc", role: key === "name" ? "lead" : ["phase", "prs", "working"].includes(key) ? "glance" : "" })),
  },
});
function draw(r, sessions = []) {
  ctx.input = { r, b: benchData(sessions) };
  return vm.runInContext(`lst.rec = input.r; lst.hist = []; lst.open = {}; logBench.data = input.b; logBench.q = logBench.path().split("?")[1] || ""; renderLog(); $("log-day").innerHTML`, ctx);
}
const between = (html, a, b) => html.slice(html.indexOf(a), b ? html.indexOf(b) : undefined);

test("the hour chart stacks each hour by project, top four by colour, the rest as Other", () => {
  const html = draw(rec());
  const legend = between(html, "Merged by hour");
  assert.deepEqual([...legend.split("</h3>")[0].matchAll(/<\/i>([^<]*)<\/span>/g)].map((m) => m[1]), ["dotfiles", "unity-core-playground", "dotfiles-private", "home-config", "Other"]);
  assert.doesNotMatch(html, /Spend by project|Spend per day/, "spend is on Costs");
  assert.doesNotMatch(html, /on Costs|<a class="kb-tile" href="#costs/, "and no tile only points there");
  const h = hourOf("2026-11-05T11:00:00Z");
  const tip = legend.match(new RegExp(`data-key="h${h}" data-tip="([^"]*)"`))[1];
  assert.equal(tip, `${String(h).padStart(2, "0")}:00 3 merged\ndotfiles-private 1\nhome-config 1\nunity-core 1`);
});

test("the lists of merged and open PRs are the Work table's now", () => {
  const html = draw(rec());
  assert.doesNotMatch(html, /<h2 class="sec">(Merged|Open PRs)/);
  assert.doesNotMatch(html, /data-proj|t709/);
});

test("a day with nothing merged has no hour legend", () => {
  const html = draw(rec({ merged: [], hours: { hours: [], rows: [], total: [] }, projects: ["bnb-platform"] }));
  assert.doesNotMatch(between(html, "Merged by hour").split("</h3>")[0], /class="legend"/);
});

test("the day shown is Work's wday when that is a date, and the live day for a window", () => {
  const day = (q) => { ctx.q = q; return vm.runInContext("st.views.log = q; urlDay()", ctx); };
  assert.equal(day("wday=2026-11-03&ws=done"), "2026-11-03");
  for (const q of ["", "wday=today", "wday=30d", "wday=all"]) assert.equal(day(q), null);
});

test("what waits on you is one tile, the server's total, linking to Home, not a second list of it", () => {
  vm.runInContext(`st.waiting = { count: 2, href: "#home" }`, ctx);
  const html = draw(rec({ waiting: { asks: [{ project: "p", question: "Ship it?" }], needs: [{ who: "w", reason: "r", idle_min: 3 }] }, waiting_total: 2 }));
  assert.match(html, /<a class="kb-tile" href="#home"[^>]*>.*waiting.*<span class="tv">2<\/span>/s);
  assert.doesNotMatch(html, /Ship it|badge-line|waiting on you/, "no list and no second line of the same count");
  vm.runInContext(`st.waiting = null`, ctx);
  assert.doesNotMatch(draw(rec({ waiting_total: 2 })), /<a class="kb-tile" href="#home"/, "a count that was not read links nowhere");
  vm.runInContext(`st.waiting = undefined`, ctx);
});

test("a session row leads with what its plan is called, and a phone sees phase, PRs and hours working, never its cost", () => {
  const bench = { sessions: [
    { target: "lab/unity-core-playground-agent-21:1", plan: "ucp-145", name: { role: "name", text: "ucp-145: first premium sets" }, phase: "5/6", prs_merged: 2, cost_usd: 3 },
    { target: "hub/dotfiles:4", phase: "1/1" },
  ] };
  const html = between(draw(rec({ bench }), bench.sessions), "Sessions");
  assert.match(draw(rec({ bench }), bench.sessions), /<h2 class="sec">Sessions with a time record <span class="n">2<\/span><\/h2>/);
  assert.match(draw(rec({ bench }), bench.sessions), /with token use that day/, "the SESSIONS tile says it counts the day's usage rows, the table below only the timed ones");
  const heads = [...html.matchAll(/<th([^>]*)>/g)].map((m) => [(m[1].match(/data-label="([^"]*)"/) || [])[1], (m[1].match(/data-role="(\w+)"/) || [])[1] || "rest"]);
  assert.deepEqual(heads.filter(([, r]) => r !== "rest").map(([l, r]) => `${l}:${r}`), ["what:lead", "phase:glance", "PRs:glance", "working:glance"]);
  assert.doesNotMatch(html, /data-label="cost"|\$3/, "a session's cost is its row on Costs Spend, only a sort here");
  const rows = [...html.matchAll(/<tr><td[^>]*>([^<]*)<\/td>/g)].map((m) => m[1]);
  assert.deepEqual(rows, ["ucp-145: first premium sets", "dotfiles:4"], "a session with no plan says its target");
  assert.match(html, /<td class="muted" title="lab\/unity-core-playground-agent-21:1">unity-\.\.\.-playground-agent-21:1<\/td>/);
});

test("Log reads only the inner tab it shows, and an event for a hidden one waits until it opens", async () => {
  const settle = async () => { for (let i = 0; i < 4; i++) await new Promise((r) => setImmediate(r)); };
  const reads = () => fetched.filter((u) => u.startsWith("/api/t-")).map((u) => u.slice(7)).join(" ");
  fetched.length = 0;
  vm.runInContext(`
    showUrl = () => {};
    for (const sec of ["work", "actions", "changes"]) {
      const q = queryTab("log-t-" + sec, { reads: () => ["/api/t-" + sec], draw() {}, kinds: ["x"], shown: () => logShows(sec) });
      LOG_PARTS.push({ sec, show: q.show, onEvent: q.onEvent });
    }
    st.tab = "log"; st.arg = "";
    TABS.log.show();`, ctx);
  await settle();
  assert.equal(reads(), "work", "opening Log reads Work alone");
  vm.runInContext(`TABS.log.onEvent({ kind: "x" })`, ctx);
  await settle();
  assert.equal(reads(), "work work", "an event re-reads the inner tab shown, not the hidden ones");
  vm.runInContext(`innerGo("log", "changes")`, ctx);
  await settle();
  assert.equal(reads(), "work work changes", "opening Changes reads the changes");
  vm.runInContext(`innerGo("log", "work")`, ctx);
  await settle();
  assert.equal(reads(), "work work changes", "Work was read and nothing changed since");
  vm.runInContext(`TABS.log.onEvent({ kind: "x" })`, ctx);
  await settle();
  vm.runInContext(`innerGo("log", "changes")`, ctx);
  await settle();
  assert.equal(reads(), "work work changes work changes", "the event while Changes was hidden is read when it opens");
  assert.match(vm.runInContext(`$("log-strip").innerHTML`, ctx), /data-itab="work".*data-itab="day".*data-itab="actions".*data-itab="changes"/);
});

test("an old #log link with Actions' view opens Actions; Work's keys and an inner tab's name keep theirs", () => {
  const arg = (h) => vm.runInContext(`route(${JSON.stringify(h)}).arg`, ctx);
  assert.equal(arg("#log?q=actor:shepherd&hours=72"), "actions", "a saved Actions link");
  assert.equal(arg("#log?hours=12"), "actions", "a window alone is Actions'");
  assert.equal(arg("#log?wq=state:failed&wday=2026-11-04"), "", "Work's own keys open Work");
  assert.equal(arg("#log"), "", "a bare link opens the first inner tab");
  assert.equal(arg("#log/work?q=x"), "work", "a named inner tab wins");
});

test("a day step on Day reads the day, not Work, and Work paints only on its own inner tab", async () => {
  vm.runInContext(`showUrl = () => {}; st.tab = "log"; st.arg = "day"; st.views.log = ""; $("log-work").innerHTML = "kept"`, ctx);
  fetched.length = 0;
  vm.runInContext(`goDay("2026-11-04")`, ctx);
  await new Promise((r) => setImmediate(r));
  assert.match(vm.runInContext("st.views.log", ctx), /wday=2026-11-04/, "the step is Work's wday, so Work opens on that day");
  assert.equal(vm.runInContext("lst.day", ctx), "2026-11-04");
  assert.ok(fetched.some((u) => u.startsWith("/api/log?date=2026-11-04")), fetched.join(" "));
  assert.ok(!fetched.some((u) => u.startsWith("/api/tasks/work")), `Work was not read: ${fetched.join(" ")}`);
  vm.runInContext("wrk.render()", ctx);
  assert.equal(vm.runInContext(`$("log-work").innerHTML`, ctx), "kept", "a hidden Work table does not repaint");
});

test("Day draws its sessions table before the charts, merges by hour, then history", () => {
  const html = draw(rec({ bench: { headline: "h" } }), [{ target: "dotfiles-agent-1:1", plan: "p", phase: "1/1", working_h: 1, waiting_h: 0, prs_merged: 1, ci_reds: 0, cost_usd: 1 }]);
  const at = (s) => { const i = html.indexOf(s); assert.ok(i >= 0, `no ${s}`); return i; };
  assert.ok(at(">Sessions with a time record <span") < at("Merged by hour"), "the table leads the chart under it");
  assert.ok(at("Merged by hour") < at('id="sec-history"'), "history, the day picker, follows");
});

test("the day's history is drawn inside Day's group, whichever inner tab is open", () => {
  vm.runInContext(`st.tab = "log"; st.arg = "work"`, ctx);
  assert.match(draw(rec()), /<div data-in="day" hidden><div id="sec-history">/, "drawn while Work shows, it is hidden with Day");
  vm.runInContext(`st.arg = "day"`, ctx);
  assert.match(draw(rec()), /<div data-in="day"><div id="sec-history">/);
});

test("History charts CI hours per day from each day's ci, gate under the rest of the pool", () => {
  ctx.input = { r: rec(), hist: [
    { date: "2026-11-10", live: false, merged: 0, areas: {}, repos: 0, sessions: null, ci: null },
    { date: "2026-11-11", live: false, merged: 0, areas: {}, repos: 0, sessions: null, ci: { pool_h: 186.6, gate_h: 161.02, runs: 204, gate_p50_min: 22 } },
  ] };
  const html = vm.runInContext(`lst.rec = input.r; lst.hist = input.hist; renderLog(); $("log-day").innerHTML`, ctx);
  const ci = between(html, "CI hours per day");
  assert.match(ci, /data-key="2026-11-11" data-tip="Wed 2026-11-11: 186.6 h on the pool, 161.0 h gating, 204 pool runs, gate p50 22 min"/);
  assert.match(ci, /data-key="2026-11-10" data-tip="Tue 2026-11-10: not measured"/);
  assert.match(ci, /<\/i>Gate<\/span>.*<\/i>Rest of the pool<\/span>/);
  ctx.input.hist = ctx.input.hist.slice(0, 1);
  assert.doesNotMatch(vm.runInContext(`lst.hist = input.hist; renderLog(); $("log-day").innerHTML`, ctx), /CI hours per day/, "no measured day, no chart");
});

test("the tiles draw the server's counts, never the lengths of the arrays beside them", () => {
  const html = draw(rec({ merged: [], open: [], waiting: {}, counts: { merged: 7, repos: 3, open: 2, nightly: 4, asks: 5 } }));
  assert.match(html, /merged<\/span><span class="tv">7<\/span><span class="ts1">3 repo\(s\)/);
  assert.match(html, /open<\/span><span class="tv">2<\/span>/);
  assert.match(html, /4 nightly, 5 asks<\/span>/);
  assert.doesNotMatch(html, /on Home/, "the tile is its own link, with no words sending the reader there");
});

// The TUI's Today and History are Log's day view (layout::RETIRED), so a bare `#today` opens Day
// as `#history` does, not Work, the first inner tab.
test("a bare #today or #history opens Log's Day, and #actions opens Actions", () => {
  for (const [hash, arg] of [["#today", "day"], ["#history", "day"], ["#actions", "actions"]]) {
    const r = ctx.route(hash);
    assert.equal(r.tab, "log", hash);
    assert.equal(r.arg, arg, hash);
  }
});

test("the sessions table is the shared table under the view keys b: a search bar, its own block, and no table at all on a day with none", () => {
  const one = [{ target: "hub/dotfiles:4", phase: "1/1", prs_merged: 1, working_h: 0.5 }];
  const html = draw(rec({ bench: { headline: "h" } }), one);
  assert.match(html, /<div data-tbl="b">.*id="lb-q"/s, "the bar and its rows sit in the b block");
  assert.match(html, /<td class="n">0\.5h<\/td>/);
  assert.doesNotMatch(draw(rec({ bench: { headline: "h" } }), []), /Sessions with a time record|data-tbl="b"/, "a day with no sessions draws no empty table");
});

test("a view over no matching session says so and offers the whole day back", () => {
  ctx.input = { b: { rows: [], table: { ...benchData([{}]).table, total: 3, shown: 0, q: "zzz" } } };
  const html = vm.runInContext(`lst.rec = ${JSON.stringify(rec({ bench: { headline: "h" } }))}; logBench.data = input.b; logBench.q = logBench.path().split("?")[1] || ""; renderLog(); $("log-day").innerHTML`, ctx);
  assert.match(html, /<div class="empty">No row on all matches &quot;zzz&quot;\. <button[^>]*data-tall="all">Show all<\/button>/);
});

test("the day's sessions are read for the day shown, beside its record", () => {
  fetched.length = 0;
  vm.runInContext(`lst.day = "2026-11-04"; lst.reading = false; logBench.refresh()`, ctx);
  return Promise.resolve().then(() => new Promise((r) => setImmediate(r))).then(() => {
    assert.ok(fetched.some((u) => u.startsWith("/api/log/bench?") && u.includes("date=2026-11-04")), fetched.join(" "));
    vm.runInContext(`lst.day = null`, ctx);
  });
});

test("Changes' switch reads the sync and tree lines too, and back", async () => {
  const settle = async () => { for (let i = 0; i < 4; i++) await new Promise((r) => setImmediate(r)); };
  const press = (vv) => clicks.changes({ target: { closest: (q) => (q === "[data-vk]" ? { dataset: { vk: "noisy", vv } } : null) } });
  vm.runInContext(`showUrl = () => {}; st.tab = "log"; innerGo("log", "changes")`, ctx);
  await settle();
  fetched.length = 0;
  press("1");
  await settle();
  assert.deepEqual(fetched.filter((u) => u.startsWith("/api/log/changes")), ["/api/log/changes?noisy=1"]);
  press("");
  await settle();
  assert.deepEqual(fetched.filter((u) => u.startsWith("/api/log/changes")), ["/api/log/changes?noisy=1", "/api/log/changes"]);
});
