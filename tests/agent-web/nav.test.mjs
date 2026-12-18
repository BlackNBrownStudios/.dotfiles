// The sidebar's outline (static/nav.js), run from tests/unit/agent_web_queue.bats: the real
// scripts in one vm context, over a stub page.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
// A fold's title is the h2 in its summary; any other lookup finds the summary's own words, which
// must never be read as its title.
const anchor = (id, title, tagName = "H2") => ({ id, tagName, open: false, scrolled: 0, matches: (q) => q === tagName.toLowerCase(), querySelector: (q) => (tagName === "H2" ? null : q === ":scope > summary > h2" ? { firstChild: { textContent: title + " " } } : { firstChild: { textContent: title + " (3)" } }), firstChild: { textContent: title + " " }, scrollIntoView() { this.scrolled++; } });
// An anchor inside a hidden group: another inner tab's, or a record page's hidden pane.
const hiddenIn = (a, group) => Object.assign(a, { closest: (q) => (q === `[${group}][hidden]` ? {} : null) });
const boards = {};
const site = Object.assign(el(), { placed: 0, after() { this.placed++; } });
const buttons = {};
const made = [];
let observed;
const heard = {};
const doc = {
  getElementById: (id) => (id.startsWith("tab-") ? (buttons[id] ??= Object.assign(el(), { hidden: false, placed: 0, after() { this.placed++; } })) : id in boards ? boards[id] : el()),
  addEventListener(ev, f) { (heard[ev] ??= []).push(f); }, querySelectorAll: () => [],
  querySelector: (q) => (q === "#tabs > .kb-site[aria-current]" ? site : el()),
  createElement: () => { const e = Object.assign(el(), { innerHTML: "" }); made.push(e); return e; },
  body: el(), title: "Agents",
};
const ctx = vm.createContext({
  console, document: doc, window: { addEventListener() {} }, URLSearchParams, history: { replaceState() {} },
  location: { hash: "", pathname: "/", search: "" },
  fetch: async () => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => [] }),
  EventSource: function () { return el(); }, setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0,
  MutationObserver: function (f) { observed = f; this.observe = () => {}; },
  requestAnimationFrame: (f) => f(),
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "app.js", "nav.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });

const outline = made.find((e) => e.className === "outl");
const show = (tab, anchors, arg = "") => {
  boards[tab] = { querySelectorAll: (q) => (q.startsWith("[id^=") ? anchors : []) };
  vm.runInContext(`st.tab = ${JSON.stringify(tab)}; st.arg = ${JSON.stringify(arg)}`, ctx);
  observed();
};
// The outline's entries in order, as [kind, id, title, marked].
const entries = () => [...outline.innerHTML.matchAll(/<button([^>]*) data-(inner|sec)="([^"]*)"([^>]*)>([^<]*)</g)]
  .map((m) => [m[2], m[3], m[5], /aria-current/.test(m[4])]);

test("the open tab's anchors are listed under its button, by their own headings", () => {
  show("infra", [anchor("sec-red", "Red now"), anchor("sec-ci", "CI")]);
  assert.match(outline.innerHTML, /data-sec="red">Red now</);
  assert.match(outline.innerHTML, /data-sec="ci">CI</);
  assert.equal(buttons["tab-infra"].placed, 1);
});

test("a site of one tab hides its button, and the outline goes under the switcher's link for the open site", () => {
  buttons["tab-kblab"] = Object.assign(el(), { hidden: true, placed: 0, after() { this.placed++; } });
  show("kblab", [anchor("sec-now", "Now")]);
  assert.equal(site.placed, 1);
  assert.equal(buttons["tab-kblab"].placed, 0);
});

test("a fold is listed by its heading's title, without the count beside it", () => {
  show("log", [anchor("sec-work", "Work"), anchor("sec-history", "History", "DETAILS")]);
  assert.match(outline.innerHTML, /data-sec="history">History</);
});

test("a fold whose summary is a line, not a heading (the Overview's vitals tally), is not a section", () => {
  const vitals = Object.assign(anchor("sec-vitals", "vitals: 3 of 4 off target", "DETAILS"), { querySelector: (q) => (q === ":scope > summary > h2" ? null : { firstChild: { textContent: "vitals: 3 of 4 off target" } }) });
  show("kblab", [anchor("sec-work", "Work"), anchor("sec-agents", "Agents"), vitals, anchor("sec-ops", "Ops")]);
  assert.deepEqual(entries().map((e) => e[2]), ["Work", "Agents", "Ops"]);
});

test("a tab with inner tabs lists them by title in strip order, the open one marked with its own sections under it", () => {
  // Infra on Tests: Machines' and Runners' anchors are in hidden groups and drawn in another order.
  const other = (id, title) => hiddenIn(anchor(id, title), "data-in");
  show("infra", [other("sec-ci", "Runners"), other("sec-pools", "Job kinds"), anchor("sec-tests", "Tests"), anchor("sec-quarantine", "Quarantine"), other("sec-machines", "Machines")], "tests");
  const inner = JSON.parse(vm.runInContext("JSON.stringify(INNER_TABS.infra.tabs.map((t) => t[1]))", ctx));
  const at = inner.indexOf("Tests");
  assert.deepEqual(entries().map((e) => e[2]), [...inner.slice(0, at + 1), "Tests", "Quarantine", ...inner.slice(at + 1)]);
  assert.deepEqual(entries().filter((e) => e[3]).map((e) => e[1]), ["tests"]);
  assert.doesNotMatch(outline.innerHTML, /Job kinds|data-sec="machines"/);
});

