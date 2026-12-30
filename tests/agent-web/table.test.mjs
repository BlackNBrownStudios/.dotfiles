// Unit tests for tblTab (.local/src/agent-web/static/table.js), the skeleton every tab on the
// shared table draws with, run by `node --test` from tests/unit/agent_web_queue.bats. The page's
// real scripts load into one vm context with a stub DOM; the tabs' own tests check what each draws,
// this checks what they all share: the placeholder, the repaint around a control in use, the view
// keys a click reads with, the pager, the scroll a whole draw keeps, and which of two tables in one block an event belongs to.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : (() => el())),
  set: (t, k, v) => { t[k] = v; return true; },
});
const on = {};
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const parts = {};
const box = (id) => (parts[id] ||= part());
box("tt").addEventListener = (ev, f) => { (on[ev] ||= []).push(f); };
const fire = (ev, e) => (on[ev] || []).forEach((f) => f(e));
const doc = { getElementById: (id) => (id.startsWith("t") ? box(id) : el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
const asked = [];
let body = {};
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: { pathname: "/", hash: "" },
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" }; },
});
// The document listeners table.js adds (the facet menus' open, tick, outside click and Escape),
// kept apart from the other scripts' so a test fires only these.
const docOn = {};
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js"]) {
  doc.addEventListener = f === "table.js" ? (ev, fn) => { (docOn[ev] ||= []).push(fn); } : () => {};
  vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
}
const fireDoc = (ev, e) => (docOn[ev] || []).forEach((f) => f(e));
const run = (src) => vm.runInContext(src, ctx);
const tick = () => new Promise((r) => setImmediate(r));

const summary = { q: "", state: "", sort: "", dir: "", total: 3, shown: 3, states: [{ name: "all", n: 3 }], columns: [], facets: [] };
// Two tables drawn into one element, as Home's are: the second's keys carry the prefix "n" and its
// block a data-tbl="n". The scroller is reset by every whole draw, as replacing innerHTML resets
// the scrolling parent in a browser.
run(`
  st.tab = "tt";
  var one = tblTab({ tab: "tt", id: "tt", api: "/api/one", hint: "", scroller: "tscroll", body: (t) => "rows " + t.data.rows.join(","),
    draw: (html) => { $("tt").innerHTML = html; $("tscroll").scrollTop = 0; } });
  var two = tblTab({ tab: "tt", id: "tn", el: "tt", pre: "n", refresh: () => {}, table: () => one.data?.table, body: () => "second", render: () => {} });
`);
const target = (data, tbl = "") => ({ dataset: data, closest: (sel) => (sel === "[data-tbl]" ? (tbl ? { dataset: { tbl } } : null) : sel === "[data-tsort]" && "tsort" in data ? { dataset: data } : null) });

test("no answer yet waits, a failed first read says why as an error", async () => {
  run(`one.data = null; one.err = null; one.render()`);
  assert.equal(box("tt").innerHTML, `<div class="empty">Loading...</div>`);
  run(`one.err = "502 bad gateway"; one.render()`);
  assert.equal(box("tt").innerHTML, `<div class="kb-card err">502 bad gateway</div>`);
});

test("a failed re-read keeps the last table and says above it that it was not read, and why", async () => {
  run(`one.err = null; one.data = { table: input, rows: ["a", "b", "c"] }`.replace("input", JSON.stringify(summary)));
  const real = ctx.fetch;
  ctx.fetch = async () => ({ ok: false, status: 502, statusText: "Bad Gateway", headers: { get: () => "text/plain" }, text: async () => "upstream gone" });
  try { await run("one.refresh()"); } finally { ctx.fetch = real; }
  const h = box("tt").innerHTML;
  assert.match(h, /rows a,b,c/, "the last table stays");
  assert.match(h, /<div id="tt-stale"><div class="kb-card err">Last read kept, not read again: Could not read one \(HTTP 502\): upstream gone\./);
  assert.ok(h.indexOf("tt-stale") < h.indexOf("rows a,b,c"), "the error sits above the stale table");
  body = { table: summary, rows: ["a", "b", "c"] };
  try { await run("one.refresh()"); } finally { body = {}; }
  assert.match(box("tt").innerHTML, /<div id="tt-stale"><\/div>/, "a good read takes it off");
});

test("a whole draw keeps the scroller where the reader left it", () => {
  run(`one.err = null; one.data = { table: input, rows: ["a", "b", "c"] }`.replace("input", JSON.stringify(summary)));
  box("tscroll").scrollTop = 40;
  run(`one.render()`);
  assert.match(box("tt").innerHTML, /rows a,b,c/);
  assert.equal(box("tscroll").scrollTop, 40);
});

test("a header click re-reads the table with the view's keys", async () => {
  body = { table: summary, rows: ["a", "b", "c"] };
  fire("click", { type: "click", target: target({ tsort: "name", tdir: "asc" }) });
  await tick();
  assert.equal(asked.at(-1), "/api/one?sort=name&dir=asc");
});

test("an event in the second table's block moves only that table's keys", () => {
  run(`st.views.tt = ""`);
  asked.length = 0;
  fire("click", { type: "click", target: target({ tsort: "when", tdir: "" }, "n") });
  assert.equal(run("st.views.tt"), "nsort=when");
  assert.equal(asked.length, 0, "the first table did not re-read");
});

test("the pager shows the ends, the pages around this one and which rows are on screen; one page draws none", () => {
  assert.equal(run("tblPager(null) + tblPager({ shown: 3 }) + tblPager({ shown: 3, pager: { page: 1, pages: 1, per: 30 } })"), "");
  const html = run("tblPager({ shown: 260, pager: { page: 5, pages: 9, per: 30 } })");
  const pages = [...html.matchAll(/data-tpg="(\d*)"[^>]*>(\d+)</g)].map((m) => m[2]);
  assert.deepEqual(pages, ["1", "4", "5", "6", "9"]);
  assert.equal((html.match(/\.\.\./g) || []).length, 2, "a gap each side");
  assert.match(html, /data-tpg=""[^>]*>1</, "page 1 is the bare view");
  assert.match(html, /aria-current="page"[^>]*>5</);
  assert.match(html, /rows 121-150 of 260/);
  const first = run("tblPager({ shown: 61, pager: { page: 1, pages: 3, per: 30 } })");
  assert.match(first, /data-tpg=""[^>]*disabled>prev/, "no page before the first");
  assert.match(run("tblPager({ shown: 61, pager: { page: 3, pages: 3, per: 30 } })"), /disabled>next.*rows 61-61 of 61/);
});

