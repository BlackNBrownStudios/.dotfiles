// The read layer (.local/src/agent-web/static/query.js), run by `node --test` from
// tests/unit/agent_web_queue.bats: ui.js and query.js in a vm context over a stub page, a fetch
// whose reads answer when the test says, a localStorage, and frames the test runs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

// A fresh page: `store` is what this browser kept before it loaded.
function page(store = new Map(), o = {}) {
  const main = { dataset: {} }, held = new Map(), sent = [], frames = [];
  const ctx = vm.createContext({
    console,
    performance: { now: () => 0 },
    document: { getElementById: (id) => (id === "main" ? main : null), hidden: false },
    st: { tab: "a" }, conn: { open: true }, location: { reload() {} }, behind: false,
    setInterval: () => 1, clearInterval() {},
    localStorage: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k), get length() { return store.size; } },
    // Each read waits for answer(path, body, head); a number body is a failed read with that
    // status; head is the answer's other headers, by lower-case name.
    fetch: (path) => { sent.push(path); return new Promise((done) => held.set(path, (body, head = {}) => done(typeof body === "number"
      ? { ok: false, status: body, statusText: "", headers: { get: () => "text/plain" }, text: async () => "boom" }
      : { ok: true, status: 200, headers: { get: (n) => head[n.toLowerCase()] ?? "application/json" }, json: async () => body }))); },
    ...(o.frames ? { requestAnimationFrame: (f) => frames.push(f) } : {}),
  });
  // keptDrop walks Object.keys(localStorage): give it the store's keys.
  Object.defineProperty(ctx.localStorage, "keys", { value: () => [...store.keys()] });
  vm.runInContext("Object.keys = ((keys) => (o) => (o === localStorage ? localStorage.keys() : keys(o)))(Object.keys)", ctx);
  for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
  const settle = async () => { for (let i = 0; i < 4; i++) await new Promise((r) => setImmediate(r)); };
  const run = (src) => vm.runInContext(src, ctx);
  // An array made in the page is another realm's: compare it as JSON.
  const val = (src) => JSON.parse(run(`JSON.stringify(${src})`));
  return {
    ctx, run, val, sent, store, settle,
    async answer(path, body, head) { const f = held.get(path); assert.ok(f, `no read of ${path} waits: ${[...held.keys()]}`); held.delete(path); f(body, head); await settle(); },
    waiting: () => [...held.keys()],
    frame() { for (const f of frames.splice(0)) f(); },
    q: (path, opts = {}) => run(`query(${JSON.stringify(path)}, ${JSON.stringify(opts)})`),
    peek: (path) => JSON.parse(run(`JSON.stringify(queryPeek(${JSON.stringify(path)}))`)),
  };
}

test("two reads of a path at once share one fetch, and a newer path of the key supersedes it", async () => {
  const p = page();
  const a = p.q("/api/x?q=1"), b = p.q("/api/x?q=1");
  assert.deepEqual(p.sent, ["/api/x?q=1"], "one fetch for both");
  await p.answer("/api/x?q=1", { n: 1 });
  assert.deepEqual([await a, await b], [{ n: 1 }, { n: 1 }]);
  const old = p.q("/api/x?q=2"), now = p.q("/api/x?q=3");
  assert.deepEqual(p.sent.slice(1), ["/api/x?q=2", "/api/x?q=3"]);
  await p.answer("/api/x?q=3", { n: 3 });
  await p.answer("/api/x?q=2", { n: 2 });
  assert.deepEqual(await old, { n: 2 }, "the superseded read still answers its caller");
  assert.deepEqual(await now, { n: 3 });
  const e = p.peek("/api/x");
  assert.deepEqual([e.data, e.path], [{ n: 3 }, "/api/x?q=3"], "the key holds the newest read, whatever landed last");
  assert.equal(p.run("QUERY.size"), 1, "a search adds no key");
});

