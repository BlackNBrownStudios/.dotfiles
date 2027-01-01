// Unit tests for the Daily tab (.local/src/agent-web/static/focus.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context; only the
// DOM is a stub. The lane split is hub_core::focus and the link resolver `notes show`, both
// tested in Rust; this checks how their answer is drawn and where its links go.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const boxes = {};
const box = (id) => (boxes[id] ||= Object.assign(el(), { innerHTML: "", scrollTop: 0, hidden: false, textContent: "", querySelectorAll: () => [] }));
const doc = { getElementById: box, addEventListener() {}, createElement: el, body: el(), querySelector: el, querySelectorAll: () => [] };
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  CSS: { escape: (s) => s },
  URLSearchParams,
  fetch: async () => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => [] }),
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "app.js", "table.js", "select.js", "outbox.js", "page.js", "triage.js", "focus.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });

// `line` is the note line of the lane's heading and `lines` the note line of each markdown line
// (hub-core focus); a fixture without them draws no live rows.
const lane = (name, markdown, open, done, line, lines) => ({ name, markdown, items: [], open, done, line, lines });
const day = {
  note: {
    target: "daily", profile: "personal", path: "/n/journal/daily/2026-11-05.md", rel: "journal/daily/2026-11-05",
    title: { role: "title", text: "2026-11-05" }, exists: true, date: "2026-11-05", prev: "2026-11-04", next: null, hash: "aa",
    markdown: "# 2026-11-05\n\n## Focus\n- [ ] fix the menu #p:demo\n",
    links: [{ target: "outbox", label: { role: "name", text: "outbox" }, exists: true }, { target: "status/inbox", label: { role: "name", text: "status/inbox" }, exists: true },
      { target: "journal/refs/2026-11-05/briefing", label: { role: "name", text: "journal/refs/2026-11-05/briefing" }, exists: true },
      { target: "lab/projects/index", label: { role: "name", text: "lab/projects/index" }, exists: true }, { target: "gone", label: { role: "name", text: "gone" }, exists: false }],
  },
  focus: {
    lanes: [lane("Urgent", "- [ ] fix the menu #p:demo #urgent\n- [/] wire the bar", 2, 0), lane("High", "", 0, 0), lane("Done", "- [x] water plants", 0, 1)],
    rollup: "### bnb\n- [ ] a bnb row", open: 2, done: 1,
  },
  sections: [{ title: { role: "title", text: "Morning" }, markdown: "See [[journal/refs/2026-11-05/briefing|the briefing]]." }],
  brief: null,
};
day.places = day.note.links;

const run = (code) => vm.runInContext(code, ctx);
const reply = (status, body) => async () => ({ ok: status < 300, status, statusText: "", headers: { get: () => "application/json" }, json: async () => body, text: async () => JSON.stringify(body) });
function draw(data, { raw = false, arg = "", acts = null, menu = null } = {}) {
  ctx.input = { data, raw, arg, acts, menu };
  vm.runInContext(`st.tab = "daily"; st.arg = input.arg; fcs.data = input.data; fcs.err = null; fcs.raw = input.raw; fcs.open = {}; fcs.undo = null; AB.rows = input.acts; fcs.menu = input.menu; fcs.did = null; renderFocus();`, ctx);
  return box("d-note").innerHTML;
}

