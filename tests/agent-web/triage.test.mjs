// Unit tests for Flow's inbox panel (.local/src/agent-web/static/triage.js, `#flow/inbox`), run by
// `node --test` from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm
// context; the DOM, fetch and prompt are stubs. What the review holds is
// hub_core::intake_review and what each button runs is action_table's intake rows, both tested in
// Rust; this checks the page draws the server's page of lines on the shared table (its view keys
// under `i` in the read, the summary's headers and bar), gates each action on its line, that every
// button posts its action-table row with the params that row takes, a row that confirms only once
// its question under the line (actbar.js) is answered, and that a project's inbox
// switch posts Settings' writer, and that a click on a line opens it in place with its steps and
// twins read on open.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const on = {};
const panel = Object.assign(el(), { innerHTML: "", addEventListener: (ev, f) => { (on[ev] ??= []).push(f); } });
// The listeners sit on the Flow tab; the panel is what triRender paints.
const flow = Object.assign(el(), { addEventListener: (ev, f) => { (on[ev] ??= []).push(f); } });
const doc = { getElementById: (id) => (id === "q-inbox" ? panel : id === "flow" ? flow : el()), addEventListener() {}, createElement: el, body: el(), querySelector: el, querySelectorAll: () => [], activeElement: null };
const NOW = Math.floor(Date.now() / 1000);

// hub_core::intake_review::Line as served: `text` and `held` are Shown notes, `written` the raw
// line less its bullet (what File as starts from).
const note = (text) => (text == null ? null : { role: "note", text });
const line = (l) => ({ ...l, words: l.text, text: note(l.text), held: note(l.held), written: l.raw.replace(/^[-* ]+/, "").replace(/^\[ \] /, "") });
const LINES = [
  { from: "outbox", raw: "- fix waybar chip", text: "fix waybar chip", source: "human", since: NOW - 3 * 3600, held: null, hash: "0123456789", says: { role: "note", text: "file on dotfiles: fix(waybar): x" }, off: false },
  { from: "outbox", raw: "- new idea", text: "new idea", source: "capture", since: null, held: null, hash: null, says: null, off: false },
  { from: "agent-runtime", owner: "human", raw: "- [ ] P6 review", text: "P6 review", source: "follow-up", since: NOW - 600, held: "left: needs a human call", hash: "abcdefabcd", says: { role: "note", text: "skip" }, off: false, writer: "ar-77", trace: "ar-12", row: "ar-12" },
  { from: "game", owner: "human", raw: "- jump", text: "jump", source: "red", since: null, held: "inbox off", hash: null, says: null, off: true },
  { from: "agent-runtime", owner: "agent", raw: "- an agent note", text: "an agent note", source: "human", since: null, held: "agent sheet", hash: null, says: null, off: true },
].map(line);
// hub_core::table's summary as agent-web sends it beside the page of rows: the columns are
// hub_core::tasks::Row's, in its order (the ones this table labels, and owner for its facet).
const col = (key) => ({ key, sort: "", next_sort: key, next_dir: "desc", role: key === "title" ? "lead" : "" });
const TABLE = {
  q: "", state: "", sort: "", dir: "", total: 5, shown: 5,
  states: [{ name: "all", n: 5 }, { name: "waiting", n: 1 }, { name: "proposed", n: 1 }, { name: "held", n: 1, tone: "warn" }, { name: "off", n: 2 }],
  columns: ["title", "project", "owner", "since", "source", "hold", "answer"].map(col),
  facets: [{ key: "owner", on: [], clear: "", values: [{ value: "human", n: 2, pct: 67, on: false, q: "owner:human" }] }],
};
const REVIEW = {
  runner_on: true,
  projects: ["agent-runtime", "dotfiles", "game"],
  errors: [],
  inboxes: [
    { profile: "home", project: "agent-runtime", lines: 1, off: false },
    { profile: "home", project: "game", lines: 1, off: true },
  ],
  // /api/tasks/inbox: a tasks row per line, the line itself its `detail`.
  stage: "inbox",
  rows: LINES.map((l, i) => ({ key: `l${i}`, stage: "inbox", title: { role: "title", text: l.words }, project: l.owner == null ? null : l.from, owner: l.owner ?? null, source: l.source, detail: l })),
  table: TABLE,
  live: ["0123456789", "abcdefabcd"],
};