test("a fresh answer comes from memory; stale time 0 or a stale mark reads again", async () => {
  const p = page();
  const first = p.q("/api/x");
  await p.answer("/api/x", { n: 1 });
  await first;
  assert.deepEqual(await p.q("/api/x"), { n: 1 });
  assert.equal(p.sent.length, 1, "fresh within QUERY_STALE_MS: no fetch");
  p.q("/api/x", { stale: 0 });
  assert.equal(p.sent.length, 2, "stale time 0 reads");
  await p.answer("/api/x", { n: 2 });
  assert.deepEqual(p.val(`queryStale("/api/x?any=1")`), ["/api/x"], "a mark ignores the query string");
  assert.deepEqual(p.peek("/api/x").data, { n: 2 }, "a stale entry still shows what it holds");
  p.q("/api/x");
  assert.equal(p.sent.length, 3, "a stale entry reads again");
  await p.answer("/api/x", { n: 3 });
});

test("queryFresh never answers with a read that started before it: a read in flight is followed by one more", async () => {
  const p = page();
  const old = p.q("/api/x");
  const fresh = p.run(`queryFresh("/api/x")`);
  assert.deepEqual(p.sent, ["/api/x"], "the read out is shared, not doubled");
  await p.answer("/api/x", { n: "before the write" });
  assert.deepEqual(await old, { n: "before the write" });
  assert.deepEqual(p.waiting(), ["/api/x"], "the key went stale while it was out, so one more read follows");
  await p.answer("/api/x", { n: "now" });
  assert.deepEqual(await fresh, { n: "now" });
  const calm = p.run(`queryFresh("/api/x")`);
  await p.answer("/api/x", { n: "again" });
  assert.deepEqual(await calm, { n: "again" }, "with nothing out it is one read");
  assert.equal(p.sent.length, 3);
});

test("a page opened again peeks what this browser kept, for this build only, and keeps no error answer", async () => {
  const store = new Map([["aw:kept::/api/x", JSON.stringify({ at: Date.now() - 120e3, path: "/api/x?q=a", v: { n: "kept" } })], ["aw:kept:old:/api/x", "{}"], ["other", "1"]]);
  const p = page(store);
  assert.ok(!store.has("aw:kept:old:/api/x"), "the last build's keys go at load");
  assert.ok(store.has("other"), "keys not ours stay");
  const e = p.peek("/api/x");
  assert.deepEqual([e.data, e.path, e.kept, e.fetching], [{ n: "kept" }, "/api/x?q=a", true, 0]);
  assert.equal(p.run(`keptAge(queryPeek("/api/x").at)`), "2m ago");
  assert.equal(p.peek("/api/none"), null, "nothing kept, nothing read: null");
  p.q("/api/x?q=a", { keep: true });
  assert.ok(p.peek("/api/x").fetching > 0, "a kept answer is stale: it is read at once");
  await p.answer("/api/x?q=a", { n: "fresh" });
  assert.equal(p.peek("/api/x").kept, false);
  assert.deepEqual(JSON.parse(store.get("aw:kept::/api/x")).v, { n: "fresh" }, "the new answer is kept");
  p.q("/api/x?q=a", { stale: 0 });
  await p.answer("/api/x?q=a", { error: "off" });
  assert.ok(!store.has("aw:kept::/api/x"), "an answer that is an error is not kept");
  store.set("aw:kept::/api/bad", "{not json");
  assert.equal(p.peek("/api/bad"), null, "a broken kept copy is nothing");
});

test("an answer that lands while the page still parses is told to the tabs at DOMContentLoaded", async () => {
  const p = page();
  const told = [], heard = {}, adds = [];
  p.ctx.told = told;
  p.ctx.document.readyState = "loading";
  p.ctx.document.addEventListener = (ev, f, o) => { heard[ev] = f; adds.push([ev, o?.once]); };
  // A tab whose reads() needs a later script's function throws if it is told before that script ran.
  p.run(`QUERY_TABS.add({ tell: (e) => { told.push(laterScript(e.data.n)); }, restale(ks) { told.push(laterScript("stale " + ks)); } })`);
  p.run(`querySet("/api/x", { n: 1 }); querySet("/api/x", { n: 2 }); queryStale("/api/x")`);
  assert.deepEqual(told, [], "nothing is told while the page parses");
  assert.deepEqual(adds, [["DOMContentLoaded", true]], "three held tells wait on one listener, run once");
  p.run(`laterScript = (n) => "told " + n`);
  p.ctx.document.readyState = "interactive";
  heard.DOMContentLoaded();
  assert.deepEqual(told, ["told 2", "told 2", "told stale /api/x"], "each held tell runs once every script has, in order, reading the entry as it is by then");
  p.run(`querySet("/api/x", { n: 3 })`);
  assert.deepEqual(told.at(-1), "told 3", "once loaded a tab hears at once");
});

