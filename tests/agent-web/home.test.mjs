// Unit tests for the Home tab (.local/src/agent-web/static/home.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them into one global scope; only the DOM is a stub. The join and the page are
// hub_core::home and home_view, tested in Rust; this checks how page.js draws it and what Home wires.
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
  CSS: { escape: (s) => s.replace(/[:"\\]/g, "\\$&") },
  history: { replaceState() {} },
  location: { hash: "", pathname: "/", search: "" },
  fetch: async (path) => { reads.push(path); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path.startsWith("/api/home/proposals") ? propAnswer({ proposals: [] }) : path.startsWith("/api/home") ? home() : path === "/api/briefing" ? { error: "off" } : path.startsWith("/api/opening") ? OPENING_NONE : []) }; },
});
// Every Home refresh also reads the Parked fold (none parked) and Work's opening (no figures, no
// cards), so a test's own fetch stub answers those reads with the fixture and only has to stub the
// reads it is about.
const PARKED_NONE = { rows: [], table: { total: 0, shown: 0, state: "all", states: [], facets: [], columns: [], sort: "back", dir: "asc", page: 1, pages: 1, from: 0 } };
const OPENING_NONE = { strip: [], sections: [] };
const fixed = (path) => (path.startsWith("/api/asks/parked") ? PARKED_NONE : path.startsWith("/api/opening") ? OPENING_NONE : undefined);
let fetchNow = ctx.fetch;
Object.defineProperty(ctx, "fetch", { get: () => fetchNow, set: (f) => {
  fetchNow = f.whole ? f : Object.assign((path, o) => (fixed(path) !== undefined ? Promise.resolve({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => fixed(path) }) : f(path, o)), { whole: true });
} });
// In the page's own order: a script that calls another at load needs it loaded first.
const page = readFileSync(new URL("../src/index.html", dir), "utf8");
const scripts = new Set(["kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "app.js", "actions.js", "table.js", "flow.js", "waiting.js", "cards.js", "opening.js", "home.js", "triage.js", "page.js", "queue.js"]);
for (const f of [...page.matchAll(/static\/([a-z-]+\.js)/g)].map((m) => m[1]).filter((f) => scripts.has(f))) vm.runInContext(readFileSync(new URL(f === "kb-ui.js" ? "../../web-kit/kb-ui.js" : f, dir), "utf8"), ctx, { filename: f });

const now = () => Math.floor(Date.now() / 1000);
function draw(home, agents = [], opened = []) {
  ctx.input = { home, agents, opened };
  return vm.runInContext(`st.agents = input.agents; hst.data = input.home; hst.err = null; hst.open = new Set(input.opened); drawWorkHome(); $("home").innerHTML`, ctx);
}
// Home's answer as the read layer holds it, for a test about what a read does next.
const seed = (h) => { ctx.input = h; vm.runInContext(`querySet("/api/home", input)`, ctx); };
// Home's answer as /api/home sends it: the raw rows an opened card reads, and `page`, the sections
// hub_core::home_view describes, built here the way it builds them (its words are tested in Rust).
const note = (text, full) => ({ role: "note", text, ...(full ? { full } : {}) });
const sum = (n, keys, o) => ({ q: "", state: "", sort: "", dir: "desc", total: n, shown: n, states: [{ name: "all", n }], facets: [],
  columns: keys.map((key) => ({ key, sort: null, next_sort: key, next_dir: "desc" })), ...o });
const col = (key, o = {}) => ({ key, name: o.name || key, ...o });
const NEED_COLS = [col("rank", { num: true }), col("kind"), col("project"), col("waited", { num: true }), col("holds", { clamp: true }), col("what", { flex: 40, lead: true })];
const LABELS = { ask: "Question", perm: "Permission", plan: "Plan to approve", turn: "Your turn", red: "Failing", blocked: "Blocked", todo: "To do", stopped: "Stopped" };
const WHAT = { stopped: "dispatch", red: "nightly failed" };
const ago = (t) => (t ? `${Math.floor((now() - t) / 3600)}h${String(Math.floor(((now() - t) % 3600) / 60)).padStart(2, "0")}m` : "-");
// Rows as hub_core::home ranks and words them; a need's text is a Shown note.
const ranked = (needs) => needs.map((n, i) => {
  const holds = (n.score && n.score.holds) || (n.score && n.score.priority ? `#${n.score.priority}` : "");
  return { rank: i + 1, label: LABELS[n.need], holds, holds_line: n.score && n.score.holds ? `holds ${n.score.holds}` : holds, what: WHAT[n.need] || "",
    ...(n.kind === "ask" ? { ask: { ...shipIt, id: n.id, title: { role: "title", text: n.text }, question: { role: "note", text: n.text } } } : {}), ...n,
    text: { role: "note", text: n.text } };
});
const needRow = (n) => ({ key: `${n.kind}:${n.id}`, cells: [{ v: String(n.rank) }, { v: (n.score && !n.score.human ? "~" : "") + n.label, ...(n.score ? {} : { tone: "bad" }) },
  { v: n.project || "-" }, { v: ago(n.since) }, { v: n.holds || "-", tone: "dim" }, { v: n.text.text }] });
const count = (v) => (v.shown === v.total ? String(v.total) : `${v.shown} of ${v.total}`);
const head = (name, o) => ({ name: { role: "title", text: name }, tone: "plain", ...o });
const STREAM_COLS = [col("stream", { lead: true, flex: 12 }), col("project"), col("newest", { num: true }), col("oldest", { num: true }), col("count", { num: true, named: true })];
const PROP_COLS = [col("stream"), col("project"), col("proposal", { flex: 20 }), col("created", { name: "age", num: true }), col("verb", { name: "action" })];
// The one row per stream the server sends (hub_core::proposals::by_stream), from the fixture's rows.
const streamsOf = (rows) => [...new Set(rows.map((p) => p.stream))].map((stream) => ({ stream, project: rows.find((p) => p.stream === stream).project, count: rows.filter((p) => p.stream === stream).length }));
// Proposals (home_view::proposals): one row per stream, and the records when `records` (their view) is given.
function propSection(o, rows) {
  const h = head("Proposals", { tone: o.proposals_failed ? "warn" : "plain", ...(o.proposals_head?.text ? { count: o.proposals_head.text } : {}) });
  const streams = streamsOf(rows);
  if (!streams.length) return { id: "proposals", head: { ...h, says: note(o.proposals_failed ? "not read: proposals, see above" : "Nothing proposed.") }, parts: [] };
  const open = /^stream:=(\S+)$/.exec(o.records?.q || "")?.[1];
  const parts = [{ kind: "table", pre: "t", id: "home-str", hint: "search, or project:dotfiles", view: sum(streams.length, STREAM_COLS.map((c) => c.key)), cols: STREAM_COLS,
    rows: streams.map((s) => ({ key: s.stream, ...(s.stream === open ? { kind: "sel" } : {}), cells: [{ v: s.stream }, { v: s.project }, { v: "10m" }, { v: "1d0h" }, { v: String(s.count) }] })), empty: note("No stream matches.") }];
  if (o.records) parts.push({ kind: "table", pre: "", id: "home-prop", hint: "search, or stream:dream project:dotfiles", view: sum(rows.length, PROP_COLS.map((c) => c.key), o.records), cols: PROP_COLS,
    rows: rows.map((p) => ({ key: p.id, cells: [{ v: p.stream }, { v: p.project }, { v: p.title.text, ...(p.error ? { more: [{ text: note("accept failed"), tone: "warn" }] } : {}) },
      { v: "1d", tip: note(p.created) }, { v: p.verb, ctl: { ctl: "prop", target: p.id, sole: true } }] })), empty: note("No proposal matches.") });
  return { id: "proposals", head: h, parts };
}
const home = (o = {}) => {
  const needs = ranked(o.needs || []), decisions = ranked(o.decisions || []), proposals = o.proposals || [];
  const view = sum(needs.length, NEED_COLS.map((c) => c.key), o.table);
  const page = [
    { id: "errors", parts: (o.errors || []).map((e) => ({ kind: "line", runs: [{ text: note(e), tone: "warn" }] })) },
    { id: "needs", parts: [{ kind: "table", pre: "n", id: "home-need", hint: "search, or kind:ask project:dotfiles -kind:red", head: head("Needs you", view.total ? { count: count(view) } : {}),
      view, cols: NEED_COLS, rows: needs.map(needRow), empty: note(view.total ? "No needs match." : "Nothing waits on you.") }] },
    ...(decisions.length ? [{ id: "decide", head: head("Decide", { count: String(decisions.length) }), parts: [{ kind: "table", pre: "", id: "home-decide", hint: "", cols: NEED_COLS, rows: decisions.map(needRow) }] }] : []),
    propSection(o, proposals),
  ];
  return { health: [], errors: [], proposals_head: note(""), ...o, needs, decisions, proposals, page };
};
// /api/home/proposals: the records and their section.
const propAnswer = (o) => ({ proposals: o.proposals, section: propSection(o, o.proposals) });
const live = (target, kind) => ({ target, short: target, session: target, project: "p", summary: target, items: [], actions: [], question: { kind, text: "Run it?" } });
const shipIt = { id: "a1", project: "p", kind: "question", question: { role: "note", text: "Ship it?" }, title: { role: "title", text: "Ship it?" }, body: "", options: ["yes", "no"], recommend: "yes", session: "x", claude_session: "", judge: "", judge_line: { role: "note", text: "" }, created: now() - 120 };
const prop = (id, o) => ({ id, stream: "dream", project: "dotfiles", title: { role: "title", text: `Keep ${id}` }, why: { role: "note", text: "said twice" }, evidence: "", verb: "queue",
  does: "agent-queue add --project dotfiles -- x", created: "2026-11-05T10:00:00Z", expires: "2026-12-05T10:00:00Z", error: null, ...o });
const PARKED_ONE = "pkd.data = { rows: [{ id: 'p1', project: 'dotfiles', parked_until: '2026-12-01', title: { role: 'title', text: 'later' } }], table: { total: 1, shown: 1, state: 'all', states: [], facets: [], columns: [], sort: 'back', dir: 'asc', page: 1, pages: 1, from: 1 } }";

test("Work's Home is the opening frame: the nine figures, Needs you as its lead, Work's cards, then Decide and Proposals", () => {
  const card = { tab: "projects", title: "Projects", big: { role: "title", text: "4" }, unit: "", tone: "ok", bar: [], parts: [], lists: [], link: "#projects", counted: { role: "note", text: "" } };
  ctx.input = { strip: [{ label: { role: "title", text: "Needs you" }, value: { role: "title", text: "2" }, hue: "c-other", tone: "ok", href: "#home", sub: [] }], sections: [{ site: "work", title: "Work", cards: [card] }] };
  vm.runInContext("openingStates.work.page = input; openingStates.work.pageErr = null", ctx);
  const decisions = [{ kind: "ask", need: "ask", project: "p", text: "Pick one?", id: "d1", since: now() - 60 }];
  const html = draw(home({ decisions }));
  const at = (re) => { const m = re.exec(html); assert.ok(m, `${re} not on Home: ${html}`); return m.index; };
  const strip = at(/class="kb-tiles kb-opening"/), needs = at(/Needs you/), cards = at(/data-card="projects"/), decide = at(/data-k="decide"/), props = at(/Proposals/);
  assert.ok(strip < needs && needs < cards && cards < decide && decide < props, `order: strip ${strip}, needs ${needs}, cards ${cards}, decide ${decide}, proposals ${props}`);
  assert.equal(html.match(/class="kb-tiles kb-opening"/g).length, 1, "one figure row");
  vm.runInContext("openingStates.work.page = null", ctx);
});

test("the Decide fold lists the day's decisions beside Parked, shut, and opens an answer card in place", () => {
  const decisions = [
    { kind: "ask", need: "ask", project: "p", text: "Pick a gate budget?", id: "d1", since: now() - 3900, score: { human: true, holds: "session" } },
    { kind: "ask", need: "ask", project: "q", text: "Rename the lane?", id: "d2", since: now() - 600 },
  ];
  vm.runInContext(`askst.open = {}; ${PARKED_ONE}`, ctx);
  const html = draw(home({ decisions }));
  const fold = /<details[^>]*data-k="decide"[^>]*>[\s\S]*?<\/details>/.exec(html);
  assert.ok(fold, html);
  assert.match(fold[0], /Decide <span class="muted">2<\/span>/);
  assert.doesNotMatch(fold[0], /open/, "shut until opened");
  assert.match(fold[0], /data-key="ask:d1"><td class="n">1<\/td><td>Question<\/td><td>p<\/td>.*Pick a gate budget\?/);
  assert.match(fold[0], /data-key="ask:d2"><td class="n">2<\/td>/);
  assert.doesNotMatch(fold[0], /data-tsort/, "the fold's headers do not sort Needs you's table");
  assert.doesNotMatch(html.slice(0, html.indexOf('data-k="decide"')), /data-key="ask:d1"/, "a decision is not a Needs you row");
  assert.ok(html.indexOf('data-k="decide"') > -1 && html.indexOf('data-k="decide"') < html.indexOf("Parked <span"), "Decide sits beside Parked, ahead of it");
  assert.match(draw(home({ decisions }), [], ["ask:d1"]), /data-key="ask:d1">[\s\S]*?<tr class="wdet">/, "an opened decision draws its answer card under its row");
  assert.doesNotMatch(draw(home()), /data-k="decide"/, "no decision, no fold");
  vm.runInContext("pkd.data = null", ctx);
});

test("Needs you is the shared table: its head, the server's chips, the rank as the order", () => {
  const html = draw(home({
    needs: [
      { kind: "ask", need: "ask", project: "p", text: "Ship it?", id: "a1", since: now() - 3900, score: { human: true, holds: "session, 2 phases" } },
      { kind: "nightly", need: "red", project: "", text: "PlayMode.Lobby red", id: "unity-core" },
    ],
    table: { states: [{ name: "all", n: 2 }, { name: "Question", n: 1 }, { name: "Failing", n: 1 }] },
  }));
  assert.match(html, /Needs you <span class="n">2<\/span><\/h3>/);
  assert.match(html, /id="home-need-q" data-tsearch placeholder="search, or kind:ask project:dotfiles -kind:red"/);
  assert.match(html, /<button class="" data-ts="Question">Question <span class="n">1<\/span><\/button>/);
  assert.match(html, /data-tsort="waited"[^>]*>waited<\/button>/);
  assert.match(html, /<tr class="click" data-key="ask:a1"><td class="n">1<\/td><td>Question<\/td><td>p<\/td><td class="n">1h05m<\/td><td class="wrap muted"><div class="c2" title="session, 2 phases">session, 2 phases<\/div><\/td><td class="wrap">Ship it\?<\/td><\/tr>/);
  assert.match(html, /data-key="nightly:unity-core"><td class="n">2<\/td><td class="bad">Failing<\/td><td>-<\/td><td class="n">-<\/td><td class="wrap muted">-<\/td>/, "an empty cell says so; a condition is red");
  assert.doesNotMatch(html, /class="kb-card need/, "a card is only an opened row");
});

test("the view keeps the count of the whole list, and no match is not an all-clear", () => {
  const html = draw(home({ table: { q: "kind:ask", total: 5, shown: 0 } }));
  assert.match(html, /Needs you <span class="n">0 of 5<\/span>/);
  assert.match(html, /No row on all matches/);
  assert.doesNotMatch(html, /Nothing waits on you/);
  assert.match(html, /id="home-need-q"[^>]*value="kind:ask"/, "the box stays, so the view can be changed back");
  assert.match(draw(home()), /Nothing waits on you\./);
});

test("an opened ask or dialog is its answer card under its row; an opened red nightly is a plain card", () => {
  const needs = [
    { kind: "ask", need: "ask", project: "p", text: "Ship it?", id: "a1", since: now() - 120 },
    { kind: "session", need: "perm", project: "p", text: "Wire the join", id: "lab/w:1", target: "lab/w:1", since: now() - 300 },
    { kind: "nightly", need: "red", project: "unity-core", text: "PlayMode.Lobby red", id: "unity-core" },
  ];
  const html = draw(home({ needs }), [live("lab/w:1", "tool")], ["ask:a1", "session:lab/w:1", "nightly:unity-core"]);
  assert.match(html, /data-key="ask:a1">.*?<\/tr><tr class="wdet"><td colspan="6"><div class="kb-card need k-ask" data-id="a1">.*data-a="yes"/s);
  assert.match(html, /data-key="session:lab\/w:1">.*<tr class="wdet">.*need k-perm" data-t="lab\/w:1".*data-k="1"/s);
  assert.match(html, /need k-red.*<span class="nkind">Failing<\/span><span>unity-core<\/span><span>nightly failed<\/span><\/div><div class="ntitle">PlayMode\.Lobby red/s, "the id that only repeats the project is not shown twice");
  assert.doesNotMatch(draw(home({ needs }), [live("lab/w:1", "tool")]), /wdet/);
});

test("a dialog's kind is the row's, as the server read it, and not worked out here", () => {
  const needs = [{ kind: "session", need: "plan", project: "p", text: "s1", id: "s1", target: "s1" }];
  assert.match(draw(home({ needs }), [live("s1", "tool")], ["session:s1"]), /need k-plan.*<span class="nkind">Plan to approve<\/span>/s);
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
  assert.match(html, /<span class="nkind">To do<\/span>.*<span>#high<\/span>/s);
  assert.match(html, /need k-stopped.*<span class="nkind">Stopped<\/span><span>dispatch<\/span><span>13h05m<\/span><\/div><div class="ntitle">Dispatch stopped 13h/s);
  assert.doesNotMatch(html, /stopped:fleet-dispatch<\/span>/);
  assert.match(html, /<tr class="sel click" data-key="queue:q1">.*?<td class="wrap muted"><div class="c2" title="2 queued">2 queued<\/div><\/td>/s, "an opened row is picked and its holds muted and clamped");
  const shut = draw(home({ needs }));
  assert.match(shut, /<tr class="click" data-key="queue:q1">/, "a shut one is not");
});

test("a need whose session is gone has no Open button, and no queue item is a need of its own", () => {
  const needs = [{ kind: "session", need: "turn", project: "p", text: "Stalled", id: "lab/x:1", target: "lab/x:1" }];
  const html = draw(home({ needs }), [], ["session:lab/x:1"]);
  assert.doesNotMatch(html, /data-open/);
  assert.match(html, /need k-turn/);
  assert.doesNotMatch(draw(home({ needs: [{ kind: "queue", need: "blocked", project: "p", text: "Review the PR", id: "fix-it" }] }), [], ["queue:fix-it"]), /Open the queue/);
});

// What the page does with an event on its board.
const fire = (type, target) => { for (const f of on[type]) f({ type, target }); };
const stub = (closest, dataset = {}) => ({ dataset, closest: (sel) => closest(sel) ?? null });
// A control inside Needs you's block (data-tbl="n"); one outside it is Proposals'.
const inNeeds = (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "n" } } : null);
// A click on the row keyed `key` inside the block whose prefix is `tbl`.
const rowClick = (key, tbl) => {
  const row = { dataset: { key }, closest: () => ({ dataset: { tbl } }) };
  fire("click", stub((sel) => (sel === "tr[data-key]" ? row : null)));
};

test("a click on a row opens its record and a second click shuts it", () => {
  draw(home({ needs: [{ kind: "ask", need: "ask", project: "p", text: "Ship it?", id: "a1" }] }));
  rowClick("ask:a1", "n");
  assert.match(box.innerHTML, /<tr class="wdet">.*data-id="a1"/s);
  rowClick("ask:a1", "n");
  assert.doesNotMatch(box.innerHTML, /wdet/);
});

test("a chip and the search box ask the server, and the view goes in the URL", async () => {
  const tab = vm.runInContext("st.tab", ctx);
  vm.runInContext(`st.tab = "home"; st.views.home = ""`, ctx);
  draw(home());
  fire("input", { dataset: { tsearch: "" }, value: "kind:ask", closest: inNeeds });
  await new Promise(setImmediate);
  assert.ok(!reads.includes("/api/home?nq=kind%3Aask"), "a keystroke alone reads nothing");
  typed();
  fire("click", stub((sel) => (sel === "[data-ts]" ? { dataset: { ts: "Question" } } : inNeeds(sel))));
  await new Promise(setImmediate);
  assert.equal(vm.runInContext("st.views.home", ctx), "nq=kind%3Aask&ns=Question");
  assert.ok(reads.at(-1).startsWith("/api/home?nq=kind%3Aask&ns=Question"), reads.join(" "));
  ctx.input = tab;
  vm.runInContext(`st.tab = input; st.views.home = ""; hst.night = null; hst.nightErr = null`, ctx);
});

test("each table's bar changes only its own view keys: Needs you's n-prefixed, Proposals' plain", async () => {
  const tab = vm.runInContext("st.tab", ctx);
  vm.runInContext(`st.tab = "home"; st.views.home = ""`, ctx);
  draw(home({ needs: [{ kind: "ask", need: "ask", project: "p", text: "x", id: "a1" }], proposals: [prop("a1")], records: {} }));
  const outside = (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "" } } : null);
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
  fire("click", chipOn("queue", outside));
  fire("click", sortOn("created", outside));
  await new Promise(setImmediate);
  assert.deepEqual(view(), { nq: "kind:ask", ns: "Question", nsort: "waited", ndir: "asc", q: "stream:dream", s: "queue", sort: "created", dir: "asc" });
  const section = reads.filter((r) => r.startsWith("/api/home/proposals"));
  assert.ok(section.length, reads.join(" "));
  for (const r of section) assert.doesNotMatch(r, /[?&]n(q|s|sort|dir)=/, "the Proposals read carries only its own keys");
  ctx.input = tab;
  vm.runInContext(`st.tab = input; st.views.home = ""; hst.night = null; hst.nightErr = null`, ctx);
});

test("a dropdown in use in one table repaints around it, and the other tables whole", () => {
  const needs = [{ kind: "ask", need: "ask", project: "p", text: "Ship it?", id: "a1" }];
  const first = draw(home({ needs, proposals: [prop("a1")], records: {} }));
  delete parts["home-prop-body"];
  doc.activeElement = { dataset: { tsv: "" }, closest: (sel) => (sel === "#home-need-facets" ? {} : null), matches: () => false };
  ctx.input = home({ needs: [...needs, { kind: "ask", need: "ask", project: "p", text: "Second", id: "a2" }], proposals: [prop("a1")], records: {} });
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
  assert.match(html, /^<div class="kb-phead"><h2 class="sec">Home<\/h2><\/div><div class="kb-tiles kb-opening"><\/div><div id="sec-errors"><div class="cline cbody"><span class="warn">Prometheus: down<\/span><\/div><\/div>/, "the page head, then what could not be read");
});

test("an overdue verdict, not a past ETA, is what etaText draws late", () => {
  const due = now() - 7200;
  ctx.input = { done: 1, total: 2, eta_epoch: due };
  assert.doesNotMatch(vm.runInContext("etaText(input)", ctx), /qlate/, "no page clock of its own");
  ctx.input.overdue = { phase: "phase 2/2", age_min: 90, expected_min: 40 };
  assert.match(vm.runInContext("etaText(input)", ctx), /<span class="qlate" title="[^"]*phase 2\/2 open 1h30m, expected 40m">overdue 1h30m \(ETA /);
  ctx.input = { overdue: { phase: "phase 2/3", age_min: 70, expected_min: 30 } };
  assert.match(vm.runInContext("etaText(input)", ctx), />overdue 1h10m<\/span>$/);
});

test("Home has no Running section and no zero-count filler", () => {
  assert.doesNotMatch(draw(home()), /Running|Nothing running|home-run/);
});

test("Proposals is one row per stream with its count; a click searches that stream", async () => {
  const rows = [prop("a1"), prop("a2"), prop("b1", { stream: "analysis" })];
  const html = draw(home({ proposals: rows, proposals_head: note("3 from 2 streams") }));
  assert.equal((html.match(/<tr class="click" data-key="(dream|analysis)"/g) || []).length, 2, "two streams, two rows");
  assert.match(html, /data-key="dream"><td class="wrap">dream<\/td><td>dotfiles<\/td><td class="n">10m<\/td><td class="n">1d0h<\/td><td class="n">2<\/td><\/tr>/);
  assert.match(html, /<div data-tbl="t">/, "the streams are the shared table under the t keys");
  assert.match(html, /<input id="home-str-q" data-tsearch/);
  assert.doesNotMatch(html, /data-accept=/, "the records open from a row, not before");
  const open = draw(home({ proposals: rows, records: { q: "stream:=dream" } }));
  assert.match(open, /<tr class="sel click" data-key="dream">/);
  assert.match(open, /data-accept="a1"/);
  // The row's click puts its stream in the search; a second click clears it.
  const tab = vm.runInContext("st.tab", ctx);
  vm.runInContext(`st.tab = "home"; st.views.home = ""`, ctx);
  rowClick("dream", "t");
  assert.equal(vm.runInContext("st.views.home", ctx), "q=stream%3A%3Ddream");
  rowClick("dream", "t");
  assert.equal(vm.runInContext("st.views.home", ctx), "");
  await new Promise(setImmediate);
  ctx.input = tab;
  vm.runInContext(`st.tab = input; st.views.home = ""`, ctx);
});

test("Home's cards are Work's opening read: Needs you leads under the figures, and Vitals is Agents'", async () => {
  const html = draw(home({ vitals: { head: "1 of 2 off target", line: "", all_ok: false, rows: [] } }));
  assert.ok(html.includes(">Needs you"), html);
  assert.doesNotMatch(html, /Vitals|home-vitals|sec-vitals/);
  const row = html.indexOf("kb-opening");
  assert.ok(row > -1, html);
  assert.doesNotMatch(html.slice(row, html.indexOf(">Needs you")), /<h2|<section|<table/, "nothing sits between the figures and Needs you");
  const tab = vm.runInContext("st.tab", ctx);
  reads.length = 0;
  vm.runInContext(`st.tab = "home"`, ctx);
  await vm.runInContext("refreshHome()", ctx);
  ctx.input = tab; vm.runInContext("st.tab = input", ctx);
  const read = reads.map((p) => p.split("?")[0]);
  assert.ok(read.includes("/api/home"), read.join(" "));
  assert.ok(reads.includes("/api/opening?site=work"), reads.join(" "));
  assert.deepEqual(read.filter((p) => !["/api/home", "/api/briefing", "/api/asks/parked", "/api/opening"].includes(p)), [], "Home reads its own three and Work's opening, no card of its own");
  // Off Home on a tab that reads none of Home's keys (the Overview reads /api/opening too, and
  // re-reads it when a write here marks it stale).
  reads.length = 0;
  vm.runInContext(`st.tab = "none"`, ctx);
  await vm.runInContext("refreshHome()", ctx);
  ctx.input = tab; vm.runInContext("st.tab = input", ctx);
  assert.equal(reads.length, 0, "off Home a write only marks its reads stale; the next show reads them");
});

test("Needs you draws the page the server sent and its pager, and a page pick asks for it", async () => {
  const needs = Array.from({ length: 6 }, (_, i) => ({ kind: "nightly", need: "red", project: "p", text: `red ${i}`, id: `r${i}` }));
  const pager = { page: 1, pages: 2, per: 6 };
  const html = draw(home({ needs, table: { total: 11, shown: 11, pager } }));
  assert.match(html, /red 5/);
  assert.match(html, /<nav class="tpager" aria-label="pages">.*rows 1-6 of 11<\/span><\/nav>/s);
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
  const html = draw(home({ proposals: rows, proposals_head: note("10 from 1 stream"), records: { q: "stream:=dream", total: 10, shown: 10, pager: { page: 1, pages: 2, per: 6 } } }));
  assert.match(html, /<h2 class="sec" id="sec-proposals">Proposals <span class="n">10 from 1 stream<\/span><\/h2>/);
  assert.match(html, /data-accept="p0".*data-reject="p0"/s);
  assert.equal((html.match(/data-accept=/g) || []).length, 6);
  assert.match(html, /<div id="home-prop-body" class="tbl-body">.*<nav class="tpager" aria-label="pages">.*rows 1-6 of 10/s);
});

test("an opened proposal says why and exactly what accept runs, and escapes it", () => {
  const p = prop("aa", { why: { role: "note", text: "<b>why</b>" }, evidence: "https://x.test/r", error: { role: "note", text: "boom" } });
  vm.runInContext(`hst.prop.open = "aa"`, ctx);
  const html = draw(home({ proposals: [p], records: { q: "stream:=dream" } }));
  vm.runInContext("hst.prop.open = null", ctx);
  assert.match(html, /Accept runs.*agent-queue add --project dotfiles -- x/s);
  assert.match(html, /&lt;b&gt;why&lt;\/b&gt;/);
  assert.match(html, /href="https:\/\/x\.test\/r"/);
  assert.match(html, /Last accept failed<\/b> boom/);
  assert.match(html, /<span class="warn">accept failed<\/span>/, "the row says its accept failed");
});

test("evidence that is not a web link is text, never an href", () => {
  vm.runInContext(`hst.prop.open = "aa"`, ctx);
  const html = draw(home({ proposals: [prop("aa", { evidence: "javascript:alert(1)" })], records: { q: "stream:=dream" } }));
  vm.runInContext("hst.prop.open = null", ctx);
  assert.match(html, /Evidence/);
  assert.doesNotMatch(html, /href="javascript/);
});

test("a click on a record opens it and a second shuts it", () => {
  draw(home({ proposals: [prop("aa")], records: { q: "stream:=dream" } }));
  rowClick("aa", "");
  assert.match(box.innerHTML, /Accept runs/);
  rowClick("aa", "");
  assert.doesNotMatch(box.innerHTML, /Accept runs/);
});

test("accept and reject post the id to their own route, and a refusal stays on the page", async () => {
  const sent = [];
  const reply = { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({}) };
  const before = ctx.fetch;
  ctx.fetch = async (path, o) => {
    if (path === "/api/briefing") return { ...reply, json: async () => ({ error: "off" }) };
    if (!path.startsWith("/api/action/proposal-")) return { ...reply, json: async () => home({ proposals: [prop("a1")] }) };
    sent.push([path, o.body]);
    return path.endsWith("proposal-reject") ? { ok: false, status: 500, statusText: "", text: async () => "already decided" } : reply;
  };
  try {
    await vm.runInContext(`propDecide("accept", "a1")`, ctx);
    assert.equal(vm.runInContext("hst.prop.err", ctx), null);
    await vm.runInContext(`propDecide("reject", "a1")`, ctx);
  } finally { ctx.fetch = before; }
  assert.deepEqual(sent, [["/api/action/proposal-accept", '{"target":"a1"}'], ["/api/action/proposal-reject", '{"target":"a1"}']]);
  assert.match(vm.runInContext("hst.prop.err", ctx), /already decided/);
  assert.equal(vm.runInContext(`mutating("prop:a1")`, ctx), false);
  vm.runInContext("hst.prop.err = null", ctx);
});

test("a failed proposals read does not say nothing is proposed", () => {
  const html = draw(home({ proposals_failed: true, errors: ["no jq, so no proposals are shown"] }));
  assert.match(html, /not read: proposals/);
  assert.doesNotMatch(html, /Nothing proposed/);
});

// Since last night as /api/briefing sends it: the night's fields and `page`, its section
// (home_view::night), built here the way it builds it.
const area = (name, level, o) => ({ name, level, line: note(`${name} line`), details: [], link: "#fleet?s=failed", fix: null, ...o });
function night(o = {}) {
  const n = { at: now(), since: now() - 3600, since_label: { epoch: now() - 3600, text: "Thu 18:00" }, rows: [], ok_line: note("all 6 areas ok"), errors: [], ...o };
  const bad = n.rows.some((r) => r.level === "bad");
  const parts = n.errors.map((e) => ({ kind: "line", runs: [{ text: note(e), tone: "warn" }] }));
  if (n.rows.length) parts.push({ kind: "table", pre: "", id: "home-night", hint: "", cols: [col("area", { lead: true }), col("state", { name: "level", pill: true }), col("what", { flex: 20 }), col("fix"), col("details", { clamp: true })],
    rows: n.rows.map((r) => ({ cells: [{ v: r.name, href: r.link }, { v: r.level, tone: r.level }, { v: r.line.text },
      r.fix ? (r.fix.queued ? { v: `queued ${r.fix.queued}`, tone: "dim" } : { v: "queue a fix", ctl: { ctl: "fix", target: r.name, sole: true } }) : { v: "" },
      { v: r.details.map((d) => d.text).join("; ") }] })) });
  if (n.ok_line.text) parts.push({ kind: "line", runs: [{ text: n.ok_line, tone: "dim" }] });
  return { ...n, page: [{ id: "night", head: head("Since last night", { tone: bad ? "bad" : n.rows.length || n.errors.length ? "warn" : "plain", says: note(`since ${n.since_label.text}`) }), parts }] };
}
function drawNight(n) {
  ctx.input = n;
  vm.runInContext("hst.night = input; hst.nightErr = null; hst.fix = {}", ctx);
  return draw(home());
}

test("Since last night shows only what is not ok, links each row and folds the ok areas", () => {
  assert.match(drawNight(night()), /<h2 class="sec" id="sec-night">Since last night<\/h2><div class="cline muted">since Thu 18:00<\/div><div class="cline"><span class="muted">all 6 areas ok<\/span><\/div>/);
  const html = drawNight(night({
    rows: [
      area("Workers overnight", "bad", { details: [note("wave-roll failed 02:10")], fix: { project: "agent-runtime", task: "Fix it" } }),
      area("Sessions", "warn", { link: "#sessions" }),
    ],
    ok_line: note("Infra, Nightly, Delivery, Costs ok"),
    errors: ["watches: no such dir"],
  }));
  assert.match(html, /<h2 class="sec bad" id="sec-night">Since last night<\/h2><div class="cline bad">since Thu 18:00<\/div><div class="cline cbody"><span class="warn">watches: no such dir<\/span><\/div>/, "a bad area hues the title");
  assert.match(html, /<td><a href="#fleet\?s=failed">Workers overnight<\/a><\/td><td><span class="cchip state bad">Bad<\/span><\/td><td class="wrap">Workers overnight line<\/td><td><button class="btn sm" data-fix="Workers overnight" data-pending="fix:Workers overnight">Queue a fix<\/button><\/td><td class="wrap"><div class="c2" title="wave-roll failed 02:10">wave-roll failed 02:10<\/div><\/td>/);
  assert.match(html, /<td><a href="#sessions">Sessions<\/a><\/td><td><span class="cchip state warn">Warn<\/span><\/td><td class="wrap">Sessions line<\/td><td><\/td><td class="wrap"><\/td>/, "a warn row has no fix");
  assert.equal(html.match(/data-fix=/g).length, 1);
  assert.match(html, /Infra, Nightly, Delivery, Costs ok/);
  // A red one leads the sections after Needs you, ahead of Parked.
  vm.runInContext(PARKED_ONE, ctx);
  const red = drawNight(night({ rows: [area("Workers overnight", "bad")] }));
  const at = (t) => red.indexOf(t);
  assert.ok(at(">Needs you") < at('id="sec-night"') && at('id="sec-night"') < at("Parked <span"), "a red night comes after Needs you and before Parked");
  const warn = drawNight(night({ rows: [area("Sessions", "warn")] }));
  assert.ok(warn.indexOf("Parked <span") > -1 && warn.indexOf("Parked <span") < warn.indexOf("Since last night") && warn.indexOf("Since last night") < warn.indexOf("Proposals"), "a warn night stays after Parked");
  vm.runInContext("pkd.data = null", ctx);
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
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({ output: "20261107-fix-it" }) };
  };
  drawNight(night({ rows: [area("Nightly", "bad", { fix: { project: "agent-runtime", task: "Fix the nightly" } })] }));
  try {
    await vm.runInContext(`queueFix("Nightly")`, ctx);
  } finally { ctx.fetch = before; }
  assert.deepEqual(sent, [["/api/action/item-add", '{"project":"agent-runtime","task":"Fix the nightly"}']]);
  const html = draw(home());
  assert.match(html, /<span class="muted">queued 20261107-fix-it<\/span>/);
  assert.doesNotMatch(html, /data-fix=/, "a queued fix is not offered again");
  vm.runInContext("hst.night = null; hst.fix = {}", ctx);
});

