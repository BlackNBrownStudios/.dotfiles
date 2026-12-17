// Unit tests for the Home tab (.local/src/agent-web/static/home.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them into one global scope; only the DOM is a stub. The join itself is
// hub_core::home, tested in Rust; this checks how its answer is drawn.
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
// The pieces a repaint replaces while a control has focus, and what the page listens for.
const parts = {};
const on = {};
box.addEventListener = (t, f) => { (on[t] ??= []).push(f); };
// No parked ask is read here, so the Parked fold is not on the page (waiting.js parkedSection).
const doc = { getElementById: (id) => (id === "home" ? box : id === "home-parked-body" ? null : (parts[id] ??= el())), addEventListener() {}, querySelector: el, querySelectorAll: () => [] };
const reads = [];
// A search waits for typing to pause (TBL_SEARCH_MS); `typed()` is that pause.
const timers = [];
const typed = () => { for (const f of timers.splice(0)) f?.(); };
const ctx = vm.createContext({
  console,
  setTimeout: (f) => timers.push(f),
  setInterval: () => 0,
  clearInterval() {},
  clearTimeout: (i) => { timers[i - 1] = null; },
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  history: { replaceState() {} },
  location: { hash: "", pathname: "/", search: "" },
  fetch: async (path) => { reads.push(path); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/home/cards" ? cards() : path === "/api/home/chain" ? chain() : path.startsWith("/api/home") ? home() : path === "/api/briefing" ? { error: "off" } : []) }; },
});
// Every Home refresh also reads the cards (refreshCards), the chain (refreshChain) and the Parked
// fold (none parked), so a test's own fetch stub answers those reads with the fixtures and only
// has to stub the reads it is about.
const PARKED_NONE = { rows: [], table: { total: 0, shown: 0, state: "all", states: [], facets: [], columns: [], sort: "back", dir: "asc", page: 1, pages: 1, from: 0 } };
const fixed = (path) => (path === "/api/home/chain" ? chain() : path.startsWith("/api/asks/parked") ? PARKED_NONE : path === "/api/home/cards" ? cards() : undefined);
let fetchNow = ctx.fetch;
Object.defineProperty(ctx, "fetch", { get: () => fetchNow, set: (f) => {
  fetchNow = f.cards ? f : Object.assign((path, o) => (fixed(path) !== undefined ? Promise.resolve({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => fixed(path) }) : f(path, o)), { cards: true });
} });
// In the page's own order: a script that calls another at load needs it loaded first.
const page = readFileSync(new URL("../src/index.html", dir), "utf8");
const scripts = new Set(["kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "app.js", "actions.js", "table.js", "flow.js", "waiting.js", "cards.js", "home.js", "triage.js", "queue.js"]);
for (const f of [...page.matchAll(/static\/([a-z-]+\.js)/g)].map((m) => m[1]).filter((f) => scripts.has(f))) vm.runInContext(readFileSync(new URL(f === "kb-ui.js" ? "../../web-kit/kb-ui.js" : f, dir), "utf8"), ctx, { filename: f });

const now = () => Math.floor(Date.now() / 1000);
function draw(home, agents = [], opened = []) {
  ctx.input = { home, agents, opened };
  return vm.runInContext(`st.agents = input.agents; hst.data = input.home; hst.err = null; hst.open = new Set(input.opened); drawHome(); $("home").innerHTML`, ctx);
}
// Home's answer as the read layer holds it, for a test about what a read does next.
const seed = (h) => { ctx.input = h; vm.runInContext(`querySet("/api/home", input)`, ctx); };
// Proposals' table summary, and Needs you's (`ntable`) over the rows it ranks.
const table = (n) => ({ q: "", state: "", sort: "", dir: "desc", total: n, shown: n, states: [{ name: "all", n }], facets: [],
  columns: ["stream", "project", "proposal", "created", "verb"].map((key) => ({ key, sort: null, next_sort: key, next_dir: "desc" })) });
const COLS = ["rank", "kind", "project", "waited", "holds", "what"];
const ntable = (needs, o) => ({ q: "", state: "", sort: "", dir: "desc", total: needs.length, shown: needs.length,
  states: [{ name: "all", n: needs.length }], columns: COLS.map((key) => ({ key, sort: null, next_sort: key, next_dir: "desc" })), facets: [], ...o });
// Rows as the server ranks and words them (hub_core::home `NeedRow`): the kind's label, what the
// row holds, the band's "holds ..." line, what a kind of row is, and an ask row's whole record.
// The page draws these; the words themselves are tested in Rust.
const LABELS = { ask: "Question", perm: "Permission", plan: "Plan to approve", turn: "Your turn", red: "Failing", blocked: "Blocked", todo: "To do", stopped: "Stopped" };
const WHAT = { stopped: "dispatch", red: "nightly failed" };
// A need's text is a Shown note (hub_core::home `Need.text`); fixtures write the words.
const ranked = (needs) => needs.map((n, i) => {
  const holds = (n.score && n.score.holds) || (n.score && n.score.priority ? `#${n.score.priority}` : "");
  return { rank: i + 1, label: LABELS[n.need], holds, holds_line: n.score && n.score.holds ? `holds ${n.score.holds}` : holds, what: WHAT[n.need] || "",
    ...(n.kind === "ask" ? { ask: { ...shipIt, id: n.id, title: { role: "title", text: n.text }, question: { role: "note", text: n.text } } } : {}), ...n,
    text: { role: "note", text: n.text } };
});
// The one row per stream the server sends (hub_core::proposals::by_stream), from the fixture's rows.
const streamsOf = (rows) => [...new Set(rows.map((p) => p.stream))].map((stream) => {
  const of = rows.filter((p) => p.stream === stream);
  return { stream, project: of[0].project, count: of.length, newest: now() - 600, oldest: now() - 86400 };
});
// The streams table's summary (hub_core::proposals::StreamRow): the same controls over its own columns.
const stable = (n) => ({ ...table(n), columns: ["stream", "project", "newest", "oldest", "count"].map((key) => ({ key, sort: null, next_sort: key, next_dir: "desc" })) });
const home = (o = {}) => {
  const needs = ranked(o.needs || []);
  const streams = streamsOf(o.proposals || []);
  const decisions = ranked(o.decisions || []);
  return { proposals: [], proposals_head: { role: "sub", text: "" }, proposals_table: table(0), streams, streams_table: stable(streams.length), health: [], errors: [], ...o, needs, table: ntable(needs, o.table), decisions };
};
const live = (target, kind) => ({ target, short: target, session: target, project: "p", summary: target, items: [], actions: [], question: { kind, text: "Run it?" } });
const shipIt = { id: "a1", project: "p", kind: "question", question: { role: "note", text: "Ship it?" }, title: { role: "title", text: "Ship it?" }, body: "", options: ["yes", "no"], recommend: "yes", session: "x", claude_session: "", judge: "", judge_line: { role: "note", text: "" }, created: now() - 120 };
const prop = (id, o) => ({ id, stream: "dream", project: "dotfiles", title: { role: "title", text: `Keep ${id}` }, why: { role: "note", text: "said twice" }, evidence: "", verb: "queue",
  does: "agent-queue add --project dotfiles -- x", created: "2026-11-05T10:00:00Z", expires: "2026-12-05T10:00:00Z", error: null, ...o });

test("the Decide fold lists the day's decisions beside Parked, shut, and opens an answer card in place", () => {
  const decisions = [
    { kind: "ask", need: "ask", project: "p", text: "Pick a gate budget?", id: "d1", since: now() - 3900, score: { holds: "session" } },
    { kind: "ask", need: "ask", project: "q", text: "Rename the lane?", id: "d2", since: now() - 600 },
  ];
  ctx.list = cards();
  vm.runInContext("hst.cards = list; hst.cardsErr = null; askst.open = {}; pkd.data = { rows: [{ id: 'p1', project: 'dotfiles', parked_until: '2026-12-01', title: { role: 'title', text: 'later' } }], table: { total: 1, shown: 1, state: 'all', states: [], facets: [], columns: [], sort: 'back', dir: 'asc', page: 1, pages: 1, from: 1 } }", ctx);
  const html = draw(home({ decisions }));
  const fold = /<details[^>]*data-k="decide"[^>]*>[\s\S]*?<\/details>/.exec(html);
  assert.ok(fold, html);
  assert.match(fold[0], /Decide <span class="muted">2<\/span>/);
  assert.doesNotMatch(fold[0], /open/, "shut until opened");
  assert.match(fold[0], /data-need="ask:d1"><td class="n">1<\/td><td>Question<\/td><td>p<\/td>.*Pick a gate budget\?/);
  assert.match(fold[0], /data-need="ask:d2"><td class="n">2<\/td>/);
  assert.doesNotMatch(fold[0], /data-tsort/, "the fold's headers do not sort Needs you's table");
  assert.match(fold[0], /<th class="n"[^>]*data-label="rank">rank<\/th>/, "and carry no sort caret");
  assert.doesNotMatch(html.slice(0, html.indexOf('data-k="decide"')), /data-need="ask:d1"/, "a decision is not a Needs you row");
  assert.ok(html.indexOf('data-k="decide"') > -1 && html.indexOf('data-k="decide"') < html.indexOf("Parked <span"), "Decide sits beside Parked, ahead of it");
  // An opened decision draws its answer card under its row, in the fold.
  assert.match(draw(home({ decisions }), [], ["ask:d1"]), /class="jr sel" data-need="ask:d1">[\s\S]*?<tr class="wdet">/);
  // Negative control: no decision, no fold.
  assert.doesNotMatch(draw(home()), /data-k="decide"/);
  // An answer cached before the server sent `decisions` draws no fold either.
  const old = home(); delete old.decisions;
  assert.doesNotMatch(draw(old), /data-k="decide"/);
  vm.runInContext("pkd.data = null", ctx);
});

test("Needs you is the shared table: the columns, the server's chips, the rank as the order", () => {
  const html = draw(home({
    needs: [
      { kind: "ask", need: "ask", project: "p", text: "Ship it?", id: "a1", since: now() - 3900, score: { holds: "session, 2 phases" } },
      { kind: "nightly", need: "red", project: "", text: "PlayMode.Lobby red", id: "unity-core" },
    ],
    table: { shown: 2, total: 2, states: [{ name: "all", n: 2 }, { name: "Question", n: 1 }, { name: "Failing", n: 1 }] },
  }));
  assert.match(html, /<h2 class="sec" id="sec-needs">Needs you <span class="n">2<\/span><\/h2>/);
  assert.match(html, /id="home-need-q" data-tsearch placeholder="search, or kind:ask project:dotfiles -kind:red"/);
  assert.match(html, /data-ts="Question"><span class="tl">Question<\/span><span class="tv">1</);
  assert.match(html, /<th class="n"[^>]*><button class="thsort" data-tsort="rank"[^>]*>rank \^<\/button><\/th>/);
  assert.match(html, /data-tsort="waited"[^>]*>waited<\/button>/);
  const row = /<tr class="jr" data-need="ask:a1"><td class="n">1<\/td><td>Question<\/td><td>p<\/td><td class="n" title="(\d{4}-\d\d-\d\dT[^"]+Z)">1h05m<\/td><td class="wrap muted"><div class="c2" title="session, 2 phases">session, 2 phases<\/div><\/td><td class="wrap"><div class="c2" title="Ship it\?">Ship it\?<\/div><\/td><\/tr>/.exec(html);
  assert.ok(row, html);
  assert.ok(Math.abs(Date.parse(row[1]) / 1000 - (now() - 3900)) < 5, "the hover is the exact time");
  assert.match(html, /data-need="nightly:unity-core"><td class="n">2<\/td><td>Failing<\/td><td>-<\/td><td class="n">-<\/td><td class="wrap muted">-<\/td>/, "an empty cell says so");
  assert.doesNotMatch(html, /class="kb-card need/, "a card is only an opened row");
  assert.doesNotMatch(html, /ntally|nchip/);
});

test("a sort asked for marks its own header and takes the mark off the rank", () => {
  const cols = COLS.map((key) => ({ key, sort: key === "waited" ? "asc" : null, next_sort: key, next_dir: "desc" }));
  const html = draw(home({ needs: [{ kind: "ask", need: "ask", project: "p", text: "x", id: "a1" }], table: { sort: "waited", dir: "asc", columns: cols } }));
  assert.match(html, /<th class="n" aria-sort="ascending"[^>]*>.*waited \^<\/button>/);
  assert.match(html, />rank<\/button>/);
});

test("the view keeps the count of the whole list, and no match is not an all-clear", () => {
  const html = draw({ ...home(), table: ntable([], { q: "kind:ask", total: 5, shown: 0 }) });
  assert.match(html, /<h2 class="sec" id="sec-needs">Needs you <span class="n">0 of 5<\/span><\/h2>/);
  assert.match(html, /No needs match\./);
  assert.doesNotMatch(html, /Nothing waits on you/);
  assert.match(html, /id="home-need-q"[^>]*value="kind:ask"/, "the box stays, so the view can be changed back");
  const none = draw(home());
  assert.match(none, /Nothing waits on you\./);
  assert.doesNotMatch(none, /id="home-need-q"/, "an empty list has nothing to search");
});

test("an opened ask or dialog is its answer card under its row; an opened red nightly is a plain card", () => {
  const needs = [
    { kind: "ask", need: "ask", project: "p", text: "Ship it?", id: "a1", since: now() - 120 },
    { kind: "session", need: "perm", project: "p", text: "Wire the join", id: "lab/w:1", target: "lab/w:1", since: now() - 300 },
    { kind: "nightly", need: "red", project: "unity-core", text: "PlayMode.Lobby red", id: "unity-core" },
  ];
  const html = draw(home({ needs }), [live("lab/w:1", "tool")], ["ask:a1", "session:lab/w:1", "nightly:unity-core"]);
  assert.match(html, /<tr class="jr sel" data-need="ask:a1">.*<\/tr><tr class="wdet"><td colspan="6"><div class="kb-card need k-ask" data-id="a1">.*data-a="yes"/s);
  assert.match(html, /data-need="session:lab\/w:1">.*<tr class="wdet">.*need k-perm" data-t="lab\/w:1".*data-k="1"/s, html);
  assert.match(html, /need k-red.*<span class="nkind">Failing<\/span><span>unity-core<\/span><span>nightly failed<\/span><\/div><div class="ntitle">PlayMode\.Lobby red/s, "the id that only repeats the project is not shown twice");
  const shut = draw(home({ needs }), [live("lab/w:1", "tool")]);
  assert.doesNotMatch(shut, /wdet/);
});

test("a dialog's kind is the row's, as the server read it, and not worked out here", () => {
  const needs = [{ kind: "session", need: "plan", project: "p", text: "s1", id: "s1", target: "s1" }];
  const html = draw(home({ needs }), [live("s1", "tool")], ["session:s1"]);
  assert.match(html, /need k-plan.*<span class="nkind">Plan to approve<\/span>/s);
});

test("the opened record says what the row holds and how long it waited, exactly", () => {
  const score = (holds) => ({ human: true, holds, value: 1 });
  const needs = [
    { kind: "queue", need: "blocked", project: "p", text: "blocked one", id: "q1", score: score("2 queued") },
    { kind: "sheet", need: "todo", project: "p", text: "sheet row", id: "t1", score: { human: true, holds: "", priority: "high", value: 1 } },
    { kind: "stopped", need: "stopped", project: "", text: "Dispatch stopped 13h: no account has room.", id: "stopped:fleet-dispatch", since: now() - 13 * 3600 - 300 },
  ];
  const html = draw(home({ needs }), [], needs.map((n) => `${n.kind}:${n.id}`));
  assert.match(html, /<span class="nkind">Blocked<\/span>.*<span>holds 2 queued<\/span>/s);
  assert.match(html, /<td class="wrap muted"><div class="c2" title="#high">#high<\/div><\/td>/, "a long cell is clamped to two lines (ui.md rule 9)");
  assert.match(html, /<span class="nkind">To do<\/span>.*<span>#high<\/span>/s);
  assert.match(html, /need k-stopped.*<span class="nkind">Stopped<\/span><span>dispatch<\/span><span>13h05m<\/span><\/div><div class="ntitle">Dispatch stopped 13h/s, html);
  assert.doesNotMatch(html, /stopped:fleet-dispatch<\/span>/);
});

test("a need whose session is gone has no Open button; a waiting queue item opens the queue", () => {
  const needs = [
    { kind: "session", need: "turn", project: "p", text: "Stalled", id: "lab/x:1", target: "lab/x:1" },
    { kind: "queue", need: "blocked", project: "p", text: "Review the PR", id: "fix-it" },
  ];
  const html = draw(home({ needs }), [], ["session:lab/x:1", "queue:fix-it"]);
  assert.doesNotMatch(html, /data-open/);
  assert.match(html, /need k-turn.*need k-blocked.*<span class="nkind">Blocked<\/span>.*data-tab="flow">Open the queue/s);
});

// What the page does with an event on its board.
const fire = (type, target) => { for (const f of on[type]) f({ type, target }); };
const stub = (closest, dataset = {}) => ({ dataset, closest: (sel) => closest(sel) ?? null });
// A control inside Needs you's block (data-tbl="n"); one outside it is Proposals'.
const inNeeds = (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "n" } } : null);

test("a click on a row opens its record and a second click shuts it", () => {
  const needs = [{ kind: "ask", need: "ask", project: "p", text: "Ship it?", id: "a1" }];
  draw(home({ needs }));
  const row = stub((sel) => (sel.startsWith("tr.jr") ? { dataset: { need: "ask:a1" } } : null));
  fire("click", row);
  assert.match(box.innerHTML, /<tr class="wdet">.*data-id="a1"/s);
  fire("click", row);
  assert.doesNotMatch(box.innerHTML, /wdet/);
});

test("a chip, a header and the search box ask the server, and the view goes in the URL", async () => {
  const tab = vm.runInContext("st.tab", ctx);
  vm.runInContext(`st.tab = "home"; st.views.home = ""`, ctx);
  draw(home());
  const search = { dataset: { tsearch: "" }, value: "kind:ask", closest: inNeeds };
  fire("input", search);
  await new Promise(setImmediate);
  assert.ok(!reads.includes("/api/home?nq=kind%3Aask"), "a keystroke alone reads nothing");
  typed();
  const chip = stub((sel) => (sel === "[data-ts]" ? { dataset: { ts: "Question" } } : inNeeds(sel)));
  fire("click", chip);
  await new Promise(setImmediate);
  assert.equal(vm.runInContext("st.views.home", ctx), "nq=kind%3Aask&ns=Question");
  assert.ok(reads.includes("/api/home?nq=kind%3Aask"), reads.join(" "));
  assert.ok(reads.at(-1).startsWith("/api/home?nq=kind%3Aask&ns=Question"), reads.join(" "));
  ctx.input = tab;
  vm.runInContext(`st.tab = input; st.views.home = ""; hst.night = null; hst.nightErr = null`, ctx);
});

test("each table's bar changes only its own view keys: Needs you's n-prefixed, Proposals' plain", async () => {
  const tab = vm.runInContext("st.tab", ctx);
  vm.runInContext(`st.tab = "home"; st.views.home = ""`, ctx);
  draw(home({ needs: [{ kind: "ask", need: "ask", project: "p", text: "x", id: "a1" }], proposals: [prop("a1")], proposals_table: table(1) }));
  const outside = () => null;
  const sortOn = (key, near) => stub((sel) => (sel === "[data-tsort]" ? { dataset: { tsort: key, tdir: "asc" } } : near(sel)));
  const chipOn = (name, near) => stub((sel) => (sel === "[data-ts]" ? { dataset: { ts: name } } : near(sel)));
  const view = () => Object.fromEntries(new URLSearchParams(vm.runInContext("st.views.home", ctx)));
  reads.length = 0;
  fire("input", { dataset: { tsearch: "" }, value: "kind:ask", closest: inNeeds });
  typed();
  fire("click", chipOn("Question", inNeeds));
  fire("click", sortOn("waited", inNeeds));
  await new Promise(setImmediate);
  assert.deepEqual(view(), { nq: "kind:ask", ns: "Question", nsort: "waited", ndir: "asc" });
  assert.ok(reads.every((r) => !r.startsWith("/api/home/proposals")), reads.join(" "));
  fire("input", { dataset: { tsearch: "" }, value: "stream:dream", closest: outside });
  typed();
  fire("change", { dataset: { tq: "" }, value: "stream:dream project:dotfiles", closest: outside });
  fire("click", chipOn("queue", outside));
  fire("click", sortOn("created", outside));
  await new Promise(setImmediate);
  assert.deepEqual(view(), { nq: "kind:ask", ns: "Question", nsort: "waited", ndir: "asc", q: "stream:dream project:dotfiles", s: "queue", sort: "created", dir: "asc" });
  const section = reads.filter((r) => r.startsWith("/api/home/proposals"));
  assert.ok(section.length, reads.join(" "));
  for (const r of section) assert.doesNotMatch(r, /[?&]n(q|s|sort|dir)=/, "the Proposals read carries only its own keys");
  ctx.input = tab;
  vm.runInContext(`st.tab = input; st.views.home = ""; hst.night = null; hst.nightErr = null`, ctx);
});

test("a dropdown in use in one table repaints around it, and the other table whole", () => {
  const needs = [{ kind: "ask", need: "ask", project: "p", text: "Ship it?", id: "a1" }];
  const first = draw(home({ needs, proposals: [prop("a1")], proposals_table: table(1) }));
  delete parts["home-prop-body"];
  doc.activeElement = { dataset: { tsv: "" }, closest: (sel) => (sel === "#home-need-facets" ? {} : null), matches: () => false };
  ctx.input = home({ needs: [...needs, { kind: "ask", need: "ask", project: "p", text: "Second", id: "a2" }], proposals: [prop("a1")], proposals_table: table(1) });
  const again = vm.runInContext(`hst.data = input; renderHome(); $("home").innerHTML`, ctx);
  doc.activeElement = undefined;
  assert.equal(again, first);
  assert.match(parts["home-need-body"].innerHTML, /Second/);
  assert.match(parts["home-prop-body"].innerHTML, /a1/, "Proposals is repainted, so it is never left stale");
  assert.equal(typeof parts["home-need-facets"]?.innerHTML, "undefined", "the dropdown in use is left alone");
});

test("a refresh repaints around the search box in use and leaves it alone", () => {
  const needs = [{ kind: "ask", need: "ask", project: "p", text: "Ship it?", id: "a1" }];
  const first = draw(home({ needs }));
  doc.activeElement = { id: "home-need-q", dataset: {}, closest: () => null, matches: () => false };
  ctx.input = home({ needs: [...needs, { kind: "ask", need: "ask", project: "p", text: "Second", id: "a2" }] });
  const again = vm.runInContext(`hst.data = input; renderHome(); $("home").innerHTML`, ctx);
  doc.activeElement = undefined;
  assert.equal(again, first, "the board with the box in it is not repainted");
  assert.match(parts["home-need-body"].innerHTML, /Second/);
  assert.match(parts["home-need-head"].innerHTML, /Needs you/);
  assert.equal(typeof parts["home-need-tiles"].innerHTML, "string");
});

test("a reply being typed in an open card survives a refresh", () => {
  const needs = [{ kind: "ask", need: "ask", project: "p", text: "Ship it?", id: "a1" }];
  draw(home({ needs }), [], ["ask:a1"]);
  const fresh = { value: "", focus() { this.focused = true; } };
  const card = { dataset: { id: "a1" }, querySelector: () => fresh };
  doc.activeElement = { value: "half a repl", closest: (sel) => (sel === "#home .kb-card" ? card : null), matches: (sel) => sel === "[data-free]" };
  doc.querySelectorAll = () => [card];
  vm.runInContext("renderHome()", ctx);
  doc.activeElement = undefined;
  doc.querySelectorAll = () => [];
  assert.equal(fresh.value, "half a repl");
  assert.ok(fresh.focused);
  assert.match(box.innerHTML, /data-id="a1"/, "the opened row is still open after the repaint");
});

test("what could not be read is drawn as hub-core worded it", () => {
  const html = draw(home({ errors: ["Prometheus: down"] }));
  assert.match(html, /^<div class="kb-phead"><h2 class="sec">Home<\/h2><\/div><div class="cline warn">Prometheus: down<\/div>/, "the page head, then what could not be read");
});

test("an overdue verdict, not a past ETA, is what etaText draws late", () => {
  const due = now() - 7200;
  // fleet-sessions' verdict decides overdue, the one the Overdue chip counts by: a past ETA it did
  // not call overdue is drawn as an ETA, not late, on every page that draws one (etaText).
  ctx.input = { done: 1, total: 2, eta_epoch: due };
  assert.doesNotMatch(vm.runInContext("etaText(input)", ctx), /qlate/, "no page clock of its own");
  ctx.input.overdue = { phase: "phase 2/2", age_min: 90, expected_min: 40 };
  assert.match(vm.runInContext("etaText(input)", ctx), /<span class="qlate" title="[^"]*phase 2\/2 open 1h30m, expected 40m">overdue 1h30m \(ETA /);
  // A verdict with no estimate still shows, and a row overdue with no phases at all (the session
  // running another plan's phase) says so instead of a dash.
  ctx.input = { overdue: { phase: "phase 2/3", age_min: 70, expected_min: 30 } };
  assert.match(vm.runInContext("etaText(input)", ctx), />overdue 1h10m<\/span>$/);
});

test("Home has no Running section and no zero-count filler", () => {
  const html = draw(home());
  assert.doesNotMatch(html, /Running|Nothing running|home-run/);
});

test("Proposals is one row per stream with its count and ages; a click searches that stream", () => {
  const rows = [prop("a1"), prop("a2"), prop("b1", { stream: "analysis" })];
  const html = draw(home({ proposals: rows, proposals_head: { role: "sub", text: "3 from 2 streams" }, proposals_table: table(3) }));
  assert.equal((html.match(/<tr class="jr pstream/g) || []).length, 2, "two streams, two rows");
  assert.match(html, /<tr class="jr pstream" data-stream="dream"><td>dream<\/td><td>dotfiles<\/td><td class="n">10m<\/td><td class="n">1d0h<\/td><td class="n">2<\/td><\/tr>/);
  assert.match(html, /<div data-tbl="t"><div id="home-str-tiles">/, "the streams are the shared table under the t keys: a bar, tiles and sortable headers");
  assert.match(html, /<input id="home-str-q" data-tsearch/);
  assert.match(html, /data-tsort="count"/);
  assert.doesNotMatch(html, /data-accept=/, "the records open from a row, not before");
  assert.doesNotMatch(html, /home-prop-q/, "no search bar until one is asked for");
  const open = draw(home({ proposals: rows, proposals_head: { role: "sub", text: "3 from 2 streams" }, proposals_table: { ...table(3), q: "stream:=dream" } }));
  assert.match(open, /<tr class="jr pstream sel" data-stream="dream">/);
  assert.match(open, /data-accept="a1"/);
  // The row's click puts its stream in the search; a second click clears it.
  const views = [];
  ctx.views = views;
  vm.runInContext("propT.view = (v) => views.push(v)", ctx);
  const row = { dataset: { stream: "dream" } };
  const click = (q) => { vm.runInContext(`hst.data.proposals_table.q = ${JSON.stringify(q)}`, ctx); on.click.forEach((f) => f({ target: { dataset: {}, closest: (sel) => (sel === "tr.pstream" ? row : null) }, preventDefault() {} })); };
  click("");
  click("stream:=dream");
  assert.deepEqual(JSON.parse(JSON.stringify(views)), [{ q: "stream:=dream", s: "" }, { q: "", s: "" }]);
});

// Cards as hub_core::cards serializes them: a link is its href.
// hub_core::cards::Card as served: its words fields each a Shown, whatever plain words a test gives.
const shown = (role, x) => (x == null || typeof x === "object" ? x : { role, text: x });
const typedCard = (c) => ({ ...c, big: shown("note", c.big), counted: shown("note", c.counted), error: shown("note", c.error),
  parts: c.parts.map((p) => ({ ...p, label: shown("name", p.label), value: shown("note", p.value) })),
  lists: c.lists.map((l) => ({ ...l, head: shown("name", l.head), rows: l.rows.map((f) => ({ ...f, text: shown("name", f.text), sub: shown("sub", f.sub) })) })) });
const card = (tab, o = {}) => typedCard({ tab, title: tab[0].toUpperCase() + tab.slice(1), big: "3", unit: "live", tone: "ok", bar: [{ tone: "ok", n: 2 }, { tone: "bad", n: 1 }],
  parts: [{ label: "Working", value: "2", tone: "ok" }], lists: [], counted: `counted on ${tab}`, error: null, link: `#${tab}`, ...o });
// The page's cards, read from hub-core: hub_core::cards::site("work"), the cards of the work site's SECTION (Needs you, Board, Projects), here in ORDER.
const CARDS_RS = readFileSync(new URL("../../.local/src/hub-core/src/cards.rs", import.meta.url), "utf8");
const SECTION = new Map([...CARDS_RS.match(/pub const SECTION: &\[\(&str, &str\)\] = &\[([^\]]*)\]/)[1].matchAll(/\("(\w+)", "(\w+)"\)/g)].map((m) => [m[1], m[2]]));
const TABS = [...CARDS_RS.match(/pub const ORDER: &\[&str\] = &\[([^\]]*)\]/)[1].matchAll(/"(\w+)"/g)].map((m) => m[1]).filter((t) => SECTION.get(t) === "work");
const cards = () => TABS.map((t) => card(t));
const cnode = (key, label, count, extra) => ({ key, chip: label, label, count, sub: null, tone: "ok", why: null, rows: [], more: 0, to: { tab: "queue", state: key, section: "" }, ...extra });
const chain = (nodes = [cnode("backlog", "Inbox", "3"), cnode("running", "Session", "5", { sub: "2 stuck", tone: "warn", why: "2 past the stall bound", rows: ["ar-1 stalled 41m"] }), cnode("done", "Done", "7")]) => ({ nodes, stale: false, as_of: null, error: null, line: "" });
function drawCards(list, o = {}) {
  ctx.list = list;
  vm.runInContext("hst.cards = list; hst.cardsErr = null", ctx);
  return draw(home(o));
}

test("the cards lead Home, one per tab, each title opening its tab with what it counted", () => {
  const html = drawCards(cards());
  for (const t of TABS) assert.match(html, new RegExp(`<section class="kcard" data-card="${t}"><a class="kt" href="#${t}" title="counted on ${t}">`));
  assert.ok(html.indexOf("kgrid") < html.indexOf("Needs you"), html);
  assert.deepEqual([...html.matchAll(/data-card="(\w+)"/g)].map((m) => m[1]), TABS, "the page keeps the list order it is sent (the server order is held by hub_core::cards tests)");
  assert.doesNotMatch(html, /Flow|Spend|cchip warn">ci/, "the cards replace the Flow, Health and Spend lines");
  assert.match(html, /<div class="kbig ok">3<span class="ku">live<\/span><\/div>/);
  assert.match(html, /<div class="kbar"[^>]*><i class="ok" style="flex:2"><\/i><i class="bad" style="flex:1"><\/i><\/div>/);
  assert.match(html, /<a class="kp" href="#board"><span>Working<\/span><b class="ok">2<\/b><\/a>/);
});

test("a look-first row opens its record, and is pilled only when it is not ok", () => {
  const first = [{ text: "trader-x", sub: "stalled 3h", tone: "bad", link: "#sessions/trader-x" }, { text: "binks", sub: "", tone: "ok", link: null }];
  const html = drawCards([card("sessions", { lists: [{ head: "Where to look first", rows: first }] })]);
  assert.match(html, /<div class="kl"><div class="kfh">Where to look first<\/div><a class="kf" href="#sessions\/trader-x"><span><b>trader-x<\/b><small>stalled 3h<\/small><\/span><em class="bad">broken<\/em><\/a>/);
  assert.match(html, /<a class="kf" href="#sessions"><span><b>binks<\/b><\/span><\/a>/, "no record: the row opens the tab, and an ok row has no pill");
});

test("a card hub_core::cards::Card::drawn capped ends in +N more, opening its tab; one not capped has none", () => {
  const rows = [{ head: "Running", rows: [{ text: "r1", sub: "", tone: "bad", link: null }] }];
  const html = drawCards([card("queue", { lists: rows, more: 4 }), card("sessions", { lists: rows, more: 0 })]);
  assert.match(html, /data-card="queue">.*<a class="kmore" href="#queue">\+4 more -&gt;<\/a><\/section>/);
  assert.equal(html.match(/class="kmore"/g).length, 1, "a card with nothing left off has no more link");
});

test("a card whose read failed says NO DATA and why, never an all-clear", () => {
  const html = drawCards([card("alerts", { big: "-", unit: "no data", tone: "neutral", bar: [], parts: [], error: "Prometheus: down" })]);
  assert.match(html, /<div class="kbig ">-<span class="ku">no data<\/span><\/div><div class="kbar" title="no data"><i><\/i><\/div><div class="cline warn">Prometheus: down<\/div>/);
  assert.doesNotMatch(html, /kbig ok/);
});

test("the cards lead Home ahead of Needs you, and Vitals is on the Overview, not here", () => {
  ctx.list = cards();
  vm.runInContext("hst.cards = list; hst.cardsErr = null", ctx);
  const html = draw(home());
  assert.ok(html.indexOf('<div class="kgrid">') < html.indexOf('id="home-need-head"'), "the grid comes before Needs you");
  assert.doesNotMatch(draw(home({ vitals: { head: "1 of 2 off target", line: "", all_ok: false, rows: [] } })), /Vitals|home-vitals/, "Vitals moved to the kblab Overview");
  assert.doesNotMatch(html, /home-status/, "the cards are no longer folded");
});

test("cards held after a failed refresh say they are stale on the grid", () => {
  ctx.list = cards();
  vm.runInContext("hst.cards = list; hst.cardsErr = 'HTTP 502'", ctx);
  const html = draw(home());
  assert.match(html, /<div class="cline warn">cards not refreshed: HTTP 502<\/div><div class="kgrid">/);
  vm.runInContext("hst.cardsErr = null", ctx);
  assert.doesNotMatch(draw(home()), /not refreshed/, "a good refresh clears it");
});

test("Home asks for the cards as their own read, beside /api/home", async () => {
  reads.length = 0;
  const tab = vm.runInContext("st.tab", ctx);
  vm.runInContext(`st.tab = "home"`, ctx);
  await vm.runInContext("refreshHome()", ctx);
  ctx.input = tab; vm.runInContext("st.tab = input", ctx);
  assert.ok(reads.includes("/api/home/cards"), reads.join(" "));
  assert.equal(vm.runInContext("hst.cards.length", ctx), TABS.length);
  reads.length = 0;
  await vm.runInContext("refreshHome()", ctx);
  assert.equal(reads.length, 0, "off Home a write only marks its reads stale; the next show reads them");
});

test("Needs you draws the page the server sent and its pager, and a page pick asks for it", async () => {
  const needs = Array.from({ length: 6 }, (_, i) => ({ kind: "nightly", need: "red", project: "p", text: `red ${i}`, id: `r${i}` }));
  const pager = { page: 1, pages: 2, per: 6 };
  const html = draw(home({ needs, table: { total: 11, shown: 11, pager } }));
  assert.match(html, /red 5/);
  assert.match(html, /<\/table><\/div><nav class="tpager" aria-label="pages">.*rows 1-6 of 11<\/span><\/nav><\/div><\/div>/s, "the pager ends the Needs you body");
  assert.doesNotMatch(html, /data-all/);
  assert.doesNotMatch(draw(home({ needs })), /tpager/, "one page, no pager");
  const tab = vm.runInContext("st.tab", ctx);
  vm.runInContext(`st.tab = "home"; st.views.home = ""`, ctx);
  draw(home({ needs, table: { total: 11, shown: 11, pager } }));
  reads.length = 0;
  fire("click", stub((sel) => (sel === "[data-tpg]" ? { dataset: { tpg: "2" } } : inNeeds(sel))));
  await new Promise(setImmediate);
  assert.equal(vm.runInContext("st.views.home", ctx), "npg=2");
  assert.ok(reads.some((r) => r.startsWith("/api/home?npg=2")), reads.join(" "));
  ctx.input = tab;
  vm.runInContext(`st.tab = input; st.views.home = ""; hst.night = null; hst.nightErr = null`, ctx);
});

test("a Home read names the open Needs you rows, which the server keeps on the page it sends", () => {
  vm.runInContext(`st.views.home = "npg=2"; hst.open = new Set(["nightly:r9", "ask:a1"])`, ctx);
  const p = new URLSearchParams(vm.runInContext("homePath()", ctx).split("?")[1]);
  assert.deepEqual([p.get("npg"), p.get("nopen")], ["2", "nightly:r9,ask:a1"]);
  vm.runInContext(`hst.open = new Set(); hst.want = "a7"`, ctx);
  assert.equal(new URLSearchParams(vm.runInContext("homePath()", ctx).split("?")[1]).get("nopen"), "ask:a7", "an ask a link wants opened, wherever it ranks");
  vm.runInContext(`hst.want = null`, ctx);
  assert.doesNotMatch(vm.runInContext("homePath()", ctx), /nopen/);
  vm.runInContext(`st.views.home = ""`, ctx);
});

test("a retired tab name lands on its new tab, and anything unknown on the landing tab, the Overview", () => {
  const of = (n) => vm.runInContext(`tabOf(${JSON.stringify(n)})`, ctx);
  assert.equal(of("waiting"), "home");
  assert.equal(of("asks"), "home");
  assert.equal(of("queue"), "flow", "the Queue tab is the Flow tab; an old #queue lands on it");
  assert.equal(of("home"), "home");
  assert.equal(of("outbox"), "daily");
  assert.equal(of("focus"), "daily");
  assert.equal(of(""), "kblab");
  assert.equal(of("nope"), "kblab");
});

test("Proposals is one line when empty and follows Needs you", () => {
  const html = draw(home());
  assert.match(html, /Nothing proposed\./);
  assert.ok(html.indexOf("Needs you") < html.indexOf("Proposals") && html.indexOf("Proposals") !== -1, html);
  assert.doesNotMatch(html, /home-prop-q/);
});

test("a proposal row carries both actions; past one page the server's pager follows", () => {
  const rows = Array.from({ length: 6 }, (_, i) => prop(`p${i}`));
  const html = draw(home({ proposals: rows, proposals_head: { role: "sub", text: "10 from 1 stream" }, proposals_table: { ...table(10), q: "stream:=dream", pager: { page: 1, pages: 2, per: 6 } } }));
  assert.match(html, /<div id="home-prop-head"><h2 class="sec" id="sec-proposals">Proposals <span class="n">10<\/span><\/h2><\/div>/);
  assert.match(html, /data-accept="p0".*data-reject="p0"/s);
  assert.equal((html.match(/data-accept=/g) || []).length, 6);
  assert.match(html, /<div id="home-prop-body" class="tbl-body">.*<nav class="tpager" aria-label="pages">.*rows 1-6 of 10/s);
  assert.doesNotMatch(html, /\+\d+ more/);
});

test("an opened proposal says why and exactly what accept runs, and escapes it", () => {
  const p = prop("aa", { why: { role: "note", text: "<b>why</b>" }, evidence: "https://x.test/r", error: { role: "note", text: "boom" } });
  ctx.input = p.id;
  vm.runInContext("hst.prop.open = input", ctx);
  const html = draw(home({ proposals: [p], proposals_head: { role: "sub", text: "1 from 1 stream" }, proposals_table: { ...table(1), q: "stream:=dream" } }));
  vm.runInContext("hst.prop.open = null", ctx);
  assert.match(html, /Accept runs.*agent-queue add --project dotfiles -- x/s);
  assert.match(html, /&lt;b&gt;why&lt;\/b&gt;/);
  assert.match(html, /href="https:\/\/x\.test\/r"/);
  assert.match(html, /Last accept failed<\/b> boom/);
});

test("evidence that is not a web link is text, never an href", () => {
  const p = prop("aa", { evidence: "javascript:alert(1)" });
  ctx.input = p.id;
  vm.runInContext("hst.prop.open = input", ctx);
  const html = draw(home({ proposals: [p], proposals_head: { role: "sub", text: "1 from 1 stream" }, proposals_table: { ...table(1), q: "stream:=dream" } }));
  vm.runInContext("hst.prop.open = null", ctx);
  assert.doesNotMatch(html, /href="javascript/);
});

test("accept and reject post the id to their own route, and a refusal stays on the page", async () => {
  const sent = [];
  const reply = { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({}) };
  const before = ctx.fetch;
  ctx.fetch = async (path, o) => {
    if (path === "/api/briefing") return { ...reply, json: async () => ({ error: "off" }) };
    if (!path.startsWith("/api/proposals/")) return { ...reply, json: async () => home({ proposals: [prop("a1")], proposals_table: table(1) }) };
    sent.push([path, o.body]);
    return path.endsWith("/reject") ? { ok: false, status: 500, statusText: "", text: async () => "already decided" } : reply;
  };
  try {
    await vm.runInContext(`propDecide("accept", "a1")`, ctx);
    assert.equal(vm.runInContext("hst.prop.err", ctx), null);
    await vm.runInContext(`propDecide("reject", "a1")`, ctx);
  } finally { ctx.fetch = before; }
  assert.deepEqual(sent, [["/api/proposals/accept", '{"id":"a1"}'], ["/api/proposals/reject", '{"id":"a1"}']]);
  assert.match(vm.runInContext("hst.prop.err", ctx), /already decided/);
  assert.equal(vm.runInContext(`mutating("prop:a1")`, ctx), false);
  vm.runInContext("hst.prop.err = null", ctx);
});

test("a failed proposals read does not say nothing is proposed", () => {
  const html = draw(home({ proposals_failed: true, errors: ["no jq, so no proposals are shown"] }));
  assert.match(html, /not read: proposals/);
  assert.doesNotMatch(html, /Nothing proposed/);
});

const night = (o) => ({ at: now(), since: now() - 3600, since_label: { epoch: now() - 3600, text: "Thu 18:00" }, rows: [], ok_line: { role: "note", text: "all 6 areas ok" }, errors: [], ...o });
// An area's line and details are display::Shown notes, as hub_core::briefing sends them.
const note = (text, full) => ({ role: "note", text, ...(full ? { full } : {}) });
const area = (name, level, o) => ({ name, level, line: note(`${name} line`), details: [], link: "#fleet?s=failed", fix: null, ...o });
function drawNight(n) {
  ctx.input = n;
  vm.runInContext("hst.night = input; hst.nightErr = null; hst.fix = {}", ctx);
  return draw(home());
}

test("Since last night shows only what is not ok, links each row and folds the ok areas", () => {
  assert.match(drawNight(night()), /<h2 class="sec" id="sec-night">Since last night<\/h2><div class="cline muted">all 6 areas ok<\/div><div class="cline muted"><b>Since<\/b> Thu 18:00<\/div>/);
  const html = drawNight(night({
    rows: [
      area("Workers overnight", "bad", { details: [note("wave-roll failed 02:10")], fix: { project: "agent-runtime", task: "Fix it" } }),
      area("Sessions", "warn", { link: "#sessions" }),
    ],
    ok_line: note("Infra, Nightly, Delivery, Costs ok"),
    errors: ["watches: no such dir"],
  }));
  assert.match(html, /<h2 class="sec bad" id="sec-night">Since last night<\/h2><div class="cline warn">watches: no such dir<\/div>/, "a bad area hues the title");
  assert.match(html, /<a href="#fleet\?s=failed">Workers overnight<\/a> <span class="cchip bad">bad<\/span> <span title="Workers overnight line">Workers overnight line<\/span> <button class="btn sm" data-fix="Workers overnight" data-pending="fix:Workers overnight">Queue a fix<\/button><\/div><div class="cline muted"><div class="c2" title="wave-roll failed 02:10">wave-roll failed 02:10<\/div><\/div>/);
  assert.match(html, /<a href="#sessions">Sessions<\/a> <span class="cchip warn">warn<\/span> <span title="Sessions line">Sessions line<\/span> <\/div>/, "a warn row has no fix");
  assert.equal(html.match(/data-fix=/g).length, 1);
  assert.match(html, /Infra, Nightly, Delivery, Costs ok/);
  // A red one leads the sections after Needs you, ahead of Parked; the cards and the Needs
  // you head stay above it, inside the first phone screen.
  ctx.list = cards();
  vm.runInContext("hst.cards = list; hst.cardsErr = null; pkd.data = { rows: [{ id: 'p1', project: 'dotfiles', parked_until: '2026-12-01', title: { role: 'title', text: 'later' } }], table: { total: 1, shown: 1, state: 'all', states: [], facets: [], columns: [], sort: 'back', dir: 'asc', page: 1, pages: 1, from: 1 } }", ctx);
  drawNight(night({ rows: [area("Workers overnight", "bad")] }));
  const red = draw(home());
  const at = (t) => red.indexOf(t);
  assert.ok(at('<div class="kgrid">') > -1 && at('<div class="kgrid">') < at('id="home-need-head"'), "the cards, then Needs you");
  assert.ok(at('id="home-need-head"') < at('id="sec-night"') && at('id="sec-night"') < at("Parked <span"), "a red night comes after Needs you and before Parked");
  // Negative control: a night with no red area keeps its place, after Parked and before Proposals.
  const warn = drawNight(night({ rows: [area("Sessions", "warn")] }));
  assert.ok(warn.indexOf("Parked <span") > -1 && warn.indexOf("Parked <span") < warn.indexOf("Since last night") && warn.indexOf("Since last night") < warn.indexOf("Proposals"), "a warn night stays after Parked");
  vm.runInContext("pkd.data = null", ctx);
});

test("an area's cut line and each detail draw as clamped notes, the whole on hover", () => {
  const whole = "ar-1 (orbit) failed: " + "long words ".repeat(300);
  const html = drawNight(night({
    rows: [area("Delivery", "warn", { line: note("5 merged; 9 failed", "5 merged; 9 failed in full"), details: [note(whole.slice(0, 197) + "...", whole), note("and 6 more")] })],
  }));
  assert.ok(html.includes(`<div class="c2" title="${whole}">`), "the whole is the hover");
  assert.match(html, /<span title="5 merged; 9 failed in full">5 merged; 9 failed<\/span>/);
  assert.match(html, /<div class="cline muted"><div class="c2" title="and 6 more">and 6 more<\/div><\/div>/);
  assert.ok(!html.includes(whole.slice(0, 198) + " "), "no run-on is drawn as text");
  assert.equal(html.match(/<div class="cline muted"><div class="c2"/g).length, 2, "one row per detail, not one joined line");
});

test("a failed briefing read says why instead of an all-clear", () => {
  vm.runInContext("hst.night = null; hst.nightErr = 'agent-web: 502'", ctx);
  const html = draw(home());
  assert.match(html, /<h2 class="sec warn" id="sec-night">Since last night<\/h2><div class="cline warn">agent-web: 502<\/div>/);
  assert.doesNotMatch(html, /areas ok/);
  vm.runInContext("hst.nightErr = null", ctx);
});

test("Queue a fix posts the area's task to the queue once and says what it queued", async () => {
  const sent = [];
  const before = ctx.fetch;
  ctx.fetch = async (path, o) => {
    sent.push([path, o && o.body]);
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({ out: "20261107-fix-it" }) };
  };
  drawNight(night({ rows: [area("Nightly", "bad", { fix: { project: "agent-runtime", task: "Fix the nightly" } })] }));
  try {
    await vm.runInContext(`queueFix("Nightly")`, ctx);
  } finally { ctx.fetch = before; }
  assert.deepEqual(sent, [["/api/queue", '{"project":"agent-runtime","task":"Fix the nightly"}']]);
  const html = draw(home());
  assert.match(html, /<span class="muted">queued 20261107-fix-it<\/span>/);
  assert.doesNotMatch(html, /data-fix=/, "a queued fix is not offered again");
  vm.runInContext("hst.night = null; hst.fix = {}", ctx);
});

test("a fix the queue already holds shows its item, and a new window offers fixes again", async () => {
  const held = night({ rows: [area("Nightly", "bad", { fix: { project: "agent-runtime", task: "Fix the nightly", queued: "20261106-fix-nightly" } })] });
  let html = drawNight(held);
  assert.match(html, /<span class="muted">queued 20261106-fix-nightly<\/span>/);
  assert.doesNotMatch(html, /data-fix=/, "a reload or the hub TUI does not queue it twice");

  const before = ctx.fetch;
  let answer = night({ rows: [area("Nightly", "bad", { fix: { project: "agent-runtime", task: "Fix the nightly" } })] });
  ctx.fetch = async (path) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/briefing" ? answer : home()) });
  const tab = vm.runInContext("st.tab", ctx);
  try {
    vm.runInContext(`st.tab = "home"; hst.fix = { Nightly: { ok: true, text: "queued x" } }`, ctx);
    await vm.runInContext("refreshHome()", ctx);
    assert.equal(vm.runInContext("hst.fix.Nightly.text", ctx), "queued x", "the same window keeps what was queued here");
    answer = { ...answer, since: answer.since - 86400 };
    await vm.runInContext("refreshHome()", ctx);
    assert.equal(vm.runInContext("hst.fix.Nightly", ctx), undefined, "a new window forgets it");
    answer = { error: "briefing: boom" };
    await vm.runInContext("refreshHome()", ctx);
    assert.equal(vm.runInContext("hst.nightErr", ctx), "briefing: boom");
    html = draw(home());
    assert.match(html, /<div class="cline warn">briefing: boom<\/div>/);
    assert.match(html, /data-fix="Nightly"/, "the last good read stays up under a failed one");
  } finally { ctx.fetch = before; ctx.input = tab; vm.runInContext("st.tab = input", ctx); }
  vm.runInContext("hst.night = null; hst.nightErr = null; hst.fix = {}", ctx);
});

test("a search reads the Proposals section alone and lays it over the Home already held", async () => {
  const seen = [];
  const before = ctx.fetch;
  ctx.URLSearchParams = URLSearchParams;
  ctx.fetch = async (path) => {
    seen.push(path);
    const body = path.startsWith("/api/home/proposals")
      ? { proposals: [prop("b2")], proposals_head: { role: "sub", text: "2 from 1 stream" }, proposals_table: table(2) }
      : home({ needs: [{ kind: "queue", project: "p", text: "kept", id: "q1" }], proposals: [prop("a1"), prop("b2")], proposals_table: table(2) });
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body };
  };
  try {
    draw(home({ needs: [{ kind: "queue", project: "p", text: "kept", id: "q1" }], proposals: [prop("a1"), prop("b2")], proposals_table: table(2) }));
    seen.length = 0;
    await vm.runInContext(`refreshProposals()`, ctx);
  } finally { ctx.fetch = before; }
  assert.equal(seen.length, 1);
  assert.match(seen[0], /^\/api\/home\/proposals/);
  assert.deepEqual(vm.runInContext("hst.data.proposals.map((p) => p.id)", ctx), ["b2"]);
  assert.equal(vm.runInContext("hst.data.needs.length", ctx), 1, "the rest of Home is untouched");
});

test("a failed section read falls back to the full Home read, which shows the error", async () => {
  const tab = vm.runInContext("st.tab", ctx);
  vm.runInContext(`st.tab = "home"`, ctx);
  const seen = [];
  const before = ctx.fetch;
  ctx.URLSearchParams = URLSearchParams;
  ctx.fetch = async (path) => {
    seen.push(path);
    if (path === "/api/briefing") return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({ error: "briefing: off" }) };
    if (path.startsWith("/api/home/proposals")) return { ok: false, status: 502, statusText: "", text: async () => "agent-propose: boom" };
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => home({ proposals_failed: true, errors: ["agent-propose: boom, so no proposals are shown"] }) };
  };
  try {
    draw(home({ proposals: [prop("a1")], proposals_table: table(1) }));
    seen.length = 0;
    await vm.runInContext(`refreshProposals()`, ctx);
  } finally { ctx.fetch = before; ctx.input = tab; vm.runInContext("st.tab = input", ctx); }
  assert.match(seen[0], /^\/api\/home\/proposals/);
  assert.ok(seen.includes("/api/home"), seen.join());
  assert.match(vm.runInContext("$('home').innerHTML", ctx), /not read: proposals/);
});

test("a slow full read that started before a search cannot put the older rows back", async () => {
  const before = ctx.fetch;
  ctx.URLSearchParams = URLSearchParams;
  let release;
  const json = (body) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body });
  ctx.fetch = (path) => {
    if (path === "/api/briefing") return Promise.resolve(json({ error: "off" }));
    if (path.startsWith("/api/home/proposals")) return Promise.resolve(json({ proposals: [prop("new")], proposals_head: { role: "sub", text: "1 from 1 stream" }, proposals_table: table(1) }));
    return new Promise((r) => { release = () => r(json(home({ needs: [{ kind: "queue", project: "p", text: "fresh", id: "q2" }], proposals: [prop("old")], proposals_table: table(1) }))); });
  };
  const tab = vm.runInContext("st.tab", ctx);
  try {
    vm.runInContext(`st.tab = "home"`, ctx);
    seed(home({ proposals: [prop("old")], proposals_table: table(1) }));
    const full = vm.runInContext(`refreshHome()`, ctx);
    await vm.runInContext(`refreshProposals()`, ctx);
    release();
    await full;
  } finally { ctx.fetch = before; ctx.input = tab; vm.runInContext("st.tab = input", ctx); }
  assert.deepEqual(vm.runInContext("hst.data.proposals.map((p) => p.id)", ctx), ["new"]);
  assert.equal(vm.runInContext("hst.data.needs.length", ctx), 1, "the rest of the full read still lands");
});

