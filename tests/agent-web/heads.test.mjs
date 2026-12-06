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
// only by pageHead's action (or the dialog's submit, which the kit draws). The few drawn in place
// are named here with why; `qadd` was the inline composer's class, gone with epic ar-6924.
// Each allowed one by its file and the line that draws it, so a second primary button in the
// same file is still refused.
const PRIMARY_IN_PLACE = {
  "app.js": [/ data-go /, "a session action's Yes, the confirm step of the action picked on that session"],
  "settings.js": [/data-set=/, "a setting's Set, edited on its own row (ui.md rule 7 covers create forms)"],
};

test("no tab draws a create form inline, and only the kit draws a page head or a dialog", () => {
  const bad = [];
  for (const f of readdirSync(dir).filter((f) => f.endsWith(".js"))) {
    readFileSync(new URL(f, dir), "utf8").split("\n").forEach((l, i) => {
      if (/\bqadd\b/.test(l)) bad.push(`${f}:${i + 1} inline form`);
      if (/class="btn primary/.test(l) && !/pageHead\(/.test(l) && !(PRIMARY_IN_PLACE[f] && PRIMARY_IN_PLACE[f][0].test(l))) bad.push(`${f}:${i + 1} primary action outside the page head`);
      if (/class="kb-phead|<dialog\b/.test(l)) bad.push(`${f}:${i + 1} hand-built head or dialog`);
    });
  }
  assert.deepEqual(bad, [], "open the form from pageHead's action in kbUi.dialog (ui.md rule 7)");
});