test("a fix the queue already holds shows its item, and a new window offers fixes again", async () => {
  let html = drawNight(night({ rows: [area("Nightly", "bad", { fix: { project: "agent-runtime", task: "Fix the nightly", queued: "20261106-fix-nightly" } })] }));
  assert.match(html, /queued 20261106-fix-nightly/);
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
    const body = path.startsWith("/api/home/proposals") ? propAnswer({ proposals: [prop("b2")], records: { q: "b2" } })
      : home({ needs: [{ kind: "queue", project: "p", text: "kept", id: "q1" }], proposals: [prop("a1"), prop("b2")] });
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body };
  };
  try {
    draw(home({ needs: [{ kind: "queue", project: "p", text: "kept", id: "q1" }], proposals: [prop("a1"), prop("b2")] }));
    seen.length = 0;
    await vm.runInContext(`refreshProposals()`, ctx);
  } finally { ctx.fetch = before; }
  assert.equal(seen.length, 1);
  assert.match(seen[0], /^\/api\/home\/proposals/);
  assert.deepEqual(vm.runInContext("hst.data.proposals.map((p) => p.id)", ctx), ["b2"]);
  assert.equal(vm.runInContext("hst.data.page.find((s) => s.id === 'proposals').parts[1].rows[0].key", ctx), "b2", "the section is the one read");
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
    draw(home({ proposals: [prop("a1")] }));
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
    if (path.startsWith("/api/home/proposals")) return Promise.resolve(json(propAnswer({ proposals: [prop("new")] })));
    return new Promise((r) => { release = () => r(json(home({ needs: [{ kind: "queue", project: "p", text: "fresh", id: "q2" }], proposals: [prop("old")] }))); });
  };
  const tab = vm.runInContext("st.tab", ctx);
  try {
    vm.runInContext(`st.tab = "home"`, ctx);
    seed(home({ proposals: [prop("old")] }));
    const full = vm.runInContext(`refreshHome()`, ctx);
    await vm.runInContext(`refreshProposals()`, ctx);
    release();
    await full;
  } finally { ctx.fetch = before; ctx.input = tab; vm.runInContext("st.tab = input", ctx); }
  assert.deepEqual(vm.runInContext("hst.data.proposals.map((p) => p.id)", ctx), ["new"]);
  assert.equal(vm.runInContext("hst.data.page.find((s) => s.id === 'proposals').parts[0].rows.length", ctx), 1, "and the section the search read");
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
    const body = path === "/api/briefing" ? { error: "off" } : home({ proposals: [prop("a1")] });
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
  assert.match(html, /href="#tasks">Open Tasks/);
  assert.equal((html.match(/data-closego/g) || []).length, 1);
  // What was picked and typed is Home's state, so the next draw shows it again.
  vm.runInContext(`hst.close["t-1"] = { how: "done:proof", why: "pr:9" }`, ctx);
  assert.match(draw(home({ needs }), [], ["sheet:t-1"]), /value="done:proof" selected.*value="pr:9"/s);
  const sent = [];
  const reply = (body) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body });
  const row = { id: "t-1", project: "p", state: "open", profile: "personal", owner: "human", raw: "- [ ] sheet row #urgent" };
  const before = ctx.fetch;
  let rows = [row, { ...row, project: "other" }];
  ctx.fetch = async (path, o) => {
    if (path.startsWith("/api/board?")) { sent.push(["read", path]); return reply({ rows }); }
    if (path === "/api/action/board-write") { sent.push(["write", JSON.parse(o.body)]); return reply({ output: "dropped" }); }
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
      ["write", { verb: "drop", why: "stale", profile: "personal", project: "p", owner: "human", raw: "- [ ] sheet row #urgent" }]]);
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
  doc.querySelector = (sel) => (sel.startsWith("#home tr") ? { scrollIntoView: (o) => picked.push([sel, o.block]) } : pick(sel));
  try {
    vm.runInContext(`st.tab = "home"; st.arg = "ask/a2"; hst.open = new Set(); takeAskArg()`, ctx);
    assert.equal(vm.runInContext("st.arg", ctx), "", "the link is taken once");
    await vm.runInContext("refreshHome()", ctx);
    assert.equal(vm.runInContext("JSON.stringify([...hst.open])", ctx), '["ask:a2"]');
    assert.deepEqual(picked, [['#home tr[data-key="ask\\:a2"]', "center"]], "and scrolls its row into view, once");
    assert.equal(vm.runInContext("hst.scroll", ctx), null);
    assert.doesNotMatch(vm.runInContext("drawWorkHome(); $('home').innerHTML", ctx), /no longer waits/);
    // Dispatch lower-cases the ids a row waits on, so the board's link finds a mixed-case ask.
    const mixed = home({ needs: [a("aB3")] });
    ctx.fetch = async (path) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (path === "/api/briefing" ? { error: "off" } : mixed) });
    vm.runInContext(`hst.open = new Set(); st.arg = "ask/ab3"; takeAskArg()`, ctx);
    await vm.runInContext("refreshHome()", ctx);
    assert.equal(vm.runInContext("JSON.stringify([[...hst.open], hst.gone])", ctx), '[["ask:aB3"],null]');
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
    assert.match(vm.runInContext("drawWorkHome(); $('home').innerHTML", ctx), /Ask gone1 no longer waits on you: it was answered or withdrawn\./);
    vm.runInContext(`takeAskArg()`, ctx);
    assert.doesNotMatch(vm.runInContext("drawWorkHome(); $('home').innerHTML", ctx), /no longer waits/, "Home shown again without a link drops the note");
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
  } finally { ctx.fetch = before; doc.querySelector = pick; vm.runInContext(`hst.open = new Set(); hst.want = null; hst.gone = null; st.tab = "home"; st.arg = ""; st.views.home = ""`, ctx); }
});