test("after a failed proposals read the next search goes to the full read, so the recovery shows", async () => {
  const tab = vm.runInContext("st.tab", ctx);
  vm.runInContext(`st.tab = "home"`, ctx);
  const seen = [];
  const before = ctx.fetch;
  ctx.URLSearchParams = URLSearchParams;
  ctx.fetch = async (path) => {
    seen.push(path);
    const body = path === "/api/briefing" ? { error: "off" } : home({ proposals: [prop("a1")], proposals_table: table(1) });
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body };
  };
  try {
    draw(home({ proposals_failed: true, errors: ["agent-propose: boom, so no proposals are shown"] }));
    seen.length = 0;
    await vm.runInContext(`refreshProposals()`, ctx);
  } finally { ctx.fetch = before; ctx.input = tab; vm.runInContext("st.tab = input", ctx); }
  assert.ok(!seen.some((p) => p.startsWith("/api/home/proposals")), seen.join());
  assert.equal(vm.runInContext("hst.data.proposals_failed", ctx), undefined);
  assert.doesNotMatch(vm.runInContext("$('home').innerHTML", ctx), /not read: proposals/);
});

test("a row that leaves Needs you closes, so its id never comes back open", async () => {
  const before = ctx.fetch;
  const a = (id) => ({ kind: "ask", need: "ask", project: "p", text: id, id });
  let answer = home({ needs: [a("a1"), a("a2")] });
  ctx.fetch = async (path) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/briefing" ? { error: "off" } : answer) });
  ctx.URLSearchParams = URLSearchParams;
  const tab = vm.runInContext("st.tab", ctx);
  try {
    vm.runInContext(`st.tab = "home"; hst.open = new Set(["ask:a1", "ask:a2"])`, ctx);
    answer = home({ needs: [a("a2")] });
    await vm.runInContext("refreshHome()", ctx);
    assert.equal(vm.runInContext("JSON.stringify([...hst.open])", ctx), '["ask:a2"]');
  } finally { ctx.fetch = before; ctx.input = tab; vm.runInContext("st.tab = input; hst.open = new Set()", ctx); }
});