test("a page pick reads that page into the URL, a disabled one does nothing, and any other view change opens page 1", async () => {
  const page = (tpg, disabled = false) => ({ type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-tpg]" ? { dataset: { tpg }, disabled } : null) } });
  run(`st.views.tt = ""`);
  body = { table: { ...summary, pager: { page: 3, pages: 4, per: 1 } }, rows: ["c"] };
  fire("click", page("3"));
  await tick();
  assert.equal(run("st.views.tt"), "pg=3");
  assert.equal(asked.at(-1), "/api/one?pg=3");
  assert.match(box("tt").innerHTML, /class="tpager"/, "the body draws the pager");
  asked.length = 0;
  fire("click", page("", true));
  assert.equal(asked.length, 0, "a disabled page asked for nothing");
  fire("click", { type: "click", target: target({ tsort: "name", tdir: "asc" }) });
  await tick();
  assert.equal(run("st.views.tt"), "sort=name&dir=asc");
  run(`st.views.tt = ""`);
  body = { table: summary, rows: ["a", "b", "c"] };
});

test("a tab that sets its view keys itself opens page 1 too, and leaves another table's page alone", () => {
  assert.equal(run(`tblSet("pg=3&q=a&npg=2", { q: "b" })`), "q=b&npg=2");
  assert.equal(run(`tblSet("pg=3&npg=2", { q: "b" }, "n")`), "pg=3&nq=b");
  assert.equal(run(`tblSet("q=a", { pg: "2" })`), "q=a&pg=2");
});

const heads = (roles) => roles.map((role, i) => ({ dataset: { role, label: "col" + i } }));
const cells = (n) => Array.from({ length: n }, (_, i) => ({ dataset: {}, textContent: "text" + i, querySelector: () => null }));
const trOf = (c) => ({ cells: c, dataset: {}, textContent: c.map((x) => x.textContent).join(""), classList: { add(k) { this[k] = true; } }, style: { setProperty(k, v) { this[k] = v; } } });
const tableOf = (roles, rows) => ({ rows: [trOf(heads(roles)), ...rows], classList: { add(k) { this[k] = true; } } });

test("a table is stamped from its own headers, and a row of another shape is left alone", () => {
  const row = trOf(cells(3)), detail = trOf(cells(1)), t = tableOf(["lead", "glance", ""], [row, detail]);
  ctx.subject = t;
  run("tblStamp(subject)");
  assert.equal(t.classList.tphone, true);
  assert.equal(t.rows[0].dataset.phone, "head");
  assert.equal(row.dataset.phone, "row");
  assert.equal(row.classList["kb-rowcard"], true, "a phone row is web-kit's card");
  assert.deepEqual(row.cells.map((c) => c.dataset.role), ["lead", "glance", "rest"]);
  assert.deepEqual(row.cells.map((c) => c.dataset.label), ["col0", "col1", "col2"]);
  assert.equal(detail.dataset.phone, undefined);
  assert.equal(detail.cells[0].dataset.role, undefined);
});

test("a card whose detail is open under it shows its own hidden fields too", () => {
  const [open, shut] = [trOf(cells(3)), trOf(cells(3))], detail = trOf(cells(1));
  detail.classList.contains = (k) => k === "wdet";
  open.nextElementSibling = detail;
  ctx.subject = tableOf(["lead", "glance", ""], [open, detail, shut]);
  run("tblStamp(subject)");
  assert.deepEqual([open.classList.tx, shut.classList.tx], [true, undefined]);
});

test("a cell holding a control is never hidden, whatever its column", () => {
  const row = trOf(cells(3)), t = tableOf(["lead", "", ""], [row]);
  row.cells[2].querySelector = () => ({});
  ctx.subject = t;
  run("tblStamp(subject)");
  assert.deepEqual(row.cells.map((c) => c.dataset.role), ["lead", "rest", "act"], "its buttons are the card's foot");
  const held = trOf(cells(3));
  held.cells.forEach((c) => { c.querySelector = () => ({}); });
  ctx.subject = tableOf(["lead", "status", "glance"], [held]);
  run("tblStamp(subject)");
  assert.deepEqual(held.cells.map((c) => c.dataset.role), ["lead", "status", "act"], "a title or a state drawn as a button keeps its place");
});

test("a card's state is not one of its facts, and the last fact shown takes the rest of the line", () => {
  const row = trOf(cells(5)), t = tableOf(["lead", "status", "glance", "glance", "glance"], [row]);
  row.cells[4].textContent = "-";
  ctx.subject = t;
  run("tblStamp(subject)");
  assert.equal(row.style["--facts"], 2);
  assert.deepEqual(row.cells.map((c) => "last" in c.dataset), [false, false, false, true, false]);
  row.cells[4].textContent = "now";
  run("tblStamp(subject)");
  assert.equal(row.style["--facts"], 3, "a redraw counts them again");
  assert.deepEqual(row.cells.map((c) => "last" in c.dataset), [false, false, false, false, true]);
});

test("a glance with nothing in it is marked empty, so a phone row does not read the same \"-\" as every other", () => {
  const row = trOf(cells(4)), t = tableOf(["lead", "glance", "glance", "glance"], [row]);
  row.cells[1].textContent = " - ";
  row.cells[2].textContent = "";
  row.cells[3].textContent = "";
  row.cells[3].querySelector = () => ({});
  ctx.subject = t;
  run("tblStamp(subject)");
  assert.deepEqual(row.cells.map((c) => "empty" in c.dataset), [false, true, true, false], "a control is never empty");
  row.cells[1].textContent = "3";
  run("tblStamp(subject)");
  assert.equal("empty" in row.cells[1].dataset, false, "a redraw with a value shows it again");
});

test("a hand-written table's labels come from its header text, and a named glance cell keeps its name", () => {
  const hs = [["lead", "host"], ["glance", "temp"], ["", "where"]].map(([role, textContent], i) => ({ dataset: i === 1 ? { role, named: "" } : { role }, textContent }));
  const row = trOf(cells(3)), t = { rows: [trOf(hs), row], classList: { add() {} } };
  ctx.subject = t;
  run("tblStamp(subject)");
  assert.deepEqual(row.cells.map((c) => c.dataset.label), ["host", "temp", "where"]);
  assert.deepEqual(row.cells.map((c) => "named" in c.dataset), [false, true, false]);
  hs[2].dataset.label = "";
  run("tblStamp(subject)");
  assert.equal(row.cells[2].dataset.label, "", "a label left blank on purpose stays blank");
});

test("a pfold is always open on a wide screen, and on a phone is a closed line until opened", () => {
  const draw = () => run(`pfold("x", "the line", "the part")`);
  assert.equal(draw(), `<details class="pfold" data-pf="x" open><summary>the line</summary>the part</details>`);
  ctx.matchMedia = () => ({ matches: true });
  assert.doesNotMatch(draw(), / open>/);
  run(`PFOLD.x = true`);
  assert.match(draw(), / open>/, "opened on a phone stays open across a redraw");
  run(`delete PFOLD.x`);
  const drawn = { dataset: { pf: "x" }, open: true }, real = doc.querySelectorAll;
  doc.querySelectorAll = (sel) => (sel === "details.pfold" ? [drawn] : real(sel));
  run(`pfoldFit()`);
  assert.equal(drawn.open, false, "narrowing closes a fold already drawn");
  delete ctx.matchMedia;
  run(`pfoldFit()`);
  assert.equal(drawn.open, true, "widening opens one, whose summary a wide screen hides");
  doc.querySelectorAll = real;
});

// A grid (a blank corner cell: days or periods one way, measures the other) keeps its columns, and so do
// the class totals' two spans.
const KEEPS_COLUMNS = (h) => h.startsWith("<tr><th></th>") || h.includes("<th>class</th><th class=\"n\">24h</th>");

test("every literal hand-written table header names a lead, a glance once it has 3 columns, and at most 3 glance columns, so a phone draws its rows", () => {
  const files = readdirSync(dir).filter((f) => f.endsWith(".js"));
  let read = 0, written = 0;
  for (const f of files) {
    const src = readFileSync(new URL(f, dir), "utf8");
    written += (src.match(/<tr><th/g) || []).length;
    for (const [h] of src.matchAll(/<tr><th.*?<\/tr>/g)) {
      read++;
      if (KEEPS_COLUMNS(h)) continue;
      assert.match(h, /data-role="lead"/, `${f}: ${h}`);
      const glances = (h.match(/data-role="(?:glance|status)"/g) || []).length;
      assert.ok(glances <= 3, `${f}: more than 3 glance columns: ${h}`);
      // A phone row of the lead alone cannot tell two rows apart (Sprints' Last score was PROJECT only).
      assert.ok(glances || (h.match(/<th\b/g) || []).length < 3, `${f}: 3 or more columns and no glance: ${h}`);
    }
  }
  // The literal headers shrink as lists move to the shared table, so no fixed count holds; the pattern
  // must still read most of the `<tr><th` written (a header split across string pieces escapes it).
  assert.ok(read * 2 >= written, `the scan read ${read} of ${written} headers: the pattern no longer matches how tables are written`);
});

test("tblPanel draws the panel, the table.tbl, its head and its rows, with a panel's own class, data and lead", () => {
  assert.equal(run(`tblPanel("<tr><th>a</th></tr>", ["<tr><td>1</td></tr>", "<tr><td>2</td></tr>"])`),
    '<div class="panel kb-scroll"><table class="tbl"><tr><th>a</th></tr><tr><td>1</td></tr><tr><td>2</td></tr></table></div>');
  assert.equal(run(`tblPanel("<tr><th>a</th></tr>", "<tr><td>1</td></tr>", "sched", { data: { tbl: "sp" }, lead: "<div>w</div>", tail: "more", table: "rrep", id: "g" })`),
    '<div class="panel kb-scroll sched" data-tbl="sp"><div>w</div><table class="tbl rrep" id="g"><tr><th>a</th></tr><tr><td>1</td></tr></table>more</div>');
  assert.equal(run(`tblTable("<tr><th>a</th></tr>", "", "rrep")`), '<table class="tbl rrep"><tr><th>a</th></tr></table>', "a table outside a panel");
});

// One table renderer: every `table.tbl` a page draws comes from tblTable or tblPanel. This sweep
// counts the hand-written `<table class="tbl` in code, per file but table.js, against TBL_ALLOW, which
// may only shrink (the shape of links.test.mjs). It is empty: an entry needs the named reason a
// conversion has to wait, and an entry whose count is off in either direction fails here.
const TBL_ALLOW = {};
const HAND_TABLE = /<table\b[^>]*\bclass=["'][^"']*\btbl\b/g;
const handTables = (text) => text.split("\n").flatMap((l, i) => (/^\s*(\/\/|\/\*|\*\s|\*$)/.test(l) ? [] : Array.from(l.matchAll(HAND_TABLE), () => i + 1)));

test("the table sweep sees a hand-written table.tbl however its attributes are written, and skips comments", () => {
  const src = [
    "const a = `<div class=\"panel kb-scroll\"><table class=\"tbl\">${h}</table></div>`;",
    "// a hand-built `<table class=\"tbl\">` in a comment",
    "const b = `<table class=\"tbl rrep\">` + `<table class=\"tbl\">`;",
    "const c = tblPanel(head, rows);",
    "const d = `<table class=\"tblx\">`;",
    "const e = `<table id=\"g\" class=\"tbl\">` + \"<table class='rrep tbl'>\";",
  ].join("\n");
  assert.deepEqual(handTables(src), [1, 3, 3, 6, 6], "an id first, single quotes or a second class are still a hand-written table");
});

test("static/*.js hand-writes no table.tbl: tblTable and tblPanel draw every one", () => {
  const bad = [], got = {};
  for (const f of readdirSync(dir).filter((f) => f.endsWith(".js") && f !== "table.js")) {
    const s = handTables(readFileSync(new URL(f, dir), "utf8"));
    if (s.length) got[f] = s;
  }
  for (const [f, lines] of Object.entries(got)) {
    const a = TBL_ALLOW[f];
    if (!a) bad.push(`${f}: ${lines.length} hand-written table(s) at ${lines.join(",")}, none allowed`);
    else if (lines.length > a.n) bad.push(`${f}: ${lines.length} hand-written tables, ${a.n} allowed (lines ${lines.join(",")})`);
    else if (lines.length < a.n) bad.push(`${f}: ${lines.length} left, TBL_ALLOW says ${a.n}: lower it, the list only shrinks`);
  }
  for (const f of Object.keys(TBL_ALLOW)) if (!(f in got)) bad.push(`${f}: no hand-written table left: delete its entry`);
  assert.deepEqual(bad, [], "draw a data table with tblPanel (in its panel) or tblTable (table.js), never a literal <table class=\"tbl\">");
  assert.ok(Object.values(TBL_ALLOW).every((a) => /^waits: /.test(a.by)), "every entry names why its conversion waits");
});

test("an open session's action buttons are one fold, and a confirm or a result stays outside it", () => {
  const acts = { hidden: true, innerHTML: "" }, real = doc.getElementById;
  doc.getElementById = (id) => (id === "acts" ? acts : real(id));
  const target = { name: "target", kind: "target", required: true };
  ctx.__rows0 = run("AB.rows");
  ctx.__rows = [{ name: "interrupt", label: "Interrupt", describe: "send Escape", danger: false, confirm: "once", on: "session", params: [target] },
    { name: "stop", label: "Stop session", describe: "end it", danger: true, confirm: "twice", on: "session", params: [target] }];
  try {
    run(`AB.rows = __rows; AB.err = null; st.accounts = []; st.sel = { target: "t1", account: "a", parked: true, actions: ["interrupt", "stop"] }; renderActs()`);
    assert.match(acts.innerHTML, /^<details class="pfold" data-pf="acts" open><summary>Actions<\/summary><div class="actrow"><span class="abar" data-abar="session:t1"><button class="btn sm" data-abn="interrupt"[^>]*>Interrupt<\/button> <button class="btn sm danger" data-abn="stop"[^>]*>Stop session<\/button><\/span><\/div><\/details>$/, "the buttons are one fold");
    run(`abPress("session:t1", { abn: "interrupt" })`);
    assert.doesNotMatch(acts.innerHTML, /pfold/, "a confirm is never folded away");
    assert.match(acts.innerHTML, /Interrupt\? This will send Escape\..*data-abgo/s, "the confirm's words come from the server's row");
    run(`abPress("session:t1", { abno: "" }); abPress("session:t1", { abn: "stop" })`);
    assert.match(acts.innerHTML, /class="btn sm danger" data-abgo/, "a danger is the server's flag, not a list in the page");
    run(`delete AB.armed["session:t1"]; AB.msg["session:t1"] = { text: "done" }; renderActs()`);
    assert.match(acts.innerHTML, /^<div class="actrow"><span class="abar" data-abar="session:t1">.*<div class="msg">done<\/div><\/span><\/div>$/s, "a result stays outside the fold");
  } finally {
    run(`delete AB.msg["session:t1"]; delete AB.armed["session:t1"]; AB.rows = __rows0; st.sel = null`);
    delete ctx.__rows; delete ctx.__rows0;
    doc.getElementById = real;
  }
});

test("a table with no lead keeps its columns", () => {
  const row = trOf(cells(2)), t = tableOf(["", ""], [row]);
  ctx.subject = t;
  run("tblStamp(subject)");
  assert.equal(t.classList.tphone, undefined);
  assert.equal(row.dataset.phone, undefined);
});

test("a row expanded by a tap is still expanded after a redraw", () => {
  const before = trOf(cells(2)), t = tableOf(["lead", ""], [before]);
  ctx.subject = t;
  run("tblStamp(subject); tblExpanded.add('text0text1')");
  const after = trOf(cells(2));
  ctx.subject = tableOf(["lead", ""], [after]);
  run("tblStamp(subject); tblExpanded.clear()");
  assert.equal(after.classList.tx, true);
});

test("the sort dropdown lists each column, marks the sort, offers its reverse, and patches the view", () => {
  ctx.subject = { sort: "run", columns: [{ key: "run", sort: "desc", next_dir: "asc" }, { key: "name", sort: null, next_dir: "asc" }] };
  const html = run("tblSort(subject)");
  assert.match(html, /<option value="\|">default sort/);
  assert.match(html, /<option value="run\|desc" selected>sort: run</);
  assert.match(html, /<option value="run\|asc">sort: run reversed</);
  assert.match(html, /<option value="name\|asc">sort: name</);
  ctx.subject = { type: "change", target: { value: "run|asc", dataset: { tsv: "" } } };
  assert.deepEqual({ ...run("tblPatch(subject)") }, { sort: "run", dir: "asc" });
  ctx.subject = { type: "change", target: { value: "|", dataset: { tsv: "" } } };
  assert.deepEqual({ ...run("tblPatch(subject)") }, { sort: "", dir: "" });
  assert.equal(run("tblSort({columns: []})"), "");
});

test("with the sort dropdown in use only what is around it repaints", () => {
  run(`one.render()`);
  box("tt").innerHTML = "the bar in use";
  doc.activeElement = { id: "", dataset: { tsv: "" }, closest: (sel) => (sel === "#tt-facets" ? {} : null) };
  run(`one.data.rows = ["y"]; one.render()`);
  doc.activeElement = null;
  assert.equal(box("tt").innerHTML, "the bar in use");
  assert.match(box("tt-body").innerHTML, /rows y/);
});

const dayTarget = (attrs, tag = "BUTTON") => ({ tagName: tag, dataset: attrs, closest: (sel) => { const k = /^\[data-(.*)\]$/.exec(sel)?.[1].replace(/-(.)/g, (m, c) => c.toUpperCase()); return k in attrs ? { dataset: attrs } : null; } });

test("the day control marks the window on, shows a picked date and escapes what it draws", () => {
  ctx.a = { key: "day", on: "2026-11-03", windows: [["today", "Today"], ["", "7d"]], date: true };
  const picked = run("tblDays(a)");
  assert.match(picked, /<button class="" data-twin="day" data-tval="today">Today<\/button>/);
  assert.match(picked, /<input type="date" class="tdate" data-twin="day" value="2026-11-03"/);
  ctx.a = { key: "day", on: "", windows: [["", "7d"]], date: true };
  assert.match(run("tblDays(a)"), /class="on" data-twin="day" data-tval="">7d/);
  assert.match(run("tblDays(a)"), /class="tdate" data-twin="day" value=""/, "a window is no date");
  ctx.a = { key: "day", on: "<x>", windows: [], date: true };
  assert.doesNotMatch(run("tblDays(a)"), /<x>/);
  ctx.a = { key: "hours", on: "", windows: [["", "24h"]] };
  assert.doesNotMatch(run("tblDays(a)"), /tdate/, "no date asked, no picker");
});

test("a window click and a picked date each patch the control's one key; a blank window clears it", () => {
  ctx.ev = (type, t, value) => ({ type, target: Object.assign(t, { value }) });
  const patch = (type, t, value) => { ctx.e = ctx.ev(type, t, value); return JSON.parse(run("JSON.stringify(tblPatch(e))")); };
  assert.deepEqual(patch("click", dayTarget({ twin: "day", tval: "30d" })), { day: "30d" });
  assert.deepEqual(patch("click", dayTarget({ twin: "day", tval: "" })), { day: "" });
  assert.deepEqual(patch("change", dayTarget({ twin: "day" }, "INPUT"), "2026-11-03"), { day: "2026-11-03" });
  ctx.b = dayTarget({ twin: "day", tval: "30d" });
  ctx.i = dayTarget({ twin: "day" }, "INPUT");
  assert.equal(run("tblDropdown(b)"), false, "a window is a button, nothing to let go of");
  assert.equal(run("tblDropdown(i)"), true);
});

// A facet as hub-core sends it: column a filtering on x and y, and a column the tab does not draw.
const facetTable = () => ({ columns: [{ key: "a", sort: null, next_sort: "a", next_dir: "desc" }, { key: "b", sort: null, next_sort: "b", next_dir: "desc" }],
  facets: [
    { key: "a", on: ["x", "y"], clear: "", values: [{ value: "x", n: 2, pct: 50, on: true, q: "a:y" }, { value: "y", n: 1, pct: 50, on: true, q: "a:x" }, { value: "<z>", n: 4, pct: 50, on: false, q: "a:x a:y a:<z>" }] },
    { key: "repo", on: [], clear: "", values: [{ value: "r", n: 1, pct: 50, on: false, q: "repo:r" }] },
  ] });

test("the filter row draws each facet under its column, and the bar draws it again for the phone's sheet only", () => {
  ctx.t = facetTable();
  assert.match(run("tblFacets(t)"), /data-fkey="a".*data-fkey="repo"/, "before any header is drawn the bar has every facet");
  const head = run(`tblHead(t, { a: ["a"], b: ["b"] })`);
  assert.match(head, /<\/tr><tr class="tfilters" data-phone="filters"><th><details class="tfacet on" data-fkey="a"[^>]*><summary[^>]*>a: x \+1<\/summary>.*<\/details><\/th><td><\/td><\/tr>$/, "a cell per drawn column, the facet under its own");
  assert.match(head, /data-fv="x" value="a:y" checked>/);
  assert.match(head, /data-fv="y" value="a:x" checked>/);
  assert.match(head, /data-fv="&lt;z&gt;" value="a:x a:y a:&lt;z&gt;"> <span>&lt;z&gt;<\/span> <span class="n">4 \(50%\)<\/span>/, "an unticked value adds itself, escaped");
  assert.doesNotMatch(head, /data-fkey="repo"/);
  const bar = run("tblFacets(t)");
  assert.match(bar, /<details class="tfacet" data-fkey="repo"/, "a facet whose column is not drawn shows in the bar");
  assert.match(bar, /<details class="tfacet on thd" data-fkey="a"/, "a drawn one is marked thd: a desk hides it, the phone's sheet shows it");
  ctx.t = { ...facetTable(), facets: [facetTable().facets[1]] };
  assert.doesNotMatch(run(`tblHead(t, { a: ["a"], b: ["b"] })`), /tfilters/, "no drawn column has a facet, no filter row");
});

test("a tick patches the query and keeps focus; clear patches the column's clear query", () => {
  ctx.e = { type: "change", target: { type: "checkbox", value: "a:x a:z", dataset: { tq: "", fv: "z" } } };
  assert.deepEqual({ ...run("tblPatch(e)") }, { q: "a:x a:z" });
  assert.equal(run("tblDropdown(e.target)"), false, "a checkbox is not let go of, so its menu stays open");
  ctx.e = { type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-tqc]" ? { dataset: { tqc: "b:1" } } : null) } };
  assert.deepEqual({ ...run("tblPatch(e)") }, { q: "b:1" });
});

// A drawn facet menu: its block, its column, and its boxes, as the redraw leaves it.
const menuOf = (key, tbl, fvs, fq = "") => {
  const boxes = fvs.map((fv) => ({ dataset: { fv }, focus() { this.focused = true; } }));
  const summary = { focus() { this.focused = true; } }, classes = new Set();
  return { dataset: { fkey: key, fq }, open: false, isConnected: true, boxes, summary, classes, classList: { add: (c) => classes.add(c), remove: (c) => classes.delete(c) },
    matches: (sel) => sel === "details.tfacet", closest: (sel) => (sel === "[data-tbl]" ? (tbl ? { dataset: { tbl } } : null) : sel.startsWith("details.tfacet") ? null : null),
    querySelector: (sel) => (sel === "summary" ? summary : null), querySelectorAll: () => boxes };
};

test("a menu ticked in waits for the answer, then stays open on the box last ticked", () => {
  const before = menuOf("a", "n", ["x", "y"]);
  before.closest = (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "n" } } : null);
  fireDoc("change", { target: { value: "a:x a:y", dataset: { fv: "y" }, closest: (sel) => (sel === "details.tfacet" ? before : null) } });
  assert.deepEqual(before.boxes.map((b) => b.disabled), [true, true], "no box built on the old view is ticked again");
  assert.ok(before.classes.has("busy"));
  assert.equal(before.summary.focused, true, "focus waits on the pill, where Escape still shuts it");
  // A redraw from the old view (the hash change, a poll) lands first: its boxes still wait.
  const stale = menuOf("a", "n", ["x", "y"], "a:x"), other = menuOf("a", "", ["x", "y"], "a:x a:y");
  ctx.root = { querySelectorAll: () => [other, stale] };
  run("tblMenuKeep(root)");
  assert.equal(stale.open, true);
  assert.deepEqual(stale.boxes.map((b) => b.disabled), [true, true]);
  assert.equal(stale.summary.focused, true);
  assert.equal(other.open, false, "the same column in another table block stays shut");
  // The answer's redraw: its boxes are built on the view asked for.
  const mine = menuOf("a", "n", ["x", "y"], " a:x  a:y");
  ctx.root = { querySelectorAll: () => [mine] };
  run("tblMenuKeep(root)");
  assert.equal(mine.open, true);
  assert.deepEqual(mine.boxes.map((b) => b.disabled), [undefined, undefined]);
  assert.equal(mine.boxes[1].focused, true, "focus is back on the box ticked");
  assert.equal(run("tblMenu.want"), null);
});

