// The source sweep behind ui.md's "UI text is a hub_core::display role, no free sentence list":
// agent-web's scripts (.local/src/agent-web/static) hold none of the three hand-built shapes the
// shared renderers (web-kit kb-ui.js, which ui.js takes) replace: a record list (<ul>, <li>: `tblRec`), an error block
// (class="err": `errPanel`) and a fold (<details>: `fold`, `cfold`, `pfold`). The migration is
// done, so the allowance is zero (the sweep reads the literal markup, so a node built with
// createElement is for review to catch): a new tab that builds one fails here. One file is exempt by
// kind, md.js, because it turns the human's own markdown into HTML, where a list is the content and
// not a record. Run by `node --test` from
// tests/unit/agent_web_queue.bats. The Rust side is hub-core's display.rs (`no_prose_field_is_a_string`),
// the live side `comms-lint report` on the `ui` channel.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const EXEMPT = new Set(["md.js"]);
const SHAPES = {
  list: [/<(?:ul|li)[\s>]/g, "tblRec"],
  err: [/class=["'][^"']*\berr\b/g, "errPanel"],
  // The old error block: a panel with the down border, one per tab (ui.md rule 16, finding 21).
  down: [/\bpanel down\b/g, "errPanel (readPanel before a first read, stalePanel over a kept one)"],
  // A list of errors mapped by hand, which drifted to a card-less look in triage.js: errPanels.
  errlist: [/\.map\(\(?\w+\)?\s*=>\s*errPanel\(/g, "errPanels"],
  fold: [/<details[\s>]/g, "fold"],
};

/** The sweep's complaints: every hand-built shape in a script that is not exempt. */
export const verdict = (files) => {
  const bad = [];
  for (const [name, src] of Object.entries(files)) {
    if (EXEMPT.has(name)) continue;
    for (const [shape, [re, use]] of Object.entries(SHAPES)) {
      const n = (src.match(re) || []).length;
      if (n) bad.push(`${name}: ${n} hand-built ${shape}: draw it with ${use} (web-kit kb-ui.js)`);
    }
  }
  return bad;
};

// Every .js, .mjs and .html under static/, keyed by its path relative to it.
const scripts = (rel = "") => readdirSync(new URL(rel, dir), { withFileTypes: true }).flatMap((e) => {
  const p = join(rel, e.name);
  if (e.isDirectory()) return scripts(p + "/");
  return /\.(?:js|mjs|html)$/.test(e.name) ? [p] : [];
});
const files = () => Object.fromEntries(
  scripts().sort().map((f) => [f, readFileSync(new URL(f, dir), "utf8")]),
);

test("agent-web's scripts hold no hand-built list, error block or fold", () => {
  assert.deepEqual(verdict(files()), []);
});

test("negative control: a list, an error block, a down panel, a hand-mapped error list and a fold added to a script are refused", () => {
  const real = files();
  const edited = { ...real, "queue.js": real["queue.js"] + '\nconst x = `<ul><li>${a}</li></ul><div class="err">${e}</div><details><summary>s</summary></details><div class="panel down">${e}</div>${errs.map((e) => errPanel(e)).join("")}`;\n' };
  const bad = verdict(edited);
  assert.equal(bad.length, 5, bad.join("\n"));
  assert.ok(bad.every((b) => b.startsWith("queue.js")));
});

test("negative control: the renderers' own file holds the markup and sits outside the sweep", () => {
  const kit = readFileSync(new URL("../../web-kit/kb-ui.js", dir), "utf8");
  assert.match(kit, /<details/);
  assert.ok(verdict({ "kb-ui.js": kit }).length, "swept, it would be refused: it must stay outside static/");
  assert.ok(!Object.keys(files()).includes("kb-ui.js"));
});

// The shared renderers themselves: what the migrated tabs now draw through.
const ui = () => {
  const ctx = vm.createContext({ console, document: {}, st: { tab: "home" }, conn: {}, location: {} });
  for (const f of ["../../web-kit/kb-ui.js", "ui.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
  return (code, input) => { ctx.input = input; return vm.runInContext(code, ctx); };
};

test("errPanel escapes its text and carries its card, tag, id and class", () => {
  const run = ui();
  assert.equal(run('errPanel("a <b>")'), '<div class="err">a &lt;b&gt;</div>');
  assert.equal(run('errPanel("", { id: "q-msg" })'), '<div class="err" id="q-msg"></div>');
  assert.equal(run('errPanel("x", { card: true })'), '<div class="kb-card err">x</div>');
  assert.equal(run('errPanel("x", { tag: "span", cls: "msg" })'), '<span class="msg err">x</span>');
});

test("readPanel is the error card for a failed first read and the wait word otherwise", () => {
  const run = ui();
  assert.equal(run('readPanel("boom <1>", "Loading...")'), '<div class="kb-card err">boom &lt;1&gt;</div>');
  assert.equal(run('readPanel(null, "Loading...")'), '<div class="empty">Loading...</div>');
});

test("stalePanel says a re-read failed over what is kept, and is nothing when the read was good", () => {
  const run = ui();
  assert.equal(run('stalePanel("HTTP <502>")'), '<div class="kb-card err">Last read kept, not read again: HTTP &lt;502&gt;</div>');
  assert.equal(run("stalePanel(null)"), "");
});

test("fold draws its class, key, id, state and summary attributes in one order", () => {
  const run = ui();
  assert.equal(run('fold("csec", "S", "<p>i</p>", { k: "a", id: "sec-a", open: true, sum: \' class="dlh"\', attrs: \' data-x="1"\' })'),
    '<details class="csec" data-k="a" id="sec-a" data-x="1" open><summary class="dlh">S</summary><p>i</p></details>');
  assert.equal(run('fold("", "S", "i")'), "<details><summary>S</summary>i</details>");
  assert.equal(run('cfold("k", "S", "i", { k: true })'), '<details class="cfold" data-k="k" open><summary>S</summary>i</details>');
});

test("tblRec draws each record as a row of cells, a row's own class kept, cells as sent", () => {
  const run = ui();
  assert.equal(run('tblRec([["<b>a</b>", "x"], { cells: ["c"], cls: "warn" }], "o-steps")'),
    '<table class="rec o-steps"><tr><td><b>a</b></td><td>x</td></tr><tr class="warn"><td>c</td></tr></table>');
});

// ui.md rules 6 and 16: a column header or KPI tile label is typed in lower case and CSS uppercases
// it (`.tbl th`, `.kb-tile .tl`), and a health word is hub_core's (`home::Level::word`, mirrored
// into ui.js in lower case as TONE_WORD), since a pill is not one of rule 6's two uppercase things.
// So no script types an uppercase word or uppercases one at run time. NOT_TEXT are the literals that are not UI text: tag names, HTTP
// methods, acronyms, values the server sends that a script compares with, and names in comments.
const NOT_TEXT = new Set(["SELECT", "INPUT", "DETAILS", "GET", "POST", "PUT", "TABS", "SHOWN", "COLUMNS", "PR", "CI",
  "watch.js MERGED", "watch.js WORKING", "projects.js FAIL", "infra.js SESSIONS"]);
export const upperWords = (files) => {
  const bad = [];
  for (const [name, src] of Object.entries(files)) {
    for (const m of src.matchAll(/["'`]([A-Z][A-Z0-9 ]*[A-Z0-9])["'`]/g)) {
      const at = `${name} ${m[1]}`;
      if (!NOT_TEXT.has(m[1]) && !NOT_TEXT.has(at)) bad.push(`${name}: "${m[1]}" typed in upper case`);
    }
    const ups = (src.match(/(?<!\[0\]|charAt\(0\))\.toUpperCase\(\)/g) || []).length;
    if (ups) bad.push(`${name}: ${ups} word(s) uppercased at run time`);
  }
  return bad;
};

test("static/*.js types no uppercase header, tile label or health word: CSS and TONE_WORD do (rules 6, 16)", () => {
  assert.deepEqual(upperWords(files()), []);
});

test("negative control: an uppercase tile label, an uppercased word and a typed RED are refused", () => {
  const bad = upperWords({ "x.js": 'tile("FLEET 24H", 1); tile(k.toUpperCase(), 2); chip("RED"); w[0].toUpperCase(); t.tagName === "SELECT";' });
  assert.equal(bad.length, 3, bad.join("\n"));
});

// ui.md rules 6, 15 and 16: a KPI tile's label is a header word, so it is hub_core's (`vocab::TILES`,
// mirrored into ui.js in lower case as TILE_WORD, or a label the server sends with the figure),
// never a word a script types as tile()'s first argument.
export const typedTiles = (files) => {
  const bad = [];
  for (const [name, src] of Object.entries(files)) {
    for (const m of src.matchAll(/\btile\(\s*(?:(["'])([^"']*)\1|`([^`]*)`)/g)) {
      // A template is typed when a word is left once its ${} parts are gone.
      if (m[3] === undefined || /[a-z]/i.test(m[3].replace(/\$\{[^}]*\}/g, ""))) bad.push(`${name}: tile label "${m[2] ?? m[3]}" typed`);
    }
  }
  return bad;
};

test("static/*.js types no KPI tile label: TILE_WORD or the server's label does (rules 6, 15, 16)", () => {
  assert.deepEqual(typedTiles(files()), []);
});

test("negative control: a typed tile label, a template one and an empty one are refused", () => {
  const bad = typedTiles({ "x.js": 'tile("fleet 24h", 1); tile(`spend ${w}`, 2); tile("", 3); tile(TILE_WORD.spend, 4); tile(esc(k.name), 5); tile(`${TILE_WORD.spend} ${w}`, 6);' });
  assert.equal(bad.length, 3, bad.join("\n"));
});

// The same rules for the sprint tables' column headers: sprints.js draws the heads hub_core's
// tasks::SPRINT_HEADS, sprint_page and project_sprints declare and /api/sprints serves, and
// types none: no literal word inside a <th> or a data-label, and no [word, class] label map.
// The other tabs' *_COLS label maps wait on hub_core::table's Column carrying its label.
export const typedHeads = (src) => {
  const shapes = [/<th\b[^>]*>[a-z]/g, /data-label="[a-z]/g, /\[\s*"[a-z][^"]*",\s*"[a-z]*"\s*(?:,\s*(?:true|false)\s*)?\]/g];
  return shapes.flatMap((re) => [...src.matchAll(re)].map((m) => m[0]));
};

test("sprints.js types no column header: the served heads do (rules 6, 15, 16)", () => {
  assert.deepEqual(typedHeads(files()["sprints.js"]), []);
});

test("negative control: a typed th, data-label and label map are refused, a served head is not", () => {
  const src = '`<th data-role="lead">project</th>`; `<th data-label="area">`; const C = { id: ["id", "", false] }; const P = [["version", "lead"]]; `<th data-label="${esc(h)}">${esc(h)}</th>`';
  assert.equal(typedHeads(src).length, 4, typedHeads(src).join("\n"));
});

// One reader of the action table (dashboards rule 8): actbar.js's abRead reads GET /api/action
// (AB_PATH) through query.js and every page asks it (abLoad, abRow), so no second copy of the rows
// can disagree with the bar's.
const actionReaders = (all) => Object.entries(all).filter(([, src]) => /\b(?:api|query)\(\s*(?:["'`]\/api\/action["'`]|AB_PATH\b)/.test(src)).map(([n]) => n);

test("GET /api/action has one reader, actbar.js abRead", () => {
  assert.deepEqual(actionReaders(files()), ["actbar.js"]);
});

test("negative control: a second reader of the action table is found", () => {
  const real = files();
  assert.deepEqual(actionReaders({ ...real, "ui.js": real["ui.js"] + '\nconst t = () => api("/api/action");\n' }), ["actbar.js", "ui.js"]);
});

// Every read goes through static/query.js (one entry per path, kept answers, stale marks, the
// tab's show): the one raw fetch is ui.js's reach, under api and mutate, api itself is called
// only by query.js and ui.js, and a tab's own timer, pushed-event refetch or coalesced read is
// gone. A new tab that fetches or calls api on its own, or brings poll, pushed or coalesce back,
// fails here.
const ownReads = (all) => Object.entries(all).flatMap(([name, src]) => {
  const code = src.replace(/\/\/.*$/gm, "");
  const bad = [];
  const fetches = (code.match(/(?<![\w.])fetch\(/g) || []).length;
  const allowed = name === "ui.js" && /async function reach\(path, opts\) \{\s*try \{\s*return await fetch\(/.test(code) ? 1 : 0;
  if (fetches > allowed) bad.push(`${name}: ${fetches - allowed} raw fetch: read with query() (query.js), write with mutate() (ui.js)`);
  const apis = name === "query.js" || name === "ui.js" ? 0 : (code.match(/(?<![\w.])api\(/g) || []).length;
  if (apis) bad.push(`${name}: ${apis} api(: read with query() (query.js), write with mutate() (ui.js)`);
  for (const f of ["poll", "pushed", "coalesce"]) {
    const n = (code.match(new RegExp(`(?<![\\w.])${f}\\(`, "g")) || []).length;
    if (n) bad.push(`${name}: ${n} ${f}(: a tab reads through queryTab (query.js), whose ms, every and kinds replace it`);
  }
  return bad;
});

test("every read in static/ goes through query.js: one raw fetch (ui.js reach), api only under it, no poll, pushed or coalesce", () => {
  assert.deepEqual(ownReads(files()), []);
});

test("negative control: a raw fetch, an api read, a poll, a pushed and a coalesce added to a script are refused", () => {
  const real = files();
  const planted = '\nconst a = () => fetch("/api/x"); api("/api/z"); poll("x", a, 1e3); pushed("x", ["y"], a); const b = coalesce(a);\n';
  const bad = ownReads({ ...real, "queue.js": real["queue.js"] + planted });
  assert.equal(bad.length, 5, bad.join("\n"));
  assert.ok(bad.every((b) => b.startsWith("queue.js")));
  assert.equal(ownReads({ "ui.js": real["ui.js"] + '\nconst c = () => fetch("/api/y");\n' }).length, 1, "a second fetch in ui.js is refused too");
});

// The write ratchet: every POST, PUT and DELETE in static/ goes through mutate (ui.js), the one
// write layer, which holds the pending state, the patch and its rollback, the said failure and the
// invalidates. A write is a quoted verb or a `method` key on a line with no mutate( call, outside
// mutate's own body; fetch and reach, the low-level helpers, are ui.js's alone; the writers
// mutate replaced do not come back; and a write's patch and invalidates name query keys, never a
// tab's own re-read or patch (a fn, which mutate no longer takes).
const WRITE = [/["'`](?:POST|PUT|DELETE|PATCH)["'`]/, /[{,]\s*method\s*[:,}]/];
const LOW = /(?<![.\w])(?:fetch|reach)\s*\(/;
const GONE = /(?<![.\w])(?:post|actRun|putBase|bWrite|qAct|releaseHold|alActRun)\s*\(/;
const OWN_READ = /\b(?:patch|invalidates)\s*:\s*(?:\([^)]*\)\s*=>|\[[^\]]*=>)/;
const MUTATE_BODY = /^async function mutate\(o\) \{[\s\S]*?^\}$/m;
export const writers = (all) => {
  const bad = [];
  for (const [name, src] of Object.entries(all)) {
    const body = name === "ui.js" ? src.replace(MUTATE_BODY, (m) => m.replace(/[^\n]/g, "")) : src;
    body.split("\n").forEach((line, i) => {
      const at = `${name}:${i + 1}`;
      if (WRITE.some((re) => re.test(line)) && !/\bmutate\(/.test(line)) bad.push(`${at}: a write outside mutate`);
      if (LOW.test(line) && name !== "ui.js") bad.push(`${at}: fetch or reach outside ui.js`);
      if (GONE.test(line)) bad.push(`${at}: a writer mutate replaced`);
      if (OWN_READ.test(line)) bad.push(`${at}: a fn in patch or invalidates: name the query keys`);
    });
  }
  return bad;
};

test("every POST, PUT and DELETE in static/ goes through mutate", () => {
  assert.deepEqual(writers(files()), []);
});

test("negative control: a raw write, a method key, a fetch, a gone writer and a write in ui.js outside mutate are refused", () => {
  const real = files();
  const planted = {
    ...real,
    "board.js": real["board.js"] + '\nconst w = () => api("/api/board", { method: "POST", body: "{}" });\n',
    "queue.js": real["queue.js"] + '\nconst m = (method) => api("/api/queue", { method });\n',
    "home.js": real["home.js"] + '\nconst f = () => fetch("/api/queue");\n',
    "focus.js": real["focus.js"] + '\nconst g = () => actRun("batch-take", {});\n',
    "ui.js": real["ui.js"] + '\nconst h = () => reach("/api/board", { method: "DELETE" });\n',
  };
  const said = writers(planted).map((s) => s.replace(/:\d+:/, ":"));
  assert.deepEqual(said.sort(), [
    "board.js: a write outside mutate",
    "focus.js: a writer mutate replaced",
    "home.js: fetch or reach outside ui.js",
    "queue.js: a write outside mutate",
    "ui.js: a write outside mutate",
  ]);
  // A mutate call naming its method is the layer itself, and stays clean.
  assert.deepEqual(writers({ "x.js": 'mutate({ route: "/api/focus", method: "PUT", params: {} });\n' }), []);
});

// One confirm for an action: actbar.js's bar. No other script opens the browser's own confirm or
// sends `confirm: true` with a write; focus.js discardEdit asks before it throws away an edit, which
// is no action. A control whose own click is its confirm posts through actSend, and each such call
// is counted here, so a new one is a choice made in this file.
const OWN_CLICK = { "flow.js": 1, "releases.js": 1, "settings-live.js": 1, "settings.js": 2, "triage.js": 1 };
const DISCARD_EDIT = /^function discardEdit\(\) \{.*\}$/m;
const confirms = (all) => {
  const bad = [];
  for (const [name, src] of Object.entries(all)) {
    if (name === "actbar.js") continue;
    const code = (name === "focus.js" ? src.replace(DISCARD_EDIT, "") : src).replace(/(^|\s)\/\/.*$/gm, "$1");
    code.split("\n").forEach((line, i) => {
      if (/\bconfirm\s*\(/.test(line)) bad.push(`${name}:${i + 1}: asks with confirm(: use actBar or actAsk (actbar.js)`);
      if (/\bconfirm["']?\s*:\s*(?:true\b|!0)|\.confirm\s*=(?!=)/.test(line)) bad.push(`${name}:${i + 1}: sends its own confirm: use actBar, actAsk or actSend (actbar.js)`);
    });
    const sends = (code.match(/\bactSend\s*\(/g) || []).length;
    if (sends !== (OWN_CLICK[name] || 0)) bad.push(`${name}: ${sends} actSend calls, ${OWN_CLICK[name] || 0} named in OWN_CLICK`);
  }
  return bad;
};

test("every action confirm in static/ goes through actbar.js", () => {
  const real = files();
  assert.match(real["focus.js"], DISCARD_EDIT, "the one exception is still there");
  assert.deepEqual(confirms(real), []);
});

test("negative control: a native confirm, a sent confirm and an uncounted actSend are refused", () => {
  const real = files();
  const said = confirms({
    ...real,
    "flow.js": real["flow.js"] + '\nconst a = () => window.confirm("Sure?");\n',
    "focus.js": real["focus.js"] + '\nconst b = () => confirm("Sure?");\n',
    "alerts.js": real["alerts.js"] + '\nconst c = () => mutate({ action: "watch-pause", params: { target: "x", confirm: true } });\n',
    "triage.js": real["triage.js"] + '\nconst d = () => actSend({ action: "outbox-drop" });\n',
  }).map((s) => s.replace(/:\d+:/, ":"));
  assert.deepEqual(said.sort(), [
    "alerts.js: sends its own confirm: use actBar, actAsk or actSend (actbar.js)",
    "flow.js: asks with confirm(: use actBar or actAsk (actbar.js)",
    "focus.js: asks with confirm(: use actBar or actAsk (actbar.js)",
    "triage.js: 2 actSend calls, 1 named in OWN_CLICK",
  ]);
});

test("negative control: a fn in a write's patch or invalidates is refused; keyed ones pass", () => {
  const plant = (line) => writers({ "alerts.js": `${line}\n` });
  assert.equal(plant(`mutate({ route: "/x", invalidates: [() => alst.refresh()] });`).length, 1);
  assert.equal(plant(`mutate({ route: "/x", patch: () => alDrop(key) });`).length, 1);
  assert.deepEqual(plant(`mutate({ route: "/x", patch: { "/api/alerts": (d) => d }, invalidates: ["/api/alerts"], say: (m) => m });`), []);
});

// A write's busy state is mutate's pending (ui.js pendingAttrs, mutating, mutateMark): a tab keeps
// no flag of its own beside it, so a redraw mid-write cannot draw a control free that is still
// sending. The sweep refuses a hand-set or declared busy or saving flag, a dialog's old busy
// argument, and an aria-busy anywhere but ui.js.
const BUSY = [
  [/\.(?:busy|saving)\s*=(?!=)/, "a hand-set busy flag"],
  [/[{,]\s*(?:busy|saving)\s*:/, "a busy flag in a state object"],
  [/\bdialogSay\([^)]*,\s*true\b/, "a dialog's busy argument"],
  [/aria-busy/, "aria-busy set by hand"],
];
// One line each, with why it stays. waiting.js's answer card is a card lock, not a control: the
// outbox row "move waiting.js's answer card lock onto mutate's pending" takes it.
const BUSY_ALLOW = [["waiting.js", 'card.setAttribute("aria-busy", what ? "true" : "false");']];
export const busyFlags = (all) => {
  const bad = [];
  for (const [name, src] of Object.entries(all)) {
    if (name === "ui.js" || !/\.m?js$/.test(name)) continue;
    src.split("\n").forEach((line, i) => {
      if (BUSY_ALLOW.some(([f, l]) => f === name && line.includes(l))) return;
      for (const [re, what] of BUSY) if (re.test(line)) bad.push(`${name}:${i + 1}: ${what}: use mutate's pending (pendingAttrs, mutating)`);
    });
  }
  return bad;
};

test("no tab keeps a busy flag beside mutate's pending, and only ui.js sets aria-busy", () => {
  assert.deepEqual(busyFlags(files()), []);
  const real = files();
  assert.deepEqual(BUSY_ALLOW.filter(([f, l]) => !(real[f] || "").includes(l)).map(([f]) => f), [], "an allowed line its file no longer holds: drop it");
});

test("negative control: a hand-set flag, a declared one, a saving flag, a dialog's busy and an aria-busy are refused; a local named busy is not", () => {
  const real = files();
  const planted = {
    ...real,
    "flow.js": real["flow.js"] + "\nrsw.busy = key;\n",
    "board.js": real["board.js"] + '\nconst bx = { feed: null, busy: false };\n',
    "focus.js": real["focus.js"] + "\nfcs.edit.saving = true;\n",
    "queue.js": real["queue.js"] + '\ndialogSay(Q_DLG, "", true, "Adding...");\n',
    "home.js": real["home.js"] + '\nb.setAttribute("aria-busy", "true");\n',
  };
  const said = busyFlags(planted).map((s) => s.replace(/:\d+:/, ":").split(": use")[0]);
  assert.deepEqual(said.sort(), [
    "board.js: a busy flag in a state object",
    "flow.js: a hand-set busy flag",
    "focus.js: a hand-set busy flag",
    "home.js: aria-busy set by hand",
    "queue.js: a dialog's busy argument",
  ]);
  // What is not a flag: a local holding a table that repaints, a color token, a series name, ui.js.
  assert.deepEqual(busyFlags({
    "x.js": 'const busy = all.find((t) => t.repaint());\nconst c = "var(--busy)";\nconst k = "cc:pool_busy";\nif (busy === t) go();\n',
    "ui.js": 'b.setAttribute("aria-busy", "true");\n',
  }), []);
});