test("an opened sheet row closes from its card: a refresh keeps the form, the row is read fresh by id, then the board's write", async () => {
  const sheet = (id) => ({ kind: "sheet", need: "todo", project: "p", text: "sheet row", id, score: { human: true, holds: "", priority: "urgent", value: 1 } });
  const needs = [sheet("t-1"), sheet("a row with no id")];
  const html = draw(home({ needs }), [], ["sheet:t-1", "sheet:a row with no id"]);
  assert.match(html, /data-close="t-1" data-closeproj="p".*data-closehow.*data-free data-closewhy.*data-closego data-pending="close:t-1">Close/s);
  assert.match(html, /href="#projects\/all">Open the board/);
  assert.equal((html.match(/data-closego/g) || []).length, 1);
  // What was picked and typed is Home's state, so the next draw shows it again.
  vm.runInContext(`hst.close["t-1"] = { how: "done:proof", why: "pr:9" }`, ctx);
  assert.match(draw(home({ needs }), [], ["sheet:t-1"]), /value="done:proof" selected.*value="pr:9"/s);
  const sent = [];
  const reply = (body) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body });
  const row = { id: "t-1", project: "p", state: "open", profile: "personal", lane: "human", raw: "- [ ] sheet row #urgent" };
  const before = ctx.fetch;
  let rows = [row, { ...row, project: "other" }];
  ctx.fetch = async (path, o) => {
    if (path.startsWith("/api/board?")) { sent.push(["read", path]); return reply({ rows }); }
    if (path === "/api/board") { sent.push(["write", JSON.parse(o.body)]); return reply({ out: "dropped" }); }
    return reply(path === "/api/briefing" ? { error: "off" } : home({ needs }));
  };
  const close = () => vm.runInContext(`closeSheetRow("t-1", "p")`, ctx);
  try {
    vm.runInContext(`hst.close["t-1"] = { how: "drop:why", why: " " }`, ctx);
    await close();
    assert.equal(vm.runInContext(`hst.close["t-1"].err`, ctx), "Say why it is dropped.");
    assert.equal(sent.length, 0);
    vm.runInContext(`hst.close["t-1"] = { how: "drop:why", why: "stale" }`, ctx);
    await close();
    assert.deepEqual(sent, [["read", "/api/board?q=id%3A%3Dt-1"],
      ["write", { verb: "drop", why: "stale", profile: "personal", project: "p", lane: "human", raw: "- [ ] sheet row #urgent" }]]);
    assert.equal(vm.runInContext(`"t-1" in hst.close`, ctx), false);
    rows = [{ ...row, state: "done" }];
    vm.runInContext(`hst.close["t-1"] = { how: "done:proof", why: "pr:9" }`, ctx);
    await close();
    assert.match(vm.runInContext(`hst.close["t-1"].err`, ctx), /t-1 is not open on the p sheet any more/);
    assert.equal(vm.runInContext(`mutating("close:t-1")`, ctx), false);
    assert.equal(sent.filter(([k]) => k === "write").length, 1);
  } finally { ctx.fetch = before; vm.runInContext(`hst.close = {}`, ctx); }
});

