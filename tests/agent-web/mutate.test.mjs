// The write layer, mutate (.local/src/agent-web/static/ui.js), run by `node --test` from
// tests/unit/agent_web_queue.bats: ui.js and query.js in a vm context over a stub page, a fetch
// whose writes answer when the test says, and stub controls on the page.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

// A stub element: attributes, children by append, innerHTML kept as text.
function el(tag) {
  const attrs = new Map(), kids = [];
  return {
    tagName: tag.toUpperCase(), dataset: {}, hidden: false, disabled: false, innerHTML: "", kids,
    setAttribute: (k, v) => attrs.set(k, String(v)), getAttribute: (k) => attrs.get(k) ?? null, removeAttribute: (k) => attrs.delete(k),
    addEventListener() {}, append: (k) => kids.push(k),
  };
}

// `drawn` is the page's controls now: a redraw swaps them for new ones.
function page() {
  const sent = [], held = [], body = el("body"), byId = new Map(), drawn = [];
  body.append = (k) => { body.kids.push(k); byId.set(k.id, k); };
  byId.set("main", el("main"));
  const ctx = vm.createContext({
    console, performance: { now: () => 0 }, drawn,
    document: { getElementById: (id) => byId.get(id) || null, hidden: false, body, createElement: el,
      querySelectorAll: (sel) => (sel === "[data-pending]" ? drawn.filter((d) => d.dataset.pending !== undefined) : []) },
    st: { tab: "a" }, conn: { open: true }, location: { reload() {} }, behind: false,
    setInterval: () => 1, clearInterval() {}, confirm: () => true,
    localStorage: { getItem: () => null, setItem() {}, removeItem() {}, length: 0 },
    // Each request waits for answer(status, body); every one is recorded with its method and body.
    fetch: (path, init = {}) => {
      sent.push({ path, method: init.method || "GET", body: init.body ? JSON.parse(init.body) : null });
      return new Promise((done) => held.push((status, b, head = {}) => done({
        ok: status < 400, status, statusText: "",
        headers: { get: (n) => head[n.toLowerCase()] ?? (typeof b === "string" ? "text/plain" : "application/json") },
        json: async () => b, text: async () => (typeof b === "string" ? b : JSON.stringify(b)),
      })));
    },
  });
  for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
  const settle = async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r)); };
  const run = (src) => vm.runInContext(src, ctx);
  // A control drawn with id `pending` (pendingAttrs), the only one on the page.
  const control = (pending) => { const b = el("button"); b.dataset.pending = pending; drawn.splice(0, drawn.length, b); return b; };
  return {
    ctx, run, sent, settle, byId, drawn, control,
    val: (src) => JSON.parse(run(`JSON.stringify(${src})`)),
    async answer(status, b, head) { const f = held.shift(); assert.ok(f, "no request waits"); f(status, b, head); await settle(); },
    async answerAt(i, status, b) { const [f] = held.splice(i, 1); assert.ok(f, "no request waits there"); f(status, b); await settle(); },
    // A key held as if read: querySet is the read layer's own way in.
    hold: (path, data) => run(`querySet(${JSON.stringify(path)}, ${JSON.stringify(data)})`),
    stale: (k) => run(`QUERY.get(${JSON.stringify(k)}).stale`),
  };
}

const ROWS = { rows: [{ id: "a", state: "todo" }, { id: "b", state: "todo" }] };
const patchA = `{ "/api/board": (d) => { d.rows.find((r) => r.id === "a").state = "doing"; return d; } }`;

test("the clicked control is pending in the click itself: disabled and aria-busy, until it settles", async () => {
  const p = page();
  p.ctx.btn = p.control("start:a");
  p.run(`globalThis.done = mutate({ route: "/api/board", params: { id: "a" }, pending: "start:a" })`);
  // No await before these reads: the pending state is set before the first await in mutate.
  assert.equal(p.run("btn.disabled"), true);
  assert.equal(p.run(`btn.getAttribute("aria-busy")`), "true");
  await p.settle();
  assert.deepEqual(p.sent.map((s) => [s.method, s.path, s.body]), [["POST", "/api/board", { id: "a" }]]);
  await p.answer(200, { out: "ok" });
  assert.deepEqual(await p.run("done"), { out: "ok" });
  assert.equal(p.run("btn.disabled"), false);
  assert.equal(p.run(`btn.getAttribute("aria-busy")`), null);
});

