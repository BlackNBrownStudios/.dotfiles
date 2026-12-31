// web-kit's renderers (.local/src/web-kit/kb-ui.js), their CSS (ui.css) and its primitives (components.css), run from
// tests/unit/agent_web_queue.bats: the markup every kblab site draws a record list, an error
// block, a fold and a clamped cell with, and the contract between that markup and ui.css.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import vm from "node:vm";

const kitDir = new URL("../../.local/src/web-kit/", import.meta.url);
const read = (f) => readFileSync(new URL(f, kitDir), "utf8");
const ctx = vm.createContext({});
vm.runInContext(read("kb-ui.js") + ";this.kbUi = kbUi;", ctx, { filename: "kb-ui.js" });
const { esc, errPanel, fold, clamp2, clamp1, rec2, tblRec } = ctx.kbUi;

test("tblRec draws each record as a row, its cells as sent, a row's own class kept", () => {
  const h = tblRec([["<b>a</b>", "b & c"], { cells: ["x"], cls: "late" }], "tags");
  assert.equal(h, '<table class="rec tags"><tr><td><b>a</b></td><td>b & c</td></tr>' +
    '<tr class="late"><td>x</td></tr></table>');
  assert.equal(tblRec([]), '<table class="rec"></table>');
  assert.equal(tblRec([["x"]], "", ["a & b"]), '<table class="rec"><tr><th>a &amp; b</th></tr><tr><td>x</td></tr></table>');
});

test("clamp2, clamp1 and rec2 escape the full text into the title and keep the cell's html", () => {
  assert.equal(clamp2("<i>t</i>", 'a "b"'), '<div class="c2" title="a &quot;b&quot;"><i>t</i></div>');
  assert.equal(clamp1("t", "x"), '<div class="c12" title="x">t</div>');
  assert.equal(rec2("name", "name", "", ""), '<div class="c1" title="name">name</div><div class="c1 muted" title="">&nbsp;</div>');
  assert.equal(rec2("n", "n", "where", "where <1>"), '<div class="c1" title="n">n</div><div class="c1 muted" title="where &lt;1&gt;">where</div>');
});

test("errPanel and fold escape their text and carry their options", () => {
  assert.equal(errPanel("a <b>"), '<div class="err">a &lt;b&gt;</div>');
  assert.equal(errPanel("x", { card: true, tag: "span", id: "m", cls: "msg" }), '<span class="msg kb-card err" id="m">x</span>');
  assert.equal(fold("cfold", "Why", "<p>x</p>", { k: "a b", open: true }), '<details class="cfold" data-k="a b" open><summary>Why</summary><p>x</p></details>');
  assert.equal(esc("<&'\">"), "&lt;&amp;&#39;&quot;&gt;");
});

