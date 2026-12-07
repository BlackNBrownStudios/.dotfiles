// Unit tests for Flow's inbox panel (.local/src/agent-web/static/triage.js, `#flow/inbox`), run by
// `node --test` from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm
// context; the DOM, fetch, prompt and confirm are stubs. What the review holds is
// hub_core::intake_review and what each button runs is action_table's intake rows, both tested in
// Rust; this checks the page draws the server's lines with their source, age and why held, gates
// each action on its line, that every button posts its action-table row with the params that row
// takes, and that a project's inbox switch posts Settings' writer.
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

const REVIEW = {
  runner_on: true,
  projects: ["agent-runtime", "dotfiles", "game"],
  errors: [],
  inboxes: [
    { profile: "home", project: "agent-runtime", lines: 1, off: false },
    { profile: "home", project: "game", lines: 1, off: true },
  ],
  lines: [
    { from: "outbox", raw: "- fix waybar chip", text: "fix waybar chip", source: "human", since: NOW - 3 * 3600, held: null, hash: "0123456789", says: "file on dotfiles: fix(waybar): x", off: false },
    { from: "outbox", raw: "- new idea", text: "new idea", source: "capture", since: null, held: null, hash: null, says: null, off: false },
    { from: "agent-runtime", lane: "human", raw: "- [ ] P6 review", text: "P6 review", source: "follow-up", since: NOW - 600, held: "left: needs a human call", hash: "abcdefabcd", says: "skip", off: false },
    { from: "game", lane: "human", raw: "- jump", text: "jump", source: "red", since: null, held: "inbox off", hash: null, says: null, off: true },
    { from: "agent-runtime", lane: "agent", raw: "- an agent note", text: "an agent note", source: "human", since: null, held: "agent sheet", hash: null, says: null, off: true },
  ],
};