test("clear waits for its answer like a tick", () => {
  const d = menuOf("a", "n", ["x"]);
  d.closest = (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "n" } } : null);
  fireDoc("click", { target: { closest: (sel) => (sel === "details.tfacet" ? d : sel === "[data-tqc]" ? { dataset: { tqc: "b:1" } } : null) } });
  assert.equal(run("tblMenu.want"), "b:1");
  assert.ok(d.classes.has("busy"));
  const next = menuOf("a", "n", ["x"], "b:1");
  ctx.root = { querySelectorAll: () => [next] };
  run("tblMenuKeep(root)");
  assert.equal(run("tblMenu.want"), null);
  assert.equal(next.classes.has("busy"), false);
  run("tblMenu = null");
});

test("a click outside a menu or Escape inside it shuts it, and nothing reopens on the next draw", () => {
  const d = menuOf("a", "n", ["x"]);
  d.open = true;
  doc.querySelectorAll = (sel) => (sel === "details.tfacet[open]" ? [d] : []);
  fireDoc("click", { target: { closest: () => null } });
  assert.equal(d.open, false);
  assert.equal(run("tblMenu"), null);
  run(`tblMenu = { tbl: "n", key: "a", fv: null }`);
  d.open = true;
  let kept = false;
  fireDoc("keydown", { key: "Escape", preventDefault: () => { kept = true; }, target: { closest: (sel) => (sel === "details.tfacet[open]" ? d : null) } });
  assert.equal(kept, true, "Escape is the menu's, so an open filter sheet stays open");
  doc.querySelectorAll = () => [];
  assert.equal(d.open, false);
  assert.equal(d.summary.focused, true, "Escape hands focus back to the pill");
  const next = menuOf("a", "n", ["x"]);
  ctx.root = { querySelectorAll: () => [next] };
  run("tblMenuKeep(root)");
  assert.equal(next.open, false);
});