test("a page's #home/ask/<id> opens that ask's answer card, and one no longer waiting says so", async () => {
  const before = ctx.fetch;
  const a = (id) => ({ kind: "ask", need: "ask", project: "p", text: id, id });
  const answer = home({ needs: [a("a1"), a("a2")] });
  ctx.fetch = async (path) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/briefing" ? { error: "off" } : answer) });
  ctx.URLSearchParams = URLSearchParams;
  const pick = doc.querySelector, picked = [];
  ctx.CSS = { escape: (s) => s.replace(/[:"\\]/g, "\\$&") };
  doc.querySelector = (sel) => (sel.startsWith("#home tr") ? { scrollIntoView: (o) => picked.push([sel, o.block]) } : pick(sel));
  try {
    vm.runInContext(`st.tab = "home"; st.arg = "ask/a2"; hst.open = new Set(); takeAskArg()`, ctx);
    assert.equal(vm.runInContext("st.arg", ctx), "", "the link is taken once");
    await vm.runInContext("refreshHome()", ctx);
    assert.equal(vm.runInContext("JSON.stringify([...hst.open])", ctx), '["ask:a2"]');
    assert.deepEqual(picked, [['#home tr[data-need="ask\\:a2"]', "center"]], "and scrolls its row into view, once");
    assert.equal(vm.runInContext("hst.scroll", ctx), null);
    assert.doesNotMatch(vm.runInContext("needsHead(hst.data.table)", ctx), /no longer waits/);
    // A link to a decision opens it inside the Decide fold, which opens with it.
    const withDecision = home({ needs: [a("a1")], decisions: [a("d9")] });
    ctx.fetch = async (path) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/briefing" ? { error: "off" } : withDecision) });
    vm.runInContext(`askst.open = {}; hst.open = new Set(); st.arg = "ask/d9"; takeAskArg()`, ctx);
    await vm.runInContext("refreshHome()", ctx);
    assert.equal(vm.runInContext("JSON.stringify([[...hst.open], askst.open.decide, hst.gone])", ctx), '[["ask:d9"],true,null]');
    assert.equal(vm.runInContext("hst.unfold", ctx), false, "the fold is marked open once, after the paint");
    ctx.fetch = async (path) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/briefing" ? { error: "off" } : answer) });
    vm.runInContext(`askst.open = {}; st.arg = "ask/gone1"; takeAskArg()`, ctx);
    await vm.runInContext("refreshHome()", ctx);
    assert.match(vm.runInContext("needsHead(hst.data.table)", ctx), /Ask gone1 no longer waits on you: it was answered or withdrawn\./);
    vm.runInContext(`takeAskArg()`, ctx);
    assert.doesNotMatch(vm.runInContext("needsHead(hst.data.table)", ctx), /no longer waits/, "Home shown again without a link drops the note");
    vm.runInContext(`st.views.home = "nq=kind:turn&ns=x&nsort=waited"; st.arg = "ask/a1"; takeAskArg()`, ctx);
    assert.equal(vm.runInContext("st.views.home", ctx), "nsort=waited", "the link clears the Needs you search and chip that could hide it");
    // A read already running when the link came cannot rule on it; the next one does.
    let release, n = 0;
    ctx.fetch = async (path) => {
      if (path.startsWith("/api/home") && n++ === 0) await new Promise((r) => { release = r; });
      return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/briefing" ? { error: "off" } : path.startsWith("/api/home") && n === 1 ? home({ needs: [] }) : answer) };
    };
    vm.runInContext(`hst.open = new Set(); hst.want = null; st.arg = ""`, ctx);
    const first = vm.runInContext("refreshHome()", ctx);
    vm.runInContext(`st.arg = "ask/a2"; takeAskArg(); refreshHome()`, ctx);
    while (!release) await new Promise((r) => setImmediate(r));
    release(); await first;
    while (vm.runInContext("hst.want", ctx)) await new Promise((r) => setImmediate(r));
    assert.equal(vm.runInContext("hst.gone", ctx), null, "the stale read did not call a waiting ask gone");
    assert.equal(vm.runInContext("JSON.stringify([...hst.open])", ctx), '["ask:a2"]');
    // Nor can a fresh answer held from before the link, even one read for that ask: the show draws
    // it and reads again.
    vm.runInContext(`hst.open = new Set(); hst.gone = null; st.views.home = ""; hst.want = "a1"; held = homePath(); hst.want = null`, ctx);
    ctx.input = home({ needs: [] });
    vm.runInContext(`querySet(held, input)`, ctx);
    ctx.fetch = async (path) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/briefing" ? { error: "off" } : answer) });
    vm.runInContext(`st.arg = "ask/a1"`, ctx);
    const shown = vm.runInContext("TABS.home.show()", ctx);
    assert.equal(vm.runInContext("hst.gone", ctx), null, "the held answer did not call the ask gone");
    await shown;
    assert.equal(vm.runInContext("JSON.stringify([...hst.open])", ctx), '["ask:a1"]', "the read after the link opens it");
  } finally { ctx.fetch = before; doc.querySelector = pick; delete ctx.CSS; vm.runInContext(`hst.open = new Set(); hst.want = null; hst.gone = null; st.tab = "home"; st.arg = ""; st.views.home = ""`, ctx); }
});

test("a reopened Home draws what this browser kept at once, says how old it is, and the read replaces it", async () => {
  const store = new Map(), before = ctx.fetch, KEY = vm.runInContext("KEPT_PRE", ctx) + "/api/home";
  ctx.URLSearchParams = URLSearchParams;
  ctx.localStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k) };
  const ask = (text) => home({ needs: [{ kind: "ask", need: "ask", project: "p", text, id: text }] });
  const json = (h) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => h });
  const aged = (ms) => store.set(KEY, JSON.stringify({ ...JSON.parse(store.get(KEY)), at: Date.now() - ms }));
  // The page opened again: memory is empty, the browser's store is not.
  const reopen = () => vm.runInContext(`QUERY.clear(); hst.data = null; hst.cards = null; hst.night = null; hst.kept = {}`, ctx);
  const html = () => vm.runInContext(`$("home").innerHTML`, ctx);
  let release = null;
  try {
    vm.runInContext(`st.tab = "home"; st.views.home = ""; hst.data = null; hst.kept = {}`, ctx);
    ctx.fetch = async (path) => json(path === "/api/briefing" ? { error: "off" } : ask("Kept ask"));
    await vm.runInContext("refreshHome()", ctx);
    assert.ok(store.has(KEY), "a read is kept");
    aged(180e3);
    reopen();
    ctx.fetch = async (path) => {
      if (path === "/api/home") await new Promise((r) => { release = r; });
      return json(path === "/api/briefing" ? { error: "off" } : ask("Fresh ask"));
    };
    const read = vm.runInContext("TABS.home.show()", ctx);
    assert.match(html(), /Kept ask/, "drawn before any read lands");
    assert.match(html(), /Showing Home as read 3m ago, reading it now\./);
    assert.notEqual(vm.runInContext(`$("home").inert`, ctx), true, "a kept Home takes clicks");
    while (!release) await new Promise((r) => setImmediate(r));
    release(); await read;
    assert.match(html(), /Fresh ask/);
    assert.doesNotMatch(html(), /Showing Home as read/, "the read replaced it, so no age is shown");
    // A kept Home whose read failed says how old it is, and no longer that a read is running.
    aged(60e3);
    reopen();
    ctx.fetch = async (path) => (path === "/api/home" ? { ok: false, status: 502, statusText: "", text: async () => "down" } : json(path === "/api/briefing" ? { error: "off" } : ask("x")));
    await vm.runInContext("TABS.home.show()", ctx);
    assert.match(html(), /Fresh ask/, "a failed read keeps what was drawn");
    assert.match(html(), /Showing Home as read 1m ago\.</);
    assert.match(html(), /down/, "and says why");
    // A search is another path: the kept answer is not drawn for it.
    reopen();
    ctx.fetch = async () => new Promise(() => {});
    vm.runInContext(`st.views.home = "nq=x"; TABS.home.show()`, ctx);
    assert.equal(vm.runInContext("hst.data", ctx), null);
  } finally { ctx.fetch = before; delete ctx.localStorage; vm.runInContext(`QUERY.clear(); hst.data = null; hst.err = null; hst.kept = {}; st.views.home = ""`, ctx); }
});

