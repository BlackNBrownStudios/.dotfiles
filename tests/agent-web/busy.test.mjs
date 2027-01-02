// Each tab's write controls are mutate's pending (static/ui.js pendingAttrs), never a flag of its
// own: a redraw while the write runs draws the clicked control disabled and aria-busy, the controls
// it locks disabled with no spinner, and the draw after it answers draws them free. Each case
// drives the tab's real handler on the whole page (tabkit) with its write held open.
import { test } from "node:test";
import assert from "node:assert/strict";
import { page } from "./tabkit.mjs";

// Writes wait until the test lets them go (refused with `fail`); reads named in `reads` answer at
// once (those also named in `wait` once freeReads lets them go), the rest wait.
function held(o = {}) {
  const p = page(o.page);
  const base = p.ctx.fetch, writes = [], waiting = [];
  const ok = (body) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body, text: async () => JSON.stringify(body) });
  p.ctx.fetch = (path, init) => {
    if (init && init.method && init.method !== "GET") return new Promise((done) => writes.push({ path, body: init.body, go: () => done(o.fail ? { ok: false, status: 500, statusText: "", headers: { get: () => "text/plain" }, text: async () => "refused" } : ok({ output: "done", out: "queued x -> f" })) }));
    const k = Object.keys(o.reads || {}).find((x) => path.split("?")[0] === x);
    if (k && (o.wait || []).includes(k)) return new Promise((done) => waiting.push(() => done(ok(o.reads[k]))));
    return k ? Promise.resolve(ok(o.reads[k])) : base(path, init);
  };
  if (o.setup) p.run(o.setup);
  const free = async () => { for (const w of writes.splice(0)) w.go(); await p.settle(); };
  const freeReads = async () => { for (const go of waiting.splice(0)) go(); await p.settle(); };
  return { p, writes, waiting, free, freeReads };
}

const re = (s) => s.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&");
// The control `id` drawn busy: disabled and aria-busy, a lock attribute between them if it has one.
const busy = (id) => new RegExp(`data-pending="${re(id)}"(?: data-lock="[^"]*")? disabled aria-busy="true"`);
const locked = (id) => new RegExp(`data-pending="${re(id)}" data-lock="[^"]*" disabled(?! aria-busy)`);
// The control `id` drawn free: no disabled and no aria-busy on its tag.
function free(html, id, why) {
  const tag = new RegExp(`data-pending="${re(id)}"([^>]*)>`).exec(html);
  assert.ok(tag, `${why}: ${id} is drawn`);
  assert.doesNotMatch(tag[1], /\bdisabled\b|aria-busy/, why);
}

// A tab's case: `start` calls the handler, `draw` redraws the control, `id` is its pending id and
// `lock` a sibling's id that is off, unspun, while it runs.
async function midWrite(c) {
  const h = held(c);
  h.p.run(c.start);
  await h.p.settle();
  assert.equal(h.writes.length, 1, `${c.id}: one write is out (${h.writes.map((w) => w.path)})`);
  const mid = h.p.run(c.draw);
  assert.match(mid, busy(c.id), `${c.id}: a redraw mid-write draws it busy`);
  if (c.lock) assert.match(mid, locked(c.lock), `${c.id}: ${c.lock} is locked with it, unspun`);
  h.p.run(c.start);
  await h.p.settle();
  assert.equal(h.writes.length, 1, `${c.id}: a second click while it runs sends nothing`);
  await h.free();
  // A control its answer replaces (Queue a fix becomes what it queued) is only not busy.
  const after = h.p.run(c.draw);
  assert.doesNotMatch(after, /aria-busy/, `${c.id}: nothing is busy once it answers`);
  if (after.includes(`data-pending="${c.id}"`)) free(after, c.id, `${c.id}: the draw after it answers draws it free`);
  if (c.lock) free(after, c.lock, `${c.id}: and frees ${c.lock}`);
  return h;
}

// Action-table rows, each asked once, as a bar draws them; `target` is the one param they take.
const acts = (...names) => `AB.rows = ${JSON.stringify(names.map((name) => ({ name, label: name, describe: name, confirm: "once", on: "x", params: [{ name: "target", kind: "word", required: false }] })))}; `;
const yes = (key) => `abPress("${key}", { abgo: "" })`;

const NIGHT = `hst.night = { rows: [{ name: "W", fix: { project: "p", task: "t" }, details: [], link: "#", level: "bad", line: { role: "note", text: "" } }] }`;
const DEMO = `({ profile: "personal", name: "demo", dispatch: "on", intake: "open", inbox: "on", prio: "normal" })`;