test("querySet answers at once and a read in flight lands on nothing; a patch shows at once and its undo puts the old back", async () => {
  const p = page();
  const told = [];
  p.ctx.told = told;
  p.run(`QUERY_TABS.add({ tell: (e) => told.push(JSON.stringify(e.data)), restale() {} })`);
  const read = p.q("/api/x");
  p.run(`querySet("/api/x", { n: "set" })`);
  await p.answer("/api/x", { n: "late" });
  assert.deepEqual(await read, { n: "late" }, "the read's own caller still gets its answer");
  assert.deepEqual(p.peek("/api/x").data, { n: "set" }, "but the entry keeps what was set after it started");
  assert.deepEqual(told, ['{"n":"set"}'], "a tab hears the set, not the late read");
  p.run(`pin = queryPatch("/api/x", (d) => ({ ...d, n: "patched" }))`);
  assert.deepEqual(p.peek("/api/x").data, { n: "patched" });
  assert.equal(p.run(`queryPeek("/api/x").data !== queryPeek("/api/x").data`), false);
  p.run("pin.undo()");
  assert.deepEqual(p.peek("/api/x").data, { n: "set" }, "undo restores");
  p.run(`pin = queryPatch("/api/x", (d) => ({ ...d, n: "patched" })); querySet("/api/x", { n: "server", m: 1 })`);
  assert.deepEqual(p.peek("/api/x").data, { n: "patched", m: 1 }, "a set while the write runs keeps the patch on top");
  p.run("pin.undo()");
  assert.deepEqual(p.peek("/api/x").data, { n: "server", m: 1 }, "an undo after the server answered shows the server's answer, not the one from before");
});

test("a read landing on a patched key mid-write keeps the patch on top until the write settles, then the next read wins", async () => {
  const p = page();
  p.q("/api/x");
  await p.answer("/api/x", { n: 1, m: "a" });
  p.run(`pin = queryPatch("/api/x", (d) => ({ ...d, n: "patched" }))`);
  // A re-read started after the patch (a pushed event) lands before the write answers.
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: 1, m: "b" });
  assert.deepEqual(p.peek("/api/x").data, { n: "patched", m: "b" }, "the read lands under the patch");
  p.run("pin.settle()");
  assert.deepEqual(p.peek("/api/x").data, { n: "patched", m: "b" }, "settling changes nothing shown");
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: 2, m: "c" });
  assert.deepEqual(p.peek("/api/x").data, { n: 2, m: "c" }, "after the write settles, the server's answer shows");
  // A refused write: its undo shows the newest read without the patch, not the answer from before it.
  p.run(`pin = queryPatch("/api/x", (d) => ({ ...d, n: "again" }))`);
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: 3, m: "d" });
  assert.deepEqual(p.peek("/api/x").data, { n: "again", m: "d" });
  p.run("pin.undo()");
  assert.deepEqual(p.peek("/api/x").data, { n: 3, m: "d" });
  // Two writes on one key: the first settling keeps the second's patch on top of the next read.
  p.run(`a = queryPatch("/api/x", (d) => ({ ...d, n: "A" })); b = queryPatch("/api/x", (d) => ({ ...d, m: "B" })); a.undo()`);
  assert.deepEqual(p.peek("/api/x").data, { n: 3, m: "B" }, "undoing one patch keeps the other");
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: 4, m: "e" });
  assert.deepEqual(p.peek("/api/x").data, { n: 4, m: "B" });
  p.run("b.settle()");
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: 5, m: "f" });
  assert.deepEqual(p.peek("/api/x").data, { n: 5, m: "f" });
  // One write settles, then another on the key fails: the settled write's change stays until the
  // next answer, with or without a read landing between.
  p.run(`a = queryPatch("/api/x", (d) => ({ ...d, n: "A" })); b = queryPatch("/api/x", (d) => ({ ...d, m: "B" })); b.settle(); a.undo()`);
  assert.deepEqual(p.peek("/api/x").data, { n: 5, m: "B" }, "no read between");
  p.run(`a = queryPatch("/api/x", (d) => ({ ...d, n: "A" })); b = queryPatch("/api/x", (d) => ({ ...d, m: "C" }))`);
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: 6, m: "g" });
  p.run("b.settle(); a.undo()");
  assert.deepEqual(p.peek("/api/x").data, { n: 6, m: "C" }, "a read between");
  // The base a write's record is built on carries the patches settled, never the ones in flight.
  p.run(`a = queryPatch("/api/x", (d) => ({ ...d, n: "A" }))`);
  assert.deepEqual(p.peek("/api/x").base, { n: 6, m: "C" });
  p.run("a.settle()");
  assert.deepEqual(p.peek("/api/x").base, { n: "A", m: "C" });
  // A pin that throws on an answer of another shape is skipped, and the read still lands.
  p.run(`a = queryPatch("/api/x", (d) => ({ ...d, n: d.n.length }))`);
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { m: "h" });
  assert.deepEqual(p.peek("/api/x").data, { m: "h" });
  assert.equal(p.peek("/api/x").err, null);
  p.run("a.settle()");
});