test("a redraw during a pending write keeps the control busy, and the draw after it settles draws it free", async () => {
  const p = page();
  p.hold("/api/board", ROWS);
  // The tab's draw: the control is drawn again from the patched answer, as queue.js does.
  p.run(`globalThis.draws = []; QUERY_TABS.add({ tell: () => draws.push(\`<button data-start="a"\${pendingAttrs("start:a")}>Start</button>\`), restale() {} })`);
  p.control("start:a");
  p.run(`globalThis.done = mutate({ route: "/api/board", params: { id: "a" }, pending: "start:a", patch: ${patchA} })`);
  assert.match(p.val("draws").at(-1), /data-pending="start:a" disabled aria-busy="true"/, "the patch's redraw draws it busy");
  assert.equal(p.run(`mutating("start:a")`), true);
  await p.settle();
  // A read that lands mid-write redraws it too: still busy.
  p.hold("/api/board", ROWS);
  assert.match(p.val("draws").at(-1), /aria-busy="true"/, "a mid-write redraw draws it busy");
  // The redrawn control is a new element: the settle frees it too.
  const fresh = p.control("start:a");
  fresh.disabled = true; fresh.setAttribute("aria-busy", "true");
  await p.answer(200, { out: "ok" });
  assert.equal(p.run(`mutating("start:a")`), false);
  assert.equal(fresh.disabled, false, "the copy on the page now is freed");
  assert.equal(fresh.getAttribute("aria-busy"), null);
  p.hold("/api/board", ROWS);
  assert.doesNotMatch(p.val("draws").at(-1), /aria-busy|disabled/, "a draw after it settles draws it free");
});

test("a read landing mid-write keeps the patched value, and after the write settles the server answer shows", async () => {
  const p = page();
  p.hold("/api/board", ROWS);
  p.run(`globalThis.done = mutate({ route: "/api/board", params: { id: "a" }, patch: ${patchA} })`);
  await p.settle();
  // A re-read started after the patch, answered before the write with the row as it was.
  p.run(`globalThis.read = query("/api/board", { stale: 0 })`);
  await p.settle();
  assert.equal(p.sent.at(-1).path, "/api/board");
  // The write waits first, the read second: answer the read first.
  assert.deepEqual(p.sent.map((s) => s.method), ["POST", "GET"]);
  await p.answerAt(1, 200, { rows: [{ id: "a", state: "todo", title: "read" }, { id: "b", state: "done" }] });
  const mid = p.val(`queryPeek("/api/board").data`);
  assert.equal(mid.rows[0].state, "doing", "the patch stays on top of a read that lands mid-write");
  assert.equal(mid.rows[0].title, "read", "over the read's own fields");
  assert.equal(mid.rows[1].state, "done", "and its other rows");
  await p.answer(200, { out: "ok" });
  p.run(`query("/api/board", { stale: 0 })`);
  await p.settle();
  await p.answer(200, { rows: [{ id: "a", state: "blocked" }] });
  assert.equal(p.val(`queryPeek("/api/board").data.rows[0].state`), "blocked", "once settled, the next read wins");
});

test("after a write settles, a read the server answered from before it shows the write, and one from after its refresh shows the server", async () => {
  const p = page();
  p.hold("/api/board", ROWS);
  p.run(`globalThis.done = mutate({ route: "/api/board", params: { id: "a" }, patch: ${patchA} })`);
  await p.settle();
  await p.answer(200, { out: "ok" });
  // The server's cache answers the row it kept from before the write (cache.rs `clear`).
  p.run(`query("/api/board", { stale: 0 })`);
  await p.settle();
  await p.answer(200, { rows: [{ id: "a", state: "todo" }, { id: "b", state: "done" }] }, { "x-before-write": "1" });
  const old = p.val(`queryPeek("/api/board").data`);
  assert.equal(old.rows[0].state, "doing", "the old row never shows after the write settled");
  assert.equal(old.rows[1].state, "done", "the read's other rows do");
  // Its refresh lands, and the next read is from after the write.
  p.run(`query("/api/board", { stale: 0 })`);
  await p.settle();
  await p.answer(200, { rows: [{ id: "a", state: "blocked" }] });
  assert.equal(p.val(`queryPeek("/api/board").data.rows[0].state`), "blocked", "the server's value shows");
});