test("a reopened Home draws what this browser kept at once, says how old it is, and the read replaces it", async () => {
  const store = new Map(), before = ctx.fetch, KEY = vm.runInContext("KEPT_PRE", ctx) + "/api/home";
  ctx.URLSearchParams = URLSearchParams;
  ctx.localStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k) };
  const ask = (text) => home({ needs: [{ kind: "ask", need: "ask", project: "p", text, id: text }] });
  const json = (h) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => h });
  const aged = (ms) => store.set(KEY, JSON.stringify({ ...JSON.parse(store.get(KEY)), at: Date.now() - ms }));
  // The page opened again: memory is empty, the browser's store is not.
  const reopen = () => vm.runInContext(`QUERY.clear(); hst.data = null; hst.night = null; hst.kept = {}`, ctx);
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

// hub_core::action_table's two rows a Needs you card carries, as GET /api/action lists them.
const NEED_ROWS = [
  { name: "hold-release", label: "Release", describe: "end the hold", confirm: "once", on: "hold", params: [{ name: "target", kind: "word", required: true }] },
  { name: "budget-raise", label: "Raise today", describe: "lift the budget", confirm: "once", on: "runner", params: [{ name: "target", kind: "word", required: true }, { name: "usd", kind: "number", required: true }] },
];
const HOLD_BAR = "need:hold:hold:dispatch", BUDGET_BAR = "need:budget:budget:claude-a";
const HELD_NEED = { kind: "hold", need: "blocked", project: "", text: "Hold dispatch, 2h: deploy.", id: "hold:dispatch", since: now() - 60 };
const BUDGET_NEED = { kind: "budget", need: "blocked", project: "", text: "claude-a stopped at its daily budget.", id: "budget:claude-a", since: now() - 60 };
const press = (key, d) => vm.runInContext(`abPress(${JSON.stringify(key)}, ${JSON.stringify(d)})`, ctx);
// `f` with the two rows read, both needs listed by every read of Home, and each write answered by
// `answer`; what was posted is its argument.
async function withBars(answer, f) {
  const was = ctx.fetch, asked = [];
  // The page's own read of the rows (none here) lands first, so it cannot replace these.
  await vm.runInContext("AB.read", ctx);
  ctx.needRows = NEED_ROWS;
  ctx.fetch = Object.assign(async (path, init) => { if (path.startsWith("/api/home")) return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => home({ needs: [HELD_NEED, BUDGET_NEED] }) }; if (init?.body === undefined) return was(path, init); asked.push([path, JSON.parse(init.body)]); return answer; }, { whole: true });
  const clean = "AB.bars = {}; AB.armed = {}; AB.vals = {}; AB.msg = {}";
  vm.runInContext(`AB.rows = needRows; ${clean}`, ctx);
  try { await f(asked); } finally { ctx.fetch = was; vm.runInContext(`AB.rows = null; ${clean}`, ctx); reads.length = 0; }
}
const settle = () => new Promise((r) => setImmediate(r));