test("every class the renderers draw has a rule in ui.css", () => {
  const css = read("ui.css");
  const k = ctx.kbUi;
  const drawn = [tblRec([["a"]]), clamp2("a", "a"), clamp1("a", "a"), rec2("a", "a", "b", "b"), errPanel("e"), fold("cfold", "s", "i"), k.secHead("x", "T", 1, "warn"),
    k.pageHead("x", "T", 1, k.dialogButton("d", "New")), k.dialog("d", "T", `<div class="kb-dlg-row"></div>`)].join("");
  const classes = new Set([...drawn.matchAll(/class="([^"]+)"/g)].flatMap((m) => m[1].split(" ")));
  for (const c of classes) assert.match(css, new RegExp(`\\.${c}\\b`), `no ui.css rule for .${c}`);
});

test("ui.css holds only the kit's tokens: no hard-coded colour or font", () => {
  const bad = read("ui.css").match(/#[0-9a-f]{3,8}\b|rgba?\(|font-family/gi);
  assert.equal(bad, null, "use tokens.css values (ui.md rule 1)");
});

test("a page head is its section head with its one action on the right", () => {
  const k = ctx.kbUi;
  assert.equal(k.pageHead("board", "Board", null, k.dialogButton("b-new", "New row")),
    '<div class="kb-phead"><h2 class="sec" id="sec-board">Board</h2><div class="kb-pact"><button type="button" class="btn primary" data-dlgopen="b-new">New row</button></div></div>');
  assert.equal(k.pageHead("x", "Rows", 3), '<div class="kb-phead"><h2 class="sec" id="sec-x">Rows <span class="n">3</span></h2></div>', "no action draws no action box");
});

test("a dialog is a native modal form: escaped title, close, cancel, a submit and a message line", () => {
  const d = ctx.kbUi.dialog("b-new", "New <row>", "<input id=f>", { submit: "Add row" });
  assert.match(d, /^<dialog class="kb-dlg" id="b-new" aria-labelledby="b-new-t">/);
  assert.match(d, /<form id="b-new-form" class="kb-dlg-form" novalidate>/, "a form, so Enter and the phone's Go submit");
  assert.match(d, /<h2 id="b-new-t">New &lt;row&gt;<\/h2>/);
  assert.match(d, /<div class="kb-dlg-b" id="b-new-body"><input id=f><\/div>/, "fields are drawn as given");
  assert.match(d, /class="err" id="b-new-msg"/);
  assert.match(d, /<button type="submit" class="btn primary" id="b-new-go" data-pending="b-new">Add row<\/button>/, "the submit is the dialog's write's pending control (mutate, pending: id)");
  assert.equal((d.match(/data-dlgclose/g) || []).length, 2, "the close glyph and Cancel");
});

test("the dialog is a bottom sheet at the phone width ui.js names, with 16px fields", () => {
  const css = read("ui.css");
  const phone = readFileSync(new URL("../../.local/src/agent-web/static/ui.js", import.meta.url), "utf8").match(/PHONE_WIDTH = "\(max-width: (\d+)px\)"/)[1];
  const block = css.slice(css.indexOf(`@media (max-width: ${phone}px)`));
  assert.ok(block.length < css.length, `ui.css has no @media (max-width: ${phone}px) block for the dialog`);
  assert.match(block, /dialog\.kb-dlg \{[^}]*width: 100vw;[^}]*margin: auto 0 0;/, "full width, at the bottom");
  assert.match(block, /input(?::not\(\[type=checkbox\]\))?, \.kb-dlg-b select, \.kb-dlg-b textarea \{[^}]*font-size: var\(--fs-lg\)/, "16px, or iOS zooms on focus");
  assert.match(read("tokens.css"), /--fs-lg: 16px;/, "--fs-lg is the 16px the phone fields need");
});

// components.css: the primitives every site draws (CONTRACT.md, Components), and agent-web on them.
const awDir = new URL("../../.local/src/agent-web/", import.meta.url);

// A sheet's rules as [selector, body, in a phone block]; one level of @media, as the kit and app.css write them.
function rules(css, phone) {
  const out = [];
  const src = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const m of src.matchAll(/@media ([^{]+)\{((?:[^{}]*\{[^{}]*\})*)\s*\}|([^{}@]+)\{([^{}]*)\}/g)) {
    if (m[3] !== undefined) { out.push([m[3].trim(), m[4], false]); continue; }
    for (const r of m[2].matchAll(/([^{}]+)\{([^{}]*)\}/g)) out.push([r[1].trim(), r[2], m[1].trim() === `(max-width: ${phone}px)`]);
  }
  return out;
}
const FIELD = /(?:^|[\s>+~])(?:input|select|textarea)(?=$|[[.:])|\.(?:tsort|tdate)\b|\[data-tsearch\]/;
const BUTTON = /(?:^|[\s>+~(])(?:button|\.btn)(?=$|[[.:#)])/;
// The px heights a rule body sets (min-height only, or height too), so one under the 44px tap target shows.
const heights = (body, min) => [...body.matchAll(min ? /(?:^|;)\s*min-height\s*:\s*([\d.]+)px/g : /(?:^|;)\s*(?:min-)?height\s*:\s*([\d.]+)px/g)].map((m) => Number(m[1]));
// A site rule that would undercut the kit's phone sizes: a field's own font, a page-head control's or phone field's own
// height, a phone tap floor (min-height) under 44px, or a button rule under 44px or unset (all:), which can outrank
// .kb-main's. A phone `height` on a non-button (a 6px meter) is a shape, not a tap, so it passes.
function undercuts(css, phone) {
  return rules(css, phone).flatMap(([sel, body, onPhone]) => sel.split(",").map((s) => s.trim()).filter((s) => {
    const last = s.split(/\s+(?![^(]*\))/).pop();
    const field = FIELD.test(" " + last), button = BUTTON.test(" " + last) && !last.includes("::");
    return (field && /(^|;)\s*font(-size)?\s*:/.test(body)) ||
      ((/\.kb-pact\b/.test(s) || (field && onPhone)) && /(^|;)\s*min-height\s*:/.test(body)) ||
      ((button || onPhone) && heights(body, !button).some((h) => h < 44)) ||
      (button && /(^|;)\s*all\s*:/.test(body));
  }));
}

test("at phone width every field is 16px text in a 44px box and every button in the page 44px tall, from ui.css", () => {
  const phone = readFileSync(new URL("static/ui.js", awDir), "utf8").match(/PHONE_WIDTH = "\(max-width: (\d+)px\)"/)[1];
  const kit = rules(read("ui.css"), phone);
  const at = (re) => kit.filter(([sel, , p]) => p && re.test(sel)).map(([, body]) => body).join(";");
  const fields = at(/^:is\(input:not\([^)]*\), select, textarea\)$/);
  assert.match(fields, /min-height: 44px/, "ui.css's phone block sizes every field to a 44px tap target (ui.md rule 14)");
  assert.match(fields, /font-size: var\(--fs-lg\)/, "ui.css's phone block sets every field's text to 16px, or iOS zooms on focus");
  assert.match(at(/^\.kb-pact /), /min-height: 44px/, "ui.css's phone block makes the page head's controls 44px tall");
  assert.match(at(/^\.kb-main :is\(button, \.btn\)$/), /min-height: 44px/, "ui.css's phone block makes every button in the page body 44px tall: row buttons, chips, tiles (ar-9959)");
  assert.match(kit.filter(([, , p]) => !p).find(([sel]) => /^input:not/.test(sel))?.[1] ?? "", /font: inherit/, "a field takes the page's face, so a site sets none");
  // NEGATIVE CONTROL: the rules the probe caught at 14px and 27px (ar-9925) and the 40px phone rows (ar-9959) are refused.
  assert.deepEqual(undercuts(".tqbar select, .tqbar input[data-tsearch] { font: inherit; }\n.tadd input { font: var(--fs-md) var(--sans); }\n" +
    "#daily .kb-pact .btn { min-height: 32px; }\n.legend button.lg { all: unset; }\n.tbl .btn.sm { height: 26px; }\n" +
    "@media (max-width: 760px) {\n  .seg button, .tsort { min-height: 40px; }\n  .stiles .kb-tile { min-height: 40px; }\n}\n", phone),
  [".tqbar select", ".tqbar input[data-tsearch]", ".tadd input", "#daily .kb-pact .btn", ".legend button.lg", ".tbl .btn.sm", ".seg button", ".tsort", ".stiles .kb-tile"]);
  assert.deepEqual(undercuts(readFileSync(new URL("static/app.css", awDir), "utf8"), phone), [],
    "app.css sets a field's font, a control's height or a tap under 44px; the kit's phone block owns them");
});
const PRIMITIVES = ["kb-card", "kb-tiles", "kb-tile", "kb-badge", "kb-scroll"];

test("components.css defines each primitive and its tones from tokens.css alone, with a phone block", () => {
  const css = read("components.css");
  for (const c of PRIMITIVES) assert.match(css, new RegExp(`(^|\\n)\\.${c} \\{`), `no components.css rule for .${c}`);
  for (const t of ["ok", "warn", "bad"]) assert.match(css, new RegExp(`\\.kb-tile\\[data-tone=${t}\\]`), `no kb-tile tone ${t}`);
  assert.equal(css.match(/#[0-9a-f]{3,8}\b|rgba?\(|font-family:(?!\s*var\()/gi), null, "use tokens.css values (ui.md rule 1)");
  const phone = readFileSync(new URL("static/ui.js", awDir), "utf8").match(/PHONE_WIDTH = "\(max-width: (\d+)px\)"/)[1];
  assert.match(css, new RegExp(`@media \\(max-width: ${phone}px\\) \\{[^}]*\\.kb-card \\{`), "the card's phone layout sits at the width ui.js names (ui.md rule 14)");
});

test("agent-web loads components.css and draws the kit's names, never its own copies", () => {
  assert.match(readFileSync(new URL("src/index.html", awDir), "utf8"), /ui\.css[^\n]*\n<link rel="stylesheet" href="\/static\/components\.css[^\n]*\n<link rel="stylesheet" href="\/static\/app\.css/,
    "components.css loads after ui.css and before app.css, so a site's own rule wins");
  const app = readFileSync(new URL("static/app.css", awDir), "utf8");
  // NEGATIVE CONTROL: the old names were agent-web's own copies; a selector for one is a second definition.
  assert.equal(app.match(/(?<![\w-])\.(card|tiles|tile|badge|scroll)(?![\w-])/g), null, "app.css styles the old names");
  for (const c of PRIMITIVES) assert.doesNotMatch(app, new RegExp(`(^|\\n)\\.${c} \\{`), `app.css redefines .${c}; it belongs to components.css`);
  const dir = new URL("static/", awDir);
  for (const f of readdirSync(dir).filter((n) => n.endsWith(".js"))) {
    const src = readFileSync(new URL(f, dir), "utf8").replace(/^\s*\/\/.*$/gm, "");
    const old = [...src.matchAll(/class=\\?"([^"\\]*)/g)].flatMap((m) => m[1].split(/\s+/)).filter((c) => /^(card|tiles|tile|badge|scroll)$/.test(c));
    // A class list passed as an argument or a default (fold("card rd"), cls = "card muted").
    const passed = [...src.matchAll(/["'`]((?:card|tiles|tile|badge)(?: [a-z][\w-]*)*)["'`]/g)].map((m) => m[1]);
    assert.deepEqual([...old, ...passed], [], `${f} draws ${[...old, ...passed].join(", ")}; use the kit's kb- names`);
  }
});