test("a menu opens under its pill, or over it when the window has more room there, never past the edge", () => {
  ctx.innerWidth = 1280; ctx.innerHeight = 900;
  const at = (top) => {
    const m = { style: {}, scrollHeight: 300, offsetHeight: 300, offsetWidth: 150 };
    ctx.d = { querySelector: (sel) => (sel === ".tfmenu" ? m : { getBoundingClientRect: () => ({ top, bottom: top + 24, left: 589 }) }) };
    run("tblPlace(d)");
    return m.style;
  };
  assert.deepEqual({ ...at(100) }, { maxHeight: "360px", top: "126px", left: "589px" });
  assert.deepEqual({ ...at(839) }, { maxHeight: "360px", top: "537px", left: "589px" }, "a pill near the bottom opens its menu upward");
  assert.equal(at(500).top, "526px", "room enough below stays below");
  assert.equal(at(700).maxHeight, "360px");
  assert.equal(at(700).top, "398px", "more room above, too little below, flips up");
  ctx.innerHeight = 150;
  assert.equal(at(90).top, "4px", "a window too short for either side never puts the menu above its top");
  ctx.innerHeight = 900;
});

test("the filter row is never stamped as a phone row", () => {
  const filters = trOf(cells(2)), row = trOf(cells(2));
  filters.dataset.phone = "filters";
  ctx.subject = tableOf(["lead", ""], [filters, row]);
  run("tblStamp(subject)");
  assert.equal(filters.dataset.phone, "filters");
  assert.deepEqual(filters.cells.map((c) => c.dataset.role), [undefined, undefined]);
  assert.equal(row.dataset.phone, "row");
});