test("a hold's and a budget stop's opened card carry the action bar their text names, which posts its row after an ask", () => withBars(
  { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({ action: "x", output: "" }) }, async (asked) => {
    const needs = [HELD_NEED, BUDGET_NEED, { kind: "red", need: "red", project: "", text: "x is red", id: "red:x" }];
    const shown = () => draw(home({ needs }), [], ["hold:hold:dispatch", "budget:budget:claude-a", "red:red:x"]);
    const html = shown();
    assert.match(html, /data-abar="need:hold:hold:dispatch"><button class="btn sm" data-abn="hold-release"[^>]*>Release<\/button>/);
    assert.match(html, /data-abar="need:budget:budget:claude-a"><button class="btn sm" data-abn="budget-raise"[^>]*>Raise today<\/button>/);
    assert.equal(html.split("data-abar=").length, 3, "no other kind has one");
    press(HOLD_BAR, { abn: "hold-release" });
    press(BUDGET_BAR, { abn: "budget-raise" });
    assert.deepEqual(asked, [], "the first press only asks");
    assert.match(shown(), /data-abin="usd" inputmode="decimal"[^>]*> <button class="btn sm" data-abgo[^>]* disabled>Yes, raise today/, "no Yes before the dollars are typed");
    press(BUDGET_BAR, { abgo: "" });
    assert.deepEqual(asked, [], "a budget with no amount is refused here");
    vm.runInContext(`AB.vals["${BUDGET_BAR}"] = { usd: " 2.50 " }`, ctx);
    press(BUDGET_BAR, { abgo: "" });
    press(HOLD_BAR, { abgo: "" });
    await settle();
    assert.deepEqual(asked, [["/api/action/budget-raise", { confirm: true, target: "claude-a", usd: "2.50" }], ["/api/action/hold-release", { confirm: true, target: "dispatch" }]]);
  }));

