// One link builder (docs/dashboards.md rule 8 and the Link pattern): a record's link comes from
// `hub_core::links`, served as `Link::href`, never a `"#<tab>/..."` string built in static/*.js.
// This sweep counts the string literals that start one, per file, against the allowlist below.
// A page builds an address with ui.js `hrefTo(kind, id)`, whose LINK_KINDS is hub_core::links
// written out (agent-web's `the_mirrored_declarations_are_what_hub_core_writes`), or draws a
// served `Link`. A `"#" + name` join, the form the first pattern does not see, is counted by its
// own sweep (JOIN below). Same pattern as heads.test.mjs, run from tests/unit/agent_web_queue.bats.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

// The tabs a hash can name, current and retired (app.js TAB_NAMES and RETIRED_TABS), then `/`,
// `?` or the closing quote: `"#queue?q="`, `` `#sessions/sessions/${id}` ``, `"#home"`. A selector
// (`"#home .card"`) and a bare `"#" + tag` do not match.
const TABS = "kblab|home|daily|reports|log|queue|sessions|projects|releases|alerts|infra|schedules|costs|stack|settings|waiting|asks|watch|shepherd|fleet|jobs|ci|machines|today|history|actions|outbox|focus|numbers|board";
const LINK = new RegExp(`["'\`]#(?:${TABS})(?:[/?]|["'\`])`, "g");

// file -> {n: lines building a link, by: why they stay}. P7 of the one-reader chain (board row
// ar-3369) sent every other site through hub_core::links, so only the markdown renderer is left:
// a note's own wikilinks and #p: tags are text the note holds, not a record link. A new entry
// needs the same reason; an entry whose count is off in either direction fails here.
const ALLOW = {
  "md.js": { n: 2, by: "keeps: a note's own wikilinks and #p: tags are text the note holds, not a record link" },
};

// Each `#<tab>` string literal in code, not in a comment, as its line number (twice on a line
// that holds two).
export function sites(text) {
  return text.split("\n").flatMap((l, i) =>
    /^\s*(\/\/|\/\*|\*\s|\*$)/.test(l) || l.startsWith("const LINK_KINDS = ") ? [] : Array.from(l.matchAll(LINK), () => i + 1));
}

const files = () => readdirSync(dir).filter((f) => f.endsWith(".js"));