// What the server's caches stamp on an answer read before a write it made (cache.rs `stamped`).
const BEFORE_WRITE = { "x-before-write": "1" };

test("after a write settles, an answer the server read before it keeps the write on top, until one read after its refresh lands", async () => {
  const p = page();
  p.q("/api/x");
  await p.answer("/api/x", { n: 1, m: "a" });
  p.run(`pin = queryPatch("/api/x", (d) => ({ ...d, n: "new" }))`);
  p.run("pin.settle()");
  // The server answers its kept copy from before the write at once and refreshes it behind.
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: 1, m: "b" }, BEFORE_WRITE);
  assert.deepEqual(p.peek("/api/x").data, { n: "new", m: "b" }, "the old row lands under the settled write");
  assert.deepEqual(p.peek("/api/x").base, { n: "new", m: "b" }, "and a write's record builds on it with the write in");
  // The refresh lands (its `ready`); the read after it is the server's own, whatever it says.
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: "server", m: "c" });
  assert.deepEqual(p.peek("/api/x").data, { n: "server", m: "c" }, "a read from after the refresh shows the server's value");
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: 1, m: "d" }, BEFORE_WRITE);
  assert.deepEqual(p.peek("/api/x").data, { n: 1, m: "d" }, "the settled write is gone: a later answer shows as it is");
  // An undo of a write in flight keeps a settled one the server has not read yet.
  p.run(`a = queryPatch("/api/x", (d) => ({ ...d, n: "A" })); b = queryPatch("/api/x", (d) => ({ ...d, m: "B" })); a.settle(); b.undo()`);
  assert.deepEqual(p.peek("/api/x").data, { n: "A", m: "d" });
  p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: 1, m: "e" }, BEFORE_WRITE);
  assert.deepEqual(p.peek("/api/x").data, { n: "A", m: "e" });
  // A read that started before the write settled may have been answered before the server's write:
  // unstamped and still old, it keeps the write on top too.
  p.run(`pin = queryPatch("/api/x", (d) => ({ ...d, m: "W" }))`);
  p.q("/api/x", { stale: 0 });
  p.run("pin.settle()");
  await p.answer("/api/x", { n: 1, m: "f" });
  assert.deepEqual(p.peek("/api/x").data, { n: 1, m: "W" }, "a read from before the settle drops no settled write");
});