test("a later write's record goes over an earlier settled patch, and both hold over a read from before them", async () => {
  const p = page();
  p.hold("/api/board", ROWS);
  p.run(`globalThis.one = mutate({ route: "/api/board", params: { id: "a" }, patch: ${patchA} })`);
  await p.settle();
  await p.answer(200, { out: "ok" });
  p.run(`globalThis.two = mutate({ route: "/api/board/close", params: { id: "a" }, into: { "/api/board": (d, r) => { d.rows[0].state = r.state; return d; } } })`);
  await p.settle();
  await p.answer(200, { state: "done" });
  assert.equal(p.val(`queryPeek("/api/board").data.rows[0].state`), "done", "the record of the later write shows");
  p.run(`query("/api/board", { stale: 0 })`);
  await p.settle();
  await p.answer(200, { rows: [{ id: "a", state: "todo" }, { id: "b", state: "todo" }] }, { "x-before-write": "1" });
  assert.equal(p.val(`queryPeek("/api/board").data.rows[0].state`), "done", "and holds over a read from before both writes");
  p.run(`query("/api/board", { stale: 0 })`);
  await p.settle();
  await p.answer(200, { rows: [{ id: "a", state: "archived" }] });
  assert.equal(p.val(`queryPeek("/api/board").data.rows[0].state`), "archived", "a read from after them shows the server's value");
});

test("a write's record goes in under the patch of another write still in flight, which applies once", async () => {
  const p = page();
  p.hold("/api/queue", { n: 0, items: [] });
  p.run(`globalThis.one = mutate({ route: "/api/one", patch: { "/api/queue": (d) => ({ ...d, n: d.n + 1 }) } })`);
  p.run(`globalThis.two = mutate({ route: "/api/two", into: { "/api/queue": (d, a) => ({ ...d, items: [a.item] }) } })`);
  await p.settle();
  await p.answerAt(1, 200, { item: "x" });
  assert.deepEqual(p.val(`queryPeek("/api/queue").data`), { n: 1, items: ["x"] }, "the record, with the other patch on top once");
  await p.answer(200, {});
  assert.deepEqual(p.val(`queryPeek("/api/queue").data`), { n: 1, items: ["x"] }, "both settled, nothing moves");
});

test("a patch shows at once and is put back on a refusal, whose reason is shown in the toast", async () => {
  const p = page();
  p.hold("/api/board?project=x", ROWS);
  p.run(`globalThis.done = mutate({ route: "/api/board", params: { id: "a" }, patch: ${patchA} })`);
  assert.equal(p.val(`queryPeek("/api/board").data.rows[0].state`), "doing", "patched before the answer");
  assert.equal(p.val(`queryPeek("/api/board").path`), "/api/board?project=x", "patched at the path it was read at");
  await p.settle();
  await p.answer(409, "row a is not open");
  assert.equal(await p.run("done"), null);
  assert.equal(p.val(`queryPeek("/api/board").data.rows[0].state`), "todo", "rolled back");
  const toast = p.byId.get("mutate-say");
  assert.ok(toast && !toast.hidden, "the failure is shown on the page, not only the console");
  assert.match(toast.innerHTML, /HTTP 409.*row a is not open/);
  assert.equal(toast.getAttribute("role"), "alert");
});

test("a caller's say hears the failure instead of the toast", async () => {
  const p = page();
  p.run(`globalThis.said = []; globalThis.done = mutate({ route: "/api/board", params: {}, say: (m) => said.push(m) })`);
  await p.settle();
  await p.answer(500, "boom");
  assert.equal(p.val("said").length, 1);
  assert.match(p.val("said")[0], /HTTP 500.*boom/);
  assert.equal(p.byId.get("mutate-say"), undefined);
});

test("the server's record is written into the kept key", async () => {
  const p = page();
  p.hold("/api/queue?page=2", { items: [{ slug: "s1", priority: "normal", start: "x" }, { slug: "s2", priority: "normal" }] });
  p.run(`globalThis.done = mutate({ route: "/api/queue/bump", params: { slug: "s1", priority: "high" },
    into: { "/api/queue": (d, a) => { Object.assign(d.items.find((i) => i.slug === a.item.slug), a.item); return d; } } })`);
  await p.settle();
  await p.answer(200, { slug: "s1", item: { slug: "s1", priority: "high", title: "served" } });
  const e = p.val(`queryPeek("/api/queue")`);
  assert.deepEqual(e.data.items[0], { slug: "s1", priority: "high", start: "x", title: "served" }, "merged with the row's own fields");
  assert.equal(e.path, "/api/queue?page=2", "kept at the path it was read at");
  assert.equal(p.stale("/api/queue"), false, "a key written from the answer is fresh, not marked to read again");
});