test("Home: a proposal's Accept spins and locks Reject; a hold's Release, a sheet row's Close and a night area's Queue a fix spin", async () => {
  await midWrite({ id: "prop:a1:accept", lock: "prop:a1:reject", start: `propDecide("accept", "a1")`, draw: `VIEW_CTL.prop({ ctl: "prop", target: "a1" })` });
  await midWrite({
    id: "ab:need:hold:hold:dispatch", setup: `AB.rows = [{ name: "hold-release", label: "Release", describe: "end the hold", confirm: "once", on: "hold", params: [{ name: "target", kind: "word", required: true }] }];
      needAction({ kind: "hold", id: "hold:dispatch" }); abPress("need:hold:hold:dispatch", { abn: "hold-release" })`,
    start: `abPress("need:hold:hold:dispatch", { abgo: "" })`, draw: `needAction({ kind: "hold", id: "hold:dispatch" })`,
  });
  await midWrite({
    id: "close:t-1", setup: `hst.close["t-1"] = { how: "drop:why", why: "stale" }`, start: `closeSheetRow("t-1", "p")`, draw: `sheetClose({ id: "t-1" })`,
    reads: { "/api/board": { rows: [{ id: "t-1", project: "p", profile: "personal", owner: "human", state: "open", raw: "- [ ] x" }] } },
  });
  await midWrite({ id: "fix:W", setup: NIGHT, start: `queueFix("W")`, draw: `VIEW_CTL.fix({ ctl: "fix", target: "W" })` });
});

test("Home: Accept stays pending through the read of Home its answer makes, so the decided row is never offered twice", async () => {
  const h = held({ setup: `st.tab = "home"`, wait: ["/api/home"], reads: { "/api/home": {}, "/api/briefing": {}, "/api/asks/parked": {}, "/api/opening": { strip: [], sections: [] } } });
  h.p.run(`propDecide("accept", "a1")`);
  await h.p.settle();
  await h.free();
  assert.ok(h.waiting.length > 0, "Home is read again");
  assert.match(h.p.run(`VIEW_CTL.prop({ ctl: "prop", target: "a1" })`), busy("prop:a1:accept"), "busy until that read lands");
  h.p.run(`propDecide("accept", "a1")`);
  await h.p.settle();
  assert.equal(h.writes.length, 0, "a second click sends nothing");
  await h.freeReads();
  assert.doesNotMatch(h.p.run(`VIEW_CTL.prop({ ctl: "prop", target: "a1" })`), /aria-busy|disabled/, "free once it has");
});

test("Home: the sheet row's Close is pending through the read that comes before its write", async () => {
  const h = held({ setup: `hst.close["t-1"] = { how: "drop:why", why: "stale" }` });
  h.p.run(`closeSheetRow("t-1", "p")`);
  await h.p.settle();
  assert.deepEqual(h.writes, [], "the row is read before anything is written");
  assert.match(h.p.run(`sheetClose({ id: "t-1" })`), busy("close:t-1"), "busy while it reads");
});

test("Settings: a project's switch spins and locks the project's others; a setting's End, Renew lease and a mode pick spin", async () => {
  await midWrite({
    id: "p:personal/demo:dispatch:off", lock: "p:personal/demo:intake:paused",
    start: `settingsProjectSet("personal/demo", "dispatch", "off", "p:personal/demo:dispatch:off")`,
    draw: `setSeg("on", ["on", "backfill", "off"], setProj(${DEMO}, "dispatch"), "dispatch") + setSeg("open", ["open", "paused"], setProj(${DEMO}, "intake"), "intake")`,
  });
  await midWrite({
    id: "set:pace.X:end:", start: `settingsAct("pace.X", "setting-end", { target: "pace.X", from: "" }, null, "set:pace.X:end:")`,
    draw: `setrowEnd({ key: "pace.X", source: "override", schedule: [{ value: "4", from: "", until: "", by: "", state: "In force", can_end: true }] })`,
  });
  await midWrite({ id: "ab:live:lease", setup: acts("renew") + `VIEW_CTL["live-lease"](); abPress("live:lease", { abn: "renew" })`, start: yes("live:lease"), draw: `VIEW_CTL["live-lease"]()` });
  await midWrite({ id: "live:mode:calm", start: `settingsLiveAct("mode", "calm")`, draw: `{ const was = slive.data; slive.data = { mode: { by: "clock", modes: [{ name: "calm" }] } }; const h = VIEW_CTL["live-mode"](); slive.data = was; h; }` });
});

test("Flow: a rail switch spins and every other switch is locked until it answers", async () => {
  await midWrite({
    id: "rail:dispatch", lock: "rail:promote",
    setup: acts("hold-release") + `railAsk("rail:dispatch", "hold-release", { target: "dispatch" }, "Release dispatch?", null, () => {})`, start: yes("rail"),
    draw: `railSwitch({ key: "dispatch", switch: "release", label: "dispatch" }) + railSwitch({ key: "promote", switch: "hold", label: "promote" })`,
  });
});