test("a refused budget raise keeps its armed confirm and the dollars typed, and says why", () => withBars(
  { ok: false, status: 400, statusText: "Bad Request", headers: { get: () => "text/plain" }, text: async () => "budget-raise: over the cap" }, async () => {
    const shown = () => draw(home({ needs: [BUDGET_NEED] }), [], ["budget:budget:claude-a"]);
    shown();
    press(BUDGET_BAR, { abn: "budget-raise" });
    vm.runInContext(`AB.vals["${BUDGET_BAR}"] = { usd: "2.50" }`, ctx);
    press(BUDGET_BAR, { abgo: "" });
    await settle();
    const html = shown();
    assert.match(html, /over the cap/);
    assert.match(html, /value="2\.50"[^>]*> <button class="btn sm" data-abgo data-pending="[^"]*">Yes/, "the dollars stay, and Yes sends again");
  }));

test("a need that left the list takes its bar's state with it, so a hold set again says nothing of the last one", () => withBars(null, async () => {
  draw(home({ needs: [HELD_NEED, BUDGET_NEED] }), [], ["hold:hold:dispatch", "budget:budget:claude-a"]);
  vm.runInContext(`AB.msg["${HOLD_BAR}"] = { text: "Release (dispatch): done." }; AB.msg["${BUDGET_BAR}"] = { text: "kept" }`, ctx);
  ctx.input = home({ needs: [BUDGET_NEED] });
  vm.runInContext("takeHome({ data: input }, homePath())", ctx);
  assert.equal(vm.runInContext(`AB.msg["${HOLD_BAR}"]`, ctx), undefined);
  assert.equal(vm.runInContext(`AB.msg["${BUDGET_BAR}"].text`, ctx), "kept", "one still listed keeps its answer");
}));