test("a failed re-read keeps the last answer and says why beside it", async () => {
  const p = page();
  const first = p.q("/api/x");
  await p.answer("/api/x", { n: 1 });
  await first;
  const again = p.q("/api/x", { stale: 0 }).catch((e) => e.message);
  await p.answer("/api/x", 502);
  assert.match(await again, /Could not read x \(HTTP 502\): boom/, "the caller gets the error");
  const e = p.peek("/api/x");
  assert.deepEqual(e.data, { n: 1 }, "the answer stays");
  assert.match(e.err, /HTTP 502/, "the reason is beside it, for the tab's errPanel");
  const ok = p.q("/api/x", { stale: 0 });
  await p.answer("/api/x", { n: 2 });
  await ok;
  assert.equal(p.peek("/api/x").err, null, "a good read clears it");
});

// A tab over two reads: what it was handed and how often it drew.
function tab(p, o = {}) {
  p.ctx.log = { got: [], draws: 0 };
  p.ctx.opts = o;
  p.run(`t = queryTab("a", { reads: () => ["/api/a", opts.two && "/api/b"], got: (q, path) => log.got.push(JSON.stringify([q.key, q.data, q.err, path])), draw: () => log.draws++, kinds: opts.kinds || ["watch"], ms: 60e3 })`);
  return p.ctx.log;
}

test("a shown tab draws what is held at once, reads in parallel, and refetches a stale key only while shown", async () => {
  const store = new Map([["aw:kept::/api/a", JSON.stringify({ at: Date.now() - 60e3, path: "/api/a", v: { n: "kept" } })]]);
  const p = page(store);
  const log = tab(p, { two: true });
  const shown = p.run("t.show()");
  assert.equal(log.draws, 1, "the show draws at once");
  assert.deepEqual(JSON.parse(log.got[0]).slice(0, 2), ["/api/a", { n: "kept" }], "from what this browser kept, never a blank tab");
  assert.deepEqual(p.waiting(), ["/api/a", "/api/b"], "both reads at once");
  await p.answer("/api/b", { n: "b" });
  await p.answer("/api/a", { n: "a" });
  await shown;
  assert.equal(log.draws, 3, "no frames here: each landing draws");
  p.run(`queryStale("/api/a")`);
  assert.deepEqual(p.waiting(), ["/api/a"], "a stale key of the shown tab reads now");
  await p.answer("/api/a", { n: "a2" });
  p.run(`st.tab = "other"; queryStale(["/api/a", "/api/b"])`);
  assert.deepEqual(p.waiting(), [], "NEGATIVE CONTROL: hidden, a stale mark reads nothing");
  p.run(`st.tab = "a"`);
  const back = p.run("t.show()");
  assert.deepEqual(p.waiting(), ["/api/a", "/api/b"], "shown again, what went stale reads");
  await p.answer("/api/a", { n: "a3" });
  await p.answer("/api/b", { n: "b3" });
  await back;
  const n = p.sent.length;
  await p.run("t.show()");
  assert.equal(p.sent.length, n, "a show with everything fresh reads nothing");
});