TABLE.picks = { sums: [], rows: LINES.map((_, i) => ({ key: `l${i}` })) };

// Serialized hub-core parts beside the task rows; action tests use the real shared drawer.
const cols = ["title", "project", "source", "since", "hold", "answer"].map((key, i) => ({ key, name: ["line", "project", "source", "age", "why held", "kept answer"][i], num: key === "since" }));
const fixtureTable = () => ({ kind: "table", pre: "i", id: "qi", hint: "search, or project:dotfiles source:red -owner:agent", view: TABLE, cols,
  empty: { text: "Nothing waits in the outbox or a project's inbox." }, rows: LINES.map((l, i) => ({ cells: [
    { v: l.words, ctl: { ctl: "inbox-approve", target: String(i), lead: true } },
    { v: l.from, ...(l.owner == null ? { tone: "dim" } : { href: `#projects/${l.from}` }) },
    { v: l.source }, { v: l.since == null ? "-" : i === 0 ? "3h00m" : "10m" },
    { v: l.held?.text || "", tone: "warn" },
    { v: l.off ? `${l.held.text}: no sweep reads it` : l.says?.text || "no kept answer yet: Propose keeps one", tone: "dim", ctl: { ctl: "inbox-actions", target: String(i), intake: [
      ...[["file", "File as..."], ["dup", "Dup of..."], ["skip", "Skip: why"], ["sheet", "To sheet"]].map(([key, label]) => ({ key, label, off: l.off || !l.hash ? { role: "note", text: "unkept" } : null })),
      ...(l.owner == null ? [{ key: "move", label: "Move to...", off: l.off ? { role: "note", text: "off" } : null }] : []),
      { key: "edit", label: "Edit" }, { key: "drop", label: "Drop" },
    ] } },
  ] })) });
REVIEW.page = [{ id: "inbox", parts: [
  { kind: "line", runs: [{ text: { text: "runner" }, tone: "dim" }, { text: { text: "inbox-triage" }, href: "#sessions/runners/inbox-triage" }, { text: { text: ": on" }, tone: "dim" }] },
  { kind: "ctl", ctl: "inbox-review", target: "" },
  { kind: "line", runs: [{ text: { text: "#inbox/off:" }, tone: "dim" }, { text: { text: "game" }, tone: "warn" }, { text: { text: "every project in Flow, intake" }, href: "#flow/gates" }] },
  { kind: "ctl", ctl: "inbox-switches", target: "" },
  fixtureTable(),
] }];

