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
  home: ["opening.js", "Home is Work's opening page, whose one frame (openingHtml) draws the head"],
};

test("every tab draws a pageHead", () => {
  const src = (f) => readFileSync(new URL(f, dir), "utf8");
  const files = readdirSync(dir).filter((f) => f.endsWith(".js"));
  const names = JSON.parse(/^const TAB_NAMES = (\[.*\]);$/m.exec(src("app.js"))[1]);
  assert.ok(names.length > 10, "app.js TAB_NAMES was read");
  const shared = vm.createContext({
    SITE_HOME: JSON.parse(/^const SITE_HOME = (\{.*\});$/m.exec(src("app.js"))[1]),
    TABS: {}, tblTab: () => ({}), queryTab: () => ({}),
  });
  vm.runInContext(src("opening.js"), shared);
  const bad = [];
  for (const tab of names) {
    const reg = files.filter((f) => new RegExp(`^TABS\\.${tab} = `, "m").test(src(f)) || f === "opening.js" && Object.hasOwn(shared.TABS, tab));
    if (reg.length !== 1) { bad.push(`${tab}: registered in ${reg.length} files`); continue; }
    const f = HEAD_IN[tab] ? HEAD_IN[tab][0] : reg[0];
    if (!/\bpageHead\(/.test(src(f))) bad.push(`${tab}: ${f} draws no pageHead`);
  }
  assert.deepEqual(bad, [], "draw the tab's title with kbUi.pageHead(id, title, count, action) (ui.md rule 7)");
});

// ui.md rule 7 holds per page, and an inner tab (app.js INNER_TABS) is a page. A tab named here
// draws one head, its own title, above whichever inner tab shows; every other tab's inner tabs each
// draw a pageHead titled as the layout names them (Log's Day, Projects' Ladder), so an inner tab
// added to the layout is refused until its page draws one. The head counts only in a file that names
// its tab ("releases"), so a head of the same title on another tab never stands in for its own. Log and
// Projects drew none on 11 inner pages until ar-9926 (live probe, 2026-12-15), Releases' Timeline and
// Flags none until ar-9958 (live probe, 2026-12-16).
/** True when `src` draws a pageHead whose title is the literal `title`. */
export const drawsHead = (src, title) =>
  new RegExp(`\\bpageHead\\([^,]*, ${JSON.stringify(title).replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}[,)]`).test(src);

const ONE_HEAD = { flow: "Flow", reports: "Reports", sessions: "Sessions", alerts: "Alerts", infra: "Infra", costs: "Costs", settings: "Settings" };

test("every inner tab draws a pageHead", () => {
  const srcs = readdirSync(dir).filter((f) => f.endsWith(".js")).map((f) => readFileSync(new URL(f, dir), "utf8"));
  const inner = JSON.parse(/^const INNER_TABS = (\{.*\});$/m.exec(readFileSync(new URL("app.js", dir), "utf8"))[1]);
  const drawn = (tab, title) => srcs.some((src) => src.includes(`"${tab}"`) && drawsHead(src, title));
  assert.ok(Object.keys(inner).length > 5, "app.js INNER_TABS was read");
  const bad = Object.keys(ONE_HEAD).filter((t) => !inner[t]).map((t) => `${t}: no inner tabs, drop it from ONE_HEAD`);
  for (const [tab, g] of Object.entries(inner)) {
    if (ONE_HEAD[tab]) { if (!drawn(tab, ONE_HEAD[tab])) bad.push(`${tab}: no pageHead("${ONE_HEAD[tab]}")`); continue; }
    for (const [id, title] of g.tabs) if (!drawn(tab, title)) bad.push(`${tab}/${id}: no pageHead titled "${title}"`);
  }
  assert.deepEqual(bad, [], "draw each inner page's title with kbUi.pageHead (ui.md rule 7)");
});

test("negative control: an inner page with no pageHead of its title is refused", () => {
  const src = 'x = pageHead("", "Day") + secHead("actions", "Actions", 3);';
  assert.equal(drawsHead(src, "Day"), true);
  assert.equal(drawsHead(src, "Actions"), false, "a section head is not the page's head");
  assert.equal(drawsHead('pageHead("", "Days")', "Day"), false, "the whole title, not a prefix");
});

// ui.md rule 7: a create or edit form opens from the page head's action in web-kit's dialog,
// never drawn inline above a view's tiles. A primary button is that one action, so it is drawn
// only by pageHead's action (or the dialog's submit, which the kit draws). A primary is any
// button class with the word in it, `btn sm primary` and a class built at run time included,
// which is how the inline board forms passed a `btn primary` match (finding 23). The few drawn
// in place are named here by file and by the attribute or class of the control that draws them,
// with why, so an inline form's button, which carries none of them, is still refused, and a
// marker in one file excuses no other. `qadd` was the inline composer's class, gone with epic
// ar-6924.
const PRIMARY_IN_PLACE = [
  [["alerts.js", "home.js", "settings-live.js"], /class="capask"|\bdata-nyes\b/, "the second click a dangerous action asks (rule 7), the one action of its prompt"],
  [["flow.js", "settings-live.js"], /class="toast"/, "a toast's Undo, the one action of the toast"],
  [["home.js"], /\bdata-accept=/, "a proposal row's Accept beside its Reject: the row's yes, not a form"],
  [["queue.js"], /\bdata-open=/, "an active queue item's Open session, its one way to the session"],
  [["focus.js"], /\bdata-f="(?:save|over)"/, "the Focus note's own editor, which is the page in edit mode, not a record form"],
];

/** Each `class="..."` value on line `l`, read to its closing quote past any `${...}`, so a quote or `>` inside an expression does not end it. */
export const classValues = (l) => {
  const out = [];
  for (let at = l.indexOf('class="'); at >= 0; at = l.indexOf('class="', at + 1)) {
    let i = at + 7;
    let depth = 0;
    for (; i < l.length; i++) {
      if (l.startsWith("${", i)) { depth++; i++; } else if (depth && l[i] === "}") depth--;
      else if (!depth && l[i] === '"') break;
    }
    out.push(l.slice(at + 7, i));
  }
  return out;
};

/** True when line `l` draws a button whose class carries `primary`. */
export const drawsPrimary = (l) => classValues(l).some((c) => /\bbtn\b/.test(c) && /\bprimary\b/.test(c));

const excused = (f, l) => PRIMARY_IN_PLACE.some(([files, re]) => files.includes(f) && re.test(l));

/** The sweep's complaints for `files` ({name: source}): an inline form, a primary button outside the page head, a hand-built head or dialog. */
export const inlineForms = (files) => {
  const bad = [];
  for (const [f, src] of Object.entries(files)) {
    src.split("\n").forEach((l, i) => {
      if (/\bqadd\b/.test(l)) bad.push(`${f}:${i + 1} inline form`);
      if (drawsPrimary(l) && !/pageHead\(/.test(l) && !excused(f, l)) bad.push(`${f}:${i + 1} primary action outside the page head`);
      if (/class="kb-phead|<dialog\b/.test(l)) bad.push(`${f}:${i + 1} hand-built head or dialog`);
    });
  }
  return bad;
};

test("no tab draws a create form inline, and only the kit draws a page head or a dialog", () => {
  const files = Object.fromEntries(readdirSync(dir).filter((f) => f.endsWith(".js")).map((f) => [f, readFileSync(new URL(f, dir), "utf8")]));
  assert.deepEqual(inlineForms(files), [], "open the form from pageHead's action in kbUi.dialog (ui.md rule 7)");
  const stale = PRIMARY_IN_PLACE.flatMap(([names, re, why]) =>
    names.filter((f) => !(files[f] || "").split("\n").some((l) => drawsPrimary(l) && re.test(l))).map((f) => `${f}: ${why}`));
  assert.deepEqual(stale, [], "an allowed in-place primary its file no longer draws: drop it");
});

test("negative control: a small or dynamic primary button in an inline form is refused", () => {
  const bad = inlineForms({
    "x.js": [
      '`<div class="bform"><input name="title"><button class="btn sm primary" data-b="add">Add</button></div>`',
      '`<button class="btn sm${busy ? "" : " primary"}" data-b="save">Save</button>`',
      '`<button class="primary btn" data-b="go">Go</button>`',
      '`<button class="btn ${n > 1 ? "wide" : ""} primary" data-b="all">All</button>`',
      '`<button class="btn sm primary" data-open="${id}">Open</button>`',
    ].join("\n"),
  });
  assert.deepEqual(bad, [1, 2, 3, 4, 5].map((n) => `x.js:${n} primary action outside the page head`), "a `>` in an expression does not end the class, and queue.js's data-open excuses no other file");
});