test("a body drawn again with no header leaves every facet to the bar", () => {
  ctx.t = facetTable();
  run(`tblHead(t, { a: ["a"], b: ["b"] })`);
  assert.match(run("tblFacets(t)"), /class="tfacet on thd" data-fkey="a"/);
  run(`tblBodyFirst(t, () => "No rows.")`);
  assert.match(run("tblFacets(t)"), /class="tfacet on" data-fkey="a"/, "the filter that emptied the table can still be taken off");
});

test("a menu kept open on one tab never opens the same column on another, and keeps its scroll", () => {
  run(`st.tab = "tt"; tblMenu = { tbl: "tt|n|", key: "a", fv: null, top: 120 }`);
  const list = { scrollTop: 0 };
  const mine = menuOf("a", "n", ["x"]);
  mine.querySelector = (sel) => (sel === ".tfmenu" ? list : sel === "summary" ? mine.summary : null);
  ctx.root = { querySelectorAll: () => [mine] };
  run("tblMenuKeep(root)");
  assert.equal(mine.open, true);
  assert.equal(list.scrollTop, 120, "a push redraw keeps where the menu was scrolled");
  assert.equal(mine.summary.focused, true, "with nothing ticked yet, focus goes back to the pill");
  const elsewhere = menuOf("a", "n", ["x"]);
  ctx.root = { querySelectorAll: () => [elsewhere] };
  run(`st.tab = "queue"; tblMenuKeep(root); st.tab = "tt"; tblMenu = null`);
  assert.equal(elsewhere.open, false);
});