test("today's lanes are cards, open but Done, with counts, and the rollup and other sections fold away", () => {
  const h = draw(day);
  assert.match(h, /<div class="kb-phead"><h2 class="sec">2026-11-05 <span class="n">2 open, 1 done<\/span><\/h2><div class="kb-pact">/);
  assert.match(h, /<details class="dlane urgent" data-k="lane:Urgent" open><summary class="dlh"><span class="dln">Urgent<\/span><span class="dlc">2<\/span><\/summary>/);
  assert.match(h, /<div class="dlane empty high"><div class="dlh"><span class="dln">High<\/span><span class="dlc">0<\/span><span class="muted">nothing here<\/span>/);
  assert.match(h, /<details class="dlane done" data-k="lane:Done"><summary class="dlh"><span class="dln">Done<\/span><span class="dlc">1<\/span>/);
  assert.match(h, /<li class="task done"><input type="checkbox" disabled checked> water plants/);
  assert.doesNotMatch(h, /ntag">#urgent</, "the Urgent lane says urgent once, in its head");
  assert.match(h, /<details class="cfold" data-k="rollup"><summary><b>Rollup/);
  assert.match(h, /<details class="cfold" data-k="sec:Morning"><summary><b>Morning/);
  assert.match(h, /class="task doing"/, "a [/] line reads as doing");
});

test("the day's reports line reads its Shown summary, never an object", () => {
  const h = draw({ ...day, reports: { label: "Reports", link: "#reports/today", text: { role: "note", text: "3 reports, 1 unread" } } });
  assert.match(h, /<a class="dref" href="#reports\/today"><b>Reports<\/b> <span class="muted">3 reports, 1 unread<\/span><\/a>/);
  assert.doesNotMatch(h, /\[object Object\]/);
});

test("a #p: tag opens its project, a wikilink opens its note, a missing one is marked", () => {
  const h = draw(day);
  assert.match(h, /<a href="#projects\/demo" class="ptag">#p:demo<\/a>/);
  assert.match(h, /<a href="#daily\/journal\/refs\/2026-11-05\/briefing" class="wl">the briefing<\/a>/);
  assert.match(box("d-nav").innerHTML, /<a class="dn missing" href="#daily\/gone" title="gone \(no such note\)">Gone<\/a>/);
  const css = readFileSync(new URL("app.css", dir), "utf8");
  assert.match(css, /\.md a\.ptag\s*\{[^}]*color:\s*var\(--c5\)/, "project tags use a distinct color from --accent links even inside .md");
});

test("Daily's one nav: the places, Daily first, each once, only the open one marked, then the note's parts", () => {
  const h = draw(day);
  assert.doesNotMatch(h, /dlinks|dlink/, "no chips row on the page");
  const nav = box("d-nav").innerHTML;
  assert.match(nav, /^<a class="dn" href="#daily" title="daily" aria-current="page">Daily<\/a><a class="dn" href="#daily\/outbox" title="outbox">Outbox<\/a><a class="dn" href="#daily\/status\/inbox" title="status\/inbox">Inbox<\/a><a class="dn" href="#daily\/journal\/refs\/2026-11-05\/briefing"[^>]*>Briefing<\/a><a class="dn" href="#daily\/lab\/projects\/index"[^>]*>Projects<\/a>/);
  assert.equal(nav.match(/#daily\/outbox"/g).length, 1, "the outbox once, though the note links it too");
  assert.equal(nav.match(/aria-current/g).length, 1);
  assert.match(nav, /<span class="dng">This note<\/span><button class="dn part" data-jump="lane:Urgent">Urgent <span class="dlc">2<\/span><\/button><button class="dn part" data-jump="lane:Done">Done <span class="dlc">1<\/span><\/button><button class="dn part" data-jump="rollup">Rollup<\/button><button class="dn part" data-jump="sec:Morning">Morning<\/button>$/);
  run(`obx.view = { doc: { waiting: 3 } }`);
  draw(day);
  assert.match(box("d-nav").innerHTML, /href="#daily\/outbox" title="outbox">Outbox <span class="dlc">3<\/span><\/a>/, "the waiting count once the outbox is read");
  run(`obx.view = null`);
  draw({ ...day, note: { ...day.note, date: null } }, { arg: "status/inbox" });
  assert.match(box("d-nav").innerHTML, /<a class="dn" href="#daily" title="daily">Daily<\/a>.*href="#daily\/status\/inbox" title="status\/inbox" aria-current="page">Inbox/, "on Inbox, Inbox is marked and Daily is the way back");
});

test("day buttons link to the neighbour that exists; the nav, not the head, is the way back", () => {
  const h = draw(day);
  assert.match(h, /href="#daily\/daily%3A2026-11-04"[^>]*>&lt;</);
  assert.doesNotMatch(h, /Day after/, "no next day, no button");
  assert.doesNotMatch(h, /data-f="back"|>Today</);
  assert.doesNotMatch(draw(day, { arg: "daily:2026-11-04" }), /data-f="back"|>Today</);
  assert.doesNotMatch(draw({ ...day, note: { ...day.note, date: null } }, { arg: "status/inbox" }), /data-f="back"/);
});

test("a note opened from a link is all sections, open, its untitled top drawn as is", () => {
  const h = draw({
    note: { ...day.note, target: "outbox", rel: "outbox", title: { role: "title", text: "Outbox" }, date: null, prev: null, markdown: "# Outbox\n", links: [] },
    focus: null,
    sections: [{ title: { role: "title", text: "" }, markdown: "One per line." }, { title: { role: "title", text: "Outbox" }, markdown: "- [ ] a line" }],
  }, { arg: "status/inbox" });
  assert.match(h, /<div class="kb-phead"><h2 class="sec">outbox<\/h2>/, "a note's head is its name; Raw shows its path");
  assert.doesNotMatch(h, /open, .* done/, "no Focus, no counts");
  assert.match(h, /<div class="md"><p>One per line\.<\/p><\/div><details class="cfold" data-k="sec:Outbox" open>/);
});

test("Raw is the note's markdown, escaped, with Copy; a missing day says so and is no error", () => {
  const raw = draw({ ...day, note: { ...day.note, markdown: "<b>x</b> [[outbox]]" } }, { raw: true });
  assert.match(raw, /data-f="copy">Copy<\/button>/);
  assert.match(raw, /<pre class="raw">&lt;b&gt;x&lt;\/b&gt; \[\[outbox\]\]<\/pre>/);
  assert.doesNotMatch(raw, /class="wl"/, "raw does not render links");
  const none = draw({ note: { ...day.note, exists: false, markdown: "", links: [] }, focus: null, sections: [] });
  assert.match(none, /No note for 2026-11-05 yet\./);
  assert.doesNotMatch(none, /class="[^"]*\berr\b/);
});

test("a hash routes to its tab and the note it opens, decoded", () => {
  const r = (h) => JSON.parse(vm.runInContext(`JSON.stringify(route(${JSON.stringify(h)}))`, ctx));
  assert.deepEqual(r("#daily/journal/refs/2026-11-05/briefing"), { name: "daily", tab: "daily", arg: "journal/refs/2026-11-05/briefing", query: "" });
  assert.deepEqual(r("#daily/daily%3A2026-11-04"), { name: "daily", tab: "daily", arg: "daily:2026-11-04", query: "" });
  assert.deepEqual(r("#focus/status/inbox"), { name: "focus", tab: "daily", arg: "status/inbox", query: "" }, "an old Focus link still opens its note");
  assert.deepEqual(r("#outbox"), { name: "outbox", tab: "daily", arg: "outbox", query: "" }, "the retired Outbox tab is Daily's outbox");
  assert.deepEqual(r("#projects/notes-cockpit"), { name: "projects", tab: "projects", arg: "notes-cockpit", query: "" });
  assert.deepEqual(r("#projects/personal/notes-cockpit/rows"), { name: "projects", tab: "projects", arg: "personal/notes-cockpit/rows", query: "" }, "a project's path is no inner tab");
  // The old Board tab and Projects' Board inner tab are the Tasks table: their old links land there, a search kept.
  assert.deepEqual(r("#board"), { name: "board", tab: "tasks", arg: "", query: "" });
  assert.deepEqual(r("#board?q=id:=ar-455"), { name: "board", tab: "tasks", arg: "", query: "q=id:=ar-455" });
  assert.deepEqual(r("#projects/all"), { name: "projects", tab: "tasks", arg: "", query: "", section: "table" });
  assert.deepEqual(r("#projects/all?q=id:=ar-455"), { name: "projects", tab: "tasks", arg: "", query: "q=id:=ar-455", section: "table" });
  assert.deepEqual(r("#projects/Deliverables?dq=x"), { name: "projects", tab: "projects", arg: "deliverables", query: "dq=x" });
  assert.deepEqual(r("#projects/rows/ar-455"), { name: "projects", tab: "projects", arg: "list", query: "", page: "rows/ar-455" }, "a row's page opens on Projects' list, where task.js draws it");
  assert.deepEqual(r("#projects/rows/a%26q%3Dx"), { name: "projects", tab: "projects", arg: "list", query: "", page: "rows/a&q=x" }, "the id is decoded once");
  assert.deepEqual(r("#projects/board"), { name: "projects", tab: "tasks", arg: "", query: "", section: "table" }, "the old section lands on the Tasks table");
  assert.deepEqual(r("#stack"), { name: "stack", tab: "flow", arg: "", query: "" }, "the retired Stack tab opens Flow");
  assert.deepEqual(r(""), { name: "", tab: "kblab", arg: "", query: "" }, "the landing tab is the first, the Overview");
  assert.deepEqual(r("#queue?q=lab&s=open"), { name: "queue", tab: "flow", arg: "", query: "q=lab&s=open" }, "after a ? is the tab's view state");
  assert.deepEqual(r("#queue/ucp-412"), { name: "queue", tab: "flow", arg: "ucp-412", query: "" }, "an old Queue link keeps its slug and lands on Flow");
  assert.deepEqual(r("#flow/next"), { name: "flow", tab: "flow", arg: "work", query: "s=ready", section: "state" }, "an old section link opens its state in the one table, on Work");
  assert.deepEqual(r("#flow/pr?q=foo"), { name: "flow", tab: "flow", arg: "work", query: "q=foo&s=on%20a%20PR", section: "state" }, "its own search keeps the state it named");
  assert.deepEqual(r("#flow/pr?s=ready"), { name: "flow", tab: "flow", arg: "work", query: "s=ready", section: "state" }, "a state the link names wins");
  assert.deepEqual(r("#nope"), { name: "nope", tab: "kblab", arg: "", query: "" });
});

test("Daily writes nothing to the outbox; #daily/outbox shows the outbox view in the note's place", () => {
  assert.doesNotMatch(draw(day), /Add to outbox|f-out/);
  const was = ctx.fetch;
  const outboxNote = { ...day, note: { ...day.note, target: "outbox", rel: "outbox", date: null }, focus: null, sections: [] };
  ctx.fetch = async (url) => reply(200, url.startsWith("/api/focus") ? (url.includes("outbox") ? outboxNote : day) : { doc: { text: "", hash: "h", waiting: 0 }, handled: [], counts: "" })();
  run(`st.tab = "daily"; st.arg = "outbox"; TABS.daily.show()`);
  assert.equal(box("d-note").hidden, true);
  assert.equal(box("outbox").hidden, false);
  assert.match(box("outbox").innerHTML, /^<div class="kb-phead"><h2 class="sec" id="sec-outbox">Outbox<\/h2><div class="kb-pact"><button type="button" class="btn primary" id="o-send">Send<\/button><\/div><\/div><div id="o-said"><\/div><textarea/, "the page head: the name and its one action, Send; the save's state under it");
  run(`st.arg = ""; TABS.daily.show()`);
  assert.equal(box("d-note").hidden, false);
  assert.equal(box("outbox").hidden, true);
  ctx.fetch = was;
  run(`obx.view = null`);
});

test("a page opened straight on the outbox reads once for the nav's places and draws them beside it", async () => {
  const was = ctx.fetch;
  // A read still in flight from the last test makes this one's wait for it, so each is awaited
  // by its call, and both are answered here.
  const called = {};
  const seen = (k) => new Promise((res) => { called[k] = res; });
  const focusRead = seen("/api/focus"), outboxRead = seen("/api/outbox");
  ctx.fetch = async (url) => {
    const k = url.split("?")[0];
    if (called[k]) called[k](url);
    return reply(200, k === "/api/focus" ? { ...day, note: { ...day.note, target: "outbox", date: null } } : { doc: { text: "", hash: "h", waiting: 0 }, handled: [], counts: "" })();
  };
  run(`fcs.data = null; fcs.links = null; st.tab = "daily"; st.arg = "outbox"; TABS.daily.show()`);
  assert.equal(await focusRead, "/api/focus?t=outbox");
  await outboxRead;
  run(`fcs.data = { ...fcs.data, ...${JSON.stringify({ note: { target: "outbox", date: null }, places: day.places })} }; redraw()`);
  assert.match(box("d-nav").innerHTML, /href="#daily\/lab\/projects\/index"[^>]*>Projects<\/a>/, "today's links, from the read");
  assert.ok(run("fcs.links.length"), "kept, so the next show reads no note");
  ctx.fetch = was;
  run(`obx.view = null; st.arg = ""`);
});

test("a read whose places are unknown (today could not be read) keeps the nav's links", () => {
  run(`st.tab = "daily"; st.arg = ""; fcs.links = ${JSON.stringify(day.places)}; fcs.data = { ...${JSON.stringify(day)}, note: { ...${JSON.stringify(day.note)}, target: "status/inbox", date: null }, places: null }; redraw()`);
  assert.match(box("d-nav").innerHTML, /href="#daily\/lab\/projects\/index"[^>]*>Projects<\/a>/);
  assert.equal(run("fcs.links.length"), day.places.length);
});

// Edit and Save: the page's side of `notes put --base` (the CLI's compare-and-swap is tested in
// notes-cli, the 200/409/502 mapping in agent-web's cli.rs).
const store = new Map();
ctx.localStorage = { getItem: (k) => (store.has(k) ? store.get(k) : null), setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k) };
ctx.confirm = () => true;
const KEY = "focus-draft:" + day.note.path;

function editing(data = day) {
  store.clear();
  draw(data);
  run("startEdit()");
  return box("d-note").innerHTML;
}

test("Edit opens the note's markdown in a textarea with Save; the reading view has none", () => {
  assert.doesNotMatch(draw(day), /<textarea/, "no editor until Edit");
  assert.match(draw(day), /data-f="edit">Edit<\/button>/);
  const h = editing();
  assert.match(h, /<textarea id="f-edit"[^>]*># 2026-11-05\n\n## Focus\n- \[ \] fix the menu #p:demo\n<\/textarea>/);
  assert.match(h, /data-f="save" data-pending="focus:edit">Save<\/button>/);
  assert.match(h, /data-f="cancel">Cancel<\/button>/);
  assert.doesNotMatch(h, /data-f="raw"/, "no Rendered/Raw while editing");
  assert.doesNotMatch(h, /data-f="edit"/);
});

test("the outbox note has no Edit: its editor is #daily/outbox", () => {
  const h = draw({ note: { ...day.note, target: "outbox", rel: "outbox", date: null, links: [] }, focus: null, sections: [] }, { arg: "outbox" });
  assert.doesNotMatch(h, /data-f="edit"/);
});

test("a re-read while editing leaves the textarea alone and warns that the note moved", async () => {
  const before = editing();
  run(`fcs.edit.text = "typed"`);
  ctx.fetch = reply(200, { ...day, note: { ...day.note, hash: "bb" } });
  await run("refreshFocus()");
  assert.equal(box("d-note").innerHTML, before, "the editor is not redrawn under the typing");
  assert.match(box("f-edit-st").textContent, /changed elsewhere since you opened it; Save will show both/);
});

test("a 409 writes nothing, shows the note as it is now beside yours, and Save mine over it takes its hash", async () => {
  editing();
  run(`fcs.edit.text = "mine"`);
  const now = { ...day, note: { ...day.note, hash: "cc", markdown: "from nvim <b>\n" } };
  ctx.fetch = reply(409, now);
  await run("saveEdit(fcs.edit.base)");
  const h = box("d-note").innerHTML;
  assert.match(h, /This note changed after you opened it\. Nothing was written\./);
  assert.match(h, /<pre class="raw">from nvim &lt;b&gt;\n<\/pre>/);
  assert.match(h, /data-f="over"[^>]*>Save mine over it<\/button>/);
  assert.match(h, /data-f="copymine">Copy mine<\/button><button class="btn sm" data-f="discard">Discard mine<\/button>/);
  assert.doesNotMatch(h, /data-f="save"/, "a plain Save would go stale again");
  assert.match(h, /<textarea id="f-edit"[^>]*>mine<\/textarea>/, "your text is still there");
  let sent = null;
  ctx.fetch = async (url, opts) => { sent = JSON.parse(opts.body); return reply(200, now)(); };
  await run("saveEdit(fcs.edit.stale.hash)");
  assert.deepEqual(sent, { t: "daily", base: "cc", text: "mine" });
  assert.equal(run("fcs.edit"), null);
  assert.equal(store.has(KEY), false, "a saved edit leaves no draft");
  assert.match(box("d-note").innerHTML, /<span class="muted">Saved [^<]+<\/span>/);
});

test("a draft kept on the device comes back; one made on an older read opens on the changed view", () => {
  store.clear();
  store.set(KEY, JSON.stringify({ base: "aa", text: "half typed", at: 1 }));
  assert.match(draw(day), /data-f="edit">Edit \(draft\)<\/button>/);
  run("startEdit()");
  let h = box("d-note").innerHTML;
  assert.match(h, /<textarea id="f-edit"[^>]*>half typed<\/textarea>/);
  assert.doesNotMatch(h, /changed after you opened it/);
  run("fcs.edit = null");
  store.set(KEY, JSON.stringify({ base: "00", text: "from last night", at: 1 }));
  draw(day);
  run("startEdit()");
  h = box("d-note").innerHTML;
  assert.match(h, /This note changed after you opened it/);
  assert.match(h, /<textarea id="f-edit"[^>]*>from last night<\/textarea>/);
  run("discardEdit()");
  assert.equal(store.has(KEY), false);
  assert.equal(run("fcs.edit"), null);
});

// Row actions on a day note: each is the one line changed in the note as read, put over its hash.
const NOTE = "---\ndate: 2026-11-05\n---\n# 2026-11-05\n\n## Focus\n\n### Urgent\n- [ ] fix the menu #p:demo #urgent\n  - [ ] a child\n- [/] wire the bar\n\n### High\n\n### Done\n- [x] water plants\n\n## Morning\n- [ ] call back\n";
const live = {
  ...day,
  note: { ...day.note, markdown: NOTE },
  focus: { lanes: [lane("Urgent", "- [ ] fix the menu #p:demo #urgent\n  - [ ] a child\n- [/] wire the bar", 2, 0, 7, [8, 9, 10]), lane("High", "", 0, 0, 12, []), lane("Done", "- [x] water plants", 0, 1, 14, [15])], rollup: "", open: 2, done: 1 },
  sections: [{ title: { role: "title", text: "Morning" }, markdown: "- [ ] call back", line: 17, lines: [18] }],
};
const lines = (t) => t.split("\n");
function putting(status = 200) {
  const sent = [];
  ctx.fetch = async (url, opts) => {
    const b = JSON.parse(opts.body);
    sent.push(b);
    return reply(status, { ...live, note: { ...live.note, hash: "h" + sent.length, markdown: status < 300 ? b.text : NOTE } })();
  };
  return sent;
}

test("on a day each task row carries its line in the note, a live box and a remove button; each lane but Done adds", () => {
  const h = draw(live);
  for (const n of [8, 9, 10, 15, 18]) assert.match(h, new RegExp(`<input type="checkbox" data-ln="${n}"`), `line ${n}`);
  assert.match(h, /<li class="task"><button class="trm" data-rm="8"[^>]*>-<\/button><input type="checkbox" data-ln="8"> fix the menu/);
  assert.match(h, /<form class="tadd" data-id="Urgent">/);
  assert.match(h, /<div class="dlane empty high">.*<form class="tadd" data-id="High">/s, "an empty lane still adds");
  assert.doesNotMatch(h, /data-id="Done"/);
  assert.doesNotMatch(draw({ ...live, note: { ...live.note, date: null } }, { arg: "status/inbox" }), /data-ln|data-rm|tadd/, "only a day note's rows are live");
});

test("a tick writes [x] on its line and an untick [ ]; nothing else in the note moves", async () => {
  draw(live);
  const sent = putting();
  ctx.input = { dataset: { ln: "8" }, checked: true };
  await run("tickRow(input)");
  assert.equal(sent[0].t, "daily:2026-11-05", "the day's own target, not the alias that moves at midnight");
  assert.equal(sent[0].base, "aa");
  const want = lines(NOTE); want[8] = "- [x] fix the menu #p:demo #urgent";
  assert.deepEqual(lines(sent[0].text), want);
  ctx.input = { dataset: { ln: "15" }, checked: false };
  await run("tickRow(input)");
  assert.equal(lines(sent[1].text)[15], "- [ ] water plants");
  assert.equal(sent[1].base, "h1", "the next write is over the hash the last one returned");
});

test("remove takes the row and its children, and Undo puts the note back over the new hash", async () => {
  draw(live);
  const sent = putting();
  await run("removeRow(8)");
  assert.deepEqual(lines(sent[0].text).slice(7, 10), ["### Urgent", "- [/] wire the bar", ""]);
  assert.match(box("d-note").innerHTML, /<span class="muted">Removed &quot;fix the menu&quot;<\/span><button class="btn sm" data-f="undo">Undo<\/button>/);
  await run("undoRemove()");
  assert.deepEqual(sent[1], { t: "daily:2026-11-05", base: "h1", text: NOTE });
  assert.doesNotMatch(box("d-note").innerHTML, /data-f="undo"/);
  // A child after a blank line is still the row's; the next row at its depth is not.
  const loose = "## Focus\n### Urgent\n- [ ] parent\n\n  - [ ] child\n- [ ] next\n";
  draw({ ...live, note: { ...live.note, markdown: loose } });
  await run("removeRow(2)");
  assert.deepEqual(lines(sent[2].text), ["## Focus", "### Urgent", "- [ ] next", ""]);
});

test("a row action while one is saving writes nothing and says so", async () => {
  draw(live);
  const sent = putting();
  ctx.input = { dataset: { ln: "8" }, checked: true };
  await run(`MUTATE_PENDING.add("focus:note")`);
  assert.equal(await run("tickRow(input)"), false);
  await run(`MUTATE_PENDING.delete("focus:note")`);
  assert.equal(sent.length, 0);
  assert.match(box("d-note").innerHTML, /Still saving the last change/);
});

test("+ adds an open task at the end of its lane, tagged as the lane unless it names a priority", async () => {
  draw(live);
  const sent = putting();
  assert.equal(await run(`addTask("High", "ring the bank")`), true);
  assert.deepEqual(lines(sent[0].text).slice(12, 15), ["### High", "- [ ] ring the bank #high", ""]);
  draw(live);
  await run(`addTask("Urgent", "ship it #low")`);
  assert.deepEqual(lines(sent[1].text).slice(10, 12), ["- [/] wire the bar", "- [ ] ship it #low"]);
});

test("a lane's rows past a placeholder row it leaves out carry their own lines, and + goes below the last", async () => {
  const note = "## Focus\n### Urgent\n- [ ] a\n- [ ]\n- [ ] b\n\n### Low\n";
  const v = { ...live, note: { ...live.note, markdown: note }, sections: [],
    focus: { lanes: [lane("Urgent", "- [ ] a\n- [ ] b", 2, 0, 1, [2, 4]), lane("Low", "", 0, 0, 6, [])], rollup: "", open: 2, done: 0 } };
  const h = draw(v);
  assert.match(h, /data-ln="2"> a/);
  assert.match(h, /data-ln="4"> b/);
  const sent = [];
  ctx.fetch = async (url, opts) => { sent.push(JSON.parse(opts.body)); return reply(200, v)(); };
  await run(`addTask("Urgent", "c")`);
  assert.deepEqual(lines(sent[0].text).slice(2, 6), ["- [ ] a", "- [ ]", "- [ ] b", "- [ ] c #urgent"]);
  draw(v);
  await run(`addTask("Low", "d")`);
  assert.deepEqual(lines(sent[1].text).slice(6, 8), ["### Low", "- [ ] d #low"]);
  // Lines that are not this note's write nothing.
  draw({ ...v, note: { ...v.note, markdown: "- [ ] other\n" } });
  assert.equal(await run(`addTask("Low", "e")`), false);
  assert.equal(sent.length, 2);
});

test("+ on the Normal lane tags #normal, and a row that names #normal keeps it", async () => {
  const note = "## Focus\n### Normal\n\n### Low\n";
  const v = { ...live, note: { ...live.note, markdown: note }, sections: [],
    focus: { lanes: [lane("Normal", "", 0, 0, 1, []), lane("Low", "", 0, 0, 3, [])], rollup: "", open: 0, done: 0 } };
  draw(v);
  const sent = [];
  ctx.fetch = async (url, opts) => { sent.push(JSON.parse(opts.body)); return reply(200, v)(); };
  await run(`addTask("Normal", "f")`);
  assert.deepEqual(lines(sent[0].text).slice(1, 3), ["### Normal", "- [ ] f #normal"]);
  draw(v);
  await run(`addTask("Low", "g #normal")`);
  assert.deepEqual(lines(sent[1].text).slice(3, 5), ["### Low", "- [ ] g #normal"]);
});

test("a note changed since the read writes nothing and is shown as it is now; a moved row writes nothing", async () => {
  draw(live);
  const sent = putting(409);
  ctx.input = { dataset: { ln: "8" }, checked: true };
  assert.equal(await run("tickRow(input)"), false);
  assert.match(box("d-note").innerHTML, /kb-card err">The note changed somewhere else, so nothing was written/);
  draw(live);
  ctx.input = { dataset: { ln: "11" }, checked: true };
  sent.length = 0;
  ctx.fetch = reply(200, live);
  assert.equal(await run("tickRow(input)"), false);
  assert.equal(sent.length, 0);
  assert.match(box("d-note").innerHTML, /That row is not where the page drew it/);
});

test("the day's briefing comes with the day and is drawn as one open fold after the lanes, a part of the note in the nav", () => {
  const brief = { note: { ...day.note, target: "journal/refs/2026-11-05/briefing", rel: "journal/refs/2026-11-05/briefing", date: null, links: [] }, focus: null,
    sections: [{ title: { role: "title", text: "" }, markdown: "As of 06:45: 2 things need you." }, { title: { role: "title", text: "Needs you" }, markdown: "- a red" }] };
  const h = draw({ ...day, brief });
  assert.match(h, /<details class="cfold" data-k="brief" open><summary><b>Briefing<\/b> <a class="muted" href="#daily\/journal\/refs\/2026-11-05\/briefing">open<\/a><\/summary>.*<p>As of 06:45: 2 things need you\.<\/p><h3>Needs you<\/h3><ul><li>a red/s);
  assert.ok(h.indexOf('data-k="brief"') > h.indexOf('data-k="lane:Done"'), "after the lanes");
  const nav = box("d-nav").innerHTML;
  assert.match(nav, /data-jump="brief">Briefing</);
  assert.doesNotMatch(nav, /href="#daily\/journal\/refs\/2026-11-05\/briefing"/, "drawn on the page, so not a place too");
  assert.doesNotMatch(draw(day), /data-k="brief"/, "a day with no briefing draws none");
});

// The notes rows of GET /api/action as agent-web's `action.rs` describes them (its test pins the shape).
const param = (name, kind, required = false) => ({ name, kind, required });
const LINE = param("target", "line", true);
const ACTS = [
  { name: "inbox-capture", label: "Inbox", describe: "append the line to today's captures inbox", danger: false, confirm: "no", on: "daily", params: [LINE] },
  { name: "zettel-create", label: "Zettel", describe: "create a zettel titled with the line", danger: false, confirm: "no", on: "daily", params: [LINE] },
  { name: "focus-start", label: "Start / back to todo", describe: "toggle the row between todo and doing", danger: false, confirm: "no", on: "focus", params: [LINE] },
  { name: "focus-move", label: "Move", describe: "move the row to another profile's Focus", danger: false, confirm: "once", on: "focus", params: [LINE, param("to", "word"), param("tag", "word"), param("untag", "flag")] },
  { name: "batch-take", label: "Take all picks", describe: "answer each ask with its pick", danger: false, confirm: "once", on: "briefing", params: [] },
];
// A press on bar `key`'s button, as actbar.js's click listener hands it over, and the ticks its run takes.
const abPress = (key, d) => run(`abPress(${JSON.stringify(key)}, ${JSON.stringify(d)})`);
const settle = async () => { for (let i = 0; i < 8; i++) await new Promise((r) => setImmediate(r)); };

test("the briefing's Needs you carries Take all picks when its line offers it, which runs the batch-take action after a confirm", async () => {
  const brief = { note: { ...day.note, target: "journal/refs/2026-11-05/briefing", rel: "journal/refs/2026-11-05/briefing", date: null, links: [] }, focus: null,
    sections: [{ title: { role: "title", text: "Needs you" }, markdown: "- ask one\n- Reply once: Take all picks (Briefing, agent-web); approvals and cuts need their own answer." }, { title: { role: "title", text: "Money" }, markdown: "- spent" }] };
  const h = draw({ ...day, brief }, { acts: ACTS });
  assert.equal(h.split('data-f="take"').length, 2, "one button, under the line that names it");
  assert.ok(h.indexOf('data-f="take"') < h.indexOf("<h3>Money</h3>"));
  assert.ok(h.indexOf('data-f="take"') > h.indexOf("ask one"));
  const was = ctx.fetch, asked = [], bar = () => run(`abInner("focus:take")`);
  let picks = reply(200, [{ role: "note", text: "yes: Rename...", full: "yes: Rename the lane? (p, ask a1)" }, { role: "note", text: "b: Which repo? (p, ask a2)" }]);
  ctx.fetch = async (url, init) => { if (url === "/api/home/picks") return picks(); if (init?.body === undefined) return reply(200, { ...day, brief })(); asked.push([url, init.body]); return reply(200, { action: "batch-take", output: "took 2" })(); };
  try {
    await run("takePicks()");
    assert.match(bar(), /these 2 asks[\s\S]*yes: Rename the lane\? \(p, ask a1\)\nb: Which repo\? \(p, ask a2\)/, "the confirm names each ask and its pick, uncut");
    abPress("focus:take", { abno: "" });
    await settle();
    assert.deepEqual(asked, [], "declined: nothing is posted");
    await run("takePicks()");
    abPress("focus:take", { abgo: "" });
    await settle();
    assert.deepEqual(asked, [["/api/action/batch-take", JSON.stringify({ confirm: true })]]);
    assert.equal(run("fcs.data.brief.sections.length"), 2, "the note is read again after a take");
    assert.match(box("d-note").innerHTML, /<pre class="joblog">took 2<\/pre>/);
    ctx.fetch = async (url, init) => url === "/api/home/picks" ? picks() : (init?.body === undefined ? reply(200, { ...day, brief })() : reply(400, { error: "no picks" })());
    await run("takePicks()");
    abPress("focus:take", { abgo: "" });
    await settle();
    assert.match(bar(), /no picks/);
    picks = reply(502, { error: "down" });
    await run("takePicks()");
    assert.match(box("d-note").innerHTML, /could not be read, so nothing was answered/);
    assert.equal(bar(), "", "unread picks are never confirmed");
  } finally {
    ctx.fetch = was;
    run("abForget('focus:take'); AB.rows = null; fcs.take = null");
  }
});

// Answers POST /api/action/{name} with `action` (status and body) and every note read with `live`.
function acting(status, body) {
  const sent = [];
  ctx.fetch = async (url, opts) => {
    if (String(url).startsWith("/api/action/")) { sent.push({ url, body: JSON.parse(opts.body) }); return reply(status, body)(); }
    return reply(200, live)();
  };
  return sent;
}

test("today's note has a capture bar and a ... on each open or doing Focus row; another day or no table has neither", () => {
  const h = draw(live, { acts: ACTS });
  assert.match(h, /<form class="capbar" data-id="capture">.*<option value="inbox-capture" selected>Inbox<\/option><option value="zettel-create">Zettel<\/option><\/select>/s);
  for (const n of [8, 9, 10]) assert.match(h, new RegExp(`<button class="tact" data-act="${n}"`), `line ${n}`);
  assert.doesNotMatch(h, /data-act="1[58]"/, "a done row and a section's row have no actions");
  assert.match(h, /<li class="task"><button class="trm" data-rm="8"[^>]*>-<\/button><input type="checkbox" data-ln="8"> fix the menu/);
  const other = draw(live, { acts: ACTS, arg: "daily:2026-11-05" });
  assert.match(other, /class="capbar"/, "a capture goes to today's inbox from any day");
  assert.doesNotMatch(other, /class="tact"/, "the focus verbs act on today's note only");
  assert.doesNotMatch(draw(live, { acts: [] }), /capbar|tact/, "a table that could not be read draws neither");
});

// The bar a row's Move asks on.
const ROW_ASK = "focus:row:- [ ] fix the menu #p:demo #urgent";

test("a row's ... opens its actions under its lane, a field per param, and Move sends the row's whole line", async () => {
  const h = draw(live, { acts: ACTS, menu: { n: 8, line: "- [ ] fix the menu #p:demo #urgent" } });
  assert.match(h, /<div class="tmenu" data-menu="8"><span class="muted">fix the menu #p:demo #urgent<\/span>/);
  assert.match(h, /<form class="tactf" data-id="act:focus-move" data-act-name="focus-move"[^>]*><input name="to" data-free[^>]*><input name="tag" data-free[^>]*><label class="muted"><input type="checkbox" name="untag"> untag<\/label><button class="btn sm">Move<\/button><\/form>/);
  const sent = acting(200, { action: "focus-move", output: "moved to work - [ ] fix the menu" });
  ctx.input = { dataset: { actName: "focus-move" }, querySelectorAll: () => [{ type: "text", name: "to", value: " work " }, { type: "text", name: "tag", value: "" }, { type: "checkbox", name: "untag", checked: true }] };
  await run("runRowAction(input)");
  assert.deepEqual(sent, [], "a once row asks first");
  assert.match(box("d-note").innerHTML, /data-abar="focus:row:- \[ \] fix the menu #p:demo #urgent"><span class="capask">Move: move the row to another profile&#39;s Focus\?/, "on the menu it was pressed in");
  abPress(ROW_ASK, { abgo: "" });
  await settle();
  assert.deepEqual(sent, [{ url: "/api/action/focus-move", body: { target: "- [ ] fix the menu #p:demo #urgent", to: "work", untag: "1", confirm: true } }]);
  const after = box("d-note").innerHTML;
  assert.match(after, /<span class="muted">moved to work - \[ \] fix the menu<\/span>/);
  assert.doesNotMatch(after, /class="tmenu"/, "the menu closes after an action");
});

test("a stale row is refused by the CLI and shown, a declined confirm sends nothing, and a new zettel links to itself", async () => {
  draw(live, { acts: ACTS, menu: { n: 8, line: "- [ ] fix the menu #p:demo #urgent" } });
  let sent = acting(200, {});
  ctx.input = { dataset: { actName: "focus-move" }, querySelectorAll: () => [{ type: "text", name: "to", value: "work" }] };
  await run("runRowAction(input)");
  abPress(ROW_ASK, { abno: "" });
  await settle();
  assert.deepEqual(sent, [], "no confirm, no send");
  assert.doesNotMatch(box("d-note").innerHTML, /class="capask"/);
  sent = acting(400, "no open focus item matches '- [ ] fix the menu'");
  assert.equal(await run(`runAction("focus-start", { target: "- [ ] fix the menu" })`), false);
  assert.match(box("d-note").innerHTML, /<div class="kb-card err">Could not send to action \(HTTP 400\): .*no open focus item matches/);
  // The menu keeps the line it opened on: a note re-read under it changes what is drawn, not what is sent.
  draw(live, { acts: ACTS, menu: { n: 8, line: "- [ ] fix the menu" } });
  sent = acting(400, "no open focus item matches");
  ctx.input = { dataset: { actName: "focus-start" }, querySelectorAll: () => [] };
  await run("runRowAction(input)");
  assert.equal(sent[0].body.target, "- [ ] fix the menu");
  draw(live, { acts: ACTS });
  sent = acting(200, { action: "zettel-create", output: "/n/zettel/20261130T1200-an-idea.md\n" });
  assert.equal(await run(`runAction("zettel-create", { target: "an idea" })`), true);
  assert.deepEqual(sent[0].body, { target: "an idea" });
  assert.match(box("d-note").innerHTML, /<span class="muted">\/n\/zettel\/20261130T1200-an-idea.md<\/span><a class="btn sm" href="#daily\/zettel\/20261130T1200-an-idea">Open<\/a>/);
  run("AB.rows = null; fcs.did = null;");
});

test("Move with no profile, tag or untag asks nothing and sends nothing; it says why and keeps the menu", async () => {
  const menu = { n: 8, line: "- [ ] fix the menu #p:demo #urgent" };
  draw(live, { acts: ACTS, menu });
  const sent = acting(200, {});
  ctx.input = { dataset: { actName: "focus-move" }, querySelectorAll: () => [{ type: "text", name: "to", value: " " }, { type: "text", name: "tag", value: "" }, { type: "checkbox", name: "untag", checked: false }] };
  assert.equal(await run("runRowAction(input)"), false);
  assert.deepEqual(sent, [], "nothing is posted");
  assert.doesNotMatch(box("d-note").innerHTML, /class="capask"/, "no confirm is shown for a form the server refuses");
  assert.match(box("d-note").innerHTML, /<div class="kb-card err">Move needs a profile to move to, a tag, or untag\.<\/div>/);
  assert.match(box("d-note").innerHTML, /class="tmenu" data-menu="8"/, "the menu stays open");
  ctx.input = { dataset: { actName: "focus-move" }, querySelectorAll: () => [{ type: "text", name: "to", value: "" }, { type: "text", name: "tag", value: "x" }, { type: "checkbox", name: "untag", checked: true }] };
  await run("runRowAction(input)");
  assert.deepEqual(sent, [], "a tag and untag together are refused too");
  assert.match(box("d-note").innerHTML, /Move takes a tag or untag, not both\./);
  run("fcs.err = null; fcs.menu = null");
});

test("a refused row action keeps its menu open with what was typed in it; a done one closes it", async () => {
  draw(live, { acts: ACTS, menu: { n: 8, line: "- [ ] fix the menu #p:demo #urgent" } });
  run(`fcs.menu.vals = { "focus-move": { to: "work", tag: "later" } }`);
  let sent = acting(400, "no profile named work");
  ctx.input = { dataset: { actName: "focus-move" }, querySelectorAll: () => [{ type: "text", name: "to", value: "work" }, { type: "text", name: "tag", value: "" }, { type: "checkbox", name: "untag", checked: false }] };
  await run("runRowAction(input)");
  abPress(ROW_ASK, { abgo: "" });
  await settle();
  assert.equal(sent.length, 1);
  let h = box("d-note").innerHTML;
  assert.match(h, /class="tmenu" data-menu="8"/, "a refusal keeps the menu");
  assert.match(h, /<input name="to" data-free value="work"/, "and the words typed into it");
  assert.match(h, /<input name="tag" data-free value="later"/);
  assert.match(h, /no profile named work/);
  // NEGATIVE CONTROL: a run that went through closes the menu.
  sent = acting(200, { action: "focus-move", output: "moved" });
  abPress(ROW_ASK, { abgo: "" });
  await settle();
  assert.equal(sent.length, 1, "the question kept its Yes for another try");
  assert.doesNotMatch(box("d-note").innerHTML, /class="tmenu"/);
  run("fcs.err = null; fcs.menu = null; fcs.did = null");
});

test("a refusal that says the row is gone closes its menu, since there is nothing left to fix", async () => {
  draw(live, { acts: ACTS, menu: { n: 8, line: "- [ ] fix the menu #p:demo #urgent" } });
  acting(400, "no open focus item matches 'fix the menu'");
  ctx.input = { dataset: { actName: "focus-move" }, querySelectorAll: () => [{ type: "text", name: "to", value: "work" }] };
  await run("runRowAction(input)");
  abPress(ROW_ASK, { abgo: "" });
  await settle();
  const h = box("d-note").innerHTML;
  assert.doesNotMatch(h, /class="tmenu"/);
  assert.match(h, /no open focus item matches/, "and says why");
  run("fcs.err = null; fcs.menu = null; fcs.did = null");
});

test("a moved row whose re-read fails says the note was not read again, never that it shows the note as it is now", async () => {
  const fetch0 = ctx.fetch;
  draw(live);
  ctx.input = { dataset: { ln: "11" }, checked: true };
  ctx.fetch = reply(502, "notes down");
  try { assert.equal(await run("tickRow(input)"), false); } finally { ctx.fetch = fetch0; }
  const h = box("d-note").innerHTML;
  assert.match(h, /That row is not where the page drew it, and the note was not read again: Could not read focus \(HTTP 502\)/);
  assert.doesNotMatch(h, /here is the note as it is now/);
});

test("a failed read of the action table says so where the capture bar goes", async () => {
  const fetch0 = ctx.fetch;
  draw(live);
  run("AB.rows = null; AB.err = null");
  ctx.fetch = reply(502, "restarting");
  try { await run("loadActs()"); } finally { ctx.fetch = fetch0; }
  run("renderFocus()");
  assert.match(box("d-note").innerHTML, /Actions not read: Could not read action \(HTTP 502\)/);
  run("AB.rows = null; AB.err = null");
});