// An opened line's reads: its steps in the intake record (hub_core intake_trace) and its twins.
const TRACE = { rows: [{ id: "ar-12", steps: [
  { phase: "inbox", at: NOW - 600, word: note("captured from outbox"), by: "human", n: 1, last: NOW - 600 },
  { phase: "row", at: NOW - 60, word: note("row ar-12 opened"), by: "inbox-triage", n: 1, last: NOW - 60, link: "#projects/rows/ar-12" },
] }] };
const TWINS = { twins: [{ id: "ar-9", percent: 81, text: { role: "note", text: "P6 review again" }, owner: "agent" }] };
// The rows the panel posts, as GET /api/action serves them (hub_core action_table/intake.rs).
const prm = (name, required = true) => ({ name, kind: "line", required });
const SHEET = [prm("target"), prm("project"), prm("owner", false), prm("profile", false)];
const actRow = (name, params, confirm = "once") => ({ name, label: { edit: "Edit", drop: "Drop", move: "Move", restore: "Restore", apply: "Apply", propose: "Propose" }[name.split("-")[1]] || name, describe: name, danger: false, confirm, on: "intake", params });
const ACTS = [
  actRow("intake-propose", [prm("project", false)]), actRow("intake-apply", [prm("only")]),
  actRow("intake-change", [prm("target"), prm("action"), ...["project", "lane", "rows", "id", "why"].map((k) => prm(k, false))], "no"),
  actRow("outbox-move", [prm("target"), prm("project")]), actRow("outbox-drop", [prm("target"), prm("why", false)]), actRow("outbox-edit", [prm("target"), prm("to")]),
  actRow("inbox-drop", [...SHEET, prm("why", false)]), actRow("inbox-edit", [...SHEET, prm("to")]), actRow("inbox-restore", SHEET), actRow("captures-restore", [prm("target")]),
];
let posts = [], prompts = [], reads = [];
// The refusal the next write is answered with, "" for none.
let refuse = "";
const ctx = vm.createContext({
  console, document: doc, window: { addEventListener() {} }, location: { reload() {} },
  setTimeout: () => 0, clearTimeout() {}, URLSearchParams,
  prompt: (q) => { prompts.push(q); return ctx.answer; },
  fetch: async (path, opts) => {
    if (opts && opts.method === "POST") {
      posts.push([path, JSON.parse(opts.body)]);
      if (refuse) return { ok: false, status: 400, statusText: "", headers: { get: () => "text/plain" }, text: async () => refuse };
    } else reads.push(path);
    const body = path === "/api/action" ? ACTS : path.startsWith("/api/tasks/inbox") ? REVIEW : path.startsWith("/api/log/intake") ? TRACE : path.startsWith("/api/intake/twins") ? TWINS : { action: "x", output: "answer changed" };
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" };
  },
});
// What intake.js takes from scripts this page does not load: queue.js's read of the intake record,
// which an opened line reads too, and settings.js's gates prefix.
vm.runInContext('const INTAKE_TRACE_API = "/api/log/intake", GATES_PRE = "gb";', ctx);
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "app.js", "table.js", "select.js", "page.js", "triage.js", "intake.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (code) => vm.runInContext(code, ctx);
run("st.tab = 'flow'");
await run("abLoad()");

async function shown() {
  run('triSelect("waiting"); PICKED.clear(); tri.said = null; AB.armed = {}; AB.vals = {}; AB.msg = {};');
  await run("TRIAGE.show(), triRead()");
  posts = []; prompts = []; reads = [];
  return panel.innerHTML;
}
// A click on the control drawn as data-t=t (data-i=i), as the panel's one listener gets it.
const click = async (t, i, extra = {}) => {
  const b = { dataset: { t, i: String(i) }, disabled: false, tagName: "BUTTON", ...extra };
  for (const f of on.click) await f({ target: { closest: () => b } });
  await run("triRead()");
};
// The shared selection (select.js) as the drawn page finds it: a ticked line is an approved one.
const PICKS = 'pickView("qi-body", "", { sums: [], rows: tri.data.rows.map((r) => [r.key]) })';
const tick = (i) => run(`pickTick(${PICKS}, ${i}, true)`);
const bar = () => run(`pickBar(${PICKS})`);
const apply = () => run(`pickActs(${PICKS})[0].run()`);
// The question open in the panel or the selection's bar: its bar's key and its HTML, null when none is asked.
const asked = () => {
  const key = run("Object.keys(AB.armed)[0]");
  if (!key) return null;
  const page = panel.innerHTML + bar(), at = page.indexOf(`data-abar="${run(`esc(${JSON.stringify(key)})`)}"`);
  assert.ok(at > 0, `the page draws the question asked on ${key}`);
  return { key, html: page.slice(at).split("</tr>")[0] };
};
// A press on the open question's button (abgo, its Yes; abno, Cancel) with `typed` in its inputs.
const press = async (what, typed = {}) => {
  const { key } = asked();
  run(`Object.assign(AB.vals[${JSON.stringify(key)}] ||= {}, ${JSON.stringify(typed)}); abPress(${JSON.stringify(key)}, { ${what}: "" })`);
  for (let i = 0; i < 12; i++) await new Promise((r) => setImmediate(r));
};
const row = (h, text) => h.split("<tr").find((r) => r.includes(text));

test("the shipped page loads the shared drawer before inbox control registration", () => {
  const html = readFileSync(new URL("../src/index.html", dir), "utf8");
  assert.ok(html.indexOf('/static/page.js') < html.indexOf('/static/triage.js'));
});

