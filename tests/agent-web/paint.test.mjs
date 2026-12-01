// paint (.local/src/agent-web/static/ui.js), run by `node --test` from tests/unit/agent_web_queue.bats:
// the one place a board's folds are recorded (a document-level toggle listener), unchanged html is
// not painted again, and a select in use holds its root's paint until it loses focus. A small DOM
// stands in for the page: innerHTML builds a node per <details data-k> and <select>, so a repaint
// is visible as new nodes, which is how a closed dropdown and a closed fold show in a browser.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);
const listeners = {};
const doc = { activeElement: null, addEventListener: (t, f) => { (listeners[t] ??= []).push(f); } };
const fire = (type, target) => (listeners[type] || []).forEach((f) => f({ type, target }));

let builds = 0;
class Root {
  constructor() { this.nodes = []; this.html = ""; this.scrollTop = 0; this.firstChild = null; }
  get innerHTML() { return this.html; }
  set innerHTML(h) {
    this.html = h; builds++;
    this.nodes = [...h.matchAll(/<(details|select)([^>]*)>/g)].map((m) => {
      const k = /data-k="([^"]*)"/.exec(m[2]);
      return { tagName: m[1].toUpperCase(), parentNode: this, dataset: k ? { k: k[1] } : {}, open: /\bopen\b/.test(m[2]), matches: (s) => s === m[1] };
    });
    this.firstChild = h ? {} : null;
  }
  querySelectorAll(sel) { return sel === "details[data-k]" ? this.nodes.filter((n) => n.tagName === "DETAILS" && n.dataset.k) : []; }
  contains(n) { return this.nodes.includes(n); }
}
const ctx = vm.createContext({ document: doc, console });
vm.runInContext(readFileSync(new URL("../../web-kit/kb-ui.js", dir), "utf8") + ";this.kbUi = kbUi;", ctx);
vm.runInContext(readFileSync(new URL("ui.js", dir), "utf8") + ";this.paint = paint;", ctx, { filename: "ui.js" });
const { paint } = ctx;
const body = (open) => `<details data-k="a"${open.a ? " open" : ""}></details><details data-k="b"${open.b ? " open" : ""}></details><select></select>`;

test("a fold opened since the last paint is recorded on toggle, so the next build draws it open", () => {
  const el = new Root(), open = {};
  paint(el, body(open), open);
  const d = el.nodes[0];
  d.open = true; fire("toggle", d);
  assert.deepEqual(open, { a: true }, "the document listener wrote the root's map before any build");
  paint(el, body(open), open);
  assert.equal(el.nodes[0].open, true, "the fold is still open after the repaint");
  el.nodes[0].open = false; fire("toggle", el.nodes[0]);
  assert.equal(open.a, false);
});

test("a fold in a root inside another root is recorded in the nearest root's map", () => {
  const outer = new Root(), inner = new Root(), om = {}, im = {};
  paint(outer, body(om), om);
  paint(inner, body(im), im);
  inner.nodes[1].parentNode = inner; outer.nodes.push(inner.nodes[1]);
  inner.nodes[1].open = true; fire("toggle", inner.nodes[1]);
  assert.deepEqual([om, im], [{}, { b: true }]);
});

test("identical html is not painted again: the nodes are the same ones", () => {
  const el = new Root(), open = {};
  paint(el, body(open), open);
  const [n, before] = [el.nodes[2], builds];
  paint(el, body(open), open);
  assert.equal(builds, before);
  assert.equal(el.nodes[2], n);
  paint(el, body({ a: true }), open);
  assert.equal(builds, before + 1, "changed html still paints");
});

test("html another writer replaced is painted, not skipped", () => {
  const el = new Root();
  paint(el, "<select></select>");
  el.innerHTML = "<p>other</p>";
  paint(el, "<select></select>");
  assert.match(el.html, /select/);
});

test("a select in use holds the paint, and focusout paints what was pending", () => {
  const el = new Root(), open = {};
  paint(el, body(open), open);
  const sel = el.nodes[2];
  doc.activeElement = sel;
  paint(el, body({ a: true }), open);
  assert.equal(el.nodes[2], sel, "the select the reader is in is the same node");
  assert.equal(el.nodes[0].open, false, "nothing was painted while it was held");
  doc.activeElement = null; fire("focusout", sel);
  assert.equal(el.nodes[0].open, true, "the pending html painted on focusout");
});

test("a picked select no longer holds, so the answer to its change paints", () => {
  const el = new Root(), open = {};
  paint(el, body(open), open);
  const sel = el.nodes[2];
  doc.activeElement = sel; fire("change", sel);
  paint(el, body({ b: true }), open);
  assert.equal(el.nodes[1].open, true);
  doc.activeElement = null;
});

test("a select in another root does not hold this one", () => {
  const a = new Root(), b = new Root(), open = {};
  paint(a, body(open), open); paint(b, body(open), open);
  doc.activeElement = b.nodes[2];
  paint(a, body({ a: true }), open);
  assert.equal(a.nodes[0].open, true);
  doc.activeElement = null;
});

test("a paint with no map unregisters its root, so another tab's folds never reach a stale map", () => {
  const el = new Root(), open = {};
  paint(el, body(open), open);
  paint(el, body({}));
  el.nodes[0].open = true; fire("toggle", el.nodes[0]);
  assert.deepEqual(open, {});
});

test("a picked select held again once it is opened again", () => {
  const el = new Root(), open = {};
  paint(el, body(open), open);
  const sel = el.nodes[2];
  doc.activeElement = sel; fire("change", sel); fire("mousedown", sel);
  paint(el, body({ a: true }), open);
  assert.equal(el.nodes[0].open, false);
  doc.activeElement = null; fire("focusout", sel);
});
