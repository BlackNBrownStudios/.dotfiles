// Unit tests for Daily's outbox view (.local/src/agent-web/static/outbox.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context; the DOM and
// fetch are stubs. The compare-and-swap itself is `notes outbox put --base` (notes-cli tests);
// this checks the page's half: the line merge, the held-back cursor line, and a 409 re-save.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const boxes = {};
const area = { value: "", selectionStart: 0, addEventListener() {}, setSelectionRange(a) { this.selectionStart = a; } };
const box = (id) => (id === "o-doc" ? area : (boxes[id] ||= Object.assign(el(), { innerHTML: "", scrollTop: 0, hidden: false, textContent: "", querySelectorAll: () => [] })));
const doc = { getElementById: box, addEventListener() {}, createElement: el, body: el(), querySelector: el, querySelectorAll: () => [], activeElement: null };
const ctx = vm.createContext({
  console, document: doc, window: { addEventListener() {} }, location: { reload() {} },
  setTimeout: () => 0, clearTimeout() {}, URLSearchParams,
  fetch: async () => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => [] }),
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "app.js", "table.js", "select.js", "outbox.js", "page.js", "triage.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (code, input) => { ctx.input = input; return JSON.parse(vm.runInContext(`JSON.stringify(${code})`, ctx)); };