let posts = [], prompts = [], asks = [];
const ctx = vm.createContext({
  console, document: doc, window: { addEventListener() {} }, location: { reload() {} },
  setTimeout: () => 0, clearTimeout() {}, URLSearchParams,
  prompt: (q) => { prompts.push(q); return ctx.answer; },
  confirm: (q) => { asks.push(q); return true; },
  fetch: async (path, opts) => {
    if (opts && opts.method === "POST") posts.push([path, JSON.parse(opts.body)]);
    const body = path === "/api/outbox/review" ? REVIEW : { action: "x", output: "answer changed" };
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" };
  },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "md.js", "app.js", "triage.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (code) => vm.runInContext(code, ctx);

async function shown() {
  run("tri.approved.clear(); tri.said = null;");
  await run("TRIAGE.show(), triRead()");
  posts = []; prompts = []; asks = [];
  return panel.innerHTML;
}
// A click on the control drawn as data-t=t (data-i=i), as the panel's one listener gets it.
const click = async (t, i, extra = {}) => {
  const b = { dataset: { t, i: String(i) }, disabled: false, tagName: "BUTTON", ...extra };
  for (const f of on.click) await f({ target: { closest: () => b } });
  await run("triRead()");
};
const row = (h, text) => h.split("<tr").find((r) => r.includes(text));

test("each waiting line is a row with its project, source, age, why held and kept answer, and the head says the runner", async () => {
  const h = await shown();
  assert.doesNotMatch(h, /<h2/, "the rail's panel head names it; the panel draws no head of its own");
  assert.match(h, /<tr><th><\/th><th>line \/ kept answer<\/th><th>project<\/th><th>source<\/th><th>age<\/th><th>why held<\/th><th><\/th><\/tr>/);
  assert.match(h, /href="#sessions\/runners\/inbox-triage">inbox-triage<\/a>: on/);
  assert.match(h, /data-t="apply" disabled>Apply 0 approved</);
  assert.match(row(h, "fix waybar chip"), /file on dotfiles: fix\(waybar\): x<\/div><\/td><td><span class="muted">outbox<\/span><\/td><td>human<\/td><td>3h00m<\/td><td><\/td>/);
  assert.match(row(h, "P6 review"), /href="#projects\/agent-runtime">agent-runtime<\/a><\/td><td>follow-up<\/td><td>10m<\/td><td><span class="warn">left: needs a human call<\/span><\/td>/);
  assert.match(row(h, "new idea"), /no kept answer yet: Propose keeps one.*<td>capture<\/td><td>-<\/td>/, "a line outside the log's window has no age");
  assert.match(row(h, "jump"), /<td>red<\/td><td>-<\/td><td><span class="warn">inbox off<\/span><\/td>/);
});

test("each listed project's #inbox/off switch posts Settings' writer and reads again", async () => {
  const h = await shown();
  assert.match(h, /data-t="inbox" data-p="home\/agent-runtime" data-v="off"[^>]*>agent-runtime on<\/button>/);
  assert.match(h, /data-t="inbox" data-p="home\/game" data-v="on"[^>]*>game <span class="warn">off<\/span><\/button>/);
  assert.match(h, /every project in <a class="wl" href="#settings\/intake">Settings<\/a>/);
  await click("inbox", 0, { dataset: { t: "inbox", p: "home/game", v: "on" } });
  assert.deepEqual(posts, [["/api/settings/project", { profile: "home", name: "game", field: "inbox", value: "on" }]]);
  assert.match(panel.innerHTML, /game inbox on\./);
});

test("a line acts only as far as it can: no kept answer moves or drops, an inbox-off or agent-sheet line only drops", async () => {
  const h = await shown();
  const kept = row(h, "fix waybar chip"), bare = row(h, "new idea"), inbox = row(h, "P6 review"), off = row(h, "jump");
  assert.doesNotMatch(kept, /disabled/);
  assert.match(bare, /data-t="file" data-i="1" disabled/);
  assert.match(bare, /data-t="move" data-i="1" aria-label="move to"><option value="">Move to...<\/option><option value="agent-runtime">/);
  assert.doesNotMatch(inbox, /data-t="move"/, "notes outbox move takes outbox lines only");
  assert.match(inbox, /data-t="drop" data-i="2">Drop</, "a project line drops through its sheet");
  assert.match(off, /inbox off: no sweep reads it/);
  assert.match(off, /data-t="approve" data-i="3" aria-label="approve" disabled/);
  assert.match(off, /data-t="drop" data-i="3">Drop</, "a drop needs no sweep");
  const agent = row(h, "an agent note");
  assert.match(agent, /agent sheet: no sweep reads it/);
  assert.match(agent, /data-t="sheet" data-i="4" disabled/);
  assert.match(agent, /data-t="drop" data-i="4">Drop</);
});

test("approved lines apply together through intake-apply, after its one ask", async () => {
  await shown();
  await click("approve", 0, { checked: true });
  await click("approve", 2, { checked: true });
  assert.match(panel.innerHTML, /data-t="apply">Apply 2 approved</);
  await click("apply");
  assert.deepEqual(posts, [["/api/action/intake-apply", { only: "0123456789,abcdefabcd", confirm: true }]]);
  assert.equal(asks.length, 1);
  assert.match(panel.innerHTML, /answer changed/);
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
  assert.deepEqual(asks, [], "intake-change asks nothing");
});

test("Move and Drop route an outbox line by its raw words through notes outbox", async () => {
  await shown();
  const sel = { dataset: { t: "move", i: "1" }, value: "game" };
  for (const f of on.change) await f({ target: { closest: () => sel } });
  await run("triRead()");
  ctx.answer = "";
  await click("drop", 0);
  ctx.answer = null;
  await click("drop", 1);
  assert.deepEqual(posts, [
    ["/api/action/outbox-move", { target: "- new idea", project: "game", confirm: true }],
    ["/api/action/outbox-drop", { target: "- fix waybar chip", why: "", confirm: true }],
  ]);
  assert.equal(asks.length, 1, "the move asks; the drop's prompt was its ask, and a cancelled prompt drops nothing");
  assert.equal(sel.value, "", "the picker resets for the next move");
});

test("Drop takes a project's line out through inbox-drop, with its project and the sheet's lane", async () => {
  await shown();
  ctx.answer = "row ar-1 done";
  await click("drop", 2);
  ctx.answer = "";
  await click("drop", 4);
  assert.deepEqual(posts, [
    ["/api/action/inbox-drop", { target: "- [ ] P6 review", project: "agent-runtime", lane: "human", why: "row ar-1 done", confirm: true }],
    ["/api/action/inbox-drop", { target: "- an agent note", project: "agent-runtime", lane: "agent", why: "", confirm: true }],
  ]);
  assert.match(prompts[0], /from agent-runtime's inbox\?/);
});

test("Propose runs the dry run, and a part the review could not read says so above the rows", async () => {
  await shown();
  await click("propose");
  assert.deepEqual(posts, [["/api/action/intake-propose", { confirm: true }]]);
  run(`tri.data = Object.assign({}, tri.data, { errors: ["agentctl-inbox-triage --report --json: no such command"] }); triRender();`);
  assert.match(panel.innerHTML, /<div class="kb-card err">not read: agentctl-inbox-triage --report --json: no such command<\/div>/);
});
