// Unit tests for the Log tab (.local/src/agent-web/static/log.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. Day's figures, charts and tips are hub_core::day's,
// tested in Rust; this checks how page.js draws the served page and how the day steps.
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
const boxes = { log: Object.assign(el(), { addEventListener: (k, f) => (clicks.log = f) }), "log-day": box, "log-changes": Object.assign(el(), { innerHTML: "", addEventListener: (k, f) => (clicks.changes = f) }) };
const doc = { getElementById: (id) => (boxes[id] ||= el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el() };
// Every URL the page asked for, so a test can say which inner tab read.
const fetched = [];
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  fetch: async (u) => (fetched.push(String(u)), { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (String(u).startsWith("/api/log/changes") ? { page: [] } : /^\/api\/log(\?|$)/.test(String(u)) ? answer() : []) }),
});
// watch.js loads before log.js in the page; its target helper is all the Sessions table uses.
vm.runInContext('const shortTarget = (t) => String(t).split("/").pop();', ctx);
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "log.js", "page.js", "work.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });

// /api/log's answer: the page hub_core::day describes, as serde writes it.
const shown = (text) => ({ role: "plain", text });
const sec = (id, name, parts, count = null) => ({ id, head: name && { name: shown(name), count, tone: "plain", says: id === "day" ? shown("Thu 2026-11-05  live, gathered 12:00") : null, fold: null }, parts });
const chart = (id, go, name, unit, bars) => ({ kind: "chart", id, go, seek: null, name: shown(name), height: 110, sel: go ? "2026-11-05" : null, every: 3, unit, bars, legend: [{ name: shown("dotfiles"), hue: "c1" }] });
const bar = (key, v) => ({ key, bar_label: key.slice(-2), tip: shown(`${key}: ${v}`), none: v == null, segs: v == null ? [] : [{ v, hue: "c1" }] });
function dayPage(sessions = true) {
  return [
    sec("day", "Day", [{ kind: "tiles", tiles: [{ label: shown("merged"), value: shown("7"), hue: "c1", sub: [{ text: shown("3 repo(s)"), tone: "dim" }] }] }]),
    ...(sessions ? [sec("sessions", "Sessions with a time record", [{ kind: "table", pre: "b", id: "lb", hint: null, head: null, view: null, cols: [], rows: [], empty: null, more: null }], "1")] : []),
    sec("hours", null, [chart("log-hours", "", "Merged by hour", "count", [bar("h9", 10)])]),
    sec("history", "History", [chart("log-ci", "wday", "CI hours per day", "hours", [bar("2026-11-04", null), bar("2026-11-05", 161.02)])]),
  ];
}
function answer(sessions = true) {
  return { date: "2026-11-05", prev: "2026-11-04", next: null, latest: "2026-11-05", page: dayPage(sessions) };
}
// The sessions section the server serves apart from the record (hub_core::log_bench), as a read
// leaves it in logBench: each row its cells by column.
const BENCH_COLS = { name: "what", phase: "phase", prs: "PRs", working: "working", session: "session" };
const benchData = (rows, o = {}) => {
  const view = {
    q: "", state: "", sort: "", dir: "", total: rows.length, shown: rows.length, states: [{ name: "all", n: rows.length }, { name: "stalled", n: 0 }], facets: [],
    columns: [...Object.keys(BENCH_COLS), "cost"].map((key) => ({ key, sort: "", next_sort: key, next_dir: "desc", role: key === "name" ? "lead" : ["phase", "prs", "working"].includes(key) ? "glance" : "" })), ...o,
  };
  const cols = Object.entries(BENCH_COLS).map(([key, name]) => ({ key, name, ...(key === "name" ? { flex: 16 } : key === "session" ? {} : { num: true }) }));
  const cells = (r) => cols.map((c) => r[c.key] || { v: "-" });
  return { table: view, page: [sec("sessions", "Sessions with a time record", [{ kind: "table", pre: "b", id: "lb", hint: "search, or state:stalled", view, cols, rows: rows.map((r) => ({ cells: cells(r) })), empty: shown("No sessions.") }])] };
};
function draw(sessions = [], a = answer(sessions.length > 0)) {
  ctx.input = { a, b: benchData(sessions) };
  return vm.runInContext(`lst.data = input.a; lst.open = {}; logBench.data = input.b; logBench.q = logBench.path().split("?")[1] || ""; renderLog(); $("log-day").innerHTML`, ctx);
}
const between = (html, a, b) => html.slice(html.indexOf(a), b ? html.indexOf(b) : undefined);

test("the day shown is Work's wday when that is a date, and the live day for a window", () => {
  const day = (q) => { ctx.q = q; return vm.runInContext("st.views.log = q; urlDay()", ctx); };
  assert.equal(day("wday=2026-11-03&ws=done"), "2026-11-03");
  for (const q of ["", "wday=today", "wday=30d", "wday=all"]) assert.equal(day(q), null);
});