test("the inbox is the shared table: its bar, sortable headers, state tiles, and each line's project, source, age, why held and kept answer", async () => {
  const h = await shown();
  assert.doesNotMatch(h.replace(/<dialog[^]*?<\/dialog>/g, ""), /<h2/, "the rail's panel head names it; the panel draws no head of its own (the Filters sheet's title is the kit's)");
  assert.match(h, /<div data-tbl="i">/, "its view keys are the i-prefixed ones");
  assert.match(h, /id="qi-q" data-tsearch placeholder="search, or project:dotfiles/, "a search box that takes key:value filters");
  assert.match(h, /data-ts="held"[^>]*><span class="tl">held<\/span><span class="tv">1<\/span>/, "a state tile per chip");
  for (const label of ["line", "project", "age", "source", "why held", "kept answer"]) assert.match(h, new RegExp(`title="sort by ${label}">${label}<`));
  assert.match(h, /data-fkey="owner"/, "the undrawn owner column's facet is in the bar");
  assert.doesNotMatch(h, /<table>|class="rec"/, "no bare table");
  assert.match(h, /href="#sessions\/runners\/inbox-triage">inbox-triage<\/a>.*: on/);
  assert.match(h, /<tr data-picks="/, "its rows can be ticked");
  assert.doesNotMatch(h, /data-t="(approve|apply)"/, "the panel draws no box or Apply of its own");
  const kept = row(h, "fix waybar chip"), inbox = row(h, "P6 review");
  assert.match(kept, /fix waybar chip/);
  assert.match(kept, /class="muted">outbox/);
  assert.match(kept, /3h00m/);
  assert.match(kept, /file on dotfiles: fix\(waybar\): x/);
  assert.match(inbox, /href="#projects\/agent-runtime">agent-runtime/);
  assert.match(inbox, /10m/);
  assert.match(inbox, /class="warn">left: needs a human call/);
  assert.match(row(h, "new idea"), /no kept answer yet: Propose keeps one/);
  assert.match(row(h, "jump"), /class="warn">inbox off/);
});

test("a search, a tile or a sort reads the server's view under the i keys, and the URL keeps it", async () => {
  await shown();
  // A view change starts its read; the read after it is the one in force once it settles.
  run("tri.view({ q: 'project:dotfiles source:red' })");
  await run("triRead()");
  assert.equal(reads.at(-1), "/api/tasks/inbox?iq=project%3Adotfiles+source%3Ared");
  assert.match(run("st.views.flow"), /iq=project%3Adotfiles\+source%3Ared/);
  run("tri.view({ s: 'held' })");
  await run("triRead()");
  assert.equal(reads.at(-1), "/api/tasks/inbox?iq=project%3Adotfiles+source%3Ared&is=held");
  run("st.views.flow = ''");
});

test("an approval outlives a view change while its line still waits, and goes once it does not", async () => {
  await shown();
  tick(0);
  tick(2);
  assert.match(bar(), /Apply 2 approved/);
  REVIEW.live = ["abcdefabcd"];
  try {
    await run("triRead()");
    assert.match(bar(), /Apply 1 approved/, "pruned by live, not by the rows on screen");
  } finally { REVIEW.live = ["0123456789", "abcdefabcd"]; }
});

test("each listed project's #inbox/off switch posts Settings' writer and reads again", async () => {
  const h = await shown();
  assert.match(h, /data-t="inbox" data-p="home\/agent-runtime" data-v="off"[^>]*>agent-runtime on<\/button>/);
  assert.match(h, /data-t="inbox" data-p="home\/game" data-v="on"[^>]*>game <span class="warn">off<\/span><\/button>/);
  assert.match(h, /href="#flow\/gates">every project in Flow, intake<\/a>/);
  await click("inbox", 0, { dataset: { t: "inbox", p: "home/game", v: "on" } });
  assert.deepEqual(posts, [["/api/action/project-switch", { profile: "home", target: "game", field: "inbox", value: "on", confirm: true }]]);
  assert.match(panel.innerHTML, /game inbox on\./);
});

test("an inbox switch marks the review and Flow's project tables stale (they show the inbox too)", async () => {
  await shown();
  run(`querySet("/api/settings/projects", { intake: {} })`);
  assert.equal(run(`queryPeek(TRI_API).stale`), false, "the inbox was just read");
  const b = { dataset: { t: "inbox", p: "home/game", v: "on" }, disabled: false, tagName: "BUTTON" };
  for (const f of on.click) await f({ target: { closest: () => b } });
  for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r));
  assert.equal(run(`queryPeek("/api/settings/projects").stale`), true, "Flow reads the project tables again on its next show");
  assert.equal(run(`queryPeek(TRI_API).stale`), true, "the inbox is due a read: the panel's queryTab reads it");
});