test("a hold's and a budget stop's opened card carry the control their text names, which runs its table action after an ask", async () => {
  const needs = [
    { kind: "hold", need: "blocked", project: "", text: "Hold dispatch, 2h: deploy.", id: "hold:dispatch", since: now() - 60 },
    { kind: "budget", need: "blocked", project: "", text: "claude-a stopped at its daily budget.", id: "budget:claude-a", since: now() - 60 },
    { kind: "red", need: "red", project: "", text: "x is red", id: "red:x" },
  ];
  const html = draw(home({ needs }), [], ["hold:hold:dispatch", "budget:budget:claude-a", "red:red:x"]);
  assert.match(html, /data-nact="hold:hold:dispatch" data-nkind="hold" data-ntarget="dispatch"><button class="btn sm" data-nask data-pending="need:hold:hold:dispatch">Release<\/button>/);
  assert.match(html, /data-nact="budget:budget:claude-a" data-nkind="budget" data-ntarget="claude-a"><input data-free data-nusd[^>]*><button class="btn sm" data-nask data-pending="need:budget:budget:claude-a">Raise today<\/button>/);
  assert.equal(html.split("data-nact=").length, 3, "no other kind has one");
  const asked = [], was = ctx.fetch;
  ctx.fetch = Object.assign(async (path, init) => { if (init?.body === undefined) return was(path, init); asked.push([path, init.body]); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({ action: "x", output: "" }) }; }, { cards: true });
  const click = (nact, kind, target, hit) => { ctx.box = { dataset: { nact, nkind: kind, ntarget: target } }; ctx.t = { closest: (sel) => (sel === hit ? {} : null) }; vm.runInContext("needActClick(box, t)", ctx); };
  click("hold:hold:dispatch", "hold", "dispatch", "[data-nask]");
  assert.deepEqual(asked, [], "the first click only asks");
  assert.equal(vm.runInContext("hst.act['hold:hold:dispatch'].ask", ctx), true);
  click("budget:budget:claude-a", "budget", "claude-a", "[data-nask]");
  assert.match(vm.runInContext("hst.act['budget:budget:claude-a'].err", ctx), /Give the dollars/, "a budget with no amount is refused here");
  vm.runInContext("hst.act['budget:budget:claude-a'].usd = '2.50'", ctx);
  click("budget:budget:claude-a", "budget", "claude-a", "[data-nask]");
  click("budget:budget:claude-a", "budget", "claude-a", "[data-nyes]");
  click("hold:hold:dispatch", "hold", "dispatch", "[data-nyes]");
  await vm.runInContext("Promise.resolve()", ctx);
  assert.deepEqual(asked.sort(), [
    ["/api/action/budget-raise", JSON.stringify({ target: "claude-a", usd: "2.50", confirm: true })],
    ["/api/action/hold-release", JSON.stringify({ target: "dispatch", confirm: true })],
  ].sort());
  await vm.runInContext("refreshHome()", ctx);
  ctx.fetch = was;
  vm.runInContext("hst.act = {}", ctx);
  reads.length = 0;
});

