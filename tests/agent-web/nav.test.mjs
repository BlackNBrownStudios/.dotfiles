// app.js's navigation (section seek, the browser title, site routes) and the sidebar's one rule, that
// it lists tabs only, run from tests/unit/agent_web_queue.bats: the real scripts in one vm context,
// over a stub page.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
// A section's `sec-` anchor on a board, counting the times it is scrolled to.
const anchor = (id) => ({ id, open: false, scrolled: 0, scrollIntoView() { this.scrolled++; } });
const boards = {};
const buttons = {};
const heard = {};
const doc = {
  getElementById: (id) => (id.startsWith("tab-") ? (buttons[id] ??= el()) : id in boards ? boards[id] : el()),
  addEventListener(ev, f) { (heard[ev] ??= []).push(f); }, querySelectorAll: () => [],
  querySelector: () => el(),
  createElement: () => Object.assign(el(), { innerHTML: "" }),
  body: el(), title: "Agents",
};
const ctx = vm.createContext({
  console, document: doc, window: { addEventListener() {} }, URLSearchParams, history: { replaceState() {} },
  location: { hash: "", pathname: "/", search: "" },
  fetch: async () => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => [] }),
  EventSource: function () { return el(); }, setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0,
  requestAnimationFrame: (f) => f(),
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "app.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });

// docs/dashboards.md Sidebar: the sidebar lists the tabs and nothing under them; a tab's inner tabs
// live in its page strip. The nav is the server's (assets.rs nav_html), and a script only marks and
// wires its tab buttons. A source check, so a heuristic: no script names the sidebar's container at
// all, and no line that names a tab button also inserts DOM or writes its innerHTML (ar-10508
// removed the outline that did).
const container = /#tabs\b|\.kb-nav\b|["'`]kb-nav["'`]|\.kb-site\b|(\$|getElementById)\(\s*["'`]tabs["'`]\s*\)/;
const button = /["'`]tab-/;
const inserts = /\.(after|before|append|appendChild|prepend|insertAdjacentHTML|insertAdjacentElement|insertBefore|replaceWith|replaceChildren)\s*\(|\.(inner|outer)HTML\s*\+?=/;
const drawsIntoSidebar = (src) => src.split("\n").filter((l) => container.test(l) || (button.test(l) && inserts.test(l)));

test("the sidebar lists tabs only: no script adds anything to it", () => {
  const hits = readdirSync(dir).filter((f) => f.endsWith(".js")).flatMap((f) => drawsIntoSidebar(readFileSync(new URL(f, dir), "utf8")).map((l) => `${f}: ${l.trim()}`));
  assert.deepEqual(hits, []);
});

test("the check catches the outline it replaced, and a split reach for the nav", () => {
  for (const l of [
    '  (tab.hidden && document.querySelector("#tabs > .kb-site[aria-current]") || tab).after(outline);',
    '  $("tab-" + st.tab).after(outline);',
    '  const nav = $("tabs");',
    '  const nav = document.querySelector(".kb-nav");',
    '  $("tab-" + n).innerHTML += sub;',
  ]) assert.equal(drawsIntoSidebar(l).length, 1, l);
  for (const l of ['  $("tab-" + n).setAttribute("aria-current", "page");', '  document.querySelector(\'meta[name="kb-site"]\')?.content']) assert.equal(drawsIntoSidebar(l).length, 0, l);
});

// The outline's inner-tab click is gone; a `#tab/section` link is the one path left that opens a
// section on another inner tab, through seekSection and innerGo.
test("a section link to another inner tab opens that tab's strip entry first", () => {
  const tests = anchor("sec-tests");
  boards.infra = { scrollTop: 0, querySelectorAll: (q) => (q.startsWith("[id^=") ? [tests] : []) };
  const home = JSON.parse(vm.runInContext('JSON.stringify(homeOf("infra", "tests"))', ctx));
  assert.ok(home, "Infra has an inner tab holding the tests section");
  const other = JSON.parse(vm.runInContext("JSON.stringify(INNER_TABS.infra.tabs.map((t) => t[0]))", ctx)).find((id) => id !== home[0]);
  vm.runInContext(`st.tab = "infra"; st.arg = ${JSON.stringify(other)}; st.section = "tests"; seekSection()`, ctx);
  assert.equal(vm.runInContext("st.arg", ctx), home[0]);
  assert.equal(tests.scrolled, 1);
});

test("a section painted later above the sought one does not leave it off screen, until the reader scrolls", () => {
  const tests = anchor("sec-tests");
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
  const tests = anchor("sec-tests");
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