// A `#` joined to a name at run time: `"#" + tab`. The router writes the open page's own URL from
// its parts, and two joins are text, not links; any other is a link built by hand.
const JOIN = /["'`]#["'`]\s*\+/g;
const JOIN_ALLOW = {
  "app.js": { n: 2, by: "keeps: urlFrag writes the open page's own URL from st, the router's half of hrefTo" },
  "board.js": { n: 1, by: "keeps: a tag chip's words, not a link" },
};

test("static/*.js joins no `#` to a tab name at run time: hrefTo builds the address", () => {
  const bad = [];
  for (const f of files()) {
    const n = readFileSync(new URL(f, dir), "utf8").split("\n")
      .filter((l) => !/^\s*(\/\/|\/\*|\*\s|\*$)/.test(l)).reduce((a, l) => a + [...l.matchAll(JOIN)].length, 0);
    const want = JOIN_ALLOW[f]?.n ?? 0;
    if (n !== want) bad.push(`${f}: ${n} "#" + joins, ${want} allowed`);
  }
  assert.deepEqual(bad, [], "build a tab or record address with hrefTo(kind, id)");
  assert.ok(Object.values(JOIN_ALLOW).every((a) => /^keeps: /.test(a.by)), "every entry says why it stays");
});

test("the sweep sees a built record link, and skips comments, selectors and tag chips", () => {
  const src = [
    "const a = (n) => \"#sessions/runners/\" + n;",
    "// href=\"#queue/<slug>\" in a comment",
    "const b = `<a href=\"#home\">Home</a>`;",
    "keepTyping(\"#home .kb-card\", draw);",
    "const c = (t) => \"#\" + t;",
    "const d = `#costs?by=model`;",
    "const e = `<a href=\"#queue\">Q</a><a href=\"#log/actions\">L</a>`;",
    "const LINK_KINDS = { \"tab\": \"#{}\", \"project\": \"#projects/{}\" };",
  ].join("\n");
  assert.deepEqual(sites(src), [1, 3, 6, 7, 7], "the generated LINK_KINDS mirror is not a built link");
});

test("static/*.js builds no record link by hand: hub_core::links serves it", () => {
  const got = {};
  for (const f of files()) {
    const s = sites(readFileSync(new URL(f, dir), "utf8"));
    if (s.length) got[f] = s;
  }
  const bad = [];
  for (const [f, lines] of Object.entries(got)) {
    const a = ALLOW[f];
    if (!a) bad.push(`${f}: ${lines.length} hand-built link(s) at ${lines.join(",")}, none allowed`);
    else if (lines.length > a.n) bad.push(`${f}: ${lines.length} hand-built links, ${a.n} allowed (lines ${lines.join(",")})`);
    else if (lines.length < a.n) bad.push(`${f}: ${lines.length} left, allowlist says ${a.n}: lower it, the list only shrinks`);
  }
  for (const f of Object.keys(ALLOW)) if (!(f in got)) bad.push(`${f}: no hand-built link left: delete its entry`);
  assert.deepEqual(bad, [], "a record link is a hub_core::links Kind served as Link::href; do not build a `#tab/id` string in JS");
  assert.ok(Object.values(ALLOW).every((a) => /^keeps: /.test(a.by)), "every entry says why it stays");
});

// A task drawn as plain text (plan why-cant-i-cliiick-lucky-kurzweil P4): a board row's id or a
// queue item's slug written into the page as words, `${esc(r.id)}` or a fold's fact `["row",
// i.row_id]`, outside an attribute. A task opens its page, `#projects/rows/<id or slug>`
// (hub_core::links Kind::Row, task_page::read): the served link (tblLink(tblLinks(t, i).id, ..))
// or hrefTo("row", key). The sites left are ids of something that is no task.
const TASK = [
  /(?<!=["'][^"'<>]*)\$\{\s*(?:esc|\w+Dash)\(\s*(?:\w+\??\.)+(?:id|slug|row_id|item|queue_item|waits_for)\s*\)\s*\}/g,
  /\[\s*["'](?:row|slug|item|hold)["']\s*,\s*(?:\w+\??\.)+\w+\s*\]/g,
];
const TASK_ALLOW = {
  "departments.js": { n: 1, by: "keeps: an outbound ledger item's own id beside its linked title, no row or slug" },
  "fleet.js": { n: 1, by: "keeps: a model call's Langfuse trace id, drawn when the trace has no link" },
  "task.js": { n: 1, by: "keeps: the task page's own id in its head" },
  "waiting.js": { n: 1, by: "keeps: a parked ask's id beside its Unpark button" },
};
export const plainTasks = (text) => text.split("\n").flatMap((l, i) =>
  /^\s*(\/\/|\/\*|\*\s|\*$)/.test(l) ? [] : TASK.flatMap((re) => Array.from(l.matchAll(re), () => i + 1)));

test("the task sweep sees a plain row id, slug or row fact, and skips a link and an attribute", () => {
  const src = [
    "const a = (r) => `<td><code>${esc(r.id)}</code></td>`;",
    "const b = (i) => `<b>${esc(i.slug)}</b>`;",
    "const c = (i) => facts([[\"row\", i.row_id], [\"kind\", i.type]]);",
    "const d = (r) => `<td>${bDash(r.id)}</td>`;",
    "const e = (r, L) => `<td><code>${tblLink(L.id, r.id)}</code></td>`;",
    "const f = (r) => `<tr data-epic=\"${esc(r.id)}\" id=\"sec-${esc(r.id)}\">`;",
    "// `${esc(r.id)}` in a comment",
    "const g = (i) => facts([[\"slug\", qTask(i.slug)]]);",
  ].join("\n");
  assert.deepEqual(plainTasks(src), [1, 2, 3, 4]);
});

test("static/*.js draws no task as plain text: it links to the task's page", () => {
  const bad = [];
  for (const f of files()) {
    const lines = plainTasks(readFileSync(new URL(f, dir), "utf8"));
    const want = TASK_ALLOW[f]?.n ?? 0;
    if (lines.length !== want) bad.push(`${f}: ${lines.length} plain task id(s) at ${lines.join(",") || "-"}, ${want} allowed`);
  }
  assert.deepEqual(bad, [], 'link a row id or item slug: tblLink(served link, id) or tblLink(hrefTo("row", key), id)');
  assert.ok(Object.values(TASK_ALLOW).every((a) => /^keeps: /.test(a.by)), "every entry says why it stays");
});

// ui.js `hrefTo` and `withQuery` as the page runs them: the empty-state words (TONE_WORD names
// NO_DATA) through the end of withQuery, LINK_KINDS (hub_core::links written out) among them,
// evaluated alone.
const ui = readFileSync(new URL("ui.js", dir), "utf8");
const run = (code) => vm.runInNewContext(`${ui.slice(ui.indexOf("const NOT_READ"), ui.indexOf("};", ui.indexOf("const withQuery")) + 2)}\n${code}`);

test("hrefTo draws the address hub_core::links does, one segment per id and a path per slash", () => {
  assert.equal(run('hrefTo("runner", "inbox-triage")'), "#sessions/runners/inbox-triage");
  assert.equal(run('hrefTo("project", "bnb/demo")'), "#projects/bnb%2Fdemo", "a slash in a project key stays in its segment");
  assert.equal(run('hrefTo("section", "infra/runs")'), "#infra/runs", "a section is a path");
  assert.equal(run('hrefTo("note", "kb/a b")'), "#daily/kb/a%20b");
  assert.equal(run('hrefTo("skill_cost", "one shot")'), "#costs?by=skill&q=one%20shot");
  assert.throws(() => run('hrefTo("nope", "x")'), /no link kind nope/);
});

test("withQuery adds a view with ? or &, and nothing for an empty one", () => {
  assert.equal(run('withQuery("#infra/runs", "bs=red")'), "#infra/runs?bs=red");
  assert.equal(run('withQuery("#costs?by=tool", "w=7d")'), "#costs?by=tool&w=7d");
  assert.equal(run('withQuery("#sessions/runners", "")'), "#sessions/runners");
  assert.equal(run('withQuery("#sessions/runners", undefined)'), "#sessions/runners");
});