test("Home's head strip draws the chain's nodes with their counts, links and the worst one's words", async () => {
  const html = vm.runInContext(`hst.chain = input.chain; hst.chainErr = null; chainHtml(hst.chain)`, Object.assign(ctx, { input: { chain: chain() } }));
  assert.match(html, /<b>3<\/b> Inbox/);
  assert.match(html, /class="cnode warn" data-chain="running"/);
  assert.match(html, /<b>5<\/b> Session <span class="csub">\(2 stuck\)<\/span>/);
  assert.match(html, /Session: 2 past the stall bound ar-1 stalled 41m/);
  assert.match(html, /href="[^"]*\?s=running" class="cnode warn"/);
});

test("an unread node reads - and the strip says the chain could not be read, never 0", async () => {
  const unread = chain([cnode("backlog", "Inbox", null, { tone: "bad", why: "not read" })]);
  const html = vm.runInContext(`chainHtml(input.chain)`, Object.assign(ctx, { input: { chain: unread } }));
  assert.match(html, /<b>-<\/b> Inbox/);
  assert.match(html, /Inbox: not read/);
  const none = vm.runInContext(`hst.chainErr = "chain: 500"; chainHtml(null)`, ctx);
  assert.match(none, /chain: 500/);
});

test("a failed chain read keeps the last strip up and says it is the last read", async () => {
  const html = vm.runInContext(`hst.chainErr = "chain: 500"; chainHtml(input.chain)`, Object.assign(ctx, { input: { chain: chain() } }));
  assert.match(html, /<b>3<\/b> Inbox/);
  assert.match(html, /chain: 500, showing the last read/);
  const calm = vm.runInContext(`hst.chainErr = null; chainHtml(input.chain)`, ctx);
  assert.ok(!calm.includes("showing the last read"));
});

test("a refused budget raise keeps its armed confirm and the dollars typed, and says why", async () => {
  const was = ctx.fetch;
  ctx.fetch = Object.assign(async (path, init) => (init?.body === undefined ? was(path, init)
    : { ok: false, status: 400, statusText: "Bad Request", headers: { get: () => "text/plain" }, text: async () => "budget-raise: over the cap" }), { cards: true });
  try {
    vm.runInContext("hst.act['budget:budget:claude-a'] = { usd: '2.50', ask: true }", ctx);
    await vm.runInContext("runNeedAction('budget:budget:claude-a', 'budget', 'claude-a')", ctx);
    const a = vm.runInContext("hst.act['budget:budget:claude-a']", ctx);
    assert.match(a.err, /over the cap/);
    assert.equal(vm.runInContext(`mutating("need:budget:budget:claude-a")`, ctx), false);
    assert.equal(a.ask, true, "the armed confirm stays, so Yes sends again");
    assert.equal(a.usd, "2.50");
  } finally { ctx.fetch = was; vm.runInContext("hst.act = {}", ctx); reads.length = 0; }
});