test("Reports on Archive lists Today and Archive, never Today's sections", () => {
  const today = (id, title) => hiddenIn(anchor(id, title), "data-in");
  show("reports", [today("sec-needs", "Needs you"), today("sec-stream", "Unread"), anchor("sec-archive", "Archive")], "archive");
  assert.deepEqual(entries(), [["inner", "today", "Today", false], ["inner", "archive", "Archive", true]]);
});

test("an inner tab with no anchor of its own is still listed (Releases' Flow)", () => {
  show("releases", [anchor("sec-releases", "Apps")]);
  const want = JSON.parse(vm.runInContext("JSON.stringify(INNER_TABS.releases.tabs.map((t) => t[1]))", ctx));
  assert.ok(want.includes("Flow"));
  assert.deepEqual(entries().map((e) => e[2]), want);
});

test("a click on an inner tab opens it, from the top of the board", () => {
  show("reports", [anchor("sec-needs", "Needs you"), anchor("sec-archive", "Archive")]);
  boards.reports.scrollTop = 500;
  outline.onclick({ target: { closest: (q) => (q === "[data-inner]" ? { dataset: { inner: "archive" } } : null) } });
  assert.equal(vm.runInContext("st.arg", ctx), "archive");
  assert.equal(boards.reports.scrollTop, 0);
  assert.deepEqual(entries().filter((e) => e[3]).map((e) => e[1]), ["archive"], "the mark moves with the click, no repaint needed");
});

test("a record's anchor (an Archive day) is not listed, only the sections around it", () => {
  const day = Object.assign(anchor("sec-day-2026-11-20", "2026-11-20", "DETAILS"), { dataset: { rec: "" } });
  show("reports", [anchor("sec-needs", "Needs you"), anchor("sec-archive", "Archive"), day]);
  assert.match(outline.innerHTML, /data-sec="archive">Archive</);
  assert.doesNotMatch(outline.innerHTML, /2026-11-20/);
});

test("a wrapper div is not listed, even with a heading inside it", () => {
  const wrap = Object.assign(anchor("sec-history", "Merges by hour", "DIV"), { querySelector: () => ({ firstChild: { textContent: "Merges by hour" } }) });
  show("log", [anchor("sec-actions", "Actions", "DETAILS"), anchor("sec-changes", "Changes", "DETAILS"), wrap]);
  assert.doesNotMatch(outline.innerHTML, /Merges/);
});

test("a section repainted away before the click leaves nothing pending", () => {
  show("infra", [anchor("sec-red", "Red now"), anchor("sec-ci", "CI")]);
  boards.infra = { querySelectorAll: () => [] };
  outline.onclick({ target: { closest: (q) => (q === "[data-sec]" ? { dataset: { sec: "ci" } } : null) } });
  assert.equal(vm.runInContext("st.section", ctx), null);
});

test("a section in a hidden pane of a record's page is left to its strip tab", () => {
  const hid = hiddenIn(anchor("sec-p-legal-needs", "Needs you"), "data-pin");
  show("projects", [anchor("sec-p-needs", "Needs you"), anchor("sec-p-flight", "In flight"), hid]);
  assert.match(outline.innerHTML, /data-sec="p-flight">In flight</);
  assert.doesNotMatch(outline.innerHTML, /p-legal-needs/);
});

test("one anchor is no outline", () => {
  show("home", [anchor("sec-needs", "Needs you")]);
  assert.equal(outline.innerHTML, "");
});

test("a repaint with the same sections writes nothing", () => {
  show("costs", [anchor("sec-burn", "Burn"), anchor("sec-table", "Costs")]);
  const placed = buttons["tab-costs"].placed;
  show("costs", [anchor("sec-burn", "Burn"), anchor("sec-table", "Costs")]);
  assert.equal(buttons["tab-costs"].placed, placed);
});

test("a click opens that section on the showing board, not a same-named one on a hidden board", () => {
  const hidden = anchor("sec-table", "Queue", "DETAILS");
  boards.flow = { querySelectorAll: () => [hidden] };
  const here = anchor("sec-table", "Costs", "DETAILS");
  show("costs", [anchor("sec-burn", "Burn"), here]);
  outline.onclick({ target: { closest: (q) => (q === "[data-sec]" ? { dataset: { sec: "table" } } : null) } });
  assert.equal(here.open, true);
  assert.equal(here.scrolled, 1);
  assert.equal(hidden.open, false);
});

