// The look rules of ~/.local/src/docs/ui.md, checked over every stylesheet agent-web loads (web-kit's
// tokens.css, ui.css, shell.css and components.css, then agent-web's app.css, and the sign-in and widget setup
// pages' card.css and their own <style>), run from tests/unit/agent_web_queue.bats.
// Each test names its rule; a failure names the stylesheet and the rule that broke it. Two read the JS too:
// a state word is a pill, never hand-hued text, and tile() draws a KPI's unit beside its number. Not covered: a named colour (`red`) and inline styles
// in the JS (spacing included).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";

const root = new URL("../../.local/src/", import.meta.url);
const SHEETS = ["web-kit/tokens.css", "web-kit/ui.css", "web-kit/shell.css", "web-kit/components.css", "agent-web/static/app.css",
  "agent-web/src/card.css", "agent-web/src/login.html", "agent-web/src/setup.html"];
// Each rule as [sheet, selector, body], comments stripped; an @media block's rules come out as rules.
// A page's rules are its <style>, less the {{...}} marks the server fills.
const rules = (sheet) => {
  let css = readFileSync(new URL(sheet, root), "utf8");
  if (sheet.endsWith(".html")) css = [...css.matchAll(/<style>([\s\S]*?)<\/style>/g)].map((m) => m[1]).join("\n").replace(/\{\{\w+\}\}/g, "");
  css = css.replace(/\/\*[\s\S]*?\*\//g, "");
  return [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map((m) => [sheet, m[1].replace(/^[\s\S]*;/, "").trim(), m[2]]);
};
const ALL = SHEETS.flatMap(rules);
const where = (hits) => hits.map(([s, sel, d]) => `${s}: ${sel} { ${d.trim()} }`).join("\n");
const breaking = (re, ok = () => false) => ALL.filter(([s, sel, body]) => !ok(s, sel) && re.test(body));

test("no shadow: a border marks elevation (rule 2)", () => {
  const hits = breaking(/box-shadow:\s*(?!none\b)/);
  assert.equal(hits.length, 0, `drop the shadow, keep the hairline border:\n${where(hits)}`);
});

test("no left stripe: state is a tint or a pill, never a coloured edge (rule 11)", () => {
  // A markdown blockquote's rule is the quote's own mark, not a state stripe.
  // Any left or inline-start edge wider than a 1px hairline, in any unit, or one coloured on its own.
  const hits = breaking(/border-(left|inline-start)(-width)?:\s*(?!0\b|1px\b)[\d.]+[a-z]*|border-(left|inline-start)-(color|width):/, (s, sel) => sel === ".md blockquote");
  assert.equal(hits.length, 0, `use a soft tint (--ok-bg, --warn-bg, --bad-bg, --accent-bg) instead:\n${where(hits)}`);
});

test("small uppercase only on table column headers and KPI tile labels (rule 6)", () => {
  const hits = breaking(/text-transform:\s*uppercase/, (s, sel) => sel === ".tbl th" || sel === ".kt" || sel === ".kb-tile .tl");
  assert.equal(hits.length, 0, `sentence case:\n${where(hits)}`);
});

test("every font size is a step of the type scale (rule 5)", () => {
  const hits = breaking(/font-size:\s*[\d.]+px|font:[^;]*?\b[\d.]+px/, (s) => s === "web-kit/tokens.css");
  assert.equal(hits.length, 0, `use --fs-xs to --fs-2xl from tokens.css:\n${where(hits)}`);
});

test("every colour comes from tokens.css (rule 1)", () => {
  const hits = breaking(/#[0-9a-f]{3,8}\b|\b(rgba?|hsla?|hwb|lab|lch|oklab|oklch)\(/i, (s) => s === "web-kit/tokens.css");
  assert.equal(hits.length, 0, `alias a kit token instead:\n${where(hits)}`);
});

test("a radius is a control's, a card's or a pill's; only a chart mark keeps its own small one (rule 2)", () => {
  const ok = (v) => /^(var\(--radius(-card|-pill)?\)|50%|0|[1-4]px)$/.test(v);
  const hits = ALL.filter(([s, , body]) => s !== "web-kit/tokens.css" &&
    [...body.matchAll(/border-radius:\s*([^;]+)/g)].some((m) => !m[1].trim().split(/\s+/).every(ok)));
  assert.equal(hits.length, 0, `use var(--radius), var(--radius-card) or var(--radius-pill):\n${where(hits)}`);
});

test("every padding, margin and gap is a step of the 4px spacing scale (rule 10)", () => {
  // scroll-margin, scroll-padding and grid-gap count too. A length in px or rem other than 0 is a literal; em and ch
  // stay, since they follow the text (a list's indent). A centring offset is a translate, not a margin.
  const literal = /(?<![\w.-])-?(?!0+(\.0+)?(px|rem)\b)\d*\.?\d+(px|rem)\b/;
  const hits = ALL.filter(([, , body]) => [...body.matchAll(/(?<![\w-])(?:scroll-)?(?:padding|margin|(?:grid-)?(?:row-|column-)?gap)(?:-[a-z-]+)?\s*:\s*([^;]+)/g)]
    .some((m) => literal.test(m[1])));
  assert.equal(hits.length, 0, `use var(--sp-half) to var(--sp-8) from tokens.css, or n * var(--sp-1) past it:\n${where(hits)}`);
});

test("a selected chip is the accent tint, not a solid fill (rule 3)", () => {
  const on = ALL.find(([, sel]) => sel === ".seg button.on");
  assert.ok(on, "no .seg button.on rule");
  assert.match(on[2], /background:\s*var\(--accent-bg\)/);
});

test("every status hue and the accent have a dark value (rule 2)", () => {
  const dark = readFileSync(new URL("web-kit/tokens.css", root), "utf8").split("prefers-color-scheme: dark")[1] || "";
  for (const t of ["--idle", "--busy", "--wait", "--accent"]) assert.match(dark, new RegExp(`${t}:`), `${t} has no dark value`);
});

test("the Tasks table's reason breaks between words, never inside one that fits", () => {
  const last = ALL.filter(([, sel]) => sel.split(",").some((x) => x.trim() === ".tbl td.bwhen")).map(([, , body]) => body.match(/overflow-wrap:\s*([\w-]+)/)?.[1]).filter(Boolean).at(-1);
  assert.equal(last, "break-word", "`anywhere` lets the column shrink under its longest word: \"you answer / ed leave\"");
});

test("a KPI tile's unit sits inline beside its number, never on a line under it (rule 8)", () => {
  const kit = (sel) => ALL.find(([s, x]) => s === "web-kit/components.css" && x === sel)?.[2] || "";
  assert.match(kit(".kb-tile"), /flex-wrap:\s*wrap/, "the tile is one wrapping row, so the unit follows the number");
  assert.match(kit(".kb-tile"), /align-content:\s*flex-start/, "in a row of uneven tiles every number sits right under its label");
  assert.match(kit(".kb-tile .tl"), /flex:\s*0 0 100%/, "the label takes the first line, over the number");
  assert.match(kit(".kb-tile .ts1"), /color:\s*var\(--muted\)/, "the unit is muted text");
  // What would drop the unit under the number again: a column tile, or a unit drawn as a block or a full-width item.
  const hits = ALL.filter(([, sel, body]) => (/kb-tile|stiles/.test(sel) && /flex-direction:\s*column/.test(body)) ||
    (/\.ts1\b/.test(sel) && /display:\s*(block|flex|grid)|flex(-basis)?:[^;]*\b100%|(?<![\w-])width:\s*100%/.test(body)));
  assert.equal(hits.length, 0, `keep the unit in the value's row:\n${where(hits)}`);
  assert.match(kit("a.kb-tile[data-tone] .ts1"), /-webkit-line-clamp:\s*2\b/, "a linked state tile's reason stops at two lines");
  // tile() draws the unit as the value's next sibling, so the two share the row.
  assert.match(readFileSync(new URL("agent-web/static/ui.js", root), "utf8"), /<span class="tv">\$\{v\}<\/span>\$\{sub \? `<span class="ts1">/);
});

// A row's state word, by the field hub-core names it in (`d.ci`, not `d.ci.says`): a cell that shows one is a state cell.
const FIELDS = "state|state_text|state_word|status|status_text|stage_text|verdict|sev|streak_word|result|conclusion|word|ci";
const STATE_FIELD = new RegExp(`\\b\\w+\\??\\.(${FIELDS})\\b(?!\\.)`);
// The same field as the printed value (`esc(r.state)`, `${r.state}`), not a word the class test reads.
const PRINTED = new RegExp(`(?:esc\\(|\\$\\{)\\w+\\??\\.(${FIELDS})\\b(?!\\.)`);
// A hand hue: levelClass or any other *Class( mapper, a *CLASS[ table, an interpolated class, a coloured
// literal class, or a td() whose class is an expression or a colour. A grey `muted` label is not a hue.
const HAND = /\b\w+Class\(|\b[A-Z_]+CLASS\[|class="\$\{|class="[^"$]*\b(?:bad|warn|ok|down)\b|\btd\((?!["`])|\btd\("[^"]*\b(?:bad|warn|ok|down)\b|<td\$\{/g;
// What one hue colours: from the open `${` before it (`stackCell(r.state, levelClass(...))`) to the
// element's close after it (`<td class="${levelClass(r.level)}">${esc(r.state)}</td>`, `td(levelClass(..), esc(..))`).
const hued = (line, i) => {
  const before = line.slice(0, i), open = before.lastIndexOf("${");
  const lead = open < 0 || before.slice(open).includes("}") ? "" : before.slice(open);
  return lead + line.slice(i).split("</")[0].slice(0, 160);
};
const static_ = new URL("agent-web/static/", root);
const JS = readdirSync(static_).filter((f) => f.endsWith(".js"));

test("a state word is a pill with a dot, never hand-hued text (rule 4)", () => {
  assert.ok(JS.length > 20, `read ${JS.length} files from ${static_.pathname}`);
  const hits = JS.flatMap((f) => readFileSync(new URL(f, static_), "utf8").split("\n").flatMap((line, n) =>
    [...line.matchAll(HAND)].map((m) => [m[0], hued(line, m.index)])
      .filter(([op, h]) => !h.includes("statePill(") && (op === "levelClass(" ? STATE_FIELD : PRINTED).test(h))
      .slice(0, 1).map(([, h]) => `${f}:${n + 1}: ${h.trim()}`)));
  assert.equal(hits.length, 0, `draw it with statePill(word, level) from ui.js:\n${hits.join("\n")}`);
});

// What writes class names: agent-web's scripts and pages and the kit's own scripts. Comments do not count.
const WRITERS = [...JS.map((f) => `agent-web/static/${f}`), "agent-web/src/index.html", "web-kit/kb-ui.js", "web-kit/kb-shell.js"]
  .map((f) => readFileSync(new URL(f, root), "utf8").replace(/(^|\s)\/\/.*$/gm, "")).join("\n");
// Classes built from a word the hub sends: a Needs you card's kind (`k-${k}`) and a session's status (`dot ${status}`).
const SENT = /^(k-\w+|shell)$/;
const unwritten = (css, text) => [...new Set(css.flatMap(([, sel]) => [...sel.matchAll(/\.([A-Za-z_][\w-]*)/g)].map((m) => m[1])))]
  .filter((c) => !SENT.test(c) && !new RegExp(`(?<![\\w-])${c}(?![\\w-])`).test(text));

test("every class app.css styles is one a script or page writes", () => {
  const css = ALL.filter(([s]) => s === "agent-web/static/app.css");
  assert.ok(css.length > 300, `read ${css.length} rules`);
  assert.deepEqual(unwritten(css, WRITERS), [], "delete the rule with the markup it styled");
  // NEGATIVE CONTROL: a class only a longer name or nothing carries is found, one a script writes is not.
  assert.deepEqual(unwritten([["", ".gone .kept", ""]], 'class="kept gone-by"'), ["gone"]);
});

test("the shared opening figures use nine columns on a desk and three on a phone", () => {
  const css = readFileSync(new URL("web-kit/components.css", root), "utf8");
  assert.match(css, /\.kb-opening\s*\{[^}]*grid-template-columns:\s*repeat\(9, minmax\(0, 1fr\)\)/);
  assert.match(css, /@media \(max-width: 899px\)\s*\{\s*\.kb-opening\s*\{[^}]*repeat\(3, minmax\(0, 1fr\)\)/);
  const js = readFileSync(new URL("agent-web/static/opening.js", root), "utf8");
  assert.match(js, /d \? openingStrip\(d.strip\)/, "the figures precede the lead and cards");
  assert.match(js, /tile\(esc\(shownFull\(t.label\)\)/, "each figure uses the shared linked tile");
});

// Small text (`.cline`, 12px muted) is for a plain sentence. A figure is a tile, a state is a pill or a tile's tone, an error is
// errPanel: so a `.cline` template holds no tone class and no state-pill helper. The entries below are the lines still to convert
// (row ar-12521 follow-up, owner agent, expires 2027-02-01): each is one line the test names, and the list only shrinks.
const CLINE_DEBT = ["ci.js: statePill(t.result", "infra.js: overallPill(cc)", "opening.js: cline vital", "setrow.js: statePill(r.state",
  "ci.js: levelClass(f.gate", "flow.js: toneClass(h.tone)", "page.js: viewCls(h.tone)", "opening.js: cline warn", "task.js: capwarn"];
const CLINE_STATE = /class="cline(?:\s+(?:\$\{|warn|bad|down|ok|vital|capwarn))|\b(?:statePill|overallPill)\(|levelClass\(|toneClass\(|viewCls\(/;
test("small text holds a plain sentence, never a figure or a state (ui.md rule 8)", () => {
  const hits = JS.flatMap((f) => readFileSync(new URL(f, static_), "utf8").split("\n").flatMap((line, n) => {
    const at = line.indexOf('class="cline');
    if (at < 0) return [];
    const one = line.slice(at).split("</div>")[0];
    return CLINE_STATE.test(one) || /class="cline vital/.test(one) ? [`${f}:${n + 1}: ${one.trim().slice(0, 140)}`] : [];
  }));
  const left = hits.filter((h) => !CLINE_DEBT.some((d) => { const [f, key] = d.split(": "); return h.startsWith(f + ":") && h.includes(key); }));
  assert.equal(left.length, 0, `a figure or state in a .cline; draw it as a tile, a pill or errPanel:\n${left.join("\n")}`);
  assert.ok(hits.length >= CLINE_DEBT.length, "a listed .cline debt is gone: delete its CLINE_DEBT entry");
});