test("the head is the state tiles, hued and explained by the server, over one search bar; a table with one state draws no tiles", () => {
  const t = { ...summary, state: "stuck", legend: { role: "note", text: "stuck: no progress in 2h" }, states: [{ name: "all", n: 3 }, { name: "stuck", n: 1, tone: "bad", means: { role: "note", text: "no progress in 2h" } }, { name: "free", n: 0 }] };
  ctx.t = t;
  const h = run(`tblBar("tt", t, "search", "<i>extra</i>")`);
  assert.doesNotMatch(h, /fseg|bfilter|tlegend/, "no chip row, no search card, no legend line");
  assert.match(h, /^<div id="tt-tiles"><div class="kb-tiles stiles kb-scroll"><button class="kb-tile on" data-tone="bad" data-ts="" title="no progress in 2h"><span class="tl">stuck<\/span><span class="tv">1<\/span><\/button><button class="kb-tile zero" data-ts="free"><span class="tl">free<\/span><span class="tv">0<\/span><\/button><i>extra<\/i><\/div><\/div><div class="tqbar"><input id="tt-q" data-tsearch/);
  assert.match(h, /data-tsearch[^>]*title="key:value matches a column[^"]*the text">/, "the search box's hover is the query syntax; the legend is tblTab's fold");
  ctx.t = { ...summary };
  assert.match(run(`tblBar("tt", t, "search")`), /^<div id="tt-tiles"><\/div><div class="tqbar">/, "a table whose only state is all has no tiles");
});

test("the bar is the search and a Filters button whose sheet holds the sort, every facet and the window", () => {
  ctx.t = { ...facetTable(), states: [], sort: "b", q: "a:x a:y" };
  ctx.days = { key: "day", on: "7d", windows: [["", "1d"], ["7d", "7d"]] };
  const h = run(`tblBar("tt", t, "search", "", days)`);
  assert.match(h, /<div class="tqbar"><input id="tt-q" data-tsearch[^>]*><span class="tqfb" id="tt-fbtn"><button type="button" class="btn tqfbtn on" data-dlgopen="tt-sheet" aria-haspopup="dialog">Filters <span class="n">4<\/span><\/button><\/span><dialog class="kb-dlg tqsheet" id="tt-sheet"/, "two ticks, a sort and a window: 4 in force");
  const sheet = h.slice(h.indexOf("<dialog"));
  assert.match(sheet, /<span class="tqf" id="tt-facets"><select class="tsort".*data-fkey="a".*data-fkey="repo".*data-twin="day".*<\/span><\/div><div class="kb-dlg-foot">/, "sort, facets and window, in that order, in the sheet");
  assert.match(sheet, /class="kb-dlg-x" data-dlgclose aria-label="Close" autofocus>/, "the close button takes focus on open, not the sort select a focused paint would hold");
  ctx.t = { ...facetTable(), states: [], facets: [{ ...facetTable().facets[1] }] };
  assert.match(run(`tblBar("tt", t, "search")`), /class="btn tqfbtn" data-dlgopen="tt-sheet" aria-haspopup="dialog">Filters<\/button>/, "nothing in force, no count");
  ctx.t = { ...summary, columns: [], facets: [] };
  assert.match(run(`tblBar("tt", t, "search")`), /data-tsearch[^>]*><span class="tqf" id="tt-facets"><\/span><\/div>$/, "nothing to filter by: no button and no sheet");
});