test("only the named invalidates go stale, and nothing else is fetched", async () => {
  const p = page();
  for (const k of ["/api/board", "/api/projects", "/api/queue", "/api/flow"]) p.hold(k, { n: 1 });
  p.run(`globalThis.done = mutate({ route: "/api/board", params: {}, invalidates: ["/api/board", "/api/projects"] })`);
  await p.settle();
  assert.equal(p.stale("/api/board"), false, "not before the answer");
  await p.answer(200, {});
  assert.deepEqual(["/api/board", "/api/projects", "/api/queue", "/api/flow"].map(p.stale), [true, true, false, false]);
  assert.deepEqual(p.sent.map((s) => s.method), ["POST"], "the write alone: no read rides on it");
});

test("a double click sends one POST", async () => {
  const p = page();
  p.control("start:a");
  p.run(`globalThis.a = mutate({ route: "/api/board", params: { id: "a" }, pending: "start:a" }); globalThis.b = mutate({ route: "/api/board", params: { id: "z" }, pending: "start:a" })`);
  await p.settle();
  assert.equal(p.sent.length, 1);
  assert.equal(await p.run("b"), null, "a second click on a pending control is a no-op");
  await p.answer(200, {});
  // The same write with no control is refused while in flight too.
  p.run(`globalThis.c = mutate({ route: "/api/board", params: { id: "b" } }); globalThis.d = mutate({ route: "/api/board", params: { id: "b" } })`);
  await p.settle();
  assert.equal(p.sent.length, 2);
  await p.answer(200, {});
  // A keystroke is meant twice.
  p.run(`mutate({ route: "/api/send", params: { key: "Down" }, repeat: true }); mutate({ route: "/api/send", params: { key: "Down" }, repeat: true })`);
  await p.settle();
  assert.equal(p.sent.length, 4);
});

test("an action asks first, sends the confirm, and a no sends nothing", async () => {
  const p = page();
  p.run(`globalThis.asked = []; confirm = (q) => { asked.push(q); return asked.length < 2; }`);
  p.run(`globalThis.a = mutate({ action: "hold-release", params: { target: "x" }, ask: ["Sure?", "Really?"] })`);
  await p.settle();
  assert.equal(await p.run("a"), null);
  assert.equal(p.sent.length, 0, "the second ask said no");
  p.run(`confirm = () => true; globalThis.b = mutate({ action: "hold-release", params: { target: "x" }, ask: "Sure?" })`);
  await p.settle();
  assert.deepEqual(p.sent[0], { path: "/api/action/hold-release", method: "POST", body: { target: "x", confirm: true } });
  await p.answer(200, { output: "released" });
  assert.deepEqual(await p.run("b"), { output: "released" });
});

test("throws hands the failure to the caller after the rollback; base answers a 409 with the doc as it is now", async () => {
  const p = page();
  p.hold("/api/board", ROWS);
  p.run(`globalThis.a = mutate({ route: "/api/board", params: {}, patch: ${patchA}, throws: true }).catch((e) => "thrown: " + e.message)`);
  await p.settle();
  await p.answer(400, "bad");
  assert.match(await p.run("a"), /^thrown: Could not send to .*HTTP 400.*bad/);
  assert.equal(p.val(`queryPeek("/api/board").data.rows[0].state`), "todo");
  p.run(`globalThis.b = mutate({ route: "/api/focus", method: "PUT", params: { base: "h1" }, base: true })`);
  await p.settle();
  assert.equal(p.sent[1].method, "PUT");
  await p.answer(409, { note: { hash: "h2" } });
  await p.run("b.then((v) => { globalThis.bv = v; })");
  assert.deepEqual(p.val("bv"), { stale: true, doc: { note: { hash: "h2" } } });
});

test("a patch that throws frees the control and the write, and puts back the patches before it", async () => {
  const p = page();
  p.hold("/api/board", ROWS);
  p.hold("/api/projects", { n: 1 });
  p.ctx.btn = p.control("start:a");
  p.run(`globalThis.said = []; globalThis.a = mutate({ route: "/api/board", params: {}, pending: "start:a", say: (m) => said.push(m),
    patch: { "/api/board": (d) => { d.rows = []; return d; }, "/api/projects": () => { throw new Error("odd shape"); } } })`);
  await p.settle();
  assert.equal(await p.run("a"), null);
  assert.equal(p.sent.length, 0, "nothing sent");
  assert.equal(p.val(`queryPeek("/api/board").data.rows.length`), 2, "the first patch is put back");
  assert.match(p.val("said")[0], /odd shape/);
  assert.equal(p.run("btn.disabled"), false);
  assert.equal(p.run(`mutating("start:a")`), false);
  // The throwing patch pinned nothing, so the next answer on its key shows as sent.
  assert.equal(p.run(`QUERY.get(queryKey("/api/projects")).pins.length`), 0);
  p.run(`querySet("/api/projects", { n: 2 })`);
  assert.deepEqual(p.val(`queryPeek("/api/projects").data`), { n: 2 });
  p.run(`mutate({ route: "/api/board", params: {} })`);
  await p.settle();
  assert.equal(p.sent.length, 1, "the same write goes again");
});

