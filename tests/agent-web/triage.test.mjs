// Unit tests for the Intake panel under Daily's outbox (.local/src/agent-web/static/triage.js), run by
// `node --test` from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm
// context; the DOM, fetch, prompt and confirm are stubs. What the review holds is
// hub_core::intake_review and what each button runs is action_table's intake rows, both tested in
// Rust; this checks the page draws the server's lines, gates each action on its line, and that every
// button posts its action-table row with the params that row takes.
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
const doc = { getElementById: (id) => (id === "o-intake" ? panel : el()), addEventListener() {}, createElement: el, body: el(), querySelector: el, querySelectorAll: () => [], activeElement: null };

const ROWS = [["intake-propose", "once"], ["intake-change", "no"], ["intake-apply", "once"], ["outbox-move", "once"], ["outbox-drop", "once"]]
  .map(([name, confirm]) => ({ name, label: name, confirm }));
const REVIEW = {
  runner_on: true,
  projects: ["agent-runtime", "dotfiles", "game"],
  errors: [],
  lines: [
    { from: "outbox", raw: "- fix waybar chip", text: "fix waybar chip", hash: "0123456789", action: "file", says: "file on dotfiles: fix(waybar): x", off: false },
    { from: "outbox", raw: "- new idea", text: "new idea", hash: null, action: null, says: null, off: false },
    { from: "agent-runtime", raw: "- [ ] P6 review", text: "P6 review", hash: "abcdefabcd", action: "skip", says: "skip", off: false },
    { from: "game", raw: "- jump", text: "jump", hash: null, action: null, says: null, off: true },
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
    const body = path === "/api/action" ? ROWS : path === "/api/outbox/review" ? REVIEW : { action: "x", output: "answer changed" };
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" };
  },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "md.js", "app.js", "outbox.js", "triage.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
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

test("each waiting line is a row with its source and kept answer, and the head says the runner", async () => {
  const h = await shown();
  assert.match(h, /<h2 class="sec" id="sec-intake">Intake <span class="n">4<\/span><\/h2>/);
  assert.match(h, /href="#sessions\/runners\/inbox-triage">inbox-triage<\/a>: on; inbox off: game; switches in <a class="wl" href="#settings">Settings<\/a>/);
  assert.match(h, /data-t="apply" disabled>Apply 0 approved</);
  assert.match(row(h, "fix waybar chip"), /file on dotfiles: fix\(waybar\): x/);
  assert.match(row(h, "P6 review"), /href="#projects\/agent-runtime">agent-runtime<\/a>/);
  assert.match(row(h, "new idea"), /no kept answer yet: Propose keeps one/);
});

test("a line acts only as far as it can: no kept answer moves or drops, an inbox-off line does nothing", async () => {
  const h = await shown();
  const kept = row(h, "fix waybar chip"), bare = row(h, "new idea"), inbox = row(h, "P6 review"), off = row(h, "jump");
  assert.doesNotMatch(kept, /disabled/);
  assert.match(bare, /data-t="file" data-i="1" disabled/);
  assert.match(bare, /data-t="move" data-i="1" aria-label="move to"><option value="">Move to...<\/option><option value="agent-runtime">/);
  assert.doesNotMatch(inbox, /data-t="move"|data-t="drop"/, "notes outbox move|drop take outbox lines only");
  assert.match(off, /inbox off: no sweep reads game/);
  assert.match(off, /data-t="approve" data-i="3" aria-label="approve" disabled/);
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

test("File as, Dup of and Skip change the kept answer; an empty answer to Dup or Skip runs nothing", async () => {
  await shown();
  ctx.answer = "fix(waybar): stale chip #low";
  await click("file", 0);
  ctx.answer = "";
  await click("dup", 0);
  await click("skip", 0);
  ctx.answer = "said twice";
  await click("skip", 2);
  assert.deepEqual(posts, [
    ["/api/action/intake-change", { target: "0123456789", action: "file", rows: "fix(waybar): stale chip #low" }],
    ["/api/action/intake-change", { target: "abcdefabcd", action: "skip", why: "said twice" }],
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
    ["/api/action/outbox-drop", { target: "- fix waybar chip", confirm: true }],
  ]);
  assert.equal(asks.length, 1, "the move asks; the drop's prompt was its ask, and a cancelled prompt drops nothing");
  assert.equal(sel.value, "", "the picker resets for the next move");
});

test("Propose runs the dry run, and a part the review could not read says so above the rows", async () => {
  await shown();
  await click("propose");
  assert.deepEqual(posts, [["/api/action/intake-propose", { confirm: true }]]);
  run(`tri.data = Object.assign({}, tri.data, { errors: ["agentctl-inbox-triage --report --json: no such command"] }); triRender();`);
  assert.match(panel.innerHTML, /<div class="err">unread: agentctl-inbox-triage --report --json: no such command<\/div>/);
});