test("a redraw that replaces an open filter sheet opens the new one, on its own tab only", () => {
  const sheetOf = (id) => ({ id, open: false, matches: (sel) => sel === "dialog.tqsheet", showModal() { this.open = true; } });
  run(`st.tab = "tt"; tblSheet = "tt|tt-sheet"`);
  const mine = sheetOf("tt-sheet"), other = sheetOf("zz-sheet");
  ctx.root = { querySelectorAll: () => [other, mine] };
  run("tblSheetKeep(root)");
  assert.equal(mine.open, true);
  assert.equal(other.open, false, "another table's sheet stays shut");
  const again = sheetOf("tt-sheet");
  ctx.root = { querySelectorAll: () => [again] };
  run(`st.tab = "queue"; tblSheetKeep(root); st.tab = "tt"; tblSheet = null`);
  assert.equal(again.open, false, "the same id on another tab is not reopened");
});

test("a draw that leaves no open filter sheet ends it, so a tab change and back does not reopen it", () => {
  const open = { id: "tt-sheet", open: true };
  run(`st.tab = "tt"; tblSheet = "tt|tt-sheet"`);
  doc.querySelectorAll = (sel) => (sel === "dialog.tqsheet[open]" ? [open] : []);
  run("tblSheetLost()");
  assert.equal(run("tblSheet"), "tt|tt-sheet", "the redraw reopened it: it stays");
  doc.querySelectorAll = () => [];
  run("tblSheetLost()");
  assert.equal(run("tblSheet"), null, "the tab change took it");
});

test("a first state that filters is a tile, lit when no state is set, so the view in force is never unseen", () => {
  const states = [{ name: "mine", n: 2 }, { name: "open", n: 5 }, { name: "done", n: 9 }];
  ctx.t = { ...summary, state: "", states };
  // NEGATIVE CONTROL: the strip used to skip the first state, so Board opened on mine with no MINE tile.
  assert.match(run(`tblTiles(t)`), /^<div class="kb-tiles stiles kb-scroll"><button class="kb-tile on" data-ts=""><span class="tl">mine<\/span><span class="tv">2<\/span><\/button><button class="kb-tile" data-ts="open">/);
  ctx.t = { ...summary, state: "open", states };
  assert.match(run(`tblTiles(t)`), /<button class="kb-tile" data-ts=""><span class="tl">mine<\/span>.*<button class="kb-tile on" data-ts=""><span class="tl">open/, "a tap on mine goes back to it");
});

test("an empty view names the chip and search that hide its rows, and its button clears both", () => {
  ctx.t = { total: 9, state: "", q: "  area:ui ", states: [{ name: "mine", n: 0 }, { name: "all", n: 9 }] };
  assert.equal(run(`tblEmpty(t, "No rows.")`), '<div class="kb-card muted">No row on mine matches &quot;area:ui&quot;. <button type="button" class="btn sm" data-tall="all">Show all</button></div>');
  ctx.t = { total: 0, states: [] };
  assert.equal(run(`tblEmpty(t, "No <rows>.", "empty")`), '<div class="empty">No &lt;rows&gt;.</div>', "an empty table has nothing to clear");
  ctx.t = { total: 3, state: "failed", q: "", states: [{ name: "active", n: 0 }, { name: "failed", n: 0 }] };
  assert.match(run(`tblEmpty(t, "")`), /No row on failed\. <button[^>]*data-tall="">Show active<\/button>/, "with no all chip it goes back to the first, and says so");
  ctx.t = { total: 3, state: "", q: "x", states: [{ name: "active", n: 0 }] };
  assert.match(run(`tblEmpty(t, "")`), /data-tall="">Clear search<\/button>/, "on the first chip only the search goes");
  ctx.t = { total: 3, state: "", q: "", states: [{ name: "active", n: 0 }, { name: "failed", n: 3 }] };
  assert.equal(run(`tblEmpty(t, "")`), '<div class="kb-card muted">No row on active.</div>', "nothing to clear on the first chip with no search");
  ctx.e = { type: "click", target: { dataset: {}, closest: (s) => (s === "[data-tall]" ? { dataset: { tall: "all" } } : null) } };
  assert.deepEqual(JSON.parse(run("JSON.stringify(tblPatch(e))")), { s: "all", q: "" });
});