test("with throws, the same write in flight is thrown, never a null the caller reads into", async () => {
  const p = page();
  p.run(`mutate({ route: "/api/outbox", method: "PUT", params: { base: "h" }, base: true, throws: true });
    globalThis.b = mutate({ route: "/api/outbox", method: "PUT", params: { base: "h" }, base: true, throws: true }).catch((e) => "thrown: " + e.message)`);
  assert.match(await p.run("b"), /^thrown: The same write is still running/);
  await p.settle();
  assert.equal(p.sent.length, 1);
});

test("an into that throws on the answer is not told as a failed write", async () => {
  const p = page();
  p.hold("/api/board", ROWS);
  p.run(`globalThis.reportError = () => {}; globalThis.said = []; globalThis.a = mutate({ route: "/api/board", params: {}, say: (m) => said.push(m),
    patch: ${patchA}, into: { "/api/board": () => { throw new Error("odd answer"); } } })`);
  await p.settle();
  await p.answer(200, { out: "ok" });
  assert.deepEqual(await p.run("a"), { out: "ok" });
  assert.equal(p.val("said").length, 0);
  assert.equal(p.val(`queryPeek("/api/board").data.rows[0].state`), "doing", "the patch stands");
});

test("a lock is one write per group: mutating reads the prefix, a sibling drawn or on the page is off with no spinner, and the settle frees it", async () => {
  const p = page();
  const go = el("button"), other = el("button"), stranger = el("button"), off = el("button");
  Object.assign(go.dataset, { pending: "tri:propose", lock: "tri" });
  Object.assign(other.dataset, { pending: "tri:apply", lock: "tri" });
  // "tric" shares the letters, not the group: a lock is matched at a ":" boundary.
  Object.assign(stranger.dataset, { pending: "tric:x", lock: "tric" });
  // Off for its own reason (pendingAttrs off draws data-off): the settle leaves it off.
  Object.assign(off.dataset, { pending: "tri:file:h1", lock: "tri", off: "" });
  off.disabled = true;
  p.drawn.splice(0, p.drawn.length, go, other, stranger, off);
  p.run(`globalThis.done = mutate({ action: "intake-propose", params: {}, pending: "tri:propose" })`);
  assert.equal(p.run(`mutating("tri")`), true);
  assert.equal(p.run(`mutating("tri:propose")`), true);
  assert.equal(p.run(`mutating("tri:apply")`), false);
  assert.equal(p.run(`mutating("tr")`), false, "a prefix is a whole id part");
  assert.ok(go.disabled && go.getAttribute("aria-busy") === "true", "the clicked one spins");
  assert.ok(other.disabled && other.getAttribute("aria-busy") === null, "its sibling is off, unspun");
  assert.ok(!stranger.disabled, "another group is untouched");
  assert.equal(p.run(`pendingAttrs("tri:apply", { lock: "tri" })`), ' data-pending="tri:apply" data-lock="tri" disabled', "a redraw draws the sibling off");
  await p.settle();
  await p.answer(200, { output: "" });
  assert.ok(!go.disabled && !other.disabled && go.getAttribute("aria-busy") === null);
  assert.ok(off.disabled, "one off for its own reason stays off");
  assert.equal(p.run(`pendingAttrs("tri:apply", { lock: "tri" })`), ' data-pending="tri:apply" data-lock="tri"');
  assert.equal(p.run(`pendingAttrs("tri:apply", { lock: "tri", off: true })`), ' data-pending="tri:apply" data-lock="tri" data-off disabled', "off is the control's own reason");
});

