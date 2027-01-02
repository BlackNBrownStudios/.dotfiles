// Unit tests for the Flow tab (.local/src/agent-web/static/queue.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The real scripts load into one vm context; only the DOM is a
// stub. What a query keeps, how it sorts and the minutes in `timing` are hub-core, tested in Rust;
// this checks what the page draws from /api/tasks/<stage> and /api/flow and the view keys it sends back.
// The page is the rail, the picked entry's panel and one table: the picked state's.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const on = {};
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const box = Object.assign(part(), { addEventListener: (ev, f) => { (on[ev] ||= []).push(f); }, querySelectorAll: () => [] });
const fire = (ev, e) => (on[ev] || []).forEach((f) => f(e));
const parts = { "qt-head": part(), "qt-facets": part(), "qt-tiles": part(), "qt-body": part(), "q-list": part(), ...Object.fromEntries(["head", "facets", "tiles", "body", "tail", "fold"].map((k) => [`qc-${k}`, part()])) };
const doc = { getElementById: (id) => (id === "flow" ? box : parts[id] || el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
let asked = [], posted = [];
let reply = {};
// Which reads a server cache answered from before a write (cache.rs `stamped`): their answer
// carries x-before-write.
let beforeWrite = () => false;
// What /api/settings/projects answers for a project switch table with no projects (settings.rs cut).
const noRows = () => ({ rows: [], table: { q: "", state: "", sort: "", dir: "desc", total: 0, shown: 0, facets: [], states: [{ name: "all", n: 0 }], columns: [] } });
const noInbox = () => {
  const { table, ...d } = noRows();
  return { ...d, page: [{ id: "inbox", parts: [{ kind: "table", pre: "i", id: "qi", hint: "", view: table, cols: [], rows: [], empty: { text: "Nothing waits." } }] }], projects: [], inboxes: [], errors: [], live: [] };
};
// What /api/dispatch/now answers when no pass is recorded and nothing waits (hub_core::flow::controls::now).
const noPass = { page: [{ id: "dispatch-now", head: { name: { role: "name", text: "Dispatch now" }, tone: "plain" }, parts: [{ kind: "line", runs: [{ text: { role: "note", text: "No dispatch pass is recorded in the dispatch store." }, tone: "dim" }] }] }] };
// Timers are held; `typed()` runs them, the pause a search waits for (TBL_SEARCH_MS).
const timers = [];
const typed = () => { for (const f of timers.splice(0)) f?.(); };
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  CSS: { escape: (s) => s },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  setTimeout: (f) => timers.push(f),
  clearTimeout: (i) => { timers[i - 1] = null; },
  location: { pathname: "/", hash: "" },
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url, o) => { asked.push(url); if (o && o.body) posted.push(`${url} ${o.body}`); return { ok: true, status: 200, headers: { get: (h) => (h === "x-before-write" ? (beforeWrite(url) ? "1" : null) : "application/json") }, json: async () => (url.startsWith("/api/flow/lanes") ? { ...noRows(), cols: [], unrecorded: 0, error: null } : url.startsWith("/api/flow/stats") ? { ...noRows(), error: null } : url.startsWith("/api/flow") ? { line: rail(), grafana: null } : url.startsWith("/api/queue/projects") ? [] : url === "/api/settings" ? { error: null, tally: { window_max_days: 30 }, groups: [] } : url === "/api/settings/projects" ? { error: null, intake: { page: [] }, dispatch: { page: [] } } : url === "/api/dispatch/now" ? noPass : typeof reply === "function" ? reply(url) : reply) }; },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "select.js", "log.js", "infra.js", "ci.js", "actions.js", "flow.js", "page.js", "jobs.js", "waiting.js", "triage.js", "queue.js", "settings-live.js", "setrow.js", "settings.js", "intake.js", "dispatch.js", "factory.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const settle = () => new Promise((r) => setImmediate(r));

// The shape hub_core::flow::Rail serializes to: six states, four links, each link drawn before
// the state it feeds. A state the one table lists opens it under its chip (`flow::STATE_TABLE`).
// A hub_core::display::Shown as it serializes; the page reads each through shownFull.
const sh = (role, text) => ({ role, text });
const node = (key, label, o = {}) => ({ key, label: sh("name", label), count: "4", subs: [], hot: false, stopped: false, tone: "plain", word: "ok", to: null, table: null, stop: null, facts: [], problems_n: 0, problems: [], moves: [], said: [], ...o });
const link = (key, from, to, o = {}) => ({ key, label: sh("name", key), from, to, path: `${from} -> ${to}`, owner: "", count: 5, state: "on", tone: "plain", word: "on", hold: key, switch: "hold", stop: null, held: null, hot: false, facts: [], problems_n: 0, problems: [], said: [], ...o });
const HELD = "held by human since Dec 01 10:00 until Dec 01 14:00: verify (kblab hold release dispatch)";
const state = (chip) => ({ tab: "flow", state: chip, section: "state" });
const nodes = (over = {}) => [
  node("inbox", "inbox", { count: "1", table: { tab: "flow", state: "", section: "inbox" } }),
  node("backlog", "agent board", { count: "312", to: { tab: "tasks", state: "open", section: "" }, table: { tab: "flow", state: "", section: "candidates" } }),
  node("queued", "up next", { count: "272", hot: true, tone: "warn", word: "past bound", subs: [{ text: sh("note", "past bound"), to: null, hot: true }, { text: sh("note", "23 ready"), to: null, hot: false }], facts: [{ label: sh("chip", "Age"), value: sh("note", "p90 23m, oldest 23m, limit 7h") }, { label: sh("chip", "Wait median"), value: sh("note", "12m") }], table: state("ready") }),
  node("running", "running", { count: "9", subs: [{ text: sh("note", "7 parked"), to: { tab: "flow", state: "running", section: "state" }, hot: false }], problems_n: 11, problems: [{ time: "01:16", subject: sh("name", "ucp-412"), kind: "failed", n: 1, why: sh("note", "died"), text: sh("note", "01:16 ucp-412 failed died"), item: "ucp-412" }, { time: "00:01", subject: sh("name", "a line"), kind: "refused", n: 1, why: sh("note", "no"), text: sh("note", "00:01 a line refused no"), item: null }],
    moves: [{ id: "requeue", kind: "loop", label: sh("name", "requeue"), count: 64, path: "running -> up next", to: "queued", switch: "dispatch", held: true },
      { id: "ask", kind: "loop", label: sh("name", "ask"), count: 2, path: "running -> up next", to: "queued", switch: null, held: false }], table: state("running") }),
  node("review", "on a PR", { count: "22", table: state("on a PR") }),
  node("done", "done today", { count: "27", table: state("done") }),
].map((n) => ({ ...n, ...(over[n.key] || {}) }));
const links = (over = {}) => [
  link("intake", "want", "backlog", { count: 520 }),
  link("promote", "backlog", "queued", { count: 98 }),
  link("dispatch", "queued", "running", { count: 660, state: "held", tone: "bad", word: "held", switch: "release", stop: sh("note", HELD), held: { resource: "dispatch", by: "human", can_release: true }, owner: "fleet-dispatch", facts: [{ label: sh("chip", "Passes, last hour"), value: sh("note", "14 held by slots") }] }),
  link("land", "review", "done", { count: 303 }),
].map((l) => ({ ...l, ...(over[l.key] || {}) }));
const HEADLINE = "Bottleneck: dispatch held.";
// The drawing order hub-core sends (`Rail::walk`, pinned by its flow tests).
const ORDER = ["inbox", "intake", "backlog", "promote", "queued", "dispatch", "running", "review", "land", "done"];
// Each state's row actions, by state id (pipeline `actions`).
const ACTS = { backlog: ["start", "promote", "demote", "prio", "drop"], review: ["item-requeue", "hold-repo", "item-cancel"], done: ["item-reopen"] };
const rail = ({ nodes: n, links: l, actions: a, ...o } = {}) => ({ nodes: nodes(n), links: links(l), order: ORDER, unplaced: [], moves_note: null, head: { text: sh("note", HEADLINE), tone: "bad", key: "dispatch" }, open: "dispatch",
  as_of: "10:20", stale: false, reading: false, error: null, absent: false, stages_error: null, actions: { ...ACTS, ...a }, ...o });
// The page head and the rail with Work's panel head. `picked` "" is an entry the human shut, null
// the rail's own `open` (or the state the URL names). `inner` is the inner tab open ("" is Work).
// What hub-core's `flow::figures` sends per entry, as page.js draws it (hub-core tests own the content).
const rn = (text, tone = "plain") => ({ text: sh("note", text), tone });
const ln = (...runs) => ({ kind: "line", runs });
const FIGURES = {
  dispatch: [ln(rn("Held by human since Dec 01 10:00 until Dec 01 14:00: verify (kblab hold release dispatch)", "bad")), ln(rn("Path"), rn("queued -> running"))],
  running: [{ kind: "fold", fold: { key: "rprob" }, name: sh("note", "Problems, 24h 11"), parts: [
    { kind: "table", id: "flow-problems", cols: [{ key: "time", name: "time" }, { key: "about", name: "about" }], rows: [
      { kind: "plain", cells: [{ v: "01:16" }, { v: "ucp-412", href: "#flow/ucp-412" }] }, { kind: "plain", cells: [{ v: "00:01" }, { v: "a line" }] }] },
    ln(rn("and 9 more", "dim"))] }],
};

const drawStrip = (line, grafana = null, picked = "", inner = "", said = []) => vm.runInContext(`(() => { const was = st.arg; st.arg = ${JSON.stringify(inner)}; qfl.data = ${JSON.stringify(line && { line, said, grafana, figures: FIGURES })}; qfl.err = null; qfl.node = ${JSON.stringify(picked)}; const h = qHead() + qFlow(); st.arg = was; return h; })()`, ctx);
// The same on Stats: the head line, the verdict lines (`said`, as hub-core flow/stats.rs `verdict`
// describes them), the picked entry's figures and the lanes.
const drawStats = (line, grafana = null, picked = "", said = []) => drawStrip(line, grafana, picked, "stats", said);
// One verdict line as hub-core describes it: its entry's label, the sentence linked to its cause,
// and the runner's Run now under it.
const sayLine = (who, text, tone, to = "", run = "") => [ln(...(who ? [rn(`${who}:`, "head")] : []), { ...rn(text, tone), ...(to ? { href: to } : {}) }),
  ...(run ? [{ kind: "ctl", ctl: "runner", target: run }] : [])];
// Both inner tabs, for a line that must be on neither.
const drawBoth = (line, grafana = null, picked = "") => drawStrip(line, grafana, picked) + drawStats(line, grafana, picked);
const pick = (key) => fire("click", { target: { id: "", dataset: {}, closest: (q) => (q === "[data-rail]" ? { dataset: { rail: key } } : null) } });

test("Work lists the merge queue under on a PR, and under no other state", () => {
  const under = { review: [ln(rn("Merge queue", "head"), rn("2 waiting to merge")), { kind: "table", id: "flow-merge-queue", cols: [{ key: "pr", name: "PR" }], rows: [{ cells: [{ v: "game#9", href: "https://github.com/o/game/pull/9" }] }] }] };
  const draw = (key) => vm.runInContext(`(() => { qfl.data = ${JSON.stringify({ line: rail(), under, said: [], figures: FIGURES })}; qfl.err = null; qfl.node = ${JSON.stringify(key)}; return qPanelHead(); })()`, ctx);
  const html = draw("review");
  assert.match(html, /2 waiting to merge/);
  assert.match(html, /href="https:\/\/github\.com\/o\/game\/pull\/9"[^>]*>game#9/);
  assert.doesNotMatch(draw("running"), /waiting to merge/);
});

test("the rail draws its entries in the order hub-core sends, and the head's entry starts open", () => {
  const html = drawStrip(rail(), "https://g.example");
  const keys = [...html.matchAll(/data-rail="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(keys, ORDER);
  const flipped = drawStrip(rail({ order: [...ORDER].reverse() }));
  assert.deepEqual([...flipped.matchAll(/data-rail="([^"]+)"/g)].map((m) => m[1]), [...ORDER].reverse(), "the order is hub-core's, not worked out here");
  assert.match(html, /class="rnode arrow stopped" data-rail="dispatch"/, "a held link is red");
  assert.match(html, /<span class="rcount">660<\/span><span class="rlabel">dispatch<\/span><\/button><button class="rsw held" data-switch="dispatch" data-pending="rail:dispatch" data-lock="rail" aria-label="dispatch is held: release it">held<\/button>/);
  assert.match(html, /<span class="rcount">98<\/span><span class="rlabel">promote<\/span><\/button><button class="rsw" data-switch="promote" data-pending="rail:promote" data-lock="rail" aria-label="promote is on: hold it">on<\/button>/, "a link that runs is a switch that reads on");
  assert.match(html, /class="rnode hot" data-rail="queued"/, "up next is past its bound, not stopped");
  assert.equal((html.match(/sec-state/g) || []).length, 0, "a shut rail is one row, no panel");
  assert.match(html, /<div class="kb-pact"><span class="muted fnote">as of 10:20 <a class="glink" href="https:\/\/g\.example\/d\/kb-agents-overview"/, "the age and graph sit in the page head");
  const open = drawStrip(rail(), null, null);
  assert.match(open, /class="rnode arrow stopped sel" data-rail="dispatch"/, "the head's link starts open");
  assert.match(open, /<div id="sec-state" class="spanel kb-card"><div class="fhead rhead"><div class="ftitle"><h3 class="sec bad">dispatch <span class="n">660<\/span><\/h3><span class="cchip state bad">Held<\/span><\/div><div class="ract"><span class="abar" data-abar="dispatch">/, "the panel is a card on the Stack flow head: title, count, pill, then one row of its controls");
  const figs = drawStats(rail(), null, null);
  assert.match(figs, /Held by human since Dec 01 10:00 until Dec 01 14:00: verify \(kblab hold release dispatch\)/, "why it stopped, drawn from the description");
  assert.match(figs, /Path queued -&gt; running/);
  assert.doesNotMatch(open, /Held by human since/, "Work's panel is its head and controls, no figures");
  assert.doesNotMatch(figs, /id="sec-state"|data-abar="dispatch"/, "Stats has no panel head or controls");
  assert.equal((open.match(/id="sec-state"/g) || []).length, 1, "one panel");
  assert.match(open, /<span class="abar" data-abar="dispatch">/, "Reap and Restore are dispatch's own controls");
  assert.doesNotMatch(drawStrip(rail(), null, "queued"), /class="glink"[^>]*>open</, "a state the table lists opens it under its panel, no link");
  assert.doesNotMatch(drawStrip(rail(), null, "backlog"), />open</, "the agent board's panel is the Candidates, no link");
  assert.doesNotMatch(drawStrip(rail(), null, "done"), />open</, "done today is the table's done state, no link to Log");
  assert.doesNotMatch(drawStrip(rail(), null, "inbox"), />open</, "the inbox's panel is its waiting lines on Flow, no link");
});

test("a deliberate hold reads held in grey on its link and its state, never red and never ok", () => {
  // The tone and word are hub-core's (`Pick::tone`, `Pick::word`); the pill draws them.
  const link = { key: "promote", state: "held", calm: true, tone: "plain", word: "held", stop: sh("note", HELD) };
  const node = { key: "queued", stopped: false, calm: true, tone: "plain", word: "held", stop: sh("note", HELD) };
  const js = (f, ...a) => run(`${f}(${a.map((x) => JSON.stringify(x)).join(",")})`);
  for (const e of [link, node]) assert.equal(js("railPill", e), js("statePill", "held", "neutral"));
  assert.equal(js("railTone", link), null);
  assert.equal(js("railPill", { ...node, calm: false, stopped: true, tone: "bad", word: "stopped" }), js("statePill", "stopped", "bad"));
});

test("a link a gate paused is amber and says why; held is red; on says nothing", () => {
  const html = drawStrip(rail({ links: { dispatch: { state: "paused", tone: "warn", word: "paused", switch: "hold", held: null, stop: sh("note", "load 26.5 is over its cap of 19.8") } } }), null, "dispatch");
  assert.match(html, /class="rnode arrow hot sel" data-rail="dispatch"/);
  assert.match(html, /<button class="rsw" data-switch="dispatch"[^>]*aria-label="dispatch is paused: hold it">paused<\/button>/, "a gate pause keeps the hold switch");
  assert.match(html, /<h3 class="sec warn">dispatch/);
  // NEGATIVE CONTROL: the same link running draws neither hue nor a state word.
  const on = drawStrip(rail({ links: { dispatch: { state: "on", tone: "plain", word: "on", switch: "hold", held: null, stop: null } } }));
  assert.match(on, /class="rnode arrow" data-rail="dispatch"/);
  assert.doesNotMatch(on, /rsub">(held|paused)</);
});

// A click on a link's switch, or on the toast's Undo. The switch asks on the rail's own bar
// (actbar.js): its question, and the presses on its Yes and Cancel.
ctx.railRows = [
  { name: "hold-set", label: "Hold", describe: "hold it", confirm: "no", on: "hold", params: [{ name: "target", required: true }, { name: "hours" }, { name: "reason" }] },
  { name: "hold-release", label: "Release", describe: "end the hold", confirm: "once", on: "hold", params: [{ name: "target", required: true }] },
];
const railBar = (on) => run(on ? "AB.rows = railRows" : 'AB.rows = null; abForget("rail"); delete AB.bars.rail; rsw.toast = null; rsw.msg = ""');
const railAsks = () => run("AB.armed.rail ? AB.bars.rail.opts.ask : null");
const railYes = () => run('abPress("rail", { abgo: "" })');
const railNo = () => run('abPress("rail", { abno: "" })');
const flip = (key) => fire("click", { target: { id: "", dataset: {}, closest: (q) => (q === "[data-switch]" ? { dataset: { switch: key } } : null) } });
const undo = () => fire("click", { target: { id: "", dataset: {}, closest: (q) => (q === "[data-rail-undo]" ? {} : null) } });

test("a link's switch holds its stage for Flow's own span and reason, asks first, and its toast undoes it", async () => {
  const on = rail({ links: { dispatch: { state: "on", tone: "plain", word: "on", switch: "hold", held: null, stop: null } } });
  railBar(true);
  drawStrip(on);
  posted = [];
  flip("dispatch");
  await settle();
  assert.match(railAsks(), /^Hold dispatch for 4 hours\? Nothing moves queued -> running/);
  assert.match(drawStrip(on), /data-abar="rail"><span class="capask">Hold dispatch for 4 hours\?[^]*data-abgo[^>]*>Yes, hold</, "asked in the page, over the rail");
  railNo();
  await settle();
  assert.equal(railAsks(), null);
  assert.deepEqual(posted, [], "NEGATIVE CONTROL: a question said no to posts nothing");
  flip("dispatch");
  railYes();
  await settle(); await settle();
  assert.deepEqual(posted, [`/api/action/hold-set ${JSON.stringify({ confirm: true, target: "dispatch", hours: "4", reason: "held from Flow" })}`]);
  const shown = drawStrip(on);
  assert.match(shown, /<div class="toast" role="status"><span>dispatch held for 4 hours \(was on\)\.<\/span> <button class="btn sm primary" data-rail-undo>Undo<\/button>/);
  // The Undo posts the opposite at once: the hold was already asked for.
  posted = [];
  undo();
  await settle(); await settle();
  assert.deepEqual(posted, [`/api/action/hold-release ${JSON.stringify({ target: "dispatch", confirm: true })}`]);
  assert.equal(railAsks(), null);
  assert.doesNotMatch(drawStrip(on), /class="toast"/);
  posted = [];
  drawStrip(rail());
  flip("dispatch");
  assert.match(railAsks(), /^Release dispatch\? Work moves queued -> running again\.$/);
  railYes();
  await settle(); await settle();
  assert.deepEqual(posted, [`/api/action/hold-release ${JSON.stringify({ confirm: true, target: "dispatch" })}`]);
  // Its Undo says it is a new hold: the released one's end and reason are not restored.
  assert.match(drawStrip(rail()), /dispatch released \(was held by human\)\.<\/span> <button class="btn sm primary" data-rail-undo>Hold again for 4 hours<\/button>/);
  railBar(false);
});

test("a running link's panel says what gets through its hold and holds it until released; each move names its switch (ar-7723)", async () => {
  const on = rail({ links: { promote: { passes: sh("note", "the human's own Start on a row") } } });
  const html = drawStrip(on, null, "promote");
  assert.match(html, /<div class="ract"><button class="btn sm" data-switch="promote" data-until="released" data-pending="rail:promote:until" data-lock="rail">Hold until released<\/button><\/div>/, "the hold sits in the head's controls row, not between fact lines");
  assert.doesNotMatch(html, /gets through/, "Work's panel keeps only its head");
  assert.match(html, /<span class="cchip state ok">On<\/span>/, "a running link's pill says on");
  // NEGATIVE CONTROL: a held link offers only its release, and a link with no passes says nothing of it.
  const held = drawBoth(rail(), null, "dispatch");
  assert.doesNotMatch(held, /data-until=/);
  assert.doesNotMatch(held, /gets through/);
  const moves = drawStats(on, null, "running");
  railBar(true);
  drawStrip(on);
  posted = [];
  fire("click", { target: { id: "", dataset: {}, closest: (q) => (q === "[data-switch]" ? { dataset: { switch: "promote", until: "released" } } : null) } });
  assert.match(railAsks(), /^Hold promote until you release it\? .*kblab hold release promote; the hold-age watch reminds you after 7 days\.$/);
  railYes();
  await settle(); await settle();
  assert.deepEqual(posted, [`/api/action/hold-set ${JSON.stringify({ confirm: true, target: "promote", hours: "released", reason: "held from Flow" })}`]);
  assert.match(drawStrip(on), /promote held until released \(was on\)\./);
  railBar(false);
});

test("a refused switch write stays above the rail on its question until Cancel, and a refused Undo until dismissed", async () => {
  const on = rail({ links: { dispatch: { state: "on", tone: "plain", word: "on", switch: "hold", held: null, stop: null } } });
  railBar(true);
  drawStrip(on);
  const real = ctx.fetch;
  ctx.fetch = async (url, o) => (url.startsWith("/api/action/") ? { ok: false, status: 409, statusText: "Conflict", text: async () => "dispatch is already held" } : real(url, o));
  try {
    flip("dispatch");
    railYes();
    await settle(); await settle();
    assert.match(drawStrip(on), /data-abar="rail"><span class="capask">Hold dispatch[^]*Hold \(dispatch\) failed\. [^<]*already held/);
    assert.doesNotMatch(drawStrip(on), /class="toast"/, "a refused hold is not told as held");
    railNo();
    assert.doesNotMatch(drawStrip(on), /already held/);
    run('rsw.toast = { text: "dispatch held.", undo: { key: "dispatch", name: "hold-release", body: { target: "dispatch" } } }');
    undo();
    await settle(); await settle();
  } finally { ctx.fetch = real; }
  assert.match(drawStrip(on), /dispatch: .*already held.*<button class="btn sm" data-rail-x>Dismiss<\/button>/s);
  fire("click", { target: { id: "", dataset: {}, closest: (q) => (q === "[data-rail-x]" ? {} : null) } });
  assert.doesNotMatch(drawStrip(on), /already held/);
  railBar(false);
});

test("a stage a session claimed reads held with no switch, and its panel names who lifts it", () => {
  const claim = rail({ links: { dispatch: { switch: "locked", held: { resource: "dispatch", by: "agent-3", can_release: false } } } });
  const html = drawStrip(claim, null, "dispatch");
  assert.match(html, /<span class="rsw held" title="its holder releases it">held<\/span>/);
  assert.doesNotMatch(html, /data-switch="dispatch"/);
  // A click that lands on no switch is the rail's pick.
  posted = [];
  flip("gone");
  assert.deepEqual([posted, railAsks()], [[], null]);
});

// A table as hub-core describes it (hub_core::view::Table) in a page of one section; the cells'
// words are hub-core's (its tests own them), these check how the page draws and wires them.
const descTable = (pre, id, keys, rows, o = {}) => ({ kind: "table", pre, id, hint: "search", view: { ...noRows().table, total: rows.length, shown: rows.length, columns: keys.map((key) => ({ key })) },
  cols: keys.map((key) => ({ key, name: key, ...(o.num?.includes(key) ? { num: true } : {}) })), rows: rows.map((cells) => ({ cells })), empty: sh("note", o.empty || "none") });

test("Stats lists each stage's figures as the table hub-core describes, under its own view keys, and says when unread", () => {
  const keys = ["stage", "in", "out", "p50", "p90", "work", "share", "reason"];
  const t = descTable("f", "flow-st", keys, [
    [{ v: "running" }, { v: "40" }, { v: "31" }, { v: "6h00m" }, { v: "19h00m" }, { v: "25d0h" }, { v: "96%" }, { v: "no <session> 31", tone: "dim" }],
    [{ v: "agent board" }, { v: "" }, { v: "0" }, { v: "" }, { v: "" }, { v: "" }, { v: "" }, { v: "", tone: "dim" }]], { num: ["in", "out", "p50", "p90", "work", "share"] });
  const stats = { page: [{ id: "stages", parts: [t] }] };
  run(`stg.data = ${JSON.stringify(stats)}; stg.err = null`);
  const html = drawStats(rail(), null, "review");
  assert.match(html, /<div id="flow-stats">.*data-tbl="f"/s, "on the shared table under its own view keys");
  assert.match(html, /<td>running<\/td><td class="n">40<\/td><td class="n">31<\/td><td class="n">6h00m<\/td><td class="n">19h00m<\/td><td class="n">25d0h<\/td><td class="n">96%<\/td><td class="muted">no &lt;session&gt; 31<\/td><\/tr>/);
  assert.ok(html.indexOf('id="flow-stats"') < html.indexOf('id="flow-lanes"'), "the table sits over the figures and the lanes");
  // NEGATIVE CONTROL: the table is Stats' alone; an unread snapshot is hub-core's line saying why,
  // and a read that failed says so too, neither a table.
  assert.doesNotMatch(drawStrip(rail(), null, "review"), /flow-stats|19h00m/);
  run(`stg.data = ${JSON.stringify({ page: [{ id: "stages", parts: [ln(rn("Stages not read: snapshot cannot be read", "bad"))] }] })}`);
  const bad = drawStats(rail());
  assert.match(bad, /Stages not read: snapshot cannot be read/);
  assert.doesNotMatch(bad, /19h00m|data-tbl="f"/);
  run(`stg.data = null; stg.err = "502"`);
  assert.match(drawStats(rail()), /Stages not read: 502/);
  run(`stg.data = null; stg.err = null`);
});

test("the lanes fold lists each live item's time per stage as hub-core describes it, a row opening its item, and says when unread", () => {
  const keys = ["title", "project", "step", "here", "queued", "running", "review"];
  const t = descTable("l", "flow-ln", keys, [[{ v: "Fix <b>", href: "#flow/b" }, { v: "agent-runtime" }, { v: "on a PR" }, { v: "4h00m" }, { v: "" }, { v: "" }, { v: "1h00m" }]], { num: ["here", "queued", "running", "review"] });
  const fold = (name, parts) => ({ kind: "fold", fold: { key: "lanes" }, name: sh("name", name), parts });
  const lanes = { page: [{ id: "lanes", parts: [fold("Items by time in stage, 1", [ln(rn("2 live items queued since then, 1 live item missing from the record.", "dim")), t])] }] };
  run(`lnt.data = ${JSON.stringify(lanes)}; lnt.err = null; qst.open = { lanes: true }`);
  assert.doesNotMatch(drawStrip(rail()), /flow-lanes|Items by time in stage/, "the lanes are Stats', not Work's");
  const html = drawStats(rail());
  assert.match(html, /Items by time in stage, 1/);
  assert.match(html, /<div id="flow-lanes">.*<div data-tbl="l">/s, "a sort here is the lanes' view, not the stage table's");
  assert.match(html, /<td><a href="#flow\/b">Fix &lt;b&gt;<\/a><\/td><td>agent-runtime<\/td><td>on a PR<\/td><td class="n">4h00m<\/td><td class="n"><\/td><td class="n"><\/td><td class="n">1h00m<\/td><\/tr>/);
  assert.match(html, /<span class="muted">2 live items queued since then, 1 live item missing from the record\.<\/span>/, "the section's note over the table");
  // NEGATIVE CONTROL: an unread record says why, never an empty table.
  run(`lnt.data = ${JSON.stringify({ page: [{ id: "lanes", parts: [fold("Items by time in stage", [ln(rn("Lanes not read: snapshot cannot be read", "bad"))])] }] })}`);
  const bad = drawStats(rail());
  assert.match(bad, /Lanes not read: snapshot cannot be read/);
  assert.doesNotMatch(bad, /4h00m/);
  run(`lnt.data = null; qst.open = {}`);
});

test("amber is a state past its bound, red one nothing can leave, and a problem alone is neither", () => {
  const html = drawStrip(rail({ nodes: { review: { stopped: true, tone: "bad", word: "stopped" } } }));
  assert.match(html, /class="rnode hot" data-rail="queued"/);
  assert.match(html, /class="rnode stopped" data-rail="review"/);
  assert.match(html, /class="rnode" data-rail="running"/);
  assert.doesNotMatch(html, /class="rsub/, "no subline on the rail");
});

test("a picked state opens its moves, the subline another page owns and its problems, five at most behind a count", () => {
  const work = drawStrip(rail(), null, "running"), html = drawStats(rail(), null, "running");
  assert.match(work, /class="rnode sel" data-rail="running"/);
  assert.match(html, /class="rnode sel" data-rail="running"/, "the rail and its pick are on Stats too");
  assert.match(work, /<div class="ract"><a class="glink" href="#flow\/state\?s=running">7 parked<\/a><\/div>/, "a part with a place of its own opens it, from the controls row");
  assert.doesNotMatch(work, /rprob/, "the problems are Stats'");
  assert.match(html, /<details class="cfold" data-k="rprob" open><summary[^>]*>Problems, 24h 11<\/summary>/, "the problems are a fold that starts open");
  assert.match(html, /<td><a href="#flow\/ucp-412">ucp-412<\/a><\/td>/, "a problem about an item opens it");
  assert.doesNotMatch(html, /<a href="[^"]*">a line<\/a>/, "one about no item is no link");
  assert.match(html, /and 9 more/);
  assert.equal((drawStrip(rail(), null, "gone").match(/sec-state/g) || []).length, 0, "an entry no longer there opens nothing");
});

test("negative control: no snapshot draws inbox -, never 0, and says so", () => {
  const html = drawBoth(rail({ as_of: null, absent: true, nodes: { inbox: { count: null } } }));
  assert.match(html, /<span class="rcount">-<\/span><span class="rlabel">inbox/);
  assert.match(drawStats(rail({ as_of: null, absent: true })), /inbox: no snapshot/, "said on Stats");
  assert.doesNotMatch(html, /href="https:/);
});

test("a stale or ageless snapshot is red, a failed read says why, and no data yet says reading", () => {
  assert.match(drawStrip(rail({ stale: true })), /<span class="rstop">as of 10:20 \(stale\)<\/span>/);
  assert.match(drawStrip(rail({ stale: true, as_of: null })), /<span class="rstop">age unknown<\/span>/);
  assert.match(drawStats(rail({ error: sh("note", "snapshot cannot be read"), as_of: null })), /inbox: snapshot cannot be read/);
  // A stage registry or hold store that cannot be read is said on Stats, beside a snapshot error.
  const both = drawStats(rail({ error: sh("note", "snapshot cannot be read"), stages_error: sh("note", "holds: denied") }));
  assert.match(both, /<div class="rstop">inbox: snapshot cannot be read<\/div><div class="rstop">stages: holds: denied<\/div>/);
  assert.doesNotMatch(drawBoth(rail()), /stages:/);
  assert.match(drawStrip(null), /class="flow muted">reading</);
});

test("Flow is said once: the rail's head is Stats' first line in its tone, and a rail with nothing wrong has none", () => {
  try {
    const h = drawStats(rail());
    assert.match(h, /<\/div><\/div><div data-in="stats"><div id="sec-stats"><div class="err">Bottleneck: dispatch held\.<\/div>/, "the head, under the rail");
    assert.doesNotMatch(drawStrip(rail()), /Bottleneck/, "Work draws no head line");
    assert.equal((h.match(/id="sec-flow"/g) || []).length, 1, "one anchor for the page, the head's");
    // The head names the held link; the hold's sentence is said once, in the figures the head opens.
    const open = drawStats(rail(), null, null);
    assert.equal((open.match(/verify \(kblab hold release dispatch/g) || []).length, 1, "the hold once");
    assert.match(open, /Held by human since Dec 01 10:00/, "in the open figures");
    const hot = drawStats(rail({ head: { text: sh("note", "Bottleneck: up next, 272 items."), tone: "warn", key: "queued" } }));
    assert.match(hot, /<div class="warn err">Bottleneck: up next, 272 items\.<\/div>/, "an amber head");
    assert.match(drawStats(rail({ head: null })), /<div id="sec-stats"><div id="flow-stats">.*<\/div><div class="muted fnote">Pick a stage/s, "the control: no head, no line");
  } finally { run("qfl.data = null; qfl.node = null"); }
});

test("the Stats button counts Stats' red and amber lines, red when one is red, so a held stage shows on Work", () => {
  try {
    const inner = (o) => vm.runInContext(`(() => { qfl.data = ${JSON.stringify({ line: rail(o), grafana: null })}; st.arg = ""; return qInnerStrip(); })()`, ctx);
    const strip = (o) => inner(o).match(/<button role="tab" data-itab="stats"[^]*?<\/button>/)?.[0];
    assert.match(inner(), /^<div class="seg fseg istrip kb-scroll" role="tablist"><button role="tab" data-itab="work" class="on" aria-selected="true"/, "Work is the inner tab a bare #flow opens");
    assert.match(strip(), /title="1 needs a look">Stats <span class="pill bad">1<\/span><\/button>$/, "the red head");
    const said = [{ line: sh("note", "22 more could start."), tone: "warn", to: "", run: "" }];
    assert.match(strip({ head: { text: sh("note", "Bottleneck: up next."), tone: "warn", key: "queued" }, links: { dispatch: { said } } }), /Stats <span class="pill warn">2<\/span>/, "amber when none is red");
    assert.match(strip({ head: null, stages_error: sh("note", "holds: denied") }), /Stats <span class="pill bad">1<\/span>/, "a read that failed counts red");
    // NEGATIVE CONTROL: nothing wrong, no count.
    assert.match(strip({ head: null }), /^<button role="tab" data-itab="stats" class="" aria-selected="false" tabindex="-1">Stats<\/button>$/);
  } finally { run("qfl.data = null; qfl.node = null"); }
});

test("Stats reads the stages and the lanes and none of Work's panels; Work reads its picked panel and neither", async () => {
  load();
  reply = (url) => (url.startsWith("/api/tasks/inbox") ? noInbox() : data);
  try {
    const reads = async (inner) => {
      // Cleared first: queryStale already fires the open tab's reads (queryTab restale).
      asked = [];
      run(`st.arg = ${JSON.stringify(inner)}; qfl.node = "inbox"; queryStale(() => true)`);
      await run("flowQ.show()");
      await settle();
      return asked;
    };
    const stats = await reads("stats");
    assert.ok(stats.some((u) => u.startsWith("/api/flow/lanes")), "the lanes: " + stats.join(" "));
    assert.ok(stats.some((u) => u.startsWith("/api/flow/stats")), "the stages: " + stats.join(" "));
    assert.ok(!stats.some((u) => u.startsWith("/api/tasks/inbox")), "no inbox lines on Stats: " + stats.join(" "));
    const work = await reads("");
    assert.ok(work.some((u) => u.startsWith("/api/tasks/inbox")), "the picked inbox's lines: " + work.join(" "));
    assert.ok(!work.some((u) => u.startsWith("/api/flow/lanes")), "no lanes on Work: " + work.join(" "));
    assert.ok(!work.some((u) => u.startsWith("/api/flow/stats")), "no stages on Work: " + work.join(" "));
  } finally { reply = {}; run("st.arg = ''; qfl.node = null"); }
});

// hub_core::tasks::Row's COLUMNS, in its order. The server sends them all; the page draws the
// ones the state's table describes (flow::items; flow::inbox).
const QCOLS = ["section", "type", "area", "title", "epic", "priority", "state", "when", "project", "owner", "id", "version", "size", "tier", "since", "text", "profile", "tag", "rows", "stage", "source", "worker", "account", "order", "in", "run", "hold", "pr", "ci", "stuck", "status", "start", "why", "blocked", "closed", "answer", "plan", "cost", "finished", "lands"];
const col = (key, sort = null, next = [key, "desc"]) => ({ key, sort, next_sort: next[0], next_dir: next[1] });
// The shape hub_core::table::Summary serializes to for the one table: no chips (the rail picks the
// state), the two facets, every column.
const tab = (n, o = {}) => ({ q: "", state: "", sort: "", dir: "", total: n, shown: n, states: [], columns: QCOLS.map((k) => col(k)), facets: [], links: [], legend: null, ...o });
const item = (slug, o = {}) => ({ state: "queued", project: "dotfiles", slug, title: { role: "title", text: `title ${slug}` }, priority: "high", ...o });
const items = [
  item("q1", { start: 1, timing: { in_state: 10 } }),
  item("q2", { start: 2, timing: { in_state: 65 } }),
];
const running = [
  item("r1", { state: "running", ci: "fail", ci_tone: "bad", pr: "o/r#7", pr_label: "r#7", pr_url: "https://github.com/o/r/pull/7", timing: { in_state: 42, wait: 3, run: 42 },
    cells: { run: { v: "42m" }, pr: { v: "r#7", href: "https://github.com/o/r/pull/7" }, ci: { v: "fail", tone: "bad" } } }),
  item("s1", { state: "running", stuck: true, state_word: "stalled", timing: { run: 130 },
    cells: { title: { v: "title s1", tone: "warn", more: [{ text: sh("note", "stalled"), tone: "warn" }, { text: sh("note", "STALLED 42m idle: PR #7 CI red"), tone: "dim" }] }, run: { v: "2h10" } } }),
];
// Each chip's stage (queue.js Q_STAGE), and the chip a served stage shows (Q_CHIP).
const STAGE = { ready: "queued", held: "held", held: "held", running: "running", "on a PR": "review", done: "done", active: "active" };
const CHIP = { queued: "ready", held: "held", running: "running", review: "on a PR", done: "done", active: "active" };
// Each served stage's columns, as hub-core flow/items.rs `cols` describes them: key, header, figure.
const QT_COLS = {
  queued: [["order", "#", 1], ["title", "title"], ["project", "project"], ["priority", "priority"], ["in", "waited", 1], ["lands", "lands"]],
  held: [["title", "title"], ["project", "project"], ["priority", "priority"], ["hold", "waiting on"], ["in", "waited", 1], ["lands", "lands"]],
  running: [["title", "title"], ["project", "project"], ["run", "run", 1], ["pr", "pr"], ["ci", "ci"], ["lands", "lands"]],
  review: [["title", "title"], ["project", "project"], ["hold", "waiting on"], ["in", "age", 1], ["pr", "pr"], ["ci", "ci"], ["lands", "lands"]],
  done: [["title", "title"], ["project", "project"], ["status", "closed"], ["pr", "pr"], ["run", "run", 1]],
  active: [["title", "title"], ["project", "project"], ["stage", "stage"], ["run", "run", 1], ["hold", "waiting on"], ["in", "in state", 1], ["pr", "pr"], ["ci", "ci"], ["lands", "lands"]],
};
// A described row: the cells an item's fixture names (`cells`, by column key), its title, else a
// dim dash; a running row's title carries its phase control, and an up-next row with a start
// place the drag the server allows (`drag: false` on the item takes it away).
const qtRow = (i, cols, st) => ({
  key: i.slug,
  cells: cols.map(([k]) => i.cells?.[k] ?? (k === "title" ? { v: i.title?.text || i.slug, ...(i.state === "running" ? { ctl: { ctl: "qphase", target: i.slug } } : {}) } : { v: "-", tone: "dim" })),
  ...(st === "ready" && i.state === "queued" && i.start != null && i.drag !== false ? { drag: true } : {}),
});
// What /api/tasks/<stage> sends: the served stage's table described once (the `qt` table of its
// page, its view the bar's), its tasks rows each with the item's view as `detail`, and its counts.
const answer = (list, st = "ready", o = {}) => {
  const cols = QT_COLS[STAGE[st]];
  const qt = { kind: "table", pre: "", id: "qt", hint: "search, or project:dotfiles kind:fix -acct:k1", view: tab(list.length, o.table),
    cols: cols.map(([key, name, num]) => ({ key, name, ...(num ? { num: true } : {}), ...(key === "title" ? { flex: 20 } : {}) })), rows: list.map((i) => qtRow(i, cols, st)) };
  return { at: 1793942700, stage: STAGE[st], page: [{ id: "state", parts: [qt] }],
    rows: list.map((i) => ({ key: i.slug, title: i.title, project: i.project, stage: STAGE[st], detail: i })), all: list.length, stuck: list.filter((i) => i.stuck).length, only: "", needs_you: 1, sel: null, ...o.rest };
};
const data = answer(items);
// `load(d)` seats a read and the rail, with the URL on the read's state, so the table is the pick.
const load = (d = data, over = {}, view = `s=${encodeURIComponent(CHIP[d.stage])}`) => {
  run(`st.tab = 'flow'; st.arg = ''; st.section = null; st.views.flow = ${JSON.stringify(view)}; Object.assign(qcd, { data: null, err: null, msg: '', dropping: null })`);
  run(`qfl.data = ${JSON.stringify({ line: rail(), grafana: null })}; qfl.err = null; qfl.node = null`);
  const desc = run("qItemsTbl")(d);
  Object.assign(run("qst"), { desc, table: desc.view, items: d.rows.map(run("qOf")), state: CHIP[d.stage], all: d.all, stuck: d.stuck, only: d.only || "", needs: d.needs_you, sel: "", selRow: null, err: null, msg: "", bad: false, open: {}, hist: {}, need: {}, ...over });
};
const opened = (i) => load(answer([]), { sel: i.slug, selRow: i });
// The state table's reads among the asked URLs: a stage's list, not the backlog's or the inbox's.
const tableReads = (urls) => urls.filter((u) => /^\/api\/tasks\/(queued|running|review|done)(\?|$)/.test(u));
const draw = () => { run("qst.render()"); return parts["q-list"].innerHTML; };
const heads = (h) => [...h.matchAll(/data-label="([^"]*)"/g)].map((m) => m[1]);
const target = (attrs, row) => ({
  dataset: attrs,
  closest: (sel) => (sel === "[data-tsort]" && "tsort" in attrs) || (sel === "[data-ts]" && "ts" in attrs) ? { dataset: attrs }
    : sel === "#q-list tr[data-key]" && row ? { dataset: { key: row } } : null,
});

test("Flow search keeps focus, text and selection across queue, candidates and flow refreshes", async () => {
  await settle();
  load();
  draw();
  const descriptors = [box, parts["q-list"]].map((parent) => [parent, Object.getOwnPropertyDescriptor(parent, "innerHTML")]);
  // Replacing either ancestor detaches the input and clears browser focus.
  for (const [parent, descriptor] of descriptors) Object.defineProperty(parent, "innerHTML", {
    configurable: true,
    get: () => descriptor.value,
    set: (html) => { descriptor.value = html; doc.activeElement = null; },
  });
  const search = { id: "qt-q", dataset: { tsearch: "" }, value: "title", selectionStart: 1, selectionEnd: 4, closest: () => null };
  doc.activeElement = search;
  reply = (url) => url.startsWith("/api/tasks/backlog") ? cands() : answer([item("fresh")], "ready", { table: { q: "title" } });
  try {
    fire("input", { type: "input", target: search });
    typed();
    await settle();
    assert.equal(run("st.views.flow"), "s=ready&q=title");
    assert.equal(doc.activeElement, search, "the query response keeps focus");
    assert.match(parts["qt-body"].innerHTML, /title fresh/, "the query response repaints the rows");
    for (const refresh of ["refreshQueue", "qcd.refresh", "refreshFlow"]) {
      run(`${refresh}()`);
      await settle();
      assert.equal(doc.activeElement, search, `${refresh} keeps the original input focused`);
      assert.equal(search.value, "title");
      assert.deepEqual([search.selectionStart, search.selectionEnd], [1, 4]);
      assert.match(parts["qt-body"].innerHTML, /title fresh/);
    }
  } finally {
    doc.activeElement = null;
    reply = {};
    for (const [parent, descriptor] of descriptors) Object.defineProperty(parent, "innerHTML", descriptor);
  }
});

// On a desk the rows scroll in their own panel (app.css .tbl-body > .panel.kb-scroll), and each
// html write makes a new one at the top, as the browser does. `panel()` is the one drawn now.
function scrollPanel(f) {
  const list = parts["q-list"], qsa = list.querySelectorAll, desc = Object.getOwnPropertyDescriptor(list, "innerHTML");
  const fresh = () => ({ id: "qt-body", firstElementChild: { scrollTop: 0, classList: { contains: (c) => c === "kb-scroll" } } });
  let body = fresh();
  Object.defineProperty(list, "innerHTML", { configurable: true, get: () => desc.value, set: (h) => { desc.value = h; body = fresh(); } });
  list.querySelectorAll = (sel) => (sel === ".tbl-body" ? [body] : []);
  // `$("qt-body")` is the body drawn now, as in the page.
  const was = parts["qt-body"];
  Object.defineProperty(parts, "qt-body", { configurable: true, enumerable: true, get: () => body });
  const restore = () => {
    Object.defineProperty(list, "innerHTML", desc); list.querySelectorAll = qsa;
    Object.defineProperty(parts, "qt-body", { configurable: true, enumerable: true, writable: true, value: was });
  };
  return Promise.resolve().then(() => f(() => body.firstElementChild)).finally(restore);
}

test("a whole Flow redraw keeps the table panel's scroll, so the 60 s poll never sends the reader to row 1", () => {
  load();
  draw();
  return scrollPanel((panel) => {
    panel().scrollTop = 900;
    load(answer([...items, item("q3")]));
    assert.match(draw(), /title q3/, "the redraw drew the new rows");
    assert.equal(panel().scrollTop, 900, "the new panel is where the reader left the old one");
  });
});

test("another state or the stuck filter is a new list, so its panel starts at row 1", async () => {
  load();
  draw();
  reply = (url) => (url.startsWith("/api/tasks/running") ? answer(running, "running") : data);
  try {
    await scrollPanel(async (panel) => {
      panel().scrollTop = 900;
      pick("running");
      await settle();
      assert.equal(run("qst.state"), "running");
      assert.equal(panel().scrollTop, 0, "a chip pick opens the new list at its top");
      panel().scrollTop = 900;
      fire("click", { target: { dataset: {}, closest: (sel) => (sel === "[data-qonly]" ? { dataset: { qonly: "stuck" } } : null) } });
      await settle();
      assert.equal(panel().scrollTop, 0, "the stuck filter opens its list at the top");
    });
  } finally { reply = {}; }
});

test("the page is one table, the picked state's, under its panel: no section per state, no head count, no done line", () => {
  load();
  const h = draw();
  assert.equal((h.match(/<table/g) || []).length, 1, "one table");
  assert.equal((h.match(/id="qt-q"/g) || []).length, 1, "one search");
  const sorts = h.match(/<select class="tsort"[^]*?<\/select>/g) || [];
  assert.equal(sorts.length, 1, "one phone sort, the bar's");
  assert.deepEqual([...sorts[0].matchAll(/>sort: ([^<]+)</g)].map((m) => m[1]), ["title", "priority", "project", "#", "waited", "lands"], "by the state's own columns, by their headers");
  assert.doesNotMatch(h, /id="sec-(needs|waiting|stuck|running|pr|next|table|candidates)"|class="csec"/, "no section per state, no Candidates fold");
  assert.match(h, /<h2 class="sec" id="sec-flow">Flow<\/h2><div class="kb-pact">/, "the head has no count: the rail is the count");
  assert.doesNotMatch(h, /qdone|shipped|Done \d/, "finished work is the done state's, on Log");
  assert.match(h, /<div id="sec-state" class="spanel kb-card"><div class="fhead rhead"><div class="ftitle"><h3 class="sec warn">up next <span class="n">272<\/span><\/h3><span class="cchip state warn">Past bound<\/span><\/div><\/div><\/div>/, "the picked state's panel heads the table");
  assert.ok(h.indexOf('id="sec-state"') < h.indexOf('id="qt-q"'), "the panel, then the table");
  run("st.arg = 'stats'");
  const s = draw();
  run("st.arg = ''");
  assert.doesNotMatch(s, /<table|id="qt-q"|id="sec-state"/, "and no table or panel head");
  assert.doesNotMatch(h, /data-qonly|data-ts=|class="kb-tile/, "up next has no stuck filter and the table no chips");
  assert.deepEqual(heads(h), ["#", "title", "project", "priority", "waited", "lands"], "the description's columns in its order");
  assert.match(h, /<tr class="click" data-key="q2" draggable="true" data-drag="q2">/);
});

test("each state draws the columns its description sends, each cell the server's words, tone and link", () => {
  load(answer(running, "running"));
  let h = draw();
  assert.match(h, /<h3 class="sec">running <span class="n">9<\/span><\/h3>/);
  assert.deepEqual(heads(h), ["title", "project", "run", "pr", "ci", "lands"]);
  assert.match(h, /data-key="r1">.*?<td class="n">42m<\/td><td><a href="https:\/\/github\.com\/o\/r\/pull\/7"[^>]*>r#7<\/a><\/td><td class="bad">fail<\/td>/, "run, the PR linked, a failed CI in red");
  // NEGATIVE CONTROL: a row with no PR or CI draws the dim dash the server sends.
  assert.match(h, /data-key="s1">.*?<td class="n">2h10<\/td><td class="muted">-<\/td><td class="muted">-<\/td>/);
  const pr = [item("p1", { state: "review", waits_for: "merge of o/r#9", cells: { hold: { v: "merge of o/r#9", tip: sh("note", "merge of o/r#9") }, in: { v: "1h15" } } })];
  load(answer(pr, "on a PR"));
  h = draw();
  assert.deepEqual(heads(h), ["title", "project", "waiting on", "age", "pr", "ci", "lands"]);
  assert.match(h, /<td title="merge of o\/r#9">merge of o\/r#9<\/td><td class="n">1h15<\/td>/);
});

test("running and on a PR filter to their stuck rows, amber with the server's why; the filter is in the URL", async () => {
  load(answer(running, "running"));
  let h = draw();
  assert.match(h, /<div class="kb-tiles stiles kb-scroll"><button class="kb-tile on" data-qonly="" aria-pressed="true"><span class="tl">all<\/span><span class="tv">2<\/span><\/button><button class="kb-tile" data-tone="warn" data-qonly="stuck" aria-pressed="false"><span class="tl">stuck<\/span><span class="tv">1<\/span><\/button><\/div>/);
  assert.match(h, /<tr class="click" data-key="s1"><td class="wrap warn">title s1 <span class="warn">stalled<\/span> <span class="muted">STALLED 42m idle: PR #7 CI red<\/span><\/td>/, "a stuck row's title is amber, its word and why after it");
  assert.match(h, /<tr class="click" data-key="r1"><td class="wrap">title r1<\/td>/, "the control: a fine row's is not");
  asked = [];
  reply = answer([running[1]], "running", { rest: { all: 2, stuck: 1, only: "stuck" } });
  try {
    fire("click", { target: { dataset: {}, closest: (q) => (q === "[data-qonly]" ? { dataset: { qonly: "stuck" } } : null) } });
    await settle();
    assert.equal(run("st.views.flow"), "s=running&only=stuck");
    assert.ok(asked.includes("/api/tasks/running?only=stuck"), asked.join(" "));
    h = parts["q-list"].innerHTML;
    assert.match(h, /data-qonly="stuck" aria-pressed="true"><span class="tl">stuck<\/span><span class="tv">1<\/span>/);
    assert.doesNotMatch(h, /data-key="r1"/);
    // NEGATIVE CONTROL: nothing stuck is said so, and zero tiles are muted.
    load(answer([], "on a PR", { rest: { only: "stuck" } }));
    h = draw();
    assert.match(h, /<div class="kb-card muted">Nothing stuck on a PR\.<\/div>/);
    assert.match(h, /class="kb-tile on zero" data-qonly="stuck"/);
  } finally { reply = {}; }
});

test("#flow/stuck opens running with the stuck filter on", async () => {
  const r = run(`route("#flow/stuck")`);
  assert.deepEqual({ tab: r.tab, section: r.section, query: r.query }, { tab: "flow", section: "state", query: "s=stuck" });
  load(answer([]), {}, "s=stuck");
  assert.equal(run("qPicked()"), "running", "an old s=stuck picks running");
  asked = [];
  reply = answer([running[1]], "running", { rest: { all: 2, stuck: 1, only: "stuck" } });
  try {
    run("refreshQueue()");
    await settle(); await settle();
    assert.ok(asked.includes("/api/tasks/running?only=stuck"), "an old s=stuck reads running's stuck rows: " + asked.join(" "));
    assert.equal(run("st.views.flow"), "s=stuck", "the read's state is the server's to work out: no second read");
    const h = parts["q-list"].innerHTML;
    assert.match(h, /<h3 class="sec">running/);
    assert.match(h, /data-qonly="stuck" aria-pressed="true"/);
  } finally { reply = {}; }
});

test("a held item says what it waits on in the held list, and up next, which can all start, has no such column (ar-12078)", () => {
  const hold = (w, m) => ({ hold: { v: w, tip: sh("note", w) }, in: { v: m } });
  const w1 = item("w1", { state_word: "needs", waits_for: "ask A1", timing: { in_state: 30 }, cells: hold("ask A1", "30m") });
  const dated = item("d1", { state_word: "held", waits_for: "at:2027-01-05T09:00", timing: { in_state: 5 }, cells: hold("at:2027-01-05T09:00", "5m") });
  load(answer([w1, dated], "held"));
  let h = draw();
  assert.deepEqual(heads(h), ["title", "project", "priority", "waiting on", "waited", "lands"], "the held list shows what an item waits on");
  assert.match(h, /data-key="w1">.*?<td title="ask A1">ask A1<\/td><td class="n">30m<\/td>/);
  assert.match(h, /data-key="d1">.*?<td title="at:2027-01-05T09:00">at:2027-01-05T09:00<\/td>/);
  assert.match(h, /<button class="on" data-qchip="held" aria-pressed="true">held</, "its chip is on");
  assert.doesNotMatch(h, /data-qonly/, "held has no stuck filter");
  // NEGATIVE CONTROL: up next draws no waiting on cell, and running filters to stuck only.
  load(answer(items, "ready"));
  assert.ok(!heads(draw()).includes("waiting on"));
  load(answer(running, "running"));
  h = draw();
  assert.match(h, /data-qonly="stuck"/);
  assert.doesNotMatch(h, /data-qonly="waiting"/);
});

test("a click picks an entry: a state the table lists sets its chip, another opens its panel alone, and the open one again shuts it", async () => {
  load(data, {}, "");
  reply = (url) => url.startsWith("/api/tasks/backlog") ? cands() : url.startsWith("/api/tasks/running") ? answer(running, "running") : data;
  try {
    assert.equal(run("qPicked()"), "dispatch", "the rail's open entry starts picked");
    let h = draw();
    assert.doesNotMatch(h, /<table|id="qt-q"/, "a link's panel has no table");
    pick("dispatch");
    assert.equal(run("qfl.node"), "", "the head's entry starts open, so its click shuts it");
    assert.doesNotMatch(parts["q-list"].innerHTML, /sec-state/);
    asked = [];
    pick("running");
    assert.equal(run("st.views.flow"), "s=running");
    assert.equal(run("qPicked()"), "running");
    await settle();
    assert.ok(asked.includes("/api/tasks/running"), asked.join(" "));
    pick("running");
    assert.equal(run("qfl.node"), "");
    asked = [];
    pick("done");
    assert.equal(run("st.views.flow"), "s=done", "done today picks the table's done state");
    await settle();
    assert.ok(asked.includes("/api/tasks/done"), asked.join(" "));
  } finally { reply = {}; }
});

test("the rail's own pick names a state the read did not serve: the URL takes its chip and reads it once", async () => {
  load(data, {}, "");
  asked = [];
  reply = (url) => url.startsWith("/api/flow") ? null : answer(running, "running");
  try {
    run(`qfl.data = ${JSON.stringify({ line: rail({ open: "running" }) })}; qSync()`);
    await settle();
    assert.equal(run("st.views.flow"), "s=running");
    assert.deepEqual(tableReads(asked), ["/api/tasks/running"]);
    asked = [];
    run("qSync()");
    assert.deepEqual(asked, [], "the control: the served state is the pick, nothing more is read");
  } finally { reply = {}; }
});

test("a cold load whose rail answered before the table still reads the rail's pick", async () => {
  load(data, { table: null }, "");
  asked = [];
  reply = (url) => url.startsWith("/api/tasks/running") ? answer(running, "running") : data;
  try {
    run(`qfl.data = ${JSON.stringify({ line: rail({ open: "running" }) })}; qSync()`);
    assert.deepEqual(asked, [], "no table yet: nothing to set the chip on");
    run("refreshQueue()");
    for (let i = 0; i < 5; i++) await settle();
    assert.equal(run("st.views.flow"), "s=running");
    assert.equal(run("qst.state"), "running");
    assert.deepEqual(tableReads(asked), ["/api/tasks/queued", "/api/tasks/running"]);
  } finally { reply = {}; }
});

test("a sorted header says its direction, and the number columns are n", () => {
  const sorted = (c) => ({ ...c, sort: "desc", next_dir: "asc", next_sort: "run" });
  load(answer(running, "running", { table: { sort: "run", dir: "desc", columns: QCOLS.map((k) => (k === "run" ? sorted(col(k)) : col(k))) } }));
  const h = draw();
  assert.match(h, /<th class="n" aria-sort="descending" data-role="" data-label="run"><button class="thsort" data-tsort="run" data-tdir="asc" title="sort by run">run v<\/button><\/th>/);
});

test("a header sorts the table and a page pick pages it; a search restarts the page and keeps the sort", async () => {
  load(answer(running, "running"), {}, "s=running&q=dotfiles");
  asked = [];
  reply = answer(running, "running");
  const inTbl = (own) => ({ dataset: own, closest: (q) => (q === "[data-tbl]" ? { dataset: { tbl: "" } } : q === "[data-tsort]" && "tsort" in own ? { dataset: own } : q === "[data-tpg]" && "tpg" in own ? { dataset: own } : null) });
  try {
    fire("click", { type: "click", target: inTbl({ tsort: "run", tdir: "desc" }) });
    await settle();
    assert.equal(ctx.history.url, "#flow?s=running&q=dotfiles&sort=run");
    assert.equal(tableReads(asked).find((u) => u.includes("?")), "/api/tasks/running?q=dotfiles&sort=run");
    fire("click", { type: "click", target: inTbl({ tpg: "2" }) });
    await settle();
    assert.equal(ctx.history.url, "#flow?s=running&q=dotfiles&sort=run&pg=2");
    fire("input", { type: "input", target: { id: "qt-q", dataset: { tsearch: "" }, value: "x", closest: () => null } });
    typed();
    await settle();
    assert.equal(ctx.history.url, "#flow?s=running&q=x&sort=run");
  } finally { reply = {}; }
});

test("the table draws the page the server sends with its pager, and a table that fits draws none", () => {
  load(answer(items, "ready", { table: { total: 3, shown: 3, pager: { page: 1, pages: 2, per: 2 } } }));
  assert.match(draw(), /data-tpg="2"[^>]*>next<\/button><span class="muted" aria-live="polite">rows 1-2 of 3<\/span>/);
  load();
  assert.doesNotMatch(draw(), /tpager/, "the control: one page draws no pager");
});

test("a link to an item reads the page that holds it, and the URL keeps its state and page", async () => {
  load(data, {}, "");
  asked = [];
  reply = answer(running, "running", { table: { pager: { page: 3, pages: 3, per: 1 } } });
  try {
    run("st.arg = 'r1'; refreshQueue()");
    await settle();
    assert.ok(asked.includes("/api/tasks/queued?sel=r1"), "no chip: the server serves the stage the item is in: " + asked.join(" "));
    assert.equal(run("qst.sel"), "r1");
    assert.equal(run("st.views.flow"), "s=running&pg=3", "a re-read stays on the item's state and page");
    assert.equal(run("qPicked()"), "running");
    asked = [];
    run("refreshQueue()");
    await settle();
    assert.ok(asked.includes("/api/tasks/running?pg=3"), "with no link the view is read, no sel: " + asked.join(" "));
  } finally { reply = {}; }
});

test("a section id scrolls to it on Work and names no item; Candidates picks the agent board", async () => {
  load(data, {}, "");
  reply = (url) => url.startsWith("/api/tasks/backlog") ? cands() : data;
  // What the URL's `#flow/<id>` becomes (app.js innerRoute), then the tab's read.
  const go = (id) => run(`(() => { const r = innerRoute({ tab: "flow", arg: "${id}" }); st.arg = r.arg; st.section = r.section ?? null; return refreshQueue(); })()`);
  try {
    for (const id of ["state", "flow"]) {
      asked = [];
      go(id);
      await settle();
      assert.equal(run("st.section"), id);
      assert.equal(run("st.arg"), "work", "Work, the inner tab that holds it");
      assert.ok(!asked.some((u) => u.includes("sel=")), asked.join(" "));
    }
    go("candidates");
    await settle();
    assert.equal(run("st.section"), "state", "the backlog's panel");
    assert.equal(run("qPicked()"), "backlog");
    assert.equal(run("st.views.flow"), "", "and no chip was set");
    run("qfl.node = null");
    go("inbox");
    await settle();
    assert.equal(run("st.section"), "state", "the inbox's panel");
    assert.equal(run("qPicked()"), "inbox");
    // An old `#daily/outbox-intake` (layout::MOVED) arrives as the section, with no arg.
    run("qfl.node = null; st.arg = ''; st.section = 'inbox'; refreshQueue()");
    assert.equal(run(`innerRoute({ tab: "flow", arg: "stats" }).arg`), "stats", "#flow/stats opens Stats");
    assert.equal(run(`innerRoute({ tab: "flow", arg: "ucp-412" }).arg`), "ucp-412", "an item's slug stays the arg (RECORD_ARGS)");
    await settle();
    assert.equal(run("qPicked()"), "inbox", "a moved link picks the inbox too");
  } finally { reply = {}; run("qfl.node = null"); }
});

test("an item's slug opens that item; one outside the view is searched for once", async () => {
  load();
  asked = [];
  reply = data;
  try {
    run("st.arg = 'q1'; refreshQueue()");
    await settle(); await settle();
    assert.equal(run("qst.sel"), "q1", "the item's record opens");
    assert.equal(run("st.arg"), "");
    // Not in this view: the tab searches for it, and the read that has it opens it.
    reply = (url) => (url.includes("q=gone") ? answer([item("gone")]) : answer([]));
    run("qst.sel = ''; st.arg = 'gone'; st.views.flow = ''");
    run("refreshQueue()");
    await settle(); await settle(); await settle();
    assert.ok(asked.some((u) => u.startsWith("/api/tasks/queued?q=gone")), asked.join(" "));
    assert.equal(run("qst.sel"), "gone");
    // An unknown slug searches once and then gives up, with the table still drawn.
    reply = answer([]);
    run("qst.sel = ''; st.arg = 'nowhere'; st.views.flow = ''");
    run("refreshQueue()");
    await settle(); await settle(); await settle();
    assert.equal(run("st.arg"), "");
    assert.equal(run("qst.sel"), "");
  } finally { reply = {}; }
});

test("a link to a finished item opens it alone over the table, and keeps the URL's view", async () => {
  const d = item("d1", { state: "done", status: "ok", pr: "o/r#7", pr_label: "r#7", pr_url: "https://github.com/o/r/pull/7", pr_merged: true, cost_label: "$6.10" });
  load();
  reply = answer(items, "ready", { rest: { sel: d } });
  try {
    run("st.arg = 'd1'; refreshQueue()");
    await settle(); await settle(); await settle();
    assert.equal(run("qst.sel"), "d1");
    assert.equal(run("st.views.flow"), "s=ready");
    const h = parts["q-list"].innerHTML;
    assert.match(h, /<div class="panel"><div class="kb-card qitem done">/);
    assert.match(h, /PR <a[^>]*>r#7<\/a> merged/);
    assert.ok(h.indexOf("qitem done") < h.indexOf('id="qt-q"'), "the opened item, then the table");
    assert.doesNotMatch(h, /data-abar="(item|repo):|data-bump/, "an ok finish has no actions");
  } finally { reply = {}; }
});

// The shape agent-web's /api/tasks/backlog sends: the page hub_core::flow::backlog::section
// describes over the agent board's open rows, tasks rows with dispatch's ranking joined on
// (`order`, `start`, `why`, `blocked`), its table hub_core::table's Summary with its pager.
// The backlog's row 1 by its address (queue.js qCandId), as its verbs name it; and as a pattern.
const K2 = "home:agent:trader:- [ ] cand 2 #id/ar-2", K2RE = K2.replace(/[[\]]/g, "\\$&");
const cand = (n, o = {}) => ({ order: n, id: `ar-${n}`, title: `cand ${n}`, project: "p", profile: "home", owner: "agent", raw: `- [ ] cand ${n} #id/ar-${n}`, why: "focus", start: "auto", held: false, priority: "normal", blocked: [], ...o });
const candRows = () => [cand(1), cand(2, { project: "trader", priority: "urgent", blocked: ["no worker covers trader", "judge: skip, too big"] })];
const CAND_COLS = [["order", "#", true], ["project", "project"], ["id", "key"], ["title", "task", false, 30], ["start", "start"], ["why", "why"], ["blocked", "blocked"]]
  .map(([key, name, num, flex]) => ({ key, name, ...(num && { num }), ...(flex && { flex }) }));
// A row's cells as backlog.rs `cells` builds them: its start cell carries the board's address.
const candCells = (c) => [
  { v: String(c.order) }, { v: c.project, href: `#projects/${c.project}` }, { v: c.id }, { v: c.title },
  { v: c.start, ...(c.held ? { tone: "warn" } : { tone: "ok" }), ctl: { ctl: "cand", target: "", board: { profile: c.profile, project: c.project, owner: c.owner, raw: c.raw, id: c.id, priority: c.priority, held: c.held } } },
  { v: c.why, tone: "dim" },
  { v: c.blocked.length ? "" : "-", more: c.blocked.map((b) => ({ text: sh("note", b), tone: c.priority === "urgent" ? "bad" : "warn" })) },
];
const candLine = (text, tone) => ({ kind: "line", runs: [{ text: sh("note", text), tone }] });
const cands = (o = {}) => {
  const c = {
    rows: candRows(), auto: 2, urgent_blocked: 1, uncovered: ["trader"], as_of: "10:20",
    table: { q: "", state: "", sort: "", dir: "", total: 41, shown: 41, pager: { page: 1, pages: 2, per: 30 }, legend: sh("note", "clear: a worker takes it"),
      states: [{ name: "all", n: 41 }, { name: "clear", n: 30 }, { name: "blocked", n: 11, tone: "warn" }],
      columns: QCOLS.map((k) => col(k)),
      facets: [{ key: "blocked", on: [], clear: "", values: [{ value: "judge: skip", n: 9, pct: 50, on: false, q: 'blocked:"judge: skip"' }] }],
      links: [] },
    ...o,
  };
  const parts = [
    ...(c.urgent_blocked ? [candLine(`${c.urgent_blocked} urgent blocked`, "warn")] : []),
    ...(c.uncovered.length ? [candLine(`Worked on today, and no worker covers a row: ${c.uncovered.join(", ")}`, "warn")] : []),
    { kind: "keys", keys: "p promotes the selected row" },
    { kind: "table", pre: "c", id: "qc", hint: "search, or project:dotfiles", view: c.table, cols: CAND_COLS, rows: c.rows.map((r) => ({ cells: candCells(r) })), empty: sh("note", "No open board row to start.") },
  ];
  const head = { name: sh("note", "Candidates"), count: `${c.auto} auto`, tone: c.urgent_blocked ? "warn" : "plain", says: sh("note", `as of ${c.as_of}`), fold: { key: "candidates", hotkey: "C" } };
  return { stage: "backlog", errors: [], page: [{ id: "candidates", head, parts }] };
};
// The drawn start cell (its board verbs) of shown row `i`, and of a row `c` alone.
const startCell = (i) => run(`viewCell(qCandTbl(qcd.data).rows[${i}].cells[4], {})`);
const cellOf = (c, i) => run(`viewCell(${JSON.stringify(candCells(c)[i])}, {})`);

test("the inbox's panel is the waiting lines with their triage, and no queue table", () => {
  load(data, {}, "");
  try {
    const line = { from: "outbox", raw: "- a want", text: "a want", source: "human", since: null, held: null, hash: null, says: null, off: false };
    const view = { q: "", state: "", sort: "", dir: "", total: 1, shown: 1, states: [{ name: "all", n: 1 }], facets: [], columns: QCOLS.map((k) => col(k)) };
    const cols = ["title", "project", "source", "since", "hold", "answer"].map((key) => ({ key, name: key === "title" ? "line" : key }));
    const cells = [
      { v: "a want", ctl: { ctl: "inbox-approve", target: "0", lead: true } },
      { v: "outbox", tone: "dim" }, { v: "human" }, { v: "-" }, { v: "", tone: "warn" },
      { v: "no kept answer yet: Propose keeps one", tone: "dim", ctl: { ctl: "inbox-actions", target: "0", intake: [{ key: "edit", label: "Edit" }, { key: "drop", label: "Drop" }] } },
    ];
    run(`qfl.node = "inbox"; tri.data = ${JSON.stringify({ stage: "inbox", runner_on: true, projects: [], errors: [], inboxes: [], live: [],
      rows: [{ key: "l1", stage: "inbox", title: { role: "title", text: "a want" }, source: "human", detail: line }],
      page: [{ id: "inbox", parts: [{ kind: "table", pre: "i", id: "qi", hint: "search a waiting line", view, cols, rows: [{ cells }], empty: { text: "Nothing waits." } }] }] })}`);
    const h = draw();
    assert.match(h, /<h3 class="sec">inbox <span class="n">1<\/span><\/h3>/);
    assert.doesNotMatch(h, /id="qt-q"/, "the queue's table is not drawn under the inbox");
    assert.match(h, /<div id="q-inbox">.*id="qi-q" data-tsearch.*<td>human<\/td>/s, "the inbox is the shared table, with its search");
    run("qfl.node = 'queued'");
    assert.doesNotMatch(draw(), /q-inbox/, "the control: another pick draws no inbox panel");
  } finally { run("qfl.node = null; tri.data = null"); }
});

test("the agent board's panel is the Candidates table: urgent blocked a warn line, every header sorts, and no queue table", () => {
  load(data, {}, "");
  try {
    run(`qfl.node = "backlog"; qcd.data = ${JSON.stringify(cands())}`);
    const h = draw();
    assert.match(h, /<h3 class="sec">agent board <span class="n">312<\/span><\/h3>/);
    assert.doesNotMatch(h, /id="qt-q"/, "the queue's table is not drawn under the backlog");
    assert.match(h, /<div id="qc-fold">.*<span class="warn">1 urgent blocked<\/span>/s);
    assert.match(h, /<span class="warn">Worked on today, and no worker covers a row: trader<\/span>/);
    assert.match(h, /<div class="cline muted">2 auto, as of 10:20<\/div>/);
    assert.match(h, /<div data-tbl="c">.*id="qc-q"/s, "its bar sits in its own block, so its keys are c-prefixed");
    assert.match(h, /<button class="kb-tile" data-tone="warn" data-ts="blocked"><span class="tl">blocked<\/span><span class="tv">11<\/span><\/button>/);
    for (const c of ["order", "project", "id", "title", "start", "why", "blocked"]) assert.match(h, new RegExp(`data-tsort="${c}"`), `${c} sorts`);
    assert.match(h, /<a href="#projects\/trader">trader<\/a>/);
    assert.match(h, /<span class="bad">judge: skip, too big<\/span>/);
    assert.match(h, new RegExp(`<button class="btn sm" data-cact="start" data-k="${K2RE}" data-pending="cand:start:home:agent:trader:[^"]*">Start</button> <button class="btn sm" data-cact="promote" data-k="${K2RE}" data-pending="[^"]*">Sooner</button> <button class="btn sm" data-cact="demote" data-k="${K2RE}" data-pending="[^"]*">Later</button> <select data-cprio="${K2RE}" title="priority" data-pending="[^"]*">`), "the backlog's verbs, in its registry order, name the row by its address");
    assert.match(h, /<span class="bad">no worker covers trader<\/span>/, "an urgent row's blocks are bad");
    assert.match(cellOf(cand(4, { blocked: ["x"] }), 6), /<span class="warn">x<\/span>/, "the control: a normal row's are warn");
    assert.match(h, /<span class="muted" aria-live="polite">rows 1-30 of 41<\/span><\/nav>/, "the pager sits under the rows");
    assert.doesNotMatch(run(`qcd.data = ${JSON.stringify(cands({ urgent_blocked: 0 }))}; qCandFold()`), /urgent blocked/, "the control: no blocked urgent row, no line");
    assert.match(run("qcd.data = null; qcd.err = 'boom'; qCandFold()"), /^<div class="kb-card err">Candidates not read: boom<\/div>$/);
    assert.match(run("qcd.err = null; qCandFold()"), /Reading candidates\.\.\./);
    const held = cellOf(cand(3, { held: true }), 4);
    assert.doesNotMatch(held, /data-cact="start"/, "a held row does not start, as the board's own row says");
    assert.match(held, /data-cact="promote"/);
  } finally { run("qcd.data = null; qcd.err = null; qfl.node = null"); }
});

test("the Candidates are read while the backlog is picked, on the snapshot's event too, and dropped on another pick", async () => {
  load(data, {}, "");
  run(`QUERY.delete("/api/tasks/backlog")`);
  asked = [];
  reply = (url) => url.startsWith("/api/tasks/backlog") ? cands() : data;
  try {
    pick("backlog");
    await settle();
    assert.deepEqual(asked.filter((u) => u.startsWith("/api/tasks/backlog")), ["/api/tasks/backlog"]);
    assert.match(parts["q-list"].innerHTML, /<div id="qc-fold">/);
    asked = [];
    run(`TABS.flow.onEvent({ kind: "candidates" })`);
    await settle();
    assert.deepEqual(asked, ["/api/tasks/backlog"]);
    asked = [];
    run(`TABS.flow.onEvent({ kind: "queue" })`);
    await settle();
    assert.ok(!asked.some((u) => u.startsWith("/api/tasks/backlog")), `a queue event is not the snapshot's: ${asked.join(" ")}`);
    pick("done");
    assert.equal(run("qcd.data"), null, "another pick holds no rows");
    asked = [];
    run(`TABS.flow.onEvent({ kind: "candidates" })`);
    await settle();
    assert.deepEqual(asked, [], "the control: nothing reads them while another entry is picked");
  } finally { reply = {}; run("qfl.node = null"); }
});

test("a Candidates search asks the server with its own keys, and a page pick asks for that page", async () => {
  load(data, {}, "");
  run("qfl.node = 'backlog'");
  asked = [];
  reply = (url) => (url.startsWith("/api/tasks/backlog") ? cands() : data);
  try {
    const search = { id: "qc-q", dataset: { tsearch: "" }, value: "trader", closest: (q) => (q === "[data-tbl]" ? { dataset: { tbl: "c" } } : null) };
    fire("input", { type: "input", target: search });
    typed();
    await settle();
    assert.equal(run("st.views.flow"), "cq=trader", "the queue's own keys stay bare");
    assert.ok(asked.includes("/api/tasks/backlog?cq=trader"), asked.join(" "));
    assert.ok(!tableReads(asked).some((u) => u.includes("?")), "the queue's view is not re-read: " + asked.join(" "));
    asked = [];
    const pg = { dataset: { tpg: "2" } };
    fire("click", { type: "click", target: { dataset: { tpg: "2" }, closest: (q) => (q === "[data-tbl]" ? { dataset: { tbl: "c" } } : q === "[data-tpg]" ? pg : null) } });
    await settle();
    assert.equal(run("st.views.flow"), "cq=trader&cpg=2");
    assert.ok(asked.includes("/api/tasks/backlog?cq=trader&cpg=2"), asked.join(" "));
  } finally { reply = {}; run("st.views.flow = ''; qcd.data = null; qfl.node = null"); }
});

test("a board verb posts for the row its board address names, when another row shares its rank and id, and re-reads the rows while picked", async () => {
  load(data, {}, "");
  run("qfl.node = 'backlog'");
  posted = []; asked = [];
  reply = (url) => (url.startsWith("/api/action/board-write") ? { output: "ok" } : url.startsWith("/api/tasks/backlog") ? cands() : data);
  const where = { profile: "home", project: "trader", owner: "agent", raw: "- [ ] cand 2 #id/ar-2" };
  const body = (p) => JSON.parse(p.slice(p.indexOf(" ") + 1));
  try {
    // Negative control: two rows can share a rank and an id (one board's row on two sheets), so
    // neither names a row; its board address does.
    const r = candRows();
    Object.assign(r[0], { order: r[1].order, id: r[1].id });
    run(`qcd.data = ${JSON.stringify(cands({ rows: r }))}`);
    fire("click", { type: "click", target: { id: "", dataset: { cact: "start", k: K2 }, closest: () => null } });
    await settle();
    assert.match(posted[0], /^\/api\/action\/board-write /);
    assert.deepEqual(body(posted[0]), { verb: "start", ...where });
    assert.ok(asked.includes("/api/tasks/backlog"), asked.join(" "));
    for (const verb of ["promote", "demote"]) {
      posted = [];
      fire("click", { type: "click", target: { id: "", dataset: { cact: verb, k: K2 }, closest: () => null } });
      await settle();
      assert.deepEqual(body(posted[0]), { verb, ...where });
    }
    posted = [];
    fire("change", { type: "change", target: { dataset: { cprio: K2 }, value: "urgent", closest: () => null } });
    await settle();
    assert.deepEqual(body(posted[0]), { verb: "priority", priority: "urgent", ...where });
  } finally { reply = {}; run("qcd.data = null; qcd.msg = ''; qfl.node = null"); }
});

test("a priority picked on a candidate shows at once, holds over re-reads from before the write, and the next pick sends the row as the write left it", async () => {
  load(data, {}, "");
  run("qfl.node = 'backlog'");
  const raw = (p) => `- [ ] cand 2 #id/ar-2 #${p}`, key = (p) => `home:agent:trader:${raw(p)}`;
  // The board as notes has it: a write rewrites the row's priority and with it its raw.
  let board = "high";
  const served = (p) => cands({ rows: [cand(1), cand(2, { project: "trader", priority: p, raw: raw(p) })] });
  const shown = () => run("qCandBoards(qcd.data)[1]");
  const selected = () => startCell(1).match(/<option selected>(\w+)/)[1];
  posted = [];
  reply = (url) => {
    if (!url.startsWith("/api/action/board-write")) return url.startsWith("/api/tasks/backlog") ? served(beforeWrite(url) ? "high" : board) : data;
    board = JSON.parse(posted.at(-1).slice(posted.at(-1).indexOf(" ") + 1)).priority;
    return { output: `tagged ${raw(board)}`, record: { row: raw(board) } };
  };
  try {
    await run("qcd.refresh()");
    assert.equal(selected(), "high");
    // Every re-read the server's cache answers from its copy kept before the writes.
    beforeWrite = (url) => url.startsWith("/api/tasks/backlog");
    for (const [from, to] of [["high", "normal"], ["normal", "high"]]) {
      fire("change", { type: "change", target: { dataset: { cprio: key(from), pending: `cand:priority:home:agent:trader:ar-2` }, value: to, closest: () => null } });
      assert.equal(shown().priority, to, `${from} -> ${to} shows in the click`);
      await settle(); await settle();
      const sent = JSON.parse(posted.at(-1).slice(posted.at(-1).indexOf(" ") + 1));
      assert.deepEqual(sent, { verb: "priority", priority: to, profile: "home", project: "trader", owner: "agent", raw: raw(from) }, "sent for the row as the last write left it");
      assert.ok(asked.filter((u) => u.startsWith("/api/tasks/backlog")).length > 1, "the rows were read again after the write");
      assert.equal(shown().priority, to, `the re-read from before the write still shows ${to}`);
      assert.equal(selected(), to);
      assert.equal(shown().raw, raw(to), "the row's address is the one the server answered");
    }
    // Negative control: the re-read from before the writes is the old row, so only the held write shows the new one.
    assert.equal(served("high").page[0].parts.at(-1).rows[1].cells[4].ctl.board.priority, "high");
    beforeWrite = () => false;
    await run("qcd.refresh()");
    assert.equal(shown().priority, "high", "a read from after the writes shows the server's row");
    assert.equal(shown().raw, raw("high"));
  } finally { reply = {}; beforeWrite = () => false; run("qcd.data = null; qcd.msg = ''; qfl.node = null"); }
});

test("Drop asks why before it posts, and posts nothing without one", async () => {
  load(data, {}, "");
  run("qfl.node = 'backlog'");
  posted = [];
  reply = (url) => (url.startsWith("/api/action/board-write") ? { output: "dropped" } : url.startsWith("/api/tasks/backlog") ? cands() : data);
  try {
    run(`qcd.data = ${JSON.stringify(cands())}`);
    fire("click", { type: "click", target: { id: "", dataset: { cact: "drop", k: K2 }, closest: () => null } });
    await settle();
    assert.deepEqual(posted, [], "the first press only asks");
    assert.match(startCell(1), new RegExp(`<input data-cdropwhy="${K2RE}" value="" placeholder="why drop it"> <button class="btn sm danger" data-cdropgo="${K2RE}" data-pending="cand:drop:[^"]*">Drop</button>`));
    const go = () => fire("click", { type: "click", target: { id: "", dataset: { cdropgo: K2 }, closest: () => null } });
    go();
    await settle();
    assert.deepEqual(posted, [], "NEGATIVE CONTROL: no why, no post");
    assert.equal(run("qcd.msg"), "Say why it is dropped.");
    fire("input", { type: "input", target: { dataset: { cdropwhy: K2 }, value: " stale " } });
    assert.match(startCell(1), new RegExp(`data-cdropwhy="${K2RE}" value=" stale "`), "a redraw keeps what was typed");
    run("qCandTbl(qcd.data).rows.reverse()");
    assert.doesNotMatch(startCell(1), /data-cdropwhy/, "a re-read that re-ranks the rows leaves the drop box on its own row");
    go();
    await settle();
    assert.deepEqual(JSON.parse(posted[0].slice(posted[0].indexOf(" ") + 1)), { verb: "drop", why: "stale", profile: "home", project: "trader", owner: "agent", raw: "- [ ] cand 2 #id/ar-2" });
    assert.equal(run("qcd.dropping"), null);
  } finally { reply = {}; run("qcd.data = null; qcd.msg = ''; qcd.dropping = null; qfl.node = null"); }
});

test("show reads the table and, only when the backlog is picked, the Candidates beside it", async () => {
  for (const backlog of [false, true]) {
    load(data, {}, "");
    run(`Q_KEYS.forEach((k) => QUERY.delete(k)); QUERY.delete("/api/tasks/backlog"); qfl.node = ${backlog ? "'backlog'" : "null"}`);
    asked = [];
    reply = (url) => url.startsWith("/api/queue/projects") ? [] : url.startsWith("/api/tasks/backlog") ? cands() : data;
    run("TABS.flow.show()");
    await settle(); await settle(); await settle();
    const c = asked.filter((u) => u.startsWith("/api/tasks/backlog"));
    assert.deepEqual(c, backlog ? ["/api/tasks/backlog"] : [], `backlog ${backlog}: ${asked.join(" ")}`);
    if (backlog) assert.ok(asked.indexOf("/api/tasks/queued") < asked.indexOf(c[0]), `the table's read goes first: ${asked.join(" ")}`);
    assert.ok(!asked.some((u) => u.includes("counts=1") || u.includes("/api/queue/stats")), "no counts or stats read");
  }
  reply = {}; run("qfl.node = null; qcd.data = null");
});

test("a link that names a state picks it over the last panel picked", async () => {
  load(data, {}, "s=running");
  run("qfl.node = 'done'");
  reply = answer(running, "running");
  try {
    run("TABS.flow.show()");
    await settle();
    assert.equal(run("qPicked()"), "running");
  } finally { reply = {}; }
});

test("the rail is the tab's header: a phone reads it as a desktop does, there is no fold to open", async () => {
  load();
  asked = [];
  reply = data;
  ctx.matchMedia = () => ({ matches: true });
  try {
    run("refreshFlow()");
    await settle();
    assert.equal(asked.filter((u) => u.startsWith("/api/flow")).length, 1, "a phone reads the flow with no fold open");
    // The lanes table under it is its own fold (flow.js `lanesFold`), not the rail.
    const stats = drawStats(rail());
    assert.ok(stats.includes('<div id="flow-lanes">'));
    assert.doesNotMatch(stats.split('<div id="flow-lanes">')[0], /<details|data-pf=/, "the rail is not a fold");
  } finally {
    delete ctx.matchMedia;
    reply = {};
  }
});

test("the badge counts everything waiting on the human, whatever the view keeps", async () => {
  load();
  reply = answer(items, "ready", { rest: { needs_you: 3 } });
  run("refreshQueue()");
  await settle();
  assert.equal(run("qst.needs"), 3);
  reply = {};
});

test("the title cell is the server's words, wrapping where it needs to, the note in full in the opened row", () => {
  const long = "x".repeat(400);
  load(answer([item("u1", { title: { role: "title", text: long }, note: { role: "note", text: "held for the release" } })]));
  assert.match(draw(), new RegExp(`<td class="wrap">${long}</td>`));
  run("qst.sel = 'u1'");
  assert.match(draw(), /<tr class="wdet">.*held for the release/s);
});

test("the removed sections, stats line, done line and Candidates fold are gone", () => {
  for (const k of ["sections", "done", "checks", "finishedAt", "stats", "candCounts", "candErr"]) assert.ok(!(k in run("qst")), `qst.${k}`);
  for (const n of ["qStrip", "railDetail", "qDoneLine", "qDispatchBar", "qIsSection", "qPages", "Q_PRE", "refreshCandAll", "qCandSum", "qCandidates", "qCandOpen", "Q_COLS", "qCell", "qRow", "qDragOn", "qTitleCell"]) assert.equal(run(`typeof ${n}`), "undefined", n);
});

test("a row opens its detail: every header, the stages with gaps, the task folded", () => {
  const w = item("w1", {
    state: "running", type: "feat", size: "m", account: "k1", task: "do the thing", timing: { in_state: 130, wait: 5, run: 70 },
    timeline: [{ step: "queued", at: "2026-11-06T10:00:00Z", gap_min: null }, { step: "started", at: "2026-11-06T10:05:00Z", gap_min: 5 }, { step: "merged", at: null, gap_min: null, sha: "abcdef0123456" }],
  });
  load(answer([w], "running"));
  fire("click", { type: "click", target: target({}, "w1") });
  const h = parts["q-list"].innerHTML;
  assert.match(h, /<tr class="sel click" data-key="w1">.*?<\/tr><tr class="wdet"><td colspan="6"><div class="kb-card qitem running">/, "the detail opens right under its row, across the table");
  assert.match(h, /queued [^>]*? -> started [^>]*? \(\+5m\) -> merged abcdef01/);
  assert.match(h, /<details class="cfold" data-k="task:w1"><summary>Full task and details<\/summary><dl>/);
  for (const k of ["state", "in state", "wait", "run", "project", "kind", "size", "acct"]) assert.match(h, new RegExp(`<dt>${k}</dt>`), k);
  assert.match(h, /<dd>2h10<\/dd>/);
  assert.match(h, /do the thing/);
  fire("click", { type: "click", target: target({}, "w1") });
  assert.doesNotMatch(parts["q-list"].innerHTML, /wdet/, "the same row again shuts it");
});

// What the page's one document-level toggle listener (ui.js) does before the tab's own: the fold's own state goes into the map its root was painted with.
const toggle = (k, open) => { run(`qst.open[${JSON.stringify(k)}] = ${open}`); fire("toggle", { target: { open, dataset: { k } } }); };
test("an opened row's History fold starts shut, reads on opening, once, and drops what it read on shutting", async () => {
  load(answer([item("w1", { state: "review" })], "on a PR"), { sel: "w1" });
  asked = [];
  const hist = { attempts: 3, steps: 54, lines: [{ at: "2026-11-12T07:04:21-08:00", text: { role: "note", text: "started on lab:ucp-agent-10, sol on codex" } }, { at: "2026-11-12T07:16:54-08:00", text: { role: "note", text: "PR tries spent, escalated" } }] };
  let land;
  reply = (url) => url.startsWith("/api/queue/history") ? new Promise((r) => { land = r; }) : data;
  assert.match(draw(), /<details class="cfold" data-k="hist:w1"><summary>History<\/summary><\/details>/);
  assert.ok(!asked.some((u) => u.startsWith("/api/queue/history")), "a shut fold reads nothing");
  const fold = (open) => toggle("hist:w1", open);
  fold(true);
  assert.match(parts["q-list"].innerHTML, /data-k="hist:w1" open><summary>History<\/summary><div class="muted">Reading history\.\.\.<\/div>/);
  fold(true);
  assert.deepEqual(asked.filter((u) => u.startsWith("/api/queue/history")), ["/api/queue/history?slug=w1"], "the redraw's toggle while it reads asks for none");
  await settle();
  land(hist);
  await settle(); await settle();
  const h = parts["q-list"].innerHTML;
  assert.match(h, /<summary>History, 3 attempts \(54 steps, last 2\)<\/summary><div class="cline"><span class="muted">[^<]+<\/span> started on lab:ucp-agent-10, sol on codex<\/div><div class="cline">.*PR tries spent, escalated/);
  fold(false);
  assert.equal(run("qst.hist.w1"), undefined, "a shut fold holds nothing");
  assert.match(parts["q-list"].innerHTML, /data-k="hist:w1"><summary>History<\/summary><\/details>/);
  // A failed read says why; an item with no steps says so, never an empty fold.
  reply = (url) => url.startsWith("/api/queue/history") ? Promise.reject(new Error("notes: no record")) : data;
  run(`readHist("w1")`);
  await settle(); await settle();
  run(`qst.open["hist:w1"] = true`);
  assert.match(draw(), /<div class="kb-card err">History not read: notes: no record<\/div>/);
  run(`qst.hist.w1 = { data: { attempts: 0, steps: 0, lines: [], days: 30 } }`);
  assert.match(draw(), /History, 0 attempts \(0 steps\)<\/summary><div class="muted">No steps in the last 30 days\.<\/div>/);
  // Shutting the row (a click on it again) drops its History, read and fold both, so a reopen
  // starts shut and reads afresh.
  run(`qst.hist.w1 = { data: { attempts: 1, steps: 1, lines: [], days: 30 } }`);
  fire("click", { type: "click", target: target({}, "w1") });
  assert.deepEqual([run("Object.keys(qst.hist).length"), run(`qst.open["hist:w1"]`)], [0, undefined]);
  fire("click", { type: "click", target: target({}, "w1") });
  assert.match(parts["q-list"].innerHTML, /data-k="hist:w1"><summary>History<\/summary><\/details>/);
  reply = {};
});

test("an opened item an ask holds draws its Needs you rows' answer cards, Answer and Park as on Home; unread, it links Home's count", async () => {
  run(`st.agents = [{ target: "lab:w-1", session: "sid-1", items: ["w1"], short: "agent-1", question: { kind: "tool", text: "Run it?" } }]; st.waiting = { count: 2, href: "#home" }`);
  try {
    opened(item("w1", { state_word: "needs", session: "lab:w-1" }));
    let h = draw();
    assert.match(h, /<div class="qhold" title="tmux session lab:w-1">Waiting on you: <a href="#home">2 on Home<\/a><\/div>/, "before its row is read");
    run(`st.waiting = null`);
    assert.match(draw(), /<div class="qhold"[^>]*>Waiting on you: not read<\/div>/, "a count that was not read says so, never 0");
    // The rows Home lists for it (GET /api/home/need): each ask draws its card, Answer and Park.
    const ask = { id: "A1", title: { role: "title", text: "Ship it?" }, question: { role: "note", text: "Ship it?" }, options: ["yes", "no"], recommend: "yes", project: "dotfiles", kind: "question" };
    asked = [];
    reply = (url) => (url.startsWith("/api/home/need") ? [{ kind: "ask", label: "Question", ask }, { kind: "ask", label: "Question", ask: { ...ask, id: "A2" } }] : {});
    run("readNeed()");
    await settle(); await settle();
    assert.ok(asked.includes("/api/home/need?slug=w1"), asked.join(" "));
    h = draw();
    assert.match(h, /<div class="kb-card need k-ask" data-id="A1">[\s\S]*<div class="kb-card need k-ask" data-id="A2">/, "a second ask for the item draws too");
    assert.match(h, /<button class="btn" data-send>Answer<\/button><button class="btn" data-park /);
    assert.doesNotMatch(h, /Waiting on you/, "the card stands for the row, not a count beside it");
    // A session row draws the session's open dialog.
    run(`qst.need.w1 = { rows: [{ kind: "session", need: "turn", label: "Your turn", target: "lab:w-1" }] }`);
    assert.match(draw(), /<div class="kb-card need k-turn" data-t="lab:w-1" data-kind="tool" data-dlg="tool:[0-9a-z]+">/);
    // NEGATIVE CONTROL: a failed read drops the cards (the ask may have closed), keeps the count
    // line and says so.
    run(`st.waiting = { count: 0, href: "#home" }`);
    reply = () => { throw new Error("home: timed out"); };
    run("readNeed()");
    await settle(); await settle();
    h = draw();
    assert.doesNotMatch(h, /kb-card need/, "no card from the last read answers");
    assert.match(h, /<div class="qhold"[^>]*>Waiting on you: <a href="#home">0 on Home<\/a><\/div>/, "the server's 0 is shown as it is");
    assert.match(h, /Needs you not read: [^<]*timed out/);
    load(answer(running, "running"), { sel: "r1" });
    assert.doesNotMatch(draw(), /Waiting on you|kb-card need/, "an item no ask holds says nothing of it");
  } finally { reply = {}; run("st.agents = []; st.waiting = undefined"); }
});

test("an opened running item draws its session's Next phase on one line, the whole words on hover", () => {
  const whole = "P4 move the 10 Option<String> prose fields to Option<Shown>, Phases.next first, and every reader of them";
  run(`st.agents = [{ target: "lab:w-2", session: "sid-2", items: ["w2"], short: "agent-2", phases: { done: 3, total: 6, next: { role: "next", text: "P4 move the 10 Option<String>...", full: ${JSON.stringify(whole)} } } }]`);
  try {
    opened(item("w2", { state: "running", session: "lab:w-2" }));
    const h = draw();
    assert.match(h, /<div class="qnext"><div class="c12" title="Next: P4 move the 10 Option&lt;String&gt; prose fields to Option&lt;Shown&gt;, Phases\.next first, and every reader of them">Next: P4 move the 10 Option&lt;String&gt;\.\.\.<\/div><\/div>/);
    // NEGATIVE CONTROL: a session with no next phase draws no Next line.
    run(`st.agents[0].phases.next = null`);
    assert.doesNotMatch(draw(), /qnext/);
    // An empty Shown (a next phase or note with no words) is no line either.
    run(`st.agents[0].phases.next = { role: "next", text: "" }`);
    assert.doesNotMatch(draw(), /qnext/);
    opened(item("w2", { state: "running", session: "lab:w-2", note: { role: "note", text: "" } }));
    assert.doesNotMatch(draw(), /qhold/);
  } finally { run("st.agents = []"); }
});

// What GET /api/action serves for the rows the queue states name, and one session row.
const P = (name) => ({ name, required: true });
const ROWS = [
  { name: "item-return", label: "Return to board", describe: "return it", danger: false, confirm: "once", on: "item", params: [P("target"), P("why")] },
  { name: "item-cancel", label: "Cancel", describe: "cancel it", danger: true, confirm: "twice", on: "item", params: [P("target")] },
  { name: "item-requeue", label: "Back to queue", describe: "requeue it", danger: false, confirm: "once", on: "item", params: [P("target")] },
  { name: "item-reopen", label: "Reopen", describe: "reopen it", danger: false, confirm: "once", on: "item", params: [P("target"), P("why")] },
  { name: "hold-repo", label: "Hold this repo", describe: "hold its repo", danger: false, confirm: "once", on: "hold", params: [P("target"), P("hours"), P("reason")] },
  { name: "stop", label: "Stop", describe: "stop its session", danger: false, confirm: "once", on: "session", params: [P("target")] },
];

test("an opened item carries the row actions the server says it offers, and a finished ok one none", () => {
  run(`AB.rows = ${JSON.stringify(ROWS)}`);
  const acts = { queued: ["dispatch-start", "item-return", "item-cancel"], running: ["stop", "item-cancel"], review: ["item-requeue", "hold-repo", "item-cancel"] };
  try {
    load(answer([item("a1", { state: "running", actions: acts.running })], "running"), { sel: "a1" });
    let h = draw();
    assert.match(h, /<span class="abar" data-abar="item:a1"><button class="btn sm danger" data-abn="item-cancel" title="cancel it">Stop and cancel<\/button><\/span>/, "a running item's Cancel says it stops the session");
    assert.doesNotMatch(h, /data-abn="stop"/, "a session's row is not an item's");
    assert.match(h, /data-bump="a1"/);
    load(answer([item("q1", { actions: acts.queued })], "ready"), { sel: "q1" });
    assert.match(draw(), /data-abar="item:q1"><button class="btn sm" data-abn="item-return"[^>]*>Return to board<\/button> <button class="btn sm danger" data-abn="item-cancel"[^>]*>Cancel</);
    load(answer([item("p1", { state: "review", repo: "home-config", actions: acts.review })], "on a PR"), { sel: "p1" });
    h = draw();
    assert.match(h, /data-abar="item:p1"><button class="btn sm" data-abn="item-requeue"[^>]*>Back to queue<\/button> <button class="btn sm danger" data-abn="item-cancel"[^>]*>Cancel</, "an item on a PR cancels too");
    load(answer([item("w1", { state_word: "needs", actions: acts.queued })], "ready"), { sel: "w1" });
    assert.match(draw(), /data-abar="item:w1">[^]*?data-abn="item-cancel"[^>]*>Cancel</, "an item an ask holds has no live session: a plain Cancel");
    load(answer([item("w1", { state_word: "needs", actions: [] })], "ready"), { sel: "w1" });
    assert.doesNotMatch(draw(), /data-abar="item:w1"/, "NEGATIVE CONTROL: no actions offered, no bar");
    assert.match(h, /data-abar="repo:p1"><button class="btn sm" data-abn="hold-repo"[^>]*>Hold this repo</);
    load(answer([item("p2", { state: "review", actions: acts.review })], "on a PR"), { sel: "p2" });
    assert.doesNotMatch(draw(), /data-abar="repo:/, "NEGATIVE CONTROL: no PR repo, no hold");
    opened(item("f1", { state: "done", status: "failed", actions: ["item-reopen"] }));
    assert.match(draw(), /data-abar="item:f1"><button class="btn sm" data-abn="item-reopen"/);
    opened(item("d1", { state: "done", status: "ok", pr: "o/r#7", pr_label: "r#7", pr_merged: true, cost_label: "$6.10", actions: [] }));
    h = draw();
    assert.doesNotMatch(h, /data-abar="(item|repo):|data-bump/, "an ok finish is not reopened from here");
    // A detail drawn before /api/action answered fills in when the rows arrive.
    run("AB.rows = null; AB.err = null");
    load(answer([item("q2", { actions: acts.queued })], "ready"), { sel: "q2" });
    assert.match(draw(), /<span class="abar" data-abar="item:q2"><\/span>/, "the bar is there, empty, while the rows are read");
    run(`AB.rows = ${JSON.stringify(ROWS)}`);
    assert.match(run(`abInner("item:q2")`), /data-abn="item-return"/);
    assert.match(h, /PR r#7 merged/);
    assert.match(h, /\$6\.10/);
  } finally { run("AB.rows = null"); }
});

// ar-12637: which rows an item offers is hub-core's (flow::items::actions, served as the item's
// `actions`), so the page draws those and never re-derives them from the rail's per-state list.
test("an item's bar draws the rows the server says it offers, not its state's rail list", () => {
  const link = { name: "item-link", label: "Wire to task", describe: "wire it", danger: false, confirm: "once", on: "item", params: [P("target"), P("row")] };
  run(`AB.rows = ${JSON.stringify([...ROWS, link])}`);
  try {
    load(answer([item("solo", { state: "running", actions: ["item-link", "item-cancel"] })], "running"), { sel: "solo" });
    assert.match(draw(), /data-abar="item:solo"><button class="btn sm" data-abn="item-link"[^>]*>Wire to task<\/button>/);
    load(answer([item("w", { state: "running", row: "dotfiles:ar-2", actions: ["item-cancel"] })], "running"), { sel: "w" });
    run(`qfl.data = ${JSON.stringify({ line: rail({ actions: { running: ["item-link", "item-cancel"] } }), grafana: null })}`);
    const h = draw();
    assert.doesNotMatch(h, /data-abn="item-link"/, "NEGATIVE CONTROL: the rail lists it, the item does not offer it");
    assert.match(h, /data-abn="item-cancel"/);
  } finally { run("AB.rows = null"); }
});

test("the repo hold asks in Flow's words and posts the PR's repo for 4 hours", async () => {
  run(`AB.rows = ${JSON.stringify(ROWS)}`);
  try {
    load(answer([item("p1", { state: "review", repo: "home-config" })], "on a PR"), { sel: "p1" });
    draw();
    run(`abPress("repo:p1", { abn: "hold-repo" })`);
    const h = run(`abInner("repo:p1")`);
    assert.match(h, /Hold home-config for 4 hours\? Dispatch skips its rows and agent-land merges no PR into it\./);
    assert.match(h, /data-abin="reason"/, "the reason is typed; the repo and span are the record's");
    assert.doesNotMatch(h, /data-abin="(target|hours)"/);
    posted = [];
    run(`AB.vals["repo:p1"] = { reason: "bad merge" }; abPress("repo:p1", { abgo: "" })`);
    await settle(); await settle();
    assert.deepEqual(posted.filter((p) => p.startsWith("/api/action/")), [`/api/action/hold-repo ${JSON.stringify({ confirm: true, target: "home-config", hours: "4", reason: "bad merge" })}`]);
  } finally { run("AB.rows = null; AB.armed = {}; AB.msg = {}; AB.vals = {}"); }
});

// Bug bash 2026-12-07, findings 3 to 6: the bar sends only complete forms and keeps its state.
const plainOf = (v) => JSON.parse(JSON.stringify(v));
const abReset = () => run("AB.rows = null; AB.err = null; AB.armed = {}; AB.msg = {}; AB.vals = {}");

test("a required input left blank keeps Yes disabled and posts nothing; typing it enables Yes in place", async () => {
  run(`AB.rows = ${JSON.stringify(ROWS)}`);
  try {
    run(`actBar("item:r1", ["item-return"], { target: "r1" })`);
    run(`abPress("item:r1", { abn: "item-return" })`);
    let h = run(`abInner("item:r1")`);
    assert.match(h, /<input class="abin" data-abin="why" value="" placeholder="why \(required\)" aria-label="why \(required\)">/);
    assert.match(h, /<button class="btn sm" data-abgo data-pending="ab:item:r1" data-off disabled>Yes, return to board<\/button>/, "Yes waits for the why");
    // While its write runs, a redraw draws Yes busy and Cancel off (the layer's pending, not the bar's own).
    run(`MUTATE_PENDING.add("ab:item:r1")`);
    assert.match(run(`abInner("item:r1")`), /data-abgo data-pending="ab:item:r1"(?: data-off)? disabled aria-busy="true">.*data-abno disabled>/);
    run(`MUTATE_PENDING.delete("ab:item:r1")`);
    posted = [];
    run(`abPress("item:r1", { abgo: "" })`);
    await settle(); await settle();
    assert.deepEqual(posted.filter((p) => p.startsWith("/api/action/")), [], "NEGATIVE CONTROL: a blank why posts nothing");
    assert.match(run(`abInner("item:r1")`), /Type why first\./);
    assert.equal(run(`AB.armed["item:r1"].name`), "item-return", "the confirm stays armed");
    // The input listener enables Yes without a redraw, so the field keeps its focus.
    run(`var __yes = { disabled: true }; abType({ value: "dup", dataset: { abin: "why" }, closest: () => ({ dataset: { abar: "item:r1" }, querySelector: () => __yes }) })`);
    assert.equal(run("__yes.disabled"), false);
    run(`abType({ value: "  ", dataset: { abin: "why" }, closest: () => ({ dataset: { abar: "item:r1" }, querySelector: () => __yes }) })`);
    assert.equal(run("__yes.disabled"), true, "blank space is blank");
    run(`AB.vals["item:r1"] = { why: "dup" }; abPress("item:r1", { abgo: "" })`);
    await settle(); await settle();
    assert.deepEqual(posted.filter((p) => p.startsWith("/api/action/")), [`/api/action/item-return ${JSON.stringify({ confirm: true, target: "r1", why: "dup" })}`]);
  } finally { abReset(); }
});

test("a refused run keeps the armed confirm and the typed text, says why, and a twice row asks Sure? again", async () => {
  run(`AB.rows = ${JSON.stringify(ROWS)}`);
  reply = (url) => { if (url.startsWith("/api/action/")) throw new Error("item-cancel refused"); return {}; };
  try {
    run(`actBar("item:c1", ["item-cancel"], { target: "c1" })`);
    run(`abPress("item:c1", { abn: "item-cancel" }); abPress("item:c1", { abgo: "" }); abPress("item:c1", { abgo: "" })`);
    await settle(); await settle();
    assert.deepEqual(plainOf(run(`AB.armed["item:c1"]`)), { name: "item-cancel", twice: false }, "armed, back at its first step");
    let h = run(`abInner("item:c1")`);
    assert.match(h, /^<span class="capask">Cancel\?/, "the danger row asks its Sure? again before the next try");
    assert.match(h, /Cancel \(c1\) failed\. [^<]*item-cancel refused/);
    const before = posted.length;
    run(`abPress("item:c1", { abgo: "" })`);
    await settle();
    assert.equal(posted.length, before, "NEGATIVE CONTROL: the first Yes after a refusal posts nothing");
    h = run(`abInner("item:c1")`);
    assert.match(h, /^<span class="capask">Sure\? Cancel\?/);
    run(`actBar("item:r2", ["item-return"], { target: "r2" }); abPress("item:r2", { abn: "item-return" }); AB.vals["item:r2"] = { why: "dup" }; abPress("item:r2", { abgo: "" })`);
    await settle(); await settle();
    assert.equal(run(`AB.vals["item:r2"].why`), "dup", "the typed why stays for the next try");
  } finally { reply = {}; abReset(); }
});

test("a failed read of the action rows says so on every bar with a Retry, and Retry reads them again", async () => {
  abReset();
  reply = (url) => { if (url === "/api/action") throw new Error("Could not read action (HTTP 502)"); return {}; };
  try {
    run(`actBar("item:n1", ["item-return"], { target: "n1" })`);
    await settle(); await settle();
    const h = run(`abInner("item:n1")`);
    assert.match(h, /Actions not read: Could not read action \(HTTP 502\)/);
    assert.match(h, /<button class="btn sm" data-abretry>Retry<\/button>/);
    reply = (url) => (url === "/api/action" ? ROWS : {});
    run(`abPress("item:n1", { abretry: "" })`);
    await settle(); await settle();
    assert.match(run(`abInner("item:n1")`), /data-abn="item-return"/);
    assert.doesNotMatch(run(`abInner("item:n1")`), /not read/);
  } finally { reply = {}; abReset(); }
});

test("a running item's Stop and cancel label is on its Cancel only, not on every row of the bar", () => {
  run(`AB.rows = ${JSON.stringify(ROWS)}`);
  try {
    load(answer([item("a2", { state: "running", actions: ["item-requeue", "item-cancel"] })], "running"), { sel: "a2" });
    const h = draw();
    assert.match(h, /data-abn="item-requeue"[^>]*>Back to queue<\/button> <button class="btn sm danger" data-abn="item-cancel"[^>]*>Stop and cancel</);
  } finally { abReset(); }
});

test("negative control: an item with no PR and no report is flagged, and an unknown cost reads -", () => {
  opened(item("u1", { state: "done", status: "ok", unproven: true }));
  const h = draw();
  assert.match(h, /class="qbad"[^>]*>! no PR, no proof</);
  assert.match(h, /<span title="dollars[^>]*>-<\/span>/);
  assert.doesNotMatch(h, /\$0/);
});

test("a finished item a link opened says how it ended, and who cancelled it and why; a PR with no recorded merge says so", () => {
  opened(item("c", { state: "done", status: "cancelled", cancelled_by: "9fd0d2fd", cancel_why: sh("note", "dead chain") }));
  let h = draw();
  assert.match(h, /done, cancelled/);
  assert.match(h, /cancelled by<\/[^>]+>[^]*9fd0d2fd/);
  assert.match(h, /cancel reason<\/[^>]+>[^]*dead chain/);
  opened(item("d", { state: "done", status: "ok" }));
  assert.doesNotMatch(draw(), /cancelled by/, "the control: a finish that ran has no such line");
  opened(item("m1", { state: "done", pr: "o/r#7", pr_label: "r#7", pr_url: "u", pr_merged: false }));
  assert.match(draw(), /PR <a href="u"[^>]*>r#7<\/a> merge not recorded/);
  opened(item("m2", { state: "done", pr: "1796", pr_label: "#1796", pr_url: null }));
  assert.match(draw(), /PR #1796 merge not recorded/);
});

test("an opened item links its session, project, row, PR and the PR's CI runs; the project cell links too", () => {
  const links = [
    { what: "session", text: sh("sub", "agent-3"), href: "#sessions/sessions/w1" },
    { what: "project", text: sh("sub", "dotfiles"), href: "#projects/dotfiles" },
    { what: "row", text: sh("sub", "ar-1726"), href: "#projects/agent-runtime?row=ar-1726" },
    { what: "pr", text: sh("sub", "o/r#7"), href: "https://github.com/o/r/pull/7" },
    { what: "ci", text: sh("sub", "CI runs of o/r#7"), href: "#infra/runs?bq=pr:=o%2Fr%237" },
  ];
  load(answer([item("w1", { links, cells: { project: { v: "dotfiles", href: "#projects/dotfiles" } } })]));
  assert.match(draw(), /<td><a href="#projects\/dotfiles">dotfiles<\/a><\/td>/, "the project cell is its page");
  fire("click", { type: "click", target: target({}, "w1") });
  const h = parts["q-list"].innerHTML;
  assert.match(h, /<div class="cline qlinks">session <a class="tl" href="#sessions\/sessions\/w1">agent-3<\/a>, project <a class="tl" href="#projects\/dotfiles">dotfiles<\/a>, row <a class="tl" href="#projects\/agent-runtime\?row=ar-1726">ar-1726<\/a>, pr <a class="tl" href="https:\/\/github.com\/o\/r\/pull\/7" target="_blank" rel="noopener">o\/r#7<\/a>, <a class="tl" href="#infra\/runs\?bq=pr:=o%2Fr%237">CI runs of o\/r#7<\/a><\/div>/);
  load(answer([item("w1")]));
  fire("click", { type: "click", target: target({}, "w1") });
  assert.doesNotMatch(parts["q-list"].innerHTML, /qlinks/, "an item that names nothing draws no line");
  fire("click", { type: "click", target: target({}, "w1") });
});

test("an up-next row carries its start place and priority, urgent amber; one with no start place has no number", () => {
  const q1 = item("q1", { priority: "urgent", start: 1, cells: { order: { v: "1" }, priority: { v: "urgent", tone: "warn" }, in: { v: "10m" } } });
  load(answer([q1, item("h", { hold: "after r", cells: { order: { v: "" } } })]));
  const h = draw();
  assert.match(h, /<tr class="click" data-key="q1" draggable="true" data-drag="q1"><td class="n">1<\/td><td class="wrap">title q1<\/td><td class="muted">-<\/td><td class="warn">urgent<\/td><td class="n">10m<\/td>/);
  assert.match(h, /<tr class="click" data-key="h"><td class="n"><\/td>/, "negative control: no start place, no number, no drag");
  assert.doesNotMatch(h.slice(h.indexOf('id="qt-q"')), /after r|Legend|<td>ready<\/td>/, "no chip, so no legend and no state cell");
  assert.doesNotMatch(h, /Dispatch paused|Run fleet-dispatch now/, "the verdict lines are the rail's, not the table head's");
});

test("each flow verdict line is drawn on Stats as hub-core describes it, named by its entry, linked, and a runner's line carries its Run now", () => {
  const TEXT = "Dispatch paused 2h00m: load 31 is over its cap of 24. See the fleet-pace skill.";
  const said = sayLine("dispatch", TEXT, "warn", "#flow/state?s=ready");
  assert.doesNotMatch(drawStrip(rail(), null, "", "", said), /Dispatch paused/, "Work draws no verdict line");
  const html = drawStats(rail(), null, "", said);
  assert.match(html, /<div class="cline cbody">dispatch: <a class="warn" href="#flow\/state\?s=ready">Dispatch paused 2h00m: load 31 is over its cap of 24\. See the fleet-pace skill\.<\/a><\/div>/, "named by its entry, its page linked");
  // NEGATIVE CONTROL: a verdict with nothing wrong draws no line.
  assert.doesNotMatch(drawStats(rail()), /Dispatch paused|class="flow"><\/div>/);
  run(`AB.rows = [{ name: "runner-run", label: "Run now", describe: "start a pass", danger: false, confirm: "once", on: "runner", params: [] }]`);
  try {
    const hold = sayLine("dispatch", "Dispatch hold 3h00m.", "bad", "", "fleet-dispatch");
    assert.match(drawStats(rail(), null, "", hold), /<span class="bad">Dispatch hold 3h00m\.<\/span><\/div><span class="abar" data-abar="flow:fleet-dispatch"><button class="btn sm" data-abn="runner-run" title="start a pass">Run fleet-dispatch now<\/button><\/span>/);
  } finally { run("AB.rows = null"); }
});

// ui.md rule 7: the page opens on one head, its title with Add to queue, which opens the kit
// dialog; a refused add answers inside the dialog.
test("the head is the page head with Add to queue; the add form is the dialog's, and a refusal stays in it", async () => {
  load();
  const h = draw();
  assert.match(h, /^<div id="qt-head"><div class="seg fseg istrip[^]*?<\/div><div class="kb-phead"><h2 class="sec" id="sec-flow">Flow<\/h2><div class="kb-pact"><span class="muted fnote">as of 10:20<\/span><button type="button" class="btn primary" data-dlgopen="q-new">Add to queue<\/button><\/div><\/div>/);
  assert.doesNotMatch(h + parts["q-list"].innerHTML, /qadd|id="q-task"|q-add/, "no inline composer");
  const f = run("qst.draft = { project: '', mode: 'plan', priority: 'low', tags: 'ui', task: 'half typed' }; qFields()");
  assert.match(f, /<label>Task<textarea id="q-task"[^>]*autofocus>half typed<\/textarea><\/label>/, "the draft fills it again");
  assert.match(f, /<option value="plan" selected>Plan first<\/option>/);
  // NEGATIVE CONTROL: no project picked, nothing is posted and the reason is the dialog's.
  parts["q-new-msg"] = part();
  posted = [];
  run("(() => { const was = qSaveDraft; qSaveDraft = () => {}; qAdd(); qSaveDraft = was; })()");
  await settle();
  assert.equal(parts["q-new-msg"].textContent, "Pick a project.");
  assert.equal(posted.filter((p) => p.startsWith("/api/action/item-add ")).length, 0);
});

// A page opened on a linked Flow view reads its stage's list once, with that view; any other tab still
// reads it once for the nav badge. Each case loads the scripts into a fresh context and fires the
// page's DOMContentLoaded listeners in the order the scripts added them.
const loadAt = async (hash) => {
  const ready = [], urls = [];
  const d = { ...doc, addEventListener: (ev, f) => { if (ev === "DOMContentLoaded") ready.push(f); } };
  const c = vm.createContext({
    console, document: d, window: { addEventListener() {} }, URLSearchParams,
    setInterval: () => 0, clearInterval() {}, setTimeout: () => 0,
    EventSource: function () { return { addEventListener() {}, close() {} }; },
    matchMedia: () => ({ matches: false, addEventListener() {} }),
    MutationObserver: function () { return { observe() {}, disconnect() {} }; },
    location: { pathname: "/", hash },
    history: { url: "", replaceState(a, b, u) { this.url = u; } },
    // Only the URLs count here: no reply ever lands, so nothing renders.
    fetch: (url) => { urls.push(url); return new Promise(() => {}); },
  });
  // The page's own script order, since the listeners' order is what this checks.
  const page = readFileSync(new URL("../src/index.html", dir), "utf8");
  for (const [, f] of page.matchAll(/<script src="\/static\/([\w-]+\.js)/g)) vm.runInContext(readFileSync(new URL(f === "kb-ui.js" ? "../../web-kit/kb-ui.js" : f, dir), "utf8"), c, { filename: f });
  ready.forEach((f) => f());
  await settle();
  return tableReads(urls);
};

test("a linked Flow view reads once with its view, and another tab reads once for the badge", async () => {
  const linked = await loadAt("#flow/state?s=running");
  assert.equal(linked.length, 1, linked.join(" "));
  assert.equal(linked[0], "/api/tasks/running", "the linked chip's stage");
  assert.equal((await loadAt("#board")).length, 1);
});

test("a failed read of the projects says so in the add dialog, and Add says it too in place of Pick a project", async () => {
  load(data, {}, "");
  run(`QUERY.delete("/api/queue/projects"); qst.projects = []; qst.projectsErr = null`);
  const real = ctx.fetch;
  ctx.fetch = async (url, o) => (url.startsWith("/api/queue/projects")
    ? { ok: false, status: 500, statusText: "", headers: { get: () => "text/plain" }, text: async () => "no map" } : real(url, o));
  try { await run("TABS.flow.show()"); } finally { ctx.fetch = real; }
  assert.match(run("qFields()"), /Projects not read: Could not read queue \(HTTP 500\): no map\./);
  // A show that reads them takes it off.
  await run("TABS.flow.show()");
  assert.doesNotMatch(run("qFields()"), /not read/);
});

test("the rail's head is its own sentence over the verdict lines; a stage's question heads its panel", () => {
  const LINE = "An urgent item sat ready too long.";
  const said = [...sayLine("dispatch", LINE, "bad", "#fleet/dispatch", "fleet-dispatch"), ...sayLine("dispatch", "22 more could start.", "warn")];
  const HEAD = "Bottleneck: on a PR, 24h in 20, out 2: land failed, checks: fast tier (19). Owner: agent-land.";
  const r = rail({ links: { dispatch: { question: sh("note", "What starts a session on a ready item?") } }, head: { text: sh("note", HEAD), tone: "warn", key: "review" } });
  const w = drawStrip(r, null, "dispatch", "", said), h = drawStats(r, null, "dispatch", said);
  assert.doesNotMatch(w, /Bottleneck|An urgent item/, "the head and the verdict lines are Stats'");
  assert.match(h, /<div class="warn err">Bottleneck: on a PR, 24h in 20, out 2: land failed, checks: fast tier \(19\)\. Owner: agent-land\.<\/div><div class="flow"><div class="cline cbody">dispatch:/, "the head, in its tone, with no links, over the verdict lines");
  assert.equal(h.split(LINE).length - 1, 1, "the verdict line is said once");
  assert.equal((h.match(/data-abar="flow:fleet-dispatch"/g) || []).length, 1, "and its Run now, once");
  assert.match(h, /dispatch: <span class="warn">22 more could start\.<\/span>/, "the other lines stay");
  assert.match(w, /<div class="muted fq">What starts a session on a ready item\?<\/div>/, "the question heads Work's panel");
  // NEGATIVE CONTROL: with no head every said line is still in place, and no head line is drawn.
  const bare = drawStats(rail({ head: null }), null, "dispatch", said);
  assert.equal(bare.split(LINE).length - 1, 1);
  assert.doesNotMatch(bare, /Bottleneck/);
  assert.doesNotMatch(drawStrip(rail(), null, "dispatch"), /class="muted fq"/, "no question, no empty line");
});

test("on a PR's panel links its oldest PR off the page and leaves its land failures as a line", () => {
  const URL = "https://github.com/o/r/pull/7";
  const subs = [{ text: sh("note", "failed checks: fast tier 19"), to: null, hot: false },
    { text: sh("note", "oldest r#7, 2.0d"), to: null, href: URL, hot: false }];
  const h = drawBoth(rail({ nodes: { review: { subs } } }), null, "review");
  assert.match(h, /<div class="ract"><a class="glink" href="https:\/\/github\.com\/o\/r\/pull\/7">oldest r#7, 2\.0d<\/a>/, "the oldest PR is a link in the panel");
  // NEGATIVE CONTROL: a subline with no href and no view is no link.
  assert.doesNotMatch(h, /<a class="glink"[^>]*>failed checks/);
});

// agent-web-shot waits on #main's data-drawn. A page opened on `#flow/inbox` learns the inbox is the
// picked panel only when /api/flow lands, so its waiting-lines read starts after the rail's: the mark
// holds off until that read answers too (ar-8227), else the shot shows "Reading the waiting lines...".
test("a page opened on #flow/inbox is marked drawn only after the waiting lines answer", async () => {
  const main = Object.assign(el(), { dataset: {} }), frames = [], waits = new Map(), urls = [], ready = [];
  const d = { ...doc, getElementById: (id) => (id === "main" ? main : doc.getElementById(id)), addEventListener: (ev, f) => { if (ev === "DOMContentLoaded") ready.push(f); } };
  const reply = (body) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" });
  const c = vm.createContext({
    console, document: d, window: { addEventListener() {} }, URLSearchParams,
    setInterval: () => 0, clearInterval() {}, setTimeout: () => 0,
    performance: { now: () => 1 },
    requestAnimationFrame: (f) => frames.push(f),
    EventSource: function () { return { addEventListener() {}, close() {} }; },
    matchMedia: () => ({ matches: false, addEventListener() {} }),
    MutationObserver: function () { return { observe() {}, disconnect() {} }; },
    location: { pathname: "/", hash: "#flow/inbox" },
    history: { url: "", replaceState(a, b, u) { this.url = u; } },
    // Each read answers when the test says; /api/flow and the inbox's are the two it holds.
    fetch: (url) => { urls.push(url); return new Promise((done) => waits.set(url, () => done(reply(url.startsWith("/api/flow/lanes") ? { ...noRows(), cols: [], unrecorded: 0, error: null } : url.startsWith("/api/flow/stats") ? { ...noRows(), error: null } : url.startsWith("/api/flow") ? { line: rail(), grafana: null } : url.startsWith("/api/tasks/inbox") ? noInbox() : url.startsWith("/api/tasks/") ? answer([]) : [])))); },
  });
  const page = readFileSync(new URL("../src/index.html", dir), "utf8");
  for (const [, f] of page.matchAll(/<script src="\/static\/([\w-]+\.js)/g)) vm.runInContext(readFileSync(new URL(f === "kb-ui.js" ? "../../web-kit/kb-ui.js" : f, dir), "utf8"), c, { filename: f });
  ready.forEach((f) => f());
  vm.runInContext("conn.open = true; drawnCheck()", c);
  const flush = async () => { await settle(); await settle(); for (const f of frames.splice(0)) f(); await settle(); };
  const answerAll = async (skip) => { for (const [u, f] of [...waits]) if (!skip || !u.startsWith(skip)) { waits.delete(u); f(); } await flush(); };
  await answerAll("/api/tasks/inbox");
  await answerAll("/api/tasks/inbox");
  assert.ok(urls.some((u) => u.startsWith("/api/tasks/inbox")), `the inbox's lines are read: ${urls.join(" ")}`);
  assert.equal(main.dataset.drawn, undefined, "the waiting lines are still out");
  for (let i = 0; i < 20 && waits.size; i++) await answerAll();
  await flush();
  assert.equal(main.dataset.drawn, "flow", `reads: ${urls.join(" ")}; tab ${vm.runInContext("st.tab", c)}`);
});

// Row drag (ar-8246): the up-next table in its own order draws its rows draggable, and a drop
// between two writes the item's place through the shared action route.
test("the ready table's rows drag only in its own order on its first page, and a drop posts item-place", async () => {
  const two = [item("q1", { start: 1 }), item("q2", { start: 2 }), item("q3", { start: 3 }), item("h1", { start: null })];
  const drawn = (d, over) => { load(d); if (over) run(`Object.assign(qst, ${JSON.stringify(over)})`); return draw(); };
  const dragged = (h) => [...h.matchAll(/data-drag="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(dragged(drawn(answer(two))), ["q1", "q2", "q3"], "a row the server lets move draws the shared drag");
  assert.match(drawn(answer(two)), /<tr class="click" data-key="q1" draggable="true" data-drag="q1"/);
  // Which rows move is the server's (flow::items `drags`: up next in its own order on its first
  // page, hub-core `only_up_next_in_its_own_order_drags`); the page draws what it says.
  assert.deepEqual(dragged(drawn(answer(two.map((i) => ({ ...i, drag: false }))))), [], "NEGATIVE CONTROL: rows the server holds still do not drag");
  assert.deepEqual(dragged(drawn(answer([item("r1", { state: "running" })], "running"))), [], "NEGATIVE CONTROL: running rows do not drag");
  load(answer(two));
  posted = []; reply = {};
  const trs = Object.fromEntries(["q1", "q2", "q3"].map((id) => [id, { dataset: { drag: id }, classList: { add() {}, remove() {} }, getBoundingClientRect: () => ({ top: 0, height: 10 }), closest: (sel) => (sel === "table" ? { querySelectorAll: () => Object.values(trs) } : trs[id]) }]));
  const dropEv = (id, y) => ({ target: trs[id], clientY: y, preventDefault() {}, dataTransfer: { setData() {} } });
  fire("dragstart", dropEv("q3", 0));
  fire("drop", dropEv("q1", 2));
  await settle();
  assert.deepEqual(posted, [`/api/action/item-place ${JSON.stringify({ target: "q3", first: "1" })}`], "q3 dropped over q1 is placed first");
  assert.equal(run("qst.msg"), "Placed q3 first.");
  posted = [];
  fire("dragstart", dropEv("q1", 0));
  fire("drop", dropEv("q2", 9));
  await settle();
  assert.deepEqual(posted, [`/api/action/item-place ${JSON.stringify({ target: "q1", after: "q2" })}`], "q1 dropped under q2 follows q2");
});

test("the active chip lists up next, running and on a PR in the one table, read from /api/tasks/active", async () => {
  load();
  let h = draw();
  assert.match(h, /<div class="flow seg"><button data-qchip="active" aria-pressed="false">active<\/button><button data-qchip="held" aria-pressed="false">held<\/button>/, "the chips sit under the rail, off");
  const flow = drawStrip(rail());
  assert.deepEqual([...flow.matchAll(/data-rail="([^"]+)"/g)].map((m) => m[1]), ORDER, "no rail node for it: active is no pipeline state");
  const rows = [
    item("q1", { timing: { in_state: 10 }, cells: { stage: { v: "up next" } } }),
    item("r1", { state: "running", pr: "o/r#7", pr_label: "r#7", pr_url: "https://github.com/o/r/pull/7", ci: "pass", ci_tone: "ok", timing: { in_state: 42, run: 42 }, cells: { stage: { v: "running" } } }),
    item("w1", { state_word: "needs", waits_for: "ask A1", timing: { in_state: 30 }, cells: { stage: { v: "up next" } } }),
    item("p1", { state: "review", waits_for: "merge of o/r#9", timing: { in_state: 75 }, cells: { stage: { v: "on a PR" } } }),
  ];
  const stages = ["queued", "running", "queued", "review"];
  const got = answer(rows, "active");
  got.rows.forEach((r, n) => { r.stage = stages[n]; });
  asked = [];
  reply = got;
  try {
    fire("click", { target: { id: "", dataset: {}, closest: (q) => (q === "[data-qchip]" ? { dataset: { qchip: "active" } } : null) } });
    await settle(); await settle();
    assert.equal(run("st.views.flow"), "s=active");
    assert.ok(asked.includes("/api/tasks/active"), asked.join(" "));
    h = parts["q-list"].innerHTML;
    assert.match(h, /<button class="on" data-qchip="active" aria-pressed="true">active</, "the chip is on");
    assert.match(h, /<div id="sec-state" class="spanel kb-card"><div class="fhead rhead"><div class="ftitle"><h3 class="sec">active <span class="n">4<\/span><\/h3><\/div>/, "its panel heads the table with the total");
    assert.equal((h.match(/<table/g) || []).length, 1, "the shared table, one");
    assert.equal((h.match(/id="qt-q"/g) || []).length, 1, "its search");
    assert.deepEqual(heads(h), ["title", "project", "stage", "run", "waiting on", "in state", "pr", "ci", "lands"]);
    assert.deepEqual([...h.matchAll(/data-key="(\w+)"><td[^>]*>[^<]*<\/td><td[^>]*>[^<]*<\/td><td>([^<]+)<\/td>/g)].map((m) => [m[1], m[2]]),
      [["q1", "up next"], ["r1", "running"], ["w1", "up next"], ["p1", "on a PR"]], "each row says its stage in the chips' words");
    // NEGATIVE CONTROL: another chip draws no stage column.
    load();
    assert.ok(!heads(draw()).includes("stage"));
  } finally { reply = {}; }
});