test("events stale only the keys their kind names, resync all of them, and a cache's ready only the keys made from it", async () => {
  const p = page();
  tab(p, { two: true, kinds: { watch: ["/api/a"] } });
  const s = p.run("t.show()");
  await p.answer("/api/a", {});
  await p.answer("/api/b", {});
  await s;
  p.run(`t.onEvent({ kind: "watch" })`);
  assert.deepEqual(p.waiting(), ["/api/a"]);
  await p.answer("/api/a", {});
  p.run(`t.onEvent({ kind: "queue" })`);
  assert.deepEqual(p.waiting(), [], "an unmapped kind reads nothing");
  p.run(`t.onEvent({ kind: "resync" })`);
  assert.deepEqual(p.waiting(), ["/api/a", "/api/b"]);
  await p.answer("/api/a", {});
  await p.answer("/api/b", {});
  // query.js maps /api/projects to the projects cache: a ready of another cache leaves it.
  const r = p.q("/api/projects");
  await p.answer("/api/projects", {});
  await r;
  assert.deepEqual(p.val(`queryReady("briefing")`), []);
  assert.deepEqual(p.val(`queryReady("projects")`), ["/api/projects"]);
  // A stage's list (Flow's tables) is made from the task list's caches, each stage its own key.
  const st = p.q("/api/tasks/running?only=stuck");
  await p.answer("/api/tasks/running?only=stuck", {});
  await st;
  assert.deepEqual(p.val(`queryReady("inbox")`), ["/api/tasks/running"]);
  assert.deepEqual(p.val(`queryReady("projects")`), ["/api/projects"]);
  // The Flow rail's counts are those lists' totals (ar-8226): a list's cache landing stales the rail
  // too, so the rail, its section head and the table never show different totals.
  const rl = p.q("/api/flow");
  await p.answer("/api/flow", {});
  await rl;
  const tk = p.q("/api/tasks");
  await p.answer("/api/tasks", {});
  await tk;
  for (const cache of ["queue", "inbox", "queue-candidates", "board"]) {
    const stale = p.val(`queryReady("${cache}")`);
    assert.ok(stale.includes("/api/flow") && stale.includes("/api/tasks"), `${cache} stales the rail and the list`);
  }
  assert.ok(p.val(`queryReady("queue-verdict")`).includes("/api/flow"), "the verdict lines under the rail's nodes");
  assert.ok(!p.val(`queryReady("briefing")`).includes("/api/flow"), "an unrelated cache leaves the rail");
});

test("a failed read hands the tab the error with the last answer, and the next show retries it", async () => {
  const p = page();
  const log = tab(p);
  const s = p.run("t.show()");
  await p.answer("/api/a", { n: 1 });
  await s;
  p.run(`queryStale("/api/a")`);
  await p.answer("/api/a", 500);
  const last = JSON.parse(log.got.at(-1));
  assert.deepEqual(last[1], { n: 1 });
  assert.match(last[2], /HTTP 500/);
  assert.deepEqual(p.waiting(), [], "a failed read is not retried in a loop");
  const again = p.run("t.show()");
  assert.deepEqual(p.waiting(), ["/api/a"], "the next show retries it");
  await p.answer("/api/a", { n: 2 });
  await again;
});

test("with frames, many landings paint once, and the drawn mark waits for that paint", async () => {
  const p = page(new Map(), { frames: true });
  const log = tab(p, { two: true });
  const s = p.run("t.show()");
  assert.equal(log.draws, 1);
  await p.answer("/api/a", {});
  await p.answer("/api/b", {});
  await s;
  assert.equal(log.draws, 1, "no paint until the frame");
  assert.equal(p.run(`[...drawnFrames].filter((m) => m.tab === "a").length`), 1, "the mark waits for the frame");
  p.frame();
  assert.equal(log.draws, 2, "one paint for both");
  assert.equal(p.run(`drawnFrames.size`), 0);
});

test("two parts of one tab (Log's, Settings') each hold the drawn mark until their own paint", async () => {
  const p = page(new Map(), { frames: true });
  p.run(`u = queryTab("a", { reads: () => ["/api/u"], draw() {} }); v = queryTab("a", { reads: () => ["/api/v"], draw() {} })`);
  const su = p.run("u.show()"), sv = p.run("v.show()");
  await p.answer("/api/u", {});
  await p.answer("/api/v", {});
  await Promise.all([su, sv]);
  assert.equal(p.run("drawnFrames.size"), 2, "one frame due per part, not one per tab name");
  p.frame();
  assert.equal(p.run("drawnFrames.size"), 0);
});

test("an entry made again for a key (the map cleared) never repeats a rev a tab drew", async () => {
  const p = page();
  p.q("/api/x");
  await p.answer("/api/x", { n: 1 });
  const was = p.peek("/api/x").rev;
  p.run("QUERY.clear()");
  p.q("/api/x");
  await p.answer("/api/x", { n: 2 });
  const now = p.peek("/api/x");
  assert.deepEqual(now.data, { n: 2 });
  assert.ok(now.rev > was, `rev ${now.rev} after ${was}: a tab that drew rev ${was} sees the new answer`);
});