test("params as an async fn: pending through the read before the write, and a throw in it is the write's failure", async () => {
  const p = page();
  const b = p.control("close:t-1");
  p.run(`globalThis.read = null; globalThis.done = mutate({ route: "/api/board", params: () => new Promise((r) => { read = r; }), pending: "close:t-1", throws: true })`);
  assert.ok(b.disabled && b.getAttribute("aria-busy") === "true", "busy while it reads");
  await p.settle();
  assert.deepEqual(p.sent, [], "nothing is sent before the body is known");
  p.run(`read({ verb: "drop", why: "stale" })`);
  await p.settle();
  assert.deepEqual(p.sent.map((s) => [s.method, s.path, s.body]), [["POST", "/api/board", { verb: "drop", why: "stale" }]]);
  assert.ok(b.disabled, "still busy through the write");
  await p.answer(200, {});
  assert.ok(!b.disabled && b.getAttribute("aria-busy") === null);
  // A read that refuses: no write, the control freed, the caller told.
  p.run(`globalThis.failed = mutate({ route: "/api/board", params: async () => { throw new Error("t-1 is not open"); }, pending: "close:t-1", throws: true }).catch((e) => e.message)`);
  await p.settle();
  assert.equal(await p.run("failed"), "t-1 is not open");
  assert.equal(p.sent.length, 1, "no write went out");
  assert.ok(!b.disabled && p.run(`mutating("close:t-1")`) === false);
});

test("after: the control stays pending until the re-read it awaits lands, and a throw in it is no failed write", async () => {
  const p = page();
  const b = p.control("prop:a1:accept");
  p.run(`globalThis.reread = null; globalThis.done = mutate({ route: "/api/proposals/accept", params: { id: "a1" }, pending: "prop:a1:accept", after: () => new Promise((r) => { reread = r; }) })`);
  await p.settle();
  await p.answer(200, {});
  assert.ok(b.disabled && b.getAttribute("aria-busy") === "true", "busy while the re-read is out");
  assert.equal(p.run(`mutating("prop:a1")`), true);
  p.run("reread()");
  await p.settle();
  assert.ok(!b.disabled && b.getAttribute("aria-busy") === null, "free once it lands");
  p.run(`globalThis.said = []; globalThis.reportError = () => {}; globalThis.got = mutate({ route: "/api/proposals/accept", params: { id: "a2" }, pending: "prop:a2:accept", say: (m) => said.push(m), after: () => { throw new Error("draw broke"); } })`);
  await p.settle();
  await p.answer(200, { ok: 1 });
  assert.deepEqual(await p.run("got"), { ok: 1 }, "the write is still its answer");
  assert.equal(p.val("said").length, 0, "and is not told as failed");
  assert.equal(p.run(`mutating("prop:a2")`), false);
});

test("a write that reads first with no pending id is refused before anything is read", async () => {
  const p = page();
  p.run(`globalThis.why = mutate({ route: "/api/board", params: async () => ({}) }).catch((e) => e.message)`);
  assert.match(await p.run("why"), /needs a pending id/);
  await p.settle();
  assert.deepEqual(p.sent, []);
});

// An action row's required params come from the action table (actbar.js abRow), so a write that
// leaves one blank is refused with no request, whichever page sent it (item-return's why).
test("an action row's blank required param is refused before any request, from the table's rows", async () => {
  const p = page();
  p.run(`globalThis.abRow = (n) => ({ "item-return": { label: "Return to board", params: [{ name: "target", required: true }, { name: "why", required: true }, { name: "note", required: false }] } })[n]`);
  const pend = p.control("ret:a");
  for (const params of [{ target: "a-1" }, { target: "a-1", why: "   " }, {}]) {
    await assert.rejects(p.run(`mutate({ action: "item-return", params: ${JSON.stringify(params)}, pending: "ret:a", throws: true })`),
      params.target ? /Return to board needs why\./ : /needs target and why\./);
    assert.equal(pend.disabled, false, "the control is freed by the refusal");
  }
  assert.deepEqual(p.sent, [], "nothing was sent");
  // Negative control: with the required ones typed it goes, an optional one left out.
  p.run(`globalThis.done = mutate({ action: "item-return", params: { target: "a-1", why: "stale" }, pending: "ret:a", throws: true })`);
  await p.settle();
  assert.deepEqual(p.sent.map((s) => [s.path, s.body]), [["/api/action/item-return", { target: "a-1", why: "stale" }]]);
  await p.answer(200, { output: "ok" });
  // A row the table does not hold (not read yet) is the server's to refuse.
  p.run(`globalThis.done2 = mutate({ action: "gone", params: {}, throws: true })`);
  await p.settle();
  assert.equal(p.sent.at(-1).path, "/api/action/gone");
});
