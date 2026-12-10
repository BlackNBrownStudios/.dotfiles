// The live line beside the header dot (static/app.js showConn), run from
// tests/unit/agent_web_queue.bats: the real scripts in one vm context, over a stub page and a stub
// EventSource the test opens, drops and reopens.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);
const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const cls = () => { const on = new Set(); return { on, add: (c) => on.add(c), remove: (c) => on.delete(c), toggle: (c, f) => (f ? on.add(c) : on.delete(c)) }; };
const parts = {
  conn: Object.assign(el(), { classList: cls(), title: "" }),
  "live-off": Object.assign(el(), { innerHTML: "", hidden: true, className: "", title: "", heard: {}, addEventListener(ev, f) { this.heard[ev] = f; } }),
  main: Object.assign(el(), { dataset: {} }),
};
const heard = {};
const doc = {
  getElementById: (id) => (parts[id] ??= el()), addEventListener(ev, f) { (heard[ev] ??= []).push(f); },
  querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), hidden: false,
};
const streams = [];
let agentsRead = null;
const urls = [];
const ctx = vm.createContext({
  console, document: doc, window: { addEventListener() {} }, URLSearchParams, history: { replaceState() {} },
  location: { hash: "", pathname: "/", search: "" },
  // The sessions read waits until the test lets it land; every other read answers at once.
  fetch: (url) => new Promise((done) => {
    urls.push(url);
    const reply = () => done({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => [] });
    if (url.startsWith("/api/agents")) agentsRead = reply; else reply();
  }),
  EventSource: function () { this.closed = false; this.close = () => { this.closed = true; }; streams.push(this); },
  setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0, MutationObserver: function () { this.observe = () => {}; },
  requestAnimationFrame: (f) => f(), performance,
  // Reads and drawing other scripts own (waiting.js, home.js, sessions.js); this test loads app.js alone.
  refreshWaiting: () => Promise.resolve(), refreshHome: () => Promise.resolve(), renderBadge() {}, sst: { render() {} }, renderHome() {},
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "app.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const settle = () => new Promise((r) => setImmediate(r));
const land = async () => { await settle(); agentsRead?.(); agentsRead = null; await settle(); await settle(); };
const pill = parts["live-off"];

test("a dropped stream says offline since when with a Retry, and a reopen catches up, then clears", async () => {
  heard.DOMContentLoaded.forEach((f) => f());
  const es = streams.at(-1);
  es.onopen();
  await land();
  assert.equal(pill.hidden, true, "live: nothing to say");
  assert.ok(parts.conn.classList.on.has("live"));
  es.onerror();
  assert.equal(pill.hidden, false);
  assert.match(pill.innerHTML, /^offline since \d\d:\d\d <button class="btn sm" id="live-retry">Retry<\/button>$/);
  assert.match(pill.className, /warn/);
  assert.ok(!parts.conn.classList.on.has("live"));
  // A second error keeps the first drop's time.
  const was = pill.innerHTML;
  es.onerror();
  assert.equal(pill.innerHTML, was);
  // Retry closes the stream and opens a new one, and says so until the new one answers.
  pill.heard.click({ target: { id: "live-retry" } });
  assert.ok(es.closed);
  assert.match(pill.innerHTML, /disabled>Retrying</);
  let again = streams.at(-1);
  assert.notEqual(again, es);
  again.onerror();
  assert.equal(pill.innerHTML, was, "a retry that failed offers Retry again, the first drop's time kept");
  pill.heard.click({ target: { id: "live-retry" } });
  again = streams.at(-1);
  again.onopen();
  await settle();
  assert.equal(pill.innerHTML, "catching up", "until the sessions read lands");
  await land();
  assert.equal(pill.hidden, true);
});

test("a hidden tab that fell behind catches up when it comes back; negative control: one that did not says nothing", async () => {
  const es = streams.at(-1);
  doc.hidden = true;
  es.onmessage({ data: JSON.stringify({ kind: "sessions" }) });
  doc.hidden = false;
  heard.visibilitychange.forEach((f) => f());
  assert.equal(pill.innerHTML, "catching up");
  await land();
  assert.equal(pill.hidden, true);
  heard.visibilitychange.forEach((f) => f());
  assert.equal(pill.hidden, true, "nothing missed, nothing said");
});

test("a frame that is not JSON throws nothing: the line says an update was not read and the page catches up", async () => {
  const es = streams.at(-1);
  assert.doesNotThrow(() => es.onmessage({ data: "{not json" }));
  assert.match(pill.innerHTML, /^update not read \(.+\), catching up$/);
  assert.equal(pill.hidden, false);
  await land();
  assert.equal(pill.hidden, true, "caught up, nothing left to say");
});

test("a bad frame in a hidden tab only marks it behind, like a good one; it catches up when it comes back", async () => {
  const es = streams.at(-1);
  doc.hidden = true;
  agentsRead = null;
  es.onmessage({ data: "{not json" });
  assert.equal(pill.hidden, true, "nothing said to a tab nobody looks at");
  assert.equal(agentsRead, null, "and nothing read");
  doc.hidden = false;
  heard.visibilitychange.forEach((f) => f());
  assert.equal(pill.innerHTML, "catching up");
  await land();
  assert.equal(pill.hidden, true);
});

test("paths the server cannot watch still say so, below a drop", async () => {
  const es = streams.at(-1);
  es.onmessage({ data: JSON.stringify({ kind: "live", off: ["/a"] }) });
  assert.equal(pill.innerHTML, "live updates off, reload to refresh");
  assert.equal(pill.title, "/a");
  es.onerror();
  assert.match(pill.innerHTML, /^offline since/);
  es.onopen();
  await land();
  assert.equal(pill.innerHTML, "live updates off, reload to refresh");
});

test("setTab takes the last tab's mark off and marks the new one once its reads land, a path heard before included", async () => {
  assert.equal(parts.main.dataset.drawn, "kblab", "the stream is open and every read landed");
  vm.runInContext('TABS.costs = { show() { api("/api/agents"); }, onEvent() {} }; setTab("costs")', ctx);
  assert.equal(parts.main.dataset.drawn, undefined, "the sessions read was heard on the Overview, and counts again");
  await land();
  assert.equal(parts.main.dataset.drawn, "costs");
});

test("a cache that landed tells no tab to resync (query.js marks what it fed stale), and the sidebar's re-reads the sidebar", async () => {
  vm.runInContext('globalThis.heardBy = []; TABS.home = { show() {}, onEvent(ev) { heardBy.push(["home", ev.kind]); } }; st.tab = "home"', ctx);
  const es = streams.at(-1);
  es.onmessage({ data: JSON.stringify({ kind: "ready", of: "queue" }) });
  assert.equal(vm.runInContext("JSON.stringify(heardBy)", ctx), "[]", "a shown tab's stale reads re-read through QUERY_READY (query.test), never a whole resync");
  agentsRead = null;
  es.onmessage({ data: JSON.stringify({ kind: "ready", of: "agents" }) });
  assert.ok(agentsRead, "the sidebar reads again");
  assert.equal(vm.runInContext("heardBy.length", ctx), 0, "and no tab hears it");
  await land();
});

test("a reopen after a drop reads the action table again (a new server binary's rows); negative control: a stream that never dropped does not", async () => {
  const actions = () => urls.filter((u) => u === "/api/action").length;
  heard.DOMContentLoaded.forEach((f) => f());
  let es = streams.at(-1);
  es.onopen();
  await land();
  const before = actions();
  es.onopen();
  await land();
  assert.equal(actions(), before, "an open with no drop before it reads no rows");
  es.onerror();
  es.onopen();
  await land();
  assert.equal(actions(), before + 1, "the reopen read /api/action");
});