test("a line acts only as far as it can: no kept answer moves or drops, an inbox-off or agent-sheet line only drops", async () => {
  const h = await shown();
  const kept = row(h, "fix waybar chip"), bare = row(h, "new idea"), inbox = row(h, "P6 review"), off = row(h, "jump");
  assert.doesNotMatch(kept, /disabled/);
  assert.match(bare, /data-t="file" data-i="1"[^>]* disabled/);
  assert.match(bare, /data-t="move" data-i="1" aria-label="move to"[^>]*><option value="">Move to...<\/option><option value="agent-runtime">/);
  assert.doesNotMatch(inbox, /data-t="move"/, "notes outbox move takes outbox lines only");
  assert.match(inbox, /data-t="drop" data-i="2"[^>]*>Drop</, "a project line drops through its sheet");
  assert.match(off, /inbox off: no sweep reads it/);
  for (const [i, why] of [[1, /Propose makes one/], [3, /inbox is off/], [4, /agent sheet/]]) {
    assert.match(run(`pickOff(${PICKS}, ${i})`), why);
    tick(i);
  }
  assert.equal(bar(), "", "a line with nothing to apply is never ticked");
  assert.match(off, /data-t="drop" data-i="3"[^>]*>Drop</, "a drop needs no sweep");
  const agent = row(h, "an agent note");
  assert.match(agent, /agent sheet: no sweep reads it/);
  assert.match(agent, /data-t="sheet" data-i="4"[^>]* disabled/);
  assert.match(agent, /data-t="drop" data-i="4"[^>]*>Drop</);
});

test("approved lines apply together through intake-apply, after its one ask", async () => {
  await shown();
  tick(0);
  tick(2);
  assert.match(bar(), /data-pact="0" data-pending="tri:apply" data-lock="tri">Apply 2 approved</);
  await apply();
  assert.deepEqual(posts, [], "nothing goes before the Yes");
  assert.match(asked().html, /File the 2 approved lines as their kept answers say\?/);
  await press("abgo");
  assert.deepEqual(posts, [["/api/action/intake-apply", { only: "0123456789,abcdefabcd", confirm: true }]]);
  assert.match(panel.innerHTML, /answer changed/);
  assert.equal(asked(), null, "the question goes with its run");
});

test("an approval changed under an asked Apply drops the question, which names the lines approved before it", async () => {
  await shown();
  tick(0);
  await apply();
  assert.match(asked().html, /File the 1 approved line as/);
  tick(2);
  assert.equal(asked(), null);
  assert.deepEqual(posts, []);
});

test("File as, Dup of, Skip and To sheet change the kept answer; an empty answer to Dup or Skip runs nothing", async () => {
  await shown();
  ctx.answer = "fix(waybar): stale chip #low";
  await click("file", 0);
  ctx.answer = "";
  await click("dup", 0);
  await click("skip", 0);
  ctx.answer = "said twice";
  await click("skip", 2);
  await click("sheet", 2);
  assert.deepEqual(posts, [
    ["/api/action/intake-change", { target: "0123456789", action: "file", rows: "fix(waybar): stale chip #low" }],
    ["/api/action/intake-change", { target: "abcdefabcd", action: "skip", why: "said twice" }],
    ["/api/action/intake-change", { target: "abcdefabcd", action: "file", lane: "human" }],
  ]);
  assert.equal(asked(), null, "intake-change asks nothing");
});