const okRes = (status, body) => ({ ok: status < 300, status, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" });

test("a line the sweep took leaves, a line typed since stays, a line an agent added arrives", () => {
  const m = run("mergeLines(input.base, input.theirs, input.mine)", {
    base: ["one", "two"],
    theirs: ["two", "agent line"],
    mine: ["one", "two", "three"],
  });
  assert.deepEqual(m.lines, ["two", "three", "agent line"]);
  assert.deepEqual(m.at, [-1, 0, 1], "one was taken; two and three moved up");
});

test("a line you deleted stays deleted, and a clean box simply becomes theirs", () => {
  assert.deepEqual(run("mergeLines(input.b, input.t, input.m).lines", { b: ["a", "b"], t: ["a", "b"], m: ["a"] }), ["a"]);
  assert.deepEqual(run("mergeLines(input.b, input.t, input.b).lines", { b: ["a", "b", "c"], t: ["c"] }), ["c"]);
  assert.deepEqual(run("mergeLines(input.b, input.t, input.m).lines", { b: ["x", "x"], t: ["x"], m: ["x", "x", "x"] }), ["x", "x"], "duplicates count one for one");
});

test("the line under the cursor is held back while new, sent once the cursor leaves it", () => {
  const typing = run("outgoing(input.t, input.t.length, ['one'])", { t: "one\nhalf a thou" });
  assert.deepEqual(typing, { text: "one", held: true });
  assert.deepEqual(run("outgoing(input.t, input.t.length, ['one'])", { t: "one\nhalf a thought\n" }), { text: "one\nhalf a thought\n", held: false }, "after Enter the cursor is on a blank line");
  assert.deepEqual(run("outgoing(input.t, 2, ['one'])", { t: "one\nnew" }), { text: "one\nnew", held: false }, "a line already saved is not held");
  assert.deepEqual(run("outgoing(input.t, -1, [])", { t: "a\nb" }), { text: "a\nb", held: false }, "an unfocused box sends all");
});

test("a 409 merges the sweep's doc and saves again against its hash; the typed line survives", async () => {
  const puts = [];
  const docs = {
    read: { doc: { path: "/n/outbox.md", hash: "aa", text: "one\ntwo", waiting: 2 } },
    swept: { path: "/n/outbox.md", hash: "bb", text: "two", waiting: 1 },
  };
  ctx.fetch = async (path, opts) => {
    const ok = (status, body) => ({ ok: status < 300, status, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" });
    if (!opts || !opts.method) return ok(200, docs.read);
    const b = JSON.parse(opts.body);
    puts.push(b);
    if (b.base === "aa") return ok(409, docs.swept);
    return ok(200, { path: "/n/outbox.md", hash: "cc", text: b.text, waiting: 2 });
  };
  vm.runInContext(`st.tab = "daily"; st.arg = "outbox"; OUTBOX.show();`, ctx);
  await new Promise((r) => setImmediate(r));
  assert.equal(area.value, "one\ntwo");
  area.value = "one\ntwo\nthree";
  await vm.runInContext(`sync()`, ctx);
  assert.deepEqual(puts, [{ base: "aa", text: "one\ntwo\nthree" }, { base: "bb", text: "two\nthree" }]);
  assert.equal(area.value, "two\nthree", "the swept line left the box; the typed one stayed");
  assert.match(box("o-said").innerHTML, /<span class="tl">waiting<\/span><span class="tv">2<\/span><span class="ts1">sent \d\d:\d\d<\/span>/, "the waiting count is a tile, when it sent under it");
});

test("Send sends the line under the cursor that typing holds back", async () => {
  const puts = [];
  ctx.fetch = async (path, opts) => {
    const ok = (status, body) => ({ ok: status < 300, status, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" });
    if (!opts || !opts.method) return ok(200, { doc: { path: "/n/outbox.md", hash: "aa", text: "one", waiting: 1 } });
    const b = JSON.parse(opts.body);
    puts.push(b);
    return ok(200, { path: "/n/outbox.md", hash: "h" + puts.length, text: b.text, waiting: 2 });
  };
  area.value = "";
  vm.runInContext(`obx.view = null; obx.wantRead = true; OUTBOX.show();`, ctx);
  await new Promise((r) => setImmediate(r));
  area.value = "one\nhalf a thou";
  area.selectionStart = area.value.length;
  doc.activeElement = area;
  await vm.runInContext(`sync()`, ctx);
  assert.equal(puts.length, 0, "the line being typed waits");
  assert.match(box("o-said").innerHTML, /The line you are on sends on Enter or Send/);
  await vm.runInContext(`send()`, ctx);
  assert.deepEqual(puts, [{ base: "aa", text: "one\nhalf a thou" }]);
  doc.activeElement = null;
});

test("Handled today is the shared table: each step says what was done, left lines stand out, and the project is a link", () => {
  const col = (key) => ({ key, sort: "", next_sort: key, next_dir: "desc", role: key === "line" ? "lead" : "" });
  const table = {
    q: "", state: "", sort: "", dir: "", total: 2, shown: 2,
    states: [{ name: "all", n: 2 }, { name: "filed", n: 1 }, { name: "left", n: 1, tone: "warn" }],
    columns: ["when", "action", "project", "id", "line", "why", "lane", "by"].map(col),
    facets: [],
    links: [{}, { project: "#projects/dodginballs" }],
  };
  const h = run("handledBody(input)", {
    table,
    rows: [
      { ts: "2026-11-05T13:40:00-08:00", action: "left", to: "", text: { role: "note", text: "maybe tidy <stuff>" }, why: { role: "note", text: "too vague" }, lane: "", by: "inbox-triage" },
      { ts: "2026-11-05T14:01:00-08:00", action: "filed", to: "dodginballs", text: { role: "note", text: "gun shot late" }, id: "db-51", lane: "agent", by: "human" },
    ],
  });
  assert.match(h, /<tr class="warn"><td class="n muted">13:40<\/td><td>left<\/td>/, "a left step is the warm row");
  assert.match(h, /maybe tidy &lt;stuff&gt;<\/td><td class="muted">too vague<\/td>/);
  assert.match(h, /14:01<\/td><td>filed<\/td><td><a class="tl" href="#projects\/dodginballs">dodginballs<\/a><\/td><td class="muted"><a class="tl" href="#projects\/rows\/db-51">db-51<\/a><\/td>/);
  assert.match(run("handledBody(input)", { rows: [], table: { ...table, total: 0, shown: 0 } }), /Nothing handled yet today\./);
  assert.match(run("handledBody(input)", { rows: [], table: { ...table, total: 2, shown: 0, q: "zzz" } }), /No row on all matches &quot;zzz&quot;\./);
});

test("Handled today reads its own route under the h view keys, never the doc's", async () => {
  const asked = [];
  ctx.fetch = async (path, opts) => {
    asked.push(path);
    return okRes(200, path.startsWith("/api/outbox/handled") ? { rows: [], table: { total: 0, shown: 0, states: [], columns: [], facets: [] } } : { doc: { path: "/n/outbox.md", hash: "aa", text: "one", waiting: 1 } });
  };
  vm.runInContext(`st.tab = "daily"; st.arg = "outbox"; st.views.daily = "hq=left&hsort=when&q=ignored"; obx.view = null; obx.wantRead = true; OUTBOX.show();`, ctx);
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  assert.ok(asked.includes("/api/outbox"), "the doc is read apart");
  assert.ok(asked.includes("/api/outbox/handled?hq=left&hsort=when"), `only the h keys travel: ${asked}`);
});

test("the tag legend is drawn from the doc's tags, escaped, and nothing when the CLI sends none", () => {
  const h = run("tagsHtml(input)", [{ tag: "#investigate", does: { role: "note", text: "a longer read-only look" } }, { tag: "<id>: <words>", does: { role: "note", text: "adds to that row" } }]);
  assert.match(h, /^<details class="o-tags"><summary class="muted">Tags<\/summary><table class="rec">/);
  assert.match(h, /<tr><td><code>#investigate<\/code><\/td><td><span class="muted">a longer read-only look<\/span><\/td><\/tr>/);
  assert.match(h, /<code>&lt;id&gt;: &lt;words&gt;<\/code>/);
  assert.equal(run("tagsHtml(input)", []), "");
  assert.equal(run("tagsHtml(input)", null), "");
});

const reset = () => vm.runInContext(`obx.view = null; obx.base = ""; obx.baseText = ""; obx.err = null; obx.savedAt = null; obx.wantRead = true; obx.flush = false;`, ctx);

test("text typed while the first read is in flight is kept after the doc it read, and saved", async () => {
  reset();
  area.value = "";
  const puts = [];
  let release;
  const gate = new Promise((r) => { release = r; });
  ctx.fetch = async (path, opts) => {
    if (!opts || !opts.method) { await gate; return okRes(200, { doc: { path: "/n/outbox.md", hash: "aa", text: "one", waiting: 1 } }); }
    const b = JSON.parse(opts.body);
    puts.push(b);
    return okRes(200, { path: "/n/outbox.md", hash: "bb", text: b.text, waiting: 2 });
  };
  const done = vm.runInContext(`st.tab = "daily"; st.arg = "outbox"; OUTBOX.show(); sync()`, ctx);
  area.value = "typed meanwhile";
  release();
  await done;
  assert.equal(area.value, "one\ntyped meanwhile", "the read does not overwrite what was typed");
  assert.deepEqual(puts, [{ base: "aa", text: "one\ntyped meanwhile" }]);
  // NEGATIVE CONTROL: an empty box simply takes the doc.
  reset();
  area.value = "";
  ctx.fetch = async (path, opts) => (opts && opts.method ? okRes(200, {}) : okRes(200, { doc: { path: "/n/outbox.md", hash: "aa", text: "one", waiting: 1 } }));
  await vm.runInContext(`sync()`, ctx);
  assert.equal(area.value, "one");
});

test("an outbox that keeps changing under three saves says so, and the text stays in the box", async () => {
  reset();
  area.value = "";
  let n = 0;
  ctx.fetch = async (path, opts) => {
    if (!opts || !opts.method) return okRes(200, { doc: { path: "/n/outbox.md", hash: "aa", text: "one", waiting: 1 } });
    n += 1;
    return okRes(409, { path: "/n/outbox.md", hash: `h${n}`, text: "one", waiting: 1 });
  };
  await vm.runInContext(`sync()`, ctx);
  area.value = "one\nmine";
  await vm.runInContext(`sync()`, ctx);
  assert.equal(n, 3, "three tries");
  assert.equal(area.value, "one\nmine");
  assert.match(box("o-said").innerHTML, /class="err">The outbox kept changing while saving/);
  vm.runInContext(`obx.err = null`, ctx);
});
