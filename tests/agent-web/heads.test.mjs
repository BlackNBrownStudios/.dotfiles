// Section heads (web-kit/kb-ui.js secHead), run from tests/unit/agent_web_queue.bats: a head is its
// title and its count, never a sentence beside it (docs/dashboards.md, Section head). The sweep
// reads every tab's source, so a hand-written head, and the prose it invites, cannot come back.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);
const ctx = vm.createContext({});
vm.runInContext(readFileSync(new URL("../../web-kit/kb-ui.js", dir), "utf8") + ";this.secHead = kbUi.secHead;", ctx, { filename: "kb-ui.js" });
const { secHead } = ctx;

test("a head is its title and its count, escaped, with an anchor id", () => {
  assert.equal(secHead("queue", "Queue", 42), `<h2 class="sec" id="sec-queue">Queue <span class="n">42</span></h2>`);
  assert.equal(secHead("", "A & B", "3 of 9"), `<h2 class="sec">A &amp; B <span class="n">3 of 9</span></h2>`);
  assert.equal(secHead(null, "Done today", null, null, "h3"), `<h3 class="sec">Done today</h3>`);
  assert.equal(secHead("x", "Runs", ""), `<h2 class="sec" id="sec-x">Runs</h2>`, "an empty count draws nothing");
});

test("a problem hues the title, and ok or unknown draws plain", () => {
  assert.match(secHead("burn", "Burn", null, "bad"), /^<h2 class="sec bad" id="sec-burn">Burn<\/h2>$/);
  assert.match(secHead("burn", "Burn", null, "warn"), /class="sec warn"/);
  for (const l of ["ok", "nodata", undefined]) assert.match(secHead("burn", "Burn", null, l), /class="sec"/);
});

test("every tab draws its section heads through secHead", () => {
  const bad = [];
  for (const f of readdirSync(dir).filter((f) => f.endsWith(".js") && f !== "ui.js")) {
    readFileSync(new URL(f, dir), "utf8").split("\n").forEach((l, i) => {
      if (/<h[23] class="sec/.test(l)) bad.push(`${f}:${i + 1}`);
    });
  }
  assert.deepEqual(bad, [], "a hand-written section head; use secHead(id, title, count)");
});

// ui.md rule 7: every page has a head. Each tab of hub_core::layout (app.js TAB_NAMES) is drawn by
// the file that registers it in TABS, and that file draws its pageHead; HEAD_IN names a tab whose
// head another file draws, with why.
const HEAD_IN = {
  sessions: ["app.js", "the page with no session open is app.js overview(), which sessions.js fills"],
  log: ["work.js", "Log opens on Work, whose table draws the head, as Releases draws its own on Apps"],
};

test("every tab draws a pageHead", () => {
  const src = (f) => readFileSync(new URL(f, dir), "utf8");
  const files = readdirSync(dir).filter((f) => f.endsWith(".js"));
  const names = JSON.parse(/^const TAB_NAMES = (\[.*\]);$/m.exec(src("app.js"))[1]);
  assert.ok(names.length > 10, "app.js TAB_NAMES was read");
  const bad = [];
  for (const tab of names) {
    const reg = files.filter((f) => new RegExp(`^TABS\\.${tab} = \\{`, "m").test(src(f)));
    if (reg.length !== 1) { bad.push(`${tab}: registered in ${reg.length} files`); continue; }
    const f = HEAD_IN[tab] ? HEAD_IN[tab][0] : reg[0];
    if (!/\bpageHead\(/.test(src(f))) bad.push(`${tab}: ${f} draws no pageHead`);
  }
  assert.deepEqual(bad, [], "draw the tab's title with kbUi.pageHead(id, title, count, action) (ui.md rule 7)");
});

// ui.md rule 7: a create or edit form opens from the page head's action in web-kit's dialog,
// never drawn inline above a view's tiles. A primary button is that one action, so it is drawn
// only by pageHead's action (or the dialog's submit, which the kit draws). A primary is any
// button class with the word in it, `btn sm primary` and a class built at run time included,
// which is how the inline board forms passed a `btn primary` match (finding 23). The few drawn
// in place are named here by the attribute or class of the control that draws them, with why,
// so an inline form's button, which carries none of them, is still refused. `qadd` was the
// inline composer's class, gone with epic ar-6924.
const PRIMARY = /class="(?=[^"]*\bbtn\b)[^>]*?\bprimary\b/;
const PRIMARY_IN_PLACE = [
  [/\bdata-set=/, "a setting's Set, edited on its own row (rule 7: a form field sent by its own Set)"],
  [/class="capask"|\bdata-nyes\b/, "the second click a dangerous action asks (rule 7), the one action of its prompt"],
  [/class="toast"/, "a toast's Undo, the one action of the toast"],
  [/\bdata-accept=/, "a proposal row's Accept beside its Reject: the row's yes, not a form"],
  [/\bdata-open=/, "an active queue item's Open session, its one way to the session"],
  [/\bdata-f="(?:save|over)"/, "the Focus note's own editor, which is the page in edit mode, not a record form"],
];

/** The sweep's complaints for `files` ({name: source}): an inline form, a primary button outside the page head, a hand-built head or dialog. */
export const inlineForms = (files) => {
  const bad = [];
  for (const [f, src] of Object.entries(files)) {
    src.split("\n").forEach((l, i) => {
      if (/\bqadd\b/.test(l)) bad.push(`${f}:${i + 1} inline form`);
      if (PRIMARY.test(l) && !/pageHead\(/.test(l) && !PRIMARY_IN_PLACE.some(([re]) => re.test(l))) bad.push(`${f}:${i + 1} primary action outside the page head`);
      if (/class="kb-phead|<dialog\b/.test(l)) bad.push(`${f}:${i + 1} hand-built head or dialog`);
    });
  }
  return bad;
};

test("no tab draws a create form inline, and only the kit draws a page head or a dialog", () => {
  const files = Object.fromEntries(readdirSync(dir).filter((f) => f.endsWith(".js")).map((f) => [f, readFileSync(new URL(f, dir), "utf8")]));
  assert.deepEqual(inlineForms(files), [], "open the form from pageHead's action in kbUi.dialog (ui.md rule 7)");
  const lines = Object.values(files).flatMap((src) => src.split("\n")).filter((l) => PRIMARY.test(l));
  const stale = PRIMARY_IN_PLACE.filter(([re]) => !lines.some((l) => re.test(l))).map(([, why]) => why);
  assert.deepEqual(stale, [], "an allowed in-place primary no line draws any more: drop its entry");
});

test("negative control: a small or dynamic primary button in an inline form is refused", () => {
  const bad = inlineForms({
    "x.js": [
      '`<div class="bform"><input name="title"><button class="btn sm primary" data-b="add">Add</button></div>`',
      '`<button class="btn sm${busy ? "" : " primary"}" data-b="save">Save</button>`',
      '`<button class="primary btn" data-b="go">Go</button>`',
    ].join("\n"),
  });
  assert.deepEqual(bad, ["x.js:1 primary action outside the page head", "x.js:2 primary action outside the page head", "x.js:3 primary action outside the page head"]);
});