test("Projects: a card's control spins and locks the card's others", async () => {
  await midWrite({
    id: "pact:personal/demo:target-clear", lock: "pact:personal/demo:version-release",
    setup: acts("target") + `pst.data = { cards: [{ name: "demo", profile: "personal", version: "v1", on_time: { version: "v1", target_on: "2026-12-20" } }] }; pAct("target-clear", "personal/demo")`,
    start: yes("pact:personal/demo"), draw: `pActions(pCard("personal/demo"), { ladder: [] })`,
  });
});

test("Triage: the clicked action spins and every other control of the inbox is locked", async () => {
  const bar = `pickBar({ ...pickView("qi-body", "", null), set: { sums: [], rows: new Map([["h1", { n: {}, row: { hash: "h1" } }]]) } })`;
  await midWrite({ id: "tri:propose", lock: "tri:apply", setup: acts("intake-propose") + `triAsk(TRI_REVIEW, "intake-propose", { project: "" }, "Propose?", "tri:propose")`, start: yes("tri:review"), draw: `viewCtl({ ctl: "inbox-review", target: "" }) + ${bar}` });
});

test("Releases: a flag's flip spins and locks every flip", async () => {
  const sw = (name, to) => `VIEW_CTL["rel-flip"]({ ctl: "rel-flip", target: "a/${name}", flip: { to: ${to}, confirm: false } })`;
  await midWrite({
    id: "flip:a/X", lock: "flip:a/Y", setup: `flst.data = { page: [] }`, start: `flagsFlip("a/X", "false")`,
    draw: `${sw("X", false)} + ${sw("Y", true)}`,
  });
});

test("Focus: Take all picks and the editor's Save spin", async () => {
  await midWrite({ id: "focus:take", setup: acts("batch-take") + `actAsk("focus:take", "batch-take", {}, null, { pending: "focus:take" })`, start: yes("focus:take"), draw: `takeAll()` });
  // A refused save keeps the editor, so the draw after it is the same Save, free.
  const h = await midWrite({
    id: "focus:edit", fail: true, setup: `fcs.edit = { path: "n.md", rel: "n.md", target: "daily", orig: "a", base: "h0", text: "b", stale: null, err: null }`,
    start: `saveEdit("h0")`, draw: `editBody()`,
  });
  assert.match(h.p.run("fcs.edit.err"), /refused/, "the refusal is said in the editor");
});

// A dialog's submit is drawn once (kb-ui dialogHtml, data-pending="<dialog id>"), outside the body a
// redraw replaces, so the layer marks it in place: busy through the write, free after.
async function dialogWrite(c) {
  const h = held(c);
  const attrs = {}, go = { dataset: { pending: c.id }, disabled: false, setAttribute: (k, v) => { attrs[k] = v; }, removeAttribute: (k) => { delete attrs[k]; } };
  h.p.ctx.document.querySelectorAll = (sel) => (sel === "[data-pending]" ? [go] : []);
  h.p.run(c.start);
  await h.p.settle();
  assert.equal(h.writes.length, 1, `${c.id}: one write is out`);
  assert.ok(go.disabled && attrs["aria-busy"] === "true", `${c.id}: its submit is busy`);
  if (c.redraw) h.p.run(c.redraw);
  assert.ok(go.disabled && attrs["aria-busy"] === "true", `${c.id}: a body redraw leaves it busy`);
  h.p.run(c.start);
  await h.p.settle();
  assert.equal(h.writes.length, 1, `${c.id}: a second submit while it runs sends nothing`);
  await h.free();
  assert.ok(!go.disabled && !attrs["aria-busy"], `${c.id}: free once it answers`);
}

test("Board, Queue, Projects' focus and Releases' build: a dialog's submit is busy through its write", async () => {
  await dialogWrite({
    id: "b-new", setup: `for (const [k, v] of Object.entries({ text: "a row", proj: "personal/p", owner: "human", prio: "", to: "" })) $("b-" + k).value = v`, start: `bAdd()`,
  });
  await dialogWrite({
    id: "q-new", setup: `for (const [k, v] of Object.entries({ project: "p", task: "t", mode: "", priority: "normal", tags: "", after: "" })) $("q-" + k).value = v`, start: `qAdd()`,
  });
  await dialogWrite({ id: "p-focus", setup: `pst.pfocus = { key: "personal/demo", hours: "" }`, start: `pFocusGo()` });
  await dialogWrite({
    id: "rel-new", setup: `Object.assign(viewFormOf("rel-new"), { vals: { version: "1.2.3" }, f: { id: "rel-new", action: "build-queue", done: "Queued", notes: [], rows: [[{ key: "version", label: "Version", entry: { kind: "text", ph: "", list: [] } }]] } })`, start: `viewFormQueue(viewFormOf("rel-new"))`,
    redraw: `viewFormDraw(viewFormOf("rel-new"))`,
  });
});