test("a session row leads with what its plan is called, and a phone sees phase, PRs and hours working, never its cost", () => {
  const ss = [
    { name: { v: "ucp-145: first premium sets", tip: shown("ucp-145") }, phase: { v: "5/6" }, prs: { v: "2" }, session: { v: "unity-core-playground-agent-21", tone: "dim", tip: shown("lab/unity-core-playground-agent-21:1") } },
    { name: { v: "dotfiles:4" }, phase: { v: "1/1" } },
  ];
  const html = between(draw(ss), "Sessions");
  assert.match(draw(ss), /<h2 class="sec" id="sec-sessions">Sessions with a time record <span class="n">1<\/span><\/h2>/, "the section's head, once");
  assert.equal(html.split("Sessions with a time record").length, 2, "the shared table draws no second head");
  const heads = [...html.matchAll(/<th([^>]*)>/g)].map((m) => [(m[1].match(/data-label="([^"]*)"/) || [])[1], (m[1].match(/data-role="(\w+)"/) || [])[1] || "rest"]);
  assert.deepEqual(heads.filter(([, r]) => r !== "rest").map(([l, r]) => `${l}:${r}`), ["what:lead", "phase:glance", "PRs:glance", "working:glance"]);
  assert.doesNotMatch(html, /data-label="cost"/, "a session's cost is its row on Costs Spend, only a sort here");
  const rows = [...html.matchAll(/<tr><td[^>]*>([^<]*)<\/td>/g)].map((m) => m[1]);
  assert.deepEqual(rows, ["ucp-145: first premium sets", "dotfiles:4"]);
  assert.match(html, /title="lab\/unity-core-playground-agent-21:1">unity-core-playground-agent-21<\/td>/);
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

test("Day draws the served page in order: its head's says line, the stepper, tiles, sessions, merges by hour, then history", () => {
  const html = draw([{ target: "dotfiles-agent-1:1", plan: "p", phase: "1/1", working_h: 1, waiting_h: 0, prs_merged: 1, ci_reds: 0, cost_usd: 1 }]);
  const at = (s) => { const i = html.indexOf(s); assert.ok(i >= 0, `no ${s}`); return i; };
  assert.ok(at("live, gathered 12:00") < at("Previous day") && at("Previous day") < at('<span class="tv">7</span>'), "says, stepper, then tiles");
  assert.ok(at('<span class="tv">7</span>') < at(">Sessions with a time record <span"), "the figures lead the table");
  assert.ok(at(">Sessions with a time record <span") < at("Merged by hour"), "the table leads the chart under it");
  assert.ok(at("Merged by hour") < at('id="sec-history"'), "history, the day picker, follows");
  assert.match(between(html, "CI hours per day"), /<span>161 h<\/span>/, "an hours chart's axis reads hours, not dollars");
  assert.match(between(html, "Merged by hour", "sec-history"), /<span>10<\/span>/, "a count chart's axis is the plain count");
  assert.match(html, /data-step="1" disabled/, "no day after the latest");
});

test("a day steps to the answer's prev and next, a history bar opens its day, and the latest is today", () => {
  ctx.input = { a: answer() };
  vm.runInContext(`showUrl = () => {}; st.tab = "log"; st.arg = "day"; st.views.log = ""`, ctx);
  vm.runInContext(`lst.data = input.a; stepDay(-1)`, ctx);
  assert.match(vm.runInContext("st.views.log", ctx), /wday=2026-11-04/);
  vm.runInContext(`lst.data = input.a; st.views.log = ""; stepDay(1)`, ctx);
  assert.doesNotMatch(vm.runInContext("st.views.log", ctx), /wday=20/, "no next day, no step");
  const click = (key) => clicks.log({ target: { closest: (q) => (q === "[data-vchart] [data-key]" ? { dataset: { key }, closest: () => ({ dataset: { vchart: "wday" } }) } : null) } });
  vm.runInContext(`lst.data = input.a`, ctx);
  click("2026-11-03");
  assert.match(vm.runInContext("st.views.log", ctx), /wday=2026-11-03/);
  vm.runInContext(`lst.data = input.a`, ctx);
  click("2026-11-05");
  assert.doesNotMatch(vm.runInContext("st.views.log", ctx), /wday=20/, "the latest day's bar is today");
  vm.runInContext(`lst.day = null`, ctx);
});

test("the day's history is drawn inside Day's group, whichever inner tab is open", () => {
  vm.runInContext(`st.tab = "log"; st.arg = "work"`, ctx);
  assert.match(draw(), /<div data-in="day" hidden><h2 class="sec" id="sec-history">/, "drawn while Work shows, it is hidden with Day");
  vm.runInContext(`st.arg = "day"`, ctx);
  assert.match(draw(), /<div data-in="day"><h2 class="sec" id="sec-history">/);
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
  const one = [{ name: { v: "dotfiles:4" }, working: { v: "0.5h" } }];
  const html = draw(one);
  assert.match(html, /<div data-tbl="b">.*id="lb-q"/s, "the bar and its rows sit in the b block");
  assert.match(html, /<td class="n">0\.5h<\/td>/);
  assert.doesNotMatch(draw([]), /Sessions with a time record|data-tbl="b"/, "a day with no sessions draws no empty table");
});

test("a view over no matching session says so and offers the whole day back", () => {
  ctx.input = { a: answer(), b: benchData([], { total: 3, shown: 0, q: "zzz" }) };
  const html = vm.runInContext(`lst.data = input.a; logBench.data = input.b; logBench.q = logBench.path().split("?")[1] || ""; renderLog(); $("log-day").innerHTML`, ctx);
  assert.match(html, /<div class="panel muted">No row on all matches &quot;zzz&quot;\. <button[^>]*data-tall="all">Show all<\/button>/);
});

test("an answer kept from before the section draws no table until the next read lands", () => {
  const { table } = benchData([{}]);
  ctx.input = { a: answer(), b: { rows: [{}], table } };
  assert.doesNotMatch(vm.runInContext(`lst.data = input.a; logBench.data = input.b; renderLog(); $("log-day").innerHTML`, ctx), /data-tbl="b"/);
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