test("Move and Drop route an outbox line by its raw words through notes outbox", async () => {
  await shown();
  const sel = { dataset: { t: "move", i: "1" }, value: "game" };
  for (const f of on.change) await f({ target: { closest: () => sel } });
  assert.match(asked().html, /Move (&quot;|")new idea(&quot;|") to game(&#39;|')s inbox\?/);
  assert.doesNotMatch(asked().html, /data-abin/, "a move has nothing to type");
  await press("abgo");
  await click("drop", 0);
  await press("abgo");
  await click("drop", 1);
  await press("abno");
  assert.equal(asked(), null, "Cancel drops the question, never the line");
  assert.deepEqual(posts, [
    ["/api/action/outbox-move", { target: "- new idea", project: "game", confirm: true }],
    ["/api/action/outbox-drop", { target: "- fix waybar chip", confirm: true }],
  ]);
  assert.deepEqual(prompts, []);
  assert.equal(sel.value, "", "the picker resets for the next move");
});

test("Drop takes a project's line out through inbox-drop, with its project and the sheet's owner", async () => {
  await shown();
  await click("drop", 2);
  const q = asked().html;
  assert.match(q, /from agent-runtime(&#39;|')s inbox\?/);
  assert.deepEqual([...q.matchAll(/data-abin="(\w+)"/g)].map((m) => m[1]), ["why"], "the one input is the why: the line's place is given, a blank profile too");
  await press("abgo", { why: "row ar-1 done" });
  await click("drop", 4);
  await press("abgo");
  assert.deepEqual(posts, [
    ["/api/action/inbox-drop", { target: "- [ ] P6 review", project: "agent-runtime", owner: "human", why: "row ar-1 done", confirm: true }],
    ["/api/action/inbox-drop", { target: "- an agent note", project: "agent-runtime", owner: "agent", confirm: true }],
  ]);
});

test("Propose runs the dry run, and a part the review could not read says so above the rows", async () => {
  await shown();
  await click("propose");
  assert.match(asked().html, /run a triage dry run over every waiting line/);
  await press("abgo");
  assert.deepEqual(posts, [["/api/action/intake-propose", { confirm: true }]]);
  run(`tri.data.page[0].parts.unshift({ kind: "line", runs: [{ text: { text: "not read: notes inbox-triage --report --json: no such command" }, tone: "bad" }] }); tri.render();`);
  assert.match(panel.innerHTML, /class="bad">not read: notes inbox-triage --report --json: no such command<\/span>/);
});


test("Edit writes exact words on outbox and project lines, including a switched-off inbox", async () => {
  await shown();
  await click("edit", 0);
  assert.match(asked().html, /data-abin="to"[^>]* value="fix waybar chip"/, "it starts from the line as written");
  await press("abgo", { to: "fixed words #high" });
  await click("edit", 3);
  await press("abgo", { to: "fixed words #high" });
  await click("edit", 2);
  await press("abgo", { to: "   " });
  assert.match(asked().html, /Type to first\./, "blank words are no edit");
  await press("abno");
  assert.deepEqual(posts, [
    ["/api/action/outbox-edit", { target: "- fix waybar chip", to: "fixed words #high", confirm: true }],
    ["/api/action/inbox-edit", { target: "- jump", project: "game", owner: "human", to: "fixed words #high", confirm: true }],
  ]);
  assert.match(panel.innerHTML, /data-t="edit"/);
});

test("a refused edit says why under its line and keeps the words typed", async () => {
  await shown();
  await click("edit", 0);
  refuse = "no such line";
  try { await press("abgo", { to: "better words" }); } finally { refuse = ""; }
  assert.match(asked().html, /value="better words"/);
  assert.match(asked().html, /Edit \(- fix waybar chip\) failed\. .*no such line/);
});

test("Dropped offers Restore with the exact stamped line and profile", async () => {
  await shown();
  const gone = { from: "game", profile: "work", owner: "agent", raw: "- [x] jump <!-- dropped: stale 2026-12-20 by human -->", text: note("jump"), why: note("stale"), day: "2026-12-20", by: "human" };
  run(`triSelect("dropped"); triDropped.data = ${JSON.stringify({ rows: [gone], errors: [], table: { ...TABLE, columns: ["text", "from", "owner", "day", "why", "by"].map(col) } })}; triRender();`);
  assert.match(panel.innerHTML, /data-t="restore"/);
  assert.match(run("st.views.flow"), /iview=dropped/);
  assert.match(panel.innerHTML, /stale/);
  assert.doesNotMatch(panel.innerHTML, /data-t="propose"/);
  const result = JSON.parse(run(`JSON.stringify(TRI_ASKS.restore(triDropped.data.rows[0]))`));
  assert.deepEqual(result.slice(0, 2), ["inbox-restore", { target: gone.raw, project: "game", owner: "agent", profile: "work" }]);
  assert.match(result[2], /Restore "jump"/);
  // A captures line has no owner either, and goes back to the captures, not the outbox.
  const capture = { ...gone, from: "captures", profile: "", owner: null };
  const back = JSON.parse(run(`JSON.stringify(TRI_ASKS.restore(${JSON.stringify(capture)}))`));
  assert.deepEqual(back.slice(0, 2), ["captures-restore", { target: gone.raw }]);
  assert.match(back[2], /to the captures\?/);
  run('triSelect("waiting")');
});

// A click on a line's row (not on a control), as the Flow tab's listener gets it.
const openLine = async (i) => {
  const key = run(`triKey(triRows()[${i}])`), tr = { dataset: { key } };
  for (const f of on.click) await f({ target: { closest: (sel) => (sel.includes("tr[data-key]") ? tr : null) } });
  for (let n = 0; n < 5; n++) await new Promise((r) => setImmediate(r));
  return panel.innerHTML;
};

test("a click on a line opens it in place: words, writer, origin, age, kept answer, its steps and twins read on open, and the row it was filed as", async () => {
  await shown();
  const h = await openLine(2);
  const opened = h.split('class="wdet"')[1] || "";
  assert.ok(opened, "the opened line's detail row is drawn");
  assert.match(opened, /P6 review/);
  assert.match(opened, /filed as<\/span> <a class="wl" href="#projects\/rows\/ar-12">ar-12<\/a>/, "a filed line links its row's page");
  assert.match(opened, /writer<\/span> ar-77 <span class="muted">\(follow-up\)/);
  assert.match(opened, /href="#projects\/agent-runtime">agent-runtime<\/a> <span class="muted">human sheet/);
  assert.match(opened, /left: needs a human call/);
  assert.match(opened, /kept answer<\/span> skip/);
  assert.match(opened, /inbox: captured from outbox/, "its steps, drawn as the intake record draws them");
  assert.match(opened, /href="#projects\/rows\/ar-9">ar-9<\/a> <span class="muted">81%, agent<\/span> P6 review again/);
  assert.ok(reads.some((p) => p.startsWith("/api/log/intake?itdays=7&itq=id%3A%3D%22ar-12%22")), "its steps are read by its trace id over the review's window");
  assert.ok(reads.some((p) => p.startsWith("/api/intake/twins?profile=") && p.includes("p=agent-runtime")), "its twins are read on open");
  assert.match(row(h, "P6 review"), /class="sel click"/, "the opened row is marked as the pick");
  const shut = await openLine(2);
  assert.doesNotMatch(shut, /class="wdet"/, "the same click shuts it");
});

test("an outbox line opens with no record and no project: it says so in words and reads nothing on open", async () => {
  await shown();
  const h = await openLine(1);
  const opened = h.split('class="wdet"')[1] || "";
  assert.match(opened, /writer<\/span> not recorded/);
  assert.match(opened, /hold no step of it/);
  assert.match(opened, /an outbox line has no project until triage routes it/);
  assert.match(opened, /none yet: Propose keeps one/);
  assert.doesNotMatch(opened, /filed as/);
  assert.deepEqual(reads.filter((p) => !p.startsWith("/api/tasks/inbox")), [], "nothing to read on open");
  await openLine(1);
});
