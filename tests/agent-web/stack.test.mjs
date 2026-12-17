// Unit tests for the Stack tab's opened flow (.local/src/agent-web/static/stack.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the browser
// loads them; only the DOM is a stub. The look is held structurally (the head's parts are there, the doc's
// heading is not drawn twice, an error is a panel), not by pixels; phone/render.mjs opens one flow at two
// widths and checks the head is on screen and nothing overflows.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : (() => el())),
  set: (t, k, v) => { t[k] = v; return true; },
});
const box = Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [], addEventListener() {} });
const doc = { getElementById: (id) => (id === "stack" ? box : el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
const ctx = vm.createContext({
  console, document: doc, window: { addEventListener() {} }, URLSearchParams, setInterval: () => 0, clearInterval() {},
  location: { pathname: "/", hash: "" }, history: { replaceState() {} },
  fetch: async () => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({}), text: async () => "" }),
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "app.js", "table.js", "stack.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);

const sh = (text) => ({ role: "note", text });
const flow = (o = {}) => ({
  flow: "Inbox", question: sh("Where does a capture go?"), source: "~/.config/agentctl/ARCHITECTURE.md#inbox",
  picture: "~/.local/src/docs/inbox.svg", checked: ["tests/unit/inbox.bats"], state: "ok", level: "", why: [], ...o,
});
// Draw `r` opened with the doc `d` read (undefined: still reading).
const detail = (r, d) => {
  run(`flowDocs[${JSON.stringify(r.flow)}] = ${JSON.stringify(d)}`);
  return run(`flowDetail(${JSON.stringify(r)})`);
};
const DOC = { text: "Captures land in the outbox.\n\n### Changing it\n\nRun the diff.", picture: true };

test("the head names the flow, its question, its state and its facts, before the doc", () => {
  const h = detail(flow(), DOC);
  const head = h.slice(h.indexOf('<div class="fhead">'), h.indexOf('<div class="md">'));
  assert.match(head, /<h3 class="sec">Inbox<\/h3>/, "the flow's name is the title");
  assert.match(head, /<div class="muted fq">Where does a capture go\?<\/div>/);
  assert.match(head, /<span class="cchip state">Ok<\/span>/, "the state is the soft pill");
  assert.match(head, /<dt>Defined in<\/dt><dd>\.config\/agentctl\/ARCHITECTURE\.md#inbox<\/dd>/, "the home is shown without ~/");
  assert.match(head, /<dt>Checked by<\/dt><dd>inbox\.bats<\/dd>/);
  assert.match(head, /<dt>Picture<\/dt><dd>inbox\.svg<\/dd>/);
  assert.ok(h.indexOf('class="fhead"') < h.indexOf('class="md"'), "the head comes before the body");
  assert.match(h, /<h3>Changing it<\/h3>/, "the doc's own subheading stays in the body");
});

test("the doc's heading for the flow is not drawn a second time", () => {
  const h = detail(flow(), DOC);
  const body = h.slice(h.indexOf('<div class="md">'));
  assert.ok(!/<h[1-6][^>]*>[^<]*Inbox/.test(body), "no heading in the body repeats the name");
  assert.match(h, /<div class="sdet flowdoc">/, "the width and h3 rules are the flow doc's, not every row detail's");
  assert.equal((h.match(/<h[1-6][ >]/g) || []).length, 2, "the title and the doc's one subheading");
});

test("a fact with no value is not drawn, and an unchecked flow says none", () => {
  const h = detail(flow({ picture: "", checked: [], question: sh("") }), { text: "x" });
  assert.ok(!/Picture/.test(h), "no picture, no Picture line");
  assert.match(h, /<dt>Checked by<\/dt><dd>none<\/dd>/);
  assert.ok(!/class="muted fq"/.test(h), "no question, no empty line");
});

test("the state pill takes the row's level", () => {
  for (const [state, level] of [["broken", "bad"], ["unchecked", "warn"], ["ok", ""]]) {
    const h = detail(flow({ state, level }), DOC);
    assert.match(h, new RegExp(`<span class="cchip state${level ? ` ${level}` : ""}">${state[0].toUpperCase() + state.slice(1)}</span>`), state);
  }
  assert.match(detail(flow({ state: "broken", level: "bad" }), DOC), /<h3 class="sec bad">Inbox<\/h3>/, "a broken flow's title is hued too");
});

test("a broken flow's reasons are error panels, not bare divs", () => {
  const h = detail(flow({ state: "broken", level: "bad", why: [sh("~/docs/states.md: no heading #nope"), sh("tests/gone.bats is gone")] }), DOC);
  assert.equal((h.match(/<div class="kb-card err">/g) || []).length, 2, "one panel for each reason");
  assert.ok(!/class="bad"/.test(h), "the unstyled div.bad is gone");
  assert.ok(!/class="err"/.test(detail(flow(), DOC)), "an ok flow draws no panel");
});

test("text from the row and the doc is escaped", () => {
  const h = detail(flow({ flow: "A <b>&", question: sh("<img src=x onerror=1>"), why: [sh("<script>")], source: "~/a<b>" }), { text: "<script>alert(1)</script>" });
  assert.ok(!/<script>|<img src=x|<b>/.test(h), h);
  assert.match(h, /A &lt;b&gt;&amp;/);
});

test("before the doc is read the head is there with a reading line, and a failed read is a panel", () => {
  const reading = run(`delete flowDocs["Inbox"], flowDetail(${JSON.stringify(flow())})`);
  assert.match(reading, /class="fhead"/);
  assert.match(reading, /Reading ~\/\.config\/agentctl\/ARCHITECTURE\.md#inbox\.\.\./);
  const failed = detail(flow(), { err: "Inbox: its doc section is gone" });
  assert.match(failed, /class="fhead"/);
  assert.match(failed, /<div class="kb-card err">Inbox: its doc section is gone<\/div>/);
});

test("the picture is drawn only when the server says there is one", () => {
  assert.match(detail(flow(), DOC), /<img class="flowpic" alt="Inbox" src="\/api\/stack\/flow\.svg\?name=Inbox">/);
  const none = detail(flow(), { ...DOC, picture: false });
  assert.ok(!/flowpic/.test(none));
  assert.ok(!/Picture/.test(none), "a picture the server will not serve is not listed as a fact either");
  assert.match(detail(flow(), DOC), /<dt>Picture<\/dt>/);
  assert.match(run(`delete flowDocs["Inbox"], flowDetail(${JSON.stringify(flow())})`), /<dt>Picture<\/dt>/, "while the doc is being read the row's picture is listed");
});