test("a section painted later above the sought one does not leave it off screen, until the reader scrolls", () => {
  const tests = anchor("sec-tests", "Tests");
  const board = { scrollTop: 0, querySelectorAll: (q) => (q.startsWith("[id^=") ? [tests] : []) };
  // Where scrollIntoView leaves the board: the anchor's offset, which a paint above it raises.
  let offset = 400;
  tests.scrollIntoView = function () { this.scrolled++; board.scrollTop = offset; };
  tests.getBoundingClientRect = () => ({ top: offset - board.scrollTop });
  boards.log = board;
  vm.runInContext('st.tab = "log"; st.section = "tests"; seekSection()', ctx);
  assert.equal(tests.scrolled, 1);
  vm.runInContext("seekSection()", ctx); // a repaint that moved nothing
  assert.equal(tests.scrolled, 1, "an anchor already on top is not scrolled again");
  offset = 9000; // the runs table paints above Tests; the board did not move, so Tests is pushed down
  vm.runInContext("seekSection()", ctx);
  assert.equal(tests.scrolled, 2);
  assert.equal(board.scrollTop, 9000);
  board.scrollTop = 8000; // the reader scrolls
  vm.runInContext("seekSection()", ctx);
  assert.equal(tests.scrolled, 2);
  board.scrollTop = 9000;
  vm.runInContext("seekSection()", ctx);
  assert.equal(tests.scrolled, 2, "a dropped hold stays dropped");
});

test("a reader's input or a new pending section ends the hold, and a hold never pulls back to an old section", () => {
  const tests = anchor("sec-tests", "Tests");
  const board = { scrollTop: 0, querySelectorAll: (q) => (q.startsWith("[id^=") ? [tests] : []) };
  let offset = 400;
  tests.scrollIntoView = function () { this.scrolled++; board.scrollTop = offset; };
  tests.getBoundingClientRect = () => ({ top: offset - board.scrollTop });
  boards.log = board;
  vm.runInContext('st.tab = "log"; st.section = "tests"; seekSection()', ctx);
  assert.equal(tests.scrolled, 1);
  // The reader opens a fold above Tests: no scroll, but a click.
  for (const f of heard.pointerdown) f({ target: doc }); // a browser always passes the event
  offset = 700;
  vm.runInContext("seekSection()", ctx);
  assert.equal(tests.scrolled, 1, "input ended the hold");
  // A fresh seek holds again; then a new section is asked for that has not painted yet.
  vm.runInContext('st.section = "tests"; seekSection()', ctx);
  assert.equal(tests.scrolled, 2);
  vm.runInContext('st.section = "jobs"', ctx);
  offset = 5000;
  vm.runInContext("seekSection()", ctx);
  assert.equal(tests.scrolled, 2, "the pending section is the target, not the old hold");
  vm.runInContext("st.section = null; seekSection()", ctx);
  assert.equal(tests.scrolled, 2, "and the old hold is gone");
});

test("the browser title is the open tab's name, then the site's from the server's <title>", () => {
  // The name <kb-shell> shows on the bar: the button's first text, not the count after it.
  Object.assign(doc.getElementById("tab-costs"), { firstChild: { textContent: "Costs " } });
  vm.runInContext('setTab("costs")', ctx);
  assert.equal(doc.title, "Costs - Agents");
  Object.assign(doc.getElementById("tab-home"), { dataset: { title: "Needs you" }, firstChild: { textContent: "Home" } });
  vm.runInContext('setTab("home")', ctx);
  assert.equal(doc.title, "Needs you - Agents", "a data-title wins, as on the bar");
});

test("Ops opens Alerts first, then Infra, and keeps moved health links", () => {
  const ops = JSON.parse(vm.runInContext('JSON.stringify(TAB_NAMES.filter((n) => TAB_SITE[n] === "ops"))', ctx));
  assert.deepEqual(ops, ["alerts", "infra", "releases", "schedules"]);
  const agents = JSON.parse(vm.runInContext('JSON.stringify(TAB_NAMES.filter((n) => TAB_SITE[n] === "agents"))', ctx));
  assert.equal(agents[0], "flow", "the agents host opens on Flow");
  for (const [hash, section] of [["#infra/health", "health"], ["#infra/red", "firing"]]) {
    const moved = JSON.parse(vm.runInContext(`JSON.stringify(route(${JSON.stringify(hash)}))`, ctx));
    assert.equal(moved.tab, "alerts");
    assert.equal(moved.section, section);
  }
});

test("the retired Agents and Ops roots land on their section of the Overview", () => {
  for (const [hash, section] of [["#agents", "agents"], ["#ops", "ops"], ["#agents/vitals", "agents"], ["#kblab/vitals", "agents"]]) {
    const to = JSON.parse(vm.runInContext(`JSON.stringify(route(${JSON.stringify(hash)}))`, ctx));
    assert.equal(to.tab, "kblab", hash);
    assert.equal(to.section, section, hash);
  }
  // NEGATIVE CONTROL: neither name is a tab any more.
  assert.ok(!vm.runInContext('TAB_NAMES.includes("agents") || TAB_NAMES.includes("ops")', ctx));
});