// One table: every list of records is a tblTab (search, key:value filters, facets, sort, tiles, pager,
// the view in the URL). A tblRec, or a tblPanel or tblTable whose head is not tblHead over a served
// summary, draws bare markup with none of that (Flow's inbox shipped so, #4733). Rule 7 of
// ~/.local/src/docs/dashboards.md names this test. OFF_TABLE_ALLOW is the count per file, and it may
// only shrink. What may stay off the table for good is one of three kinds, each named in its entry:
// `detail` (the key/value detail of one opened record), `legend` (a static key) or `breakdown` (a
// fixed set of rows hub-core words, one per class or hour, with no records to filter). `lists` counts
// the entries that are still a list of records: LISTS_PENDING is its ceiling, and it is zero now that
// plan why-the-fruck-ddi-tidy-star P10 converted the last two.
const KINDS = new Set(["detail", "legend", "breakdown"]);
const entryKinds = (a) => a.kind.split("+").filter((k) => k !== "list");
const LISTS_PENDING = 0;
const OFF_TABLE_ALLOW = {
  "ci.js": { n: 1, kind: "breakdown", why: "Cost by class is a fixed breakdown of run classes hub-core words, not a list of records" },
  "flow-intake.js": { n: 1, kind: "breakdown", why: "the hourly table is a fixed per-hour breakdown of counts, not a list of records" },
  "fleet.js": { n: 4, kind: "breakdown+detail", why: "a runner page's per-day runs grid and its 24h/7d call totals are fixed breakdowns, its status file and conf are key/value detail of the one opened runner" },
  "flow-dispatch.js": { n: 1, kind: "breakdown", why: "Dispatch now's Limits is a fixed breakdown of the dispatch gates hub-core words, not a list of records" },
  "infra.js": { n: 1, kind: "breakdown", why: "CI POOL TAKEN BY is a fixed breakdown hub-core words, not a list of records" },
  "outbox.js": { n: 1, kind: "legend", why: "the Tags legend of the outbox box, a static key/value legend, not a list of records" },
  "setrow.js": { n: 1, kind: "detail", why: "setPanel: Flow's intake and dispatch keys and Switches' mode and lease are controls with a form in each, a fixed set with no view to change; Settings' Fleet and Bars are shared tables" },
  "watch.js": { n: 2, kind: "detail", why: "one session's PRs and blockers, detail of its card on Sessions" },
};
const OFF_CALL = /\b(tblRec|tblPanel|tblTable)\(/g;
// The first argument of a call, up to its top-level comma or close.
const firstArg = (s) => { let d = 0, i = 0; for (; i < s.length; i++) { const c = s[i]; if ("([{".includes(c)) d++; else if (")]}".includes(c)) { if (!d) break; d--; } else if (c === "," && !d) break; } return s.slice(0, i); };
const offTable = (text) => {
  const lines = text.split("\n");
  return lines.flatMap((l, i) => {
    if (/^\s*(\/\/|\/\*|\*\s|\*$)/.test(l)) return [];
    return Array.from(l.matchAll(OFF_CALL)).filter((m) => m[1] === "tblRec" || !/\btblHead\(/.test(firstArg(lines.slice(i, i + 3).join(" ").slice(m.index + m[0].length)))).map(() => i + 1);
  });
};

test("the off-table sweep counts tblRec and a bare-headed tblPanel or tblTable, not one over tblHead, and skips comments", () => {
  const src = [
    "const a = tblRec(rows, \"x\", COLS);",
    "// tblRec(rows) in a comment",
    "const b = tblPanel(tblHead(t, COLS), rows) + tblPanel(`<tr><th>a</th></tr>`, rows);",
    "const c = tblPanel(on() ? tblHead(t, A) : tblHead(t, B), rows);",
    "const d = tblTable(head, rows, \"rdjobs\");",
  ].join("\n");
  assert.deepEqual(offTable(src), [1, 3, 5], "a conditional tblHead head is on the table; a literal or variable head is not");
});

test("every list of records is the shared table: the off-table count per file only falls", () => {
  const bad = [], got = {};
  for (const f of readdirSync(dir).filter((f) => f.endsWith(".js") && f !== "table.js")) {
    const s = offTable(readFileSync(new URL(f, dir), "utf8"));
    if (s.length) got[f] = s;
  }
  for (const [f, lines] of Object.entries(got)) {
    const a = OFF_TABLE_ALLOW[f];
    if (!a) bad.push(`${f}: ${lines.length} list(s) off the shared table at ${lines.join(",")}, none allowed`);
    else if (lines.length > a.n) bad.push(`${f}: ${lines.length} lists off the shared table, ${a.n} allowed (lines ${lines.join(",")})`);
    else if (lines.length < a.n) bad.push(`${f}: ${lines.length} left, OFF_TABLE_ALLOW says ${a.n}: lower it, the list only shrinks`);
  }
  for (const f of Object.keys(OFF_TABLE_ALLOW)) if (!(f in got)) bad.push(`${f}: no list off the shared table left: delete its entry`);
  let pending = 0;
  for (const [f, a] of Object.entries(OFF_TABLE_ALLOW)) {
    pending += a.lists || 0;
    const ks = a.kind.split("+"), others = entryKinds(a);
    if (new Set(ks).size !== ks.length || !others.every((k) => KINDS.has(k)) || ks.includes("list") !== !!a.lists) bad.push(`${f}: kind "${a.kind}" is unique words of detail, legend or breakdown, plus list exactly when lists is set`);
    if (a.lists && (others.length ? a.lists >= a.n : a.lists !== a.n)) bad.push(`${f}: ${a.lists} lists pending of ${a.n} off the table, with kind "${a.kind}"`);
    if (!a.why) bad.push(`${f}: an entry names its reason`);
  }
  if (pending !== LISTS_PENDING) bad.push(`${pending} record lists are pending in OFF_TABLE_ALLOW and LISTS_PENDING says ${LISTS_PENDING}: a conversion lowers both, a new bare list is never added`);
  assert.deepEqual(bad, [], "draw a list of records with tblTab over a hub_core::table::Row summary (static/table.js), never bare tblRec/tblPanel/tblTable");
  assert.ok(!("triage.js" in got), "Flow's inbox is a tblTab");
});

// Row drag (ar-8246): where a dropped row lands among the table's rows, and what a drag on a
// table's root calls the tab with.
test("tblDropAt names the row a dropped one follows, first at the top, and nothing for the place it has", () => {
  const at = (drag, over, before) => run(`tblDropAt(["a", "b", "c", "d"], ${JSON.stringify(drag)}, ${JSON.stringify(over)}, ${before})`);
  assert.deepEqual({ ...at("d", "b", false) }, { after: "b" }, "dropped under b");
  assert.deepEqual({ ...at("d", "b", true) }, { after: "a" }, "dropped over b is under a");
  assert.deepEqual({ ...at("c", "a", true) }, { first: true }, "dropped over the first row");
  assert.deepEqual({ ...at("a", "d", false) }, { after: "d" }, "the first row to the end");
  assert.equal(at("b", "a", false), null, "NEGATIVE CONTROL: under the row it already follows");
  assert.equal(at("b", "c", true), null, "NEGATIVE CONTROL: over the row that already follows it");
  assert.equal(at("a", "a", true), null, "NEGATIVE CONTROL: onto itself");
  assert.equal(at("a", "z", true), null, "NEGATIVE CONTROL: onto a row the table does not hold");
  assert.equal(at("z", "a", true), null, "NEGATIVE CONTROL: a row the table does not hold");
});

test("tblDrag calls the tab once, with the row and its place, on a drop that moves it", () => {
  const ons = {}, root = { addEventListener: (ev, f) => { ons[ev] = f; }, querySelectorAll: () => [] };
  const rows = ["a", "b", "c"].map((id) => ({ dataset: { drag: id }, classList: { add() {}, remove() {} }, getBoundingClientRect: () => ({ top: 0, height: 10 }) }));
  const table = { querySelectorAll: () => rows };
  for (const r of rows) r.closest = (sel) => (sel === "table" ? table : r);
  const drops = [];
  vm.runInContext("(root, f) => tblDrag(root, f)", ctx)(root, (id, at) => drops.push([id, { ...at }]));
  const ev = (tr, y) => ({ target: tr, clientY: y, preventDefault() {}, dataTransfer: { setData() {} } });
  ons.drop(ev(rows[0], 9));
  assert.deepEqual(drops, [], "NEGATIVE CONTROL: a drop with no drag started calls nothing");
  ons.dragstart({ ...ev(rows[2], 0), target: { closest: () => rows[2] } });
  ons.drop(ev(rows[0], 2));
  assert.deepEqual(drops, [], "NEGATIVE CONTROL: a drag that began on a link inside the row is not the row's");
  ons.dragstart(ev(rows[2], 0));
  ons.drop(ev(rows[0], 2));
  assert.deepEqual(drops, [["c", { first: true }]], "c dropped on the top half of a goes first");
  ons.drop(ev(rows[1], 2));
  assert.equal(drops.length, 1, "NEGATIVE CONTROL: the drag ended with the drop");
  ons.dragstart(ev(rows[0], 0));
  ons.drop(ev(rows[1], 9));
  assert.deepEqual(drops[1], ["a", { after: "b" }], "a dropped on the bottom half of b follows b");
  ons.dragstart(ev(rows[1], 0));
  ons.drop(ev(rows[0], 9));
  assert.equal(drops.length, 2, "NEGATIVE CONTROL: b dropped under a is where it already is");
  assert.equal(vm.runInContext("tblDragRow('x\"y')", ctx), ' draggable="true" data-drag="x&quot;y"');
});
