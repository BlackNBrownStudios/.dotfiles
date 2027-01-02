// Unit tests for the Alerts tab (.local/src/agent-web/static/alerts.js on page.js), run by
// `node --test` from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm
// context, as the browser loads them; only the DOM is a stub. What each section says, which rows a
// table keeps, their order and every count are hub_core::alerts::page, tested in Rust and drawn by
// the hub TUI too; this checks alerts.js wires the description it is sent: the inner tabs, each
// table's own keys, a firing row's `sel`, and the controls a `ctl` marks.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : (() => el())),
  set: (t, k, v) => { t[k] = v; return true; },
});
const on = {};
const box = Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [], addEventListener: (ev, f) => { (on[ev] ||= []).push(f); } });
const fire = (ev, e) => (on[ev] || []).forEach((f) => f(e));
// `drawn` is the controls drawn with a pending id now (ui.js mutateMark finds them by data-pending).
const drawn = [];
// Each other element by id, kept, so a test reads what a repaint put in it.
const parts = {};
const doc = { getElementById: (id) => (id === "alerts" ? box : (parts[id] ||= el())), addEventListener() {}, querySelector: el, querySelectorAll: (sel) => (sel === "[data-pending]" ? drawn : []), createElement: el, body: el(), activeElement: null };
// A search waits for typing to pause (TBL_SEARCH_MS); `typed()` is that pause.
const timers = [];
const typed = () => { for (const f of timers.splice(0)) f?.(); };
const ctx = vm.createContext({
  console,
  setTimeout: (f) => timers.push(f),
  clearTimeout: (i) => { timers[i - 1] = null; },
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  CSS: { escape: (s) => s },
  setInterval: () => 0,
  clearInterval() {},
  location: { pathname: "/", hash: "" },
  history: { replaceState() {} },
  fetch: async () => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => ({}), text: async () => "" }),
});
const settle = async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r)); };
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "select.js", "page.js", "alerts.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const alst = run("alst");

// hub_core::view as serialized.
const sh = (text, role = "note") => ({ role, text });
const runOf = (text, tone = "plain", href) => ({ text: sh(text), tone, ...(href ? { href } : {}) });
// A state tile, as hub_core::view::Tile::state sends one; no data carries no tone.
const stateOf = (name, word, tone, why, href) => ({ label: sh(name), value: sh(word), hue: "c-other", ...(tone ? { tone } : {}), sub: why ? [runOf(why, "dim")] : [], ...(href ? { href } : {}) });
const line = (...runs) => ({ kind: "line", runs });
const col = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
const view = (n, keys, states = [{ name: "all", n }]) => ({ q: "", state: "", sort: "", dir: "", total: n, shown: n, states, columns: keys.map(col), facets: [] });
const cols = (keys) => keys.map((key) => ({ key, name: key }));
const cell = (v, o = {}) => ({ v, ...o });
const head = (name, count, tone = "plain", says) => ({ name: sh(name, "title"), ...(count == null ? {} : { count: String(count) }), tone, ...(says ? { says: sh(says) } : {}), fold: { key: name.toLowerCase() } });
const ctl = (c, target = "", more = {}) => ({ ctl: c, target, ...more });

// A firing row: its cells as hub_core::alerts::page `firing_cells` writes them, keyed by `page::key`.
const FIRE = ["sev", "what", "project", "system", "source", "since", "owner", "state"];
const frow = (what, o = {}) => {
  const source = o.source || "sentinel", key = [source, what, o.place || ""].join("\x1f");
  return {
    key, cells: [cell(o.sev || "high", { tone: "bad" }), cell(what), cell(o.project || "-", { tone: "dim" }), cell("-", { tone: "dim" }), cell(source, { tone: "dim" }),
      cell("1h00m"), cell(o.owner || "-", o.href ? { href: o.href } : {}), cell(o.state || "no owner", { tone: "bad" })],
    go: { key: "sel", pick: key, how: "flip" },
  };
};
// A watch's row as `watch_cells` writes it: its name carries Recheck and Resolve, its quarantine
// cell its pause and quarantine with what the watch holds now.
const WATCH = ["name", "state", "severity", "project", "system", "since", "lastrun", "place", "quarantine"];
const wrow = (name, state = "TRIP", o = {}) => {
  const flags = { hold: { paused: !!o.paused, held: !!o.quarantine, can: o.can ?? state === "TRIP" } };
  const shown = o.paused ? `paused (was ${state})` : o.quarantine ? `${state}/Q` : state;
  const q = o.quarantine
    ? cell(`until ${o.quarantine.until} by ${o.quarantine.owner}`, { tone: "warn", more: [runOf(o.quarantine.why, "dim")], ctl: ctl("watch-hold", name, flags) })
    : cell("", { ctl: ctl("watch-hold", name, flags) });
  return { cells: [cell(name, { ctl: ctl("watch", name) }), cell(shown, { tone: state === "OK" ? "ok" : "bad" }), cell("normal", { tone: "dim" }), cell(o.project || "-", { tone: "dim" }),
    cell("-", { tone: "dim" }), cell("10:00"), cell("10:01"), cell("GitHub", { tone: "dim" }), q] };
};
const firingTable = (rows) => ({ kind: "table", pre: "", id: "al", hint: "search, or project:dotfiles", view: view(rows.length, FIRE, [{ name: "all", n: rows.length }, { name: "trip", n: 1 }]),
  cols: cols(FIRE), rows: rows.map(({ key, ...r }) => r), empty: sh(rows.length ? "No firing row matches." : "Nothing is firing.") });

// A body as agent-web's alerts.rs answers it: the tab's level and strip, then the page.
// `open` is the opened firing row: its key and the parts hub-core draws under the table.
function data(o = {}) {
  const firing = o.firing ?? [frow("playground-nightly", { project: "unity-core-playground", owner: "ar-9 fixing", href: "#queue/ar-9", state: "fixing" }), frow("dream", { sev: "normal", state: "error" })];
  const watches = o.watches ?? [wrow("playground-nightly"), wrow("dream", "ERROR", { can: false }), wrow("disk", "OK")];
  const sel = o.open && firing.find((r) => r.key === o.open.key);
  const ftable = firingTable(firing.map((r) => (r === sel ? { ...r, kind: "sel" } : r)));
  const pending = o.pending || 0;
  const page = o.page || [
    { id: "health", head: head("Health", 2, "bad"), parts: [{ kind: "tiles", tiles: [stateOf("agents", "ok", "ok", "3 live", "#sessions"), stateOf("k3s", "red", "bad", "", "#infra"), stateOf("ntfy", "no data", undefined, "timed out")] }, line(runOf("Read 10:00", "dim"))] },
    { id: "firing", head: head("Firing", firing.length, o.tone === "ok" ? "plain" : "bad", "1 trip, 1 error, 0 no owner, 0 alertmanager"), parts: [ftable, ...(sel ? o.open.parts : []), { kind: "keys", keys: "/ searches" }] },
    { id: "fixes", head: head("Fixes", 1, "plain", "1 open"), parts: [{ kind: "table", pre: "f", id: "al-f", hint: "search, or outcome:fixing", view: view(1, ["outcome", "row", "red", "project", "queued"]),
      cols: cols(["outcome", "row", "red", "project", "queued"]), rows: [{ cells: [cell("Came back", { tone: "bad" }), cell("ar-3", { href: "#tasks?q=id:=ar-3" }), cell("watch ar-3", { more: [runOf("item red-x-1124", "plain", "#queue/red-x-1124")] }), cell("-", { tone: "dim" }), cell("3h00m")] }] }] },
    { id: "watches", head: head("Watches", watches.length, "warn", o.watchesSays ?? "2 of 3 need a look"), parts: [{ kind: "ctl", ...ctl("sentinel") }, { kind: "table", pre: "w", id: "al-w", hint: "search, or severity:high", view: view(watches.length, WATCH), cols: cols(WATCH), rows: watches, empty: sh("No watch matches.") }] },
    { id: "history", head: head("History", 4, "plain", "pages in 7 days"), parts: [
      ...(pending ? [line(runOf(`${pending} page${pending === 1 ? "" : "s"} waiting for ntfy`, "warn"))] : []),
      { kind: "ctl", ...ctl("flush", "", { count: pending }) },
      ...(pending ? [{ kind: "table", pre: "p", id: "al-p", hint: "search, or priority:high", view: view(1, ["at", "priority", "title"]), cols: cols(["at", "priority", "title"]), rows: [{ cells: [cell("2026-11-30T20:01:02-08:00"), cell("high", { tone: "dim" }), cell("Sentinel: spend")] }] }] : []),
      { kind: "table", pre: "h", id: "al-h", hint: "search, or verb:tripped", view: view(1, ["when", "verb", "text"]), cols: cols(["when", "verb", "text"]), rows: [{ cells: [cell("10:00"), cell("tripped", { tone: "dim" }), cell("Sentinel: playground-nightly")] }] },
      line(runOf("+3 older on Log", "plain", "#log/actions")),
    ] },
  ];
  return { at: 1, tone: o.tone || "bad", counts: { firing: firing.length }, strip: o.strip || { firing: 2, fixes: 1, watches: 2 }, errors: o.errors || [], quarantine_hours: o.quarantine_hours || [4, 24, 72, 168], page };
}
// The read landed: query.js holds it (a write's patch edits that), the tab takes it and draws.
const show = (d, inner = "") => {
  run(`st.tab = 'alerts'; st.arg = ${JSON.stringify(inner)}`);
  ctx.__shown = d;
  run("querySet(alst.path(), __shown)");
  alst.take({ data: d, err: null, path: alst.path() });
  for (const k of Object.keys(run("alertsOpen"))) delete run("alertsOpen")[k];
  run("alst.render()");
  return box.innerHTML;
};
// A click on a page element that sets a view key (page.js viewClick).
const clickRow = (vk, vv, vhow = "flip") => fire("click", { target: { dataset: { vk, vv, vhow }, closest: (s) => (s === "[data-vk]" ? { dataset: { vk, vv, vhow } } : null) } });

test("the sections come in the layout's order, each in its inner tab, under the strip and the tab's head", () => {
  const h = show(data());
  const at = (k) => h.indexOf(`id="sec-${k}"`);
  const order = ["health", "firing", "fixes", "watches", "history"].map(at);
  assert.ok(order.every((i) => i >= 0), order.join(","));
  assert.deepEqual([...order].sort((a, b) => a - b), order);
  assert.ok(h.indexOf('class="seg fseg istrip kb-scroll"') < order[0], "the strip is the first row");
  assert.match(h, /<div class="kb-phead"><h2 class="sec bad">Alerts<\/h2><div class="kb-pact"><span class="cchip bad">firing<\/span><\/div><\/div>/, "the page head, hued by the tab's level, with its word");
  assert.match(h, /<h2 class="sec bad">Firing <span class="n">2<\/span><\/h2>/, "a head is its name and count in its tone");
  assert.match(h, /1 trip, 1 error, 0 no owner/, "and its says line");
  // Health is a row of tiles: each wears its state, one with a page opens it, and no data is grey.
  assert.match(h, /<div class="kb-tiles roomy"><a class="kb-tile" href="#sessions" title="3 live" data-tone="ok"><span class="tl">agents<\/span><span class="tv">ok<\/span><span class="ts1"><span class="muted">3 live<\/span><\/span><\/a>/);
  assert.match(h, /<a class="kb-tile" href="#infra" data-tone="bad"><span class="tl">k3s<\/span><span class="tv">red<\/span><\/a>/);
  assert.match(h, /<div class="kb-tile" style="--c:var\(--c-other\)"><span class="tl">ntfy<\/span><span class="tv">no data<\/span>/);
  // Health and Firing show; the rest wait behind the strip.
  assert.match(h, /<div data-in="firing"><details[^>]*id="sec-health"/);
  assert.match(h, /<div data-in="firing"><details[^>]*id="sec-firing"/);
  for (const k of ["fixes", "watches", "history"]) assert.match(h, new RegExp(`<div data-in="${k}" hidden><details[^>]*id="sec-${k}"`));
  assert.match(h, /data-itab="watches"[^>]*>Watches <span class="pill warn">2<\/span>/, "a label carries the strip's count");
  assert.match(h, /data-itab="history"[^>]*>History<\/button>/, "History none");
  // Firing's table is the tab's own: its bar, its state tiles, its rows, each one a click sets `sel` with.
  const firing = h.slice(order[1], order[2]);
  assert.match(firing, /<input id="al-q" data-tsearch/);
  assert.match(firing, /data-ts="trip"/);
  assert.match(firing, /<tr data-vk="sel" data-vv="sentinel\x1fplayground-nightly\x1f" data-vhow="flip" class="click">/);
  assert.match(firing, /<a href="#queue\/ar-9">ar-9 fixing<\/a>/, "the owner opens hub-core's queue link");
  assert.equal(h.split('id="al-q"').length, 2, "drawn once, not again by page.js");
  // A cell's runs and a linked line are drawn as sent.
  assert.match(h, /watch ar-3 <a href="#queue\/red-x-1124">item red-x-1124<\/a>/);
  assert.match(h, /<a href="#log\/actions">\+3 older on Log<\/a>/);
  assert.doesNotMatch(h, /\/ searches/, "keys are the terminal's");
});

test("an old #alerts/<section> link opens the inner tab holding it", () => {
  assert.equal(run("route('#alerts/watches').arg"), "watches");
  assert.equal(run("route('#alerts/history').arg"), "history");
  assert.equal(run("route('#alerts/firing').arg"), "firing");
  assert.equal(run("route('#infra/red').arg"), "firing");
  assert.equal(run("route('#infra/reds').arg"), "fixes");
  assert.equal(run("route('#alerts/health').arg"), "firing", "Health opens with Firing");
  assert.equal(run("route('#infra/health').section"), "health", "a moved name still scrolls to it");
  const h = show(data(), "history");
  assert.match(h, /<div data-in="history"><details[^>]*id="sec-history"/);
  assert.match(h, /<div data-in="firing" hidden><details[^>]*id="sec-health"/);
});

test("a firing row's click opens it by `sel` in the URL, which the server answers with its words under the table", async () => {
  const asked = [];
  const opened = { key: "sentinel\x1fplayground-nightly\x1f", parts: [line({ text: sh("playground-nightly"), tone: "head" }), line(runOf("What it checks", "dim"), runOf("the nightly on main")), line(runOf("PlayMode 2 failed", "dim"))] };
  ctx.fetch = async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => data({ open: opened }) }; };
  run("st.views.alerts = ''");
  show(data());
  assert.ok(!box.innerHTML.includes("PlayMode 2 failed"), "every row starts closed");
  clickRow("sel", "sentinel\x1fplayground-nightly\x1f");
  await settle();
  assert.deepEqual(asked, ["/api/alerts?sel=sentinel%1Fplayground-nightly%1F"]);
  assert.equal(run("st.views.alerts"), "sel=sentinel%1Fplayground-nightly%1F", "an opened row is a link");
  const h = show(data({ open: opened }));
  assert.match(h, /<tr data-vk="sel" data-vv="sentinel\x1fplayground-nightly\x1f" data-vhow="flip" class="sel click">/);
  assert.ok(h.indexOf("</table>") < h.indexOf("the nightly on main"), "its words come under the table");
  assert.match(h, /PlayMode 2 failed/);
  // The same row again shuts it.
  clickRow("sel", "sentinel\x1fplayground-nightly\x1f");
  await settle();
  assert.equal(asked.at(-1), "/api/alerts");
  assert.equal(run("st.views.alerts"), "");
});

test("a standing hold's opened row has Release, which runs hold-release after a confirm and stays busy until the page is read again", async () => {
  freshBars();
  const hold = frow("hold dispatch", { source: "hold", state: "firing" });
  const withHold = data({ firing: [hold], open: { key: hold.key, parts: [line({ text: sh("hold dispatch"), tone: "head" }), { kind: "ctl", ...ctl("hold-release", "dispatch") }] } });
  const KEY = "hold:dispatch", bar = () => run(`abInner("${KEY}")`);
  assert.doesNotMatch(show(data({ firing: [hold] })), /data-abn="hold-release"/, "a closed row carries no button");
  const held = () => show(withHold);
  assert.match(held(), /data-abar="hold:dispatch"><button class="btn sm" data-abn="hold-release"[^>]*>Release<\/button>/);
  // A write waits for reply(); a read of the list answers at once with what the server holds now.
  const asked = [], reads = [], was = ctx.fetch;
  let answer = null, server = withHold;
  const json = (status, body) => ({ ok: status === 200, status, statusText: "", headers: { get: () => "application/json" }, json: async () => body, text: async () => (typeof body === "string" ? body : "") });
  ctx.fetch = (url, init) => {
    if (!init?.method || init.method === "GET") { reads.push(url); return Promise.resolve(json(200, server)); }
    asked.push([url, JSON.parse(init.body)]); return new Promise((done) => { answer = done; });
  };
  const reply = (status, body) => answer(json(status, body));
  try {
    abPress(KEY, { abn: "hold-release" });
    assert.match(bar(), /Release the hold on dispatch\? What waited on it goes on\./);
    abPress(KEY, { abno: "" });
    await settle();
    assert.deepEqual(asked, [], "declined: nothing is posted");
    assert.match(bar(), /data-abn="hold-release"/, "and the button is back");
    abPress(KEY, { abn: "hold-release" });
    abPress(KEY, { abgo: "" });
    assert.match(bar(), /data-abgo[^>]* aria-busy="true"/, "pending in the click");
    assert.deepEqual(asked, [["/api/action/hold-release", { target: "dispatch", confirm: true }]]);
    assert.deepEqual(reads, [], "nothing is read before the write answers");
    server = data({ firing: [] });
    reply(200, { action: "hold-release", output: "" });
    await settle();
    assert.deepEqual(reads.map((u) => u.split("?")[0]), ["/api/alerts"], "the page is read again");
    assert.doesNotMatch(box.innerHTML, /data-abn="hold-release"/, "and the read has no hold row");
    // A refusal says why on the row, which the server still holds.
    server = withHold;
    held();
    abPress(KEY, { abn: "hold-release" });
    abPress(KEY, { abgo: "" });
    reply(409, "hold dispatch is not held");
    await settle();
    assert.match(held(), /data-abar="hold:dispatch">[\s\S]*Release \(dispatch\) failed\. [^<]*hold dispatch is not held/, "the row stays and the refusal says why");
  } finally { ctx.fetch = was; run("AB.rows = null"); }
});

test("a search in Watches or History asks the server with that table's own keys, beside the others", async () => {
  const asked = [];
  ctx.fetch = async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => data() }; };
  show(data(), "watches");
  run("st.views.alerts = 's=error'");
  const box = (tbl, v) => ({ type: "input", target: { value: v, dataset: { tsearch: "" }, closest: (sel) => (sel === "[data-tbl]" ? { dataset: { tbl } } : null) } });
  fire("input", box("w", "dotfiles"));
  typed();
  await new Promise((r) => setTimeout(r, 0));
  fire("input", box("h", "tripped"));
  typed();
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(asked, ["/api/alerts?s=error&wq=dotfiles", "/api/alerts?s=error&wq=dotfiles&hq=tripped"]);
  assert.equal(run("st.views.alerts"), "s=error&wq=dotfiles&hq=tripped", "a filtered view is a link");
  run("st.views.alerts = ''");
});

test("a read while Watches' search has focus repaints that table around it and redraws every other, Firing's included", () => {
  show(data(), "watches");
  box.innerHTML = "whole tab";
  const focus = { id: "al-w-q" };
  parts["al-tail"] = Object.assign(el(), { innerHTML: "tail with the search box", contains: (n) => n === focus });
  doc.activeElement = focus;
  alst.take({ data: data({ firing: [frow("newly-red")], watches: [wrow("disk", "OK")] }), err: null, path: alst.path() });
  run("alst.render()");
  assert.equal(box.innerHTML, "whole tab", "the tab is not redrawn around the search box");
  assert.equal(parts["al-tail"].innerHTML, "tail with the search box", "the part holding the box keeps it");
  assert.match(parts["al-body"].innerHTML, /newly-red/, "Firing is redrawn, never left stale");
  assert.match(parts["al-head"].innerHTML, /Health/, "the head above Firing is redrawn");
  assert.match(parts["al-w-body"].innerHTML, /disk/, "the table in use repaints its rows");
  assert.match(parts["al-h-body"].innerHTML, /tripped/, "History, beside it, redraws");
  // negative control: with focus elsewhere the read draws the whole tab
  doc.activeElement = null;
  run("alst.render()");
  assert.match(box.innerHTML, /newly-red/);
  delete parts["al-tail"];
});

test("a read while Firing's own search has focus repaints its rows around it and redraws the tables after it", () => {
  show(data(), "watches");
  box.innerHTML = "whole tab";
  doc.activeElement = { id: "al-q" };
  alst.take({ data: data({ firing: [frow("newly-red")], watches: [wrow("disk", "OK")] }), err: null, path: alst.path() });
  run("alst.render()");
  assert.equal(box.innerHTML, "whole tab", "the tab is not redrawn around the search box");
  assert.match(parts["al-body"].innerHTML, /newly-red/, "Firing's rows repaint");
  assert.match(parts["al-w-body"].innerHTML, /disk/, "Watches is redrawn, never left stale");
  doc.activeElement = null;
});

test("a page pick or a search in Fixes or the spooled pages asks the server by their own keys, beside the other keys", async () => {
  const asked = [];
  ctx.fetch = async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => data({ pending: 1 }) }; };
  show(data({ pending: 1 }), "fixes");
  run("st.views.alerts = 's=error'");
  const pg = { dataset: { tpg: "2" }, disabled: false };
  fire("click", { type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-tpg]" ? pg : sel === "[data-tbl]" ? { dataset: { tbl: "f" } } : null) } });
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(asked, ["/api/alerts?s=error&fpg=2"]);
  assert.equal(run("st.views.alerts"), "s=error&fpg=2");
  fire("input", { type: "input", target: { dataset: { tsearch: "" }, value: "priority:high", closest: (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "p" } } : null) } });
  typed();
  await new Promise((r) => setTimeout(r, 0));
  assert.equal(asked[1], "/api/alerts?s=error&fpg=2&pq=priority%3Ahigh");
  run("st.views.alerts = ''");
});

test("an error body with no page shows its error, not a blank tab", () => {
  const h = show({ errors: [sh("join panicked")] });
  assert.match(h, /<div class="kb-card err">join panicked<\/div>/);
});

// hub_core::action_table's rows as GET /api/action lists them (only what the page reads).
const prm = (name, required = false) => ({ name, required });
const ACTION_ROWS = [
  { name: "recheck", label: "Recheck", describe: "Probe the watch now.", confirm: "no", on: "watch", params: [prm("target")] },
  { name: "resolve", label: "Resolve", describe: "Count from the fix's merge.", confirm: "once", on: "watch", params: [prm("target", true), prm("pr", true)] },
  { name: "sentinel-run", label: "Run a pass", describe: "One Sentinel pass.", confirm: "once", on: "sentinel", params: [] },
  { name: "flush", label: "Resend now", describe: "Resend the spooled pages.", confirm: "no", on: "pager", params: [] },
  { name: "watch-pause", label: "Pause", describe: "Stop probing the watch.", confirm: "once", on: "watch", params: [prm("target", true)] },
  { name: "watch-resume", label: "Resume", describe: "Probe the watch again.", confirm: "no", on: "watch", params: [prm("target", true)] },
  { name: "hold-release", label: "Release", describe: "End the hold.", confirm: "once", on: "hold", params: [prm("target", true)] },
];
// The action bars start clean: nothing armed, typed or said from an earlier test.
const freshBars = () => {
  ctx.actionRowsSet = ACTION_ROWS;
  run("AB.rows = actionRowsSet; for (const o of [AB.armed, AB.vals, AB.msg, AB.bars]) for (const k of Object.keys(o)) delete o[k]");
};
// A press on bar `key`'s button, as actbar.js's click listener hands it over.
const abPress = (key, d) => run(`abPress(${JSON.stringify(key)}, ${JSON.stringify(d)})`);
const tick = () => new Promise((r) => setTimeout(r, 0));

test("Sentinel's and the pager's controls draw where the page marks them, each an actBar posting its confirm", async () => {
  freshBars();
  const nightly = "sentinel\x1fplayground-nightly\x1f";
  const opened = { key: nightly, parts: [{ kind: "ctl", ...ctl("watch", "playground-nightly", { pr: "Kblack0610-lab/.dotfiles#1170" }) }] };
  const page = data({ pending: 1 });
  const posted = [];
  ctx.fetch = async (url, o) => {
    if (o?.method === "POST") posted.push([url, JSON.parse(o.body)]);
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (o?.method === "POST" ? { output: "spend OK" } : page) };
  };
  let h = show(page);
  assert.match(h, /data-abar="alert:w:disk"><button class="btn sm" data-abn="recheck"[^>]*>Recheck<\/button> <button class="btn sm" data-abn="resolve"/, "each watch has its Recheck and Resolve");
  assert.match(h, /data-abar="alerts:sentinel"><button class="btn sm" data-abn="recheck"[^>]*>Recheck tripped<\/button> <button class="btn sm" data-abn="sentinel-run"/);
  assert.match(h, /1 page waiting for ntfy<\/span><\/div><div class="set-row"><span class="abar" data-abar="alerts:flush"><button class="btn sm" data-abn="flush"/);
  assert.match(h, /Sentinel: spend/);
  assert.doesNotMatch(show(data()), /data-abar="alerts:flush"/, "nothing waiting, no Resend");
  run('AB.msg["alerts:flush"] = { text: "Resend now: done.", out: "sent 1\\nsent 2" }');
  assert.match(show(data()), /Resend now: done\.<\/div><pre class="joblog">sent 1\nsent 2<\/pre>/, "the emptied spool keeps the run's output with its line breaks");
  run('delete AB.msg["alerts:flush"]');

  // Recheck asks nothing: one press posts it.
  show(page);
  abPress("alert:w:disk", { abn: "recheck" });
  await tick();
  assert.deepEqual(posted.shift(), ["/api/action/recheck", { target: "disk", confirm: true }]);

  // Run a pass asks once: the first press only asks, the Yes posts.
  abPress("alerts:sentinel", { abn: "sentinel-run" });
  assert.equal(posted.length, 0);
  assert.match(run('abInner("alerts:sentinel")'), /Run a pass\? This will One Sentinel pass\./);
  abPress("alerts:sentinel", { abgo: "" });
  await tick();
  assert.deepEqual(posted.shift(), ["/api/action/sentinel-run", { confirm: true }]);
  assert.match(run('abInner("alerts:sentinel")'), /<pre class="joblog">spend OK<\/pre>/, "a run's output keeps its line breaks in a pre");

  // A firing watch's Resolve fills the fix PR the page names; the Yes posts the PR typed or kept,
  // and the Watches table, which names none, does not take the draft away.
  show(data({ pending: 1, open: opened }));
  abPress("alert:f:playground-nightly", { abn: "resolve" });
  assert.equal(run('AB.vals["alert:f:playground-nightly"].pr'), "Kblack0610-lab/.dotfiles#1170");
  abPress("alert:f:playground-nightly", { abgo: "" });
  await tick();
  assert.deepEqual(posted.shift(), ["/api/action/resolve", { target: "playground-nightly", pr: "Kblack0610-lab/.dotfiles#1170", confirm: true }]);
  assert.equal(run('AB.armed["alert:f:playground-nightly"]'), undefined, "a sent Resolve closes its form");
  run("AB.rows = null");
});

test("a refused action shows the server's words under its control, and Cancel drops an ask", async () => {
  freshBars();
  ctx.fetch = async (url, o) => (o?.method === "POST"
    ? { ok: false, status: 400, statusText: "Bad Request", headers: { get: () => "text/plain" }, text: async () => "watch-companion-loop: no watch named gone" }
    : { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => data() });
  show(data());
  abPress("alert:w:disk", { abn: "recheck" });
  await tick();
  assert.match(run('AB.msg["alert:w:disk"].text'), /no watch named gone/);
  assert.equal(run('AB.msg["alert:w:disk"].err'), true);
  abPress("alerts:sentinel", { abn: "sentinel-run" });
  assert.equal(run('AB.armed["alerts:sentinel"].name'), "sentinel-run");
  abPress("alerts:sentinel", { abno: "" });
  assert.equal(run('AB.armed["alerts:sentinel"]'), undefined);
  // With the table unread, no control is drawn.
  run("AB.rows = null");
  assert.doesNotMatch(show(data()), /data-abn=/);
});

test("Resolve with no PR typed does not post: it says what to type and keeps the confirm open", async () => {
  freshBars();
  const posted = [];
  ctx.fetch = async (url, o) => {
    if (o?.method === "POST") posted.push([url, JSON.parse(o.body)]);
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => data() };
  };
  show(data());
  abPress("alert:w:disk", { abn: "resolve" });
  abPress("alert:w:disk", { abgo: "" });
  await tick();
  assert.deepEqual(posted, [], "nothing is posted");
  assert.equal(run('AB.armed["alert:w:disk"].name'), "resolve", "the confirm stays open");
  assert.match(run('AB.msg["alert:w:disk"].text'), /Type pr first/);
  // NEGATIVE CONTROL: a typed PR posts.
  run('AB.vals["alert:w:disk"] = { pr: "o/r#7" }');
  abPress("alert:w:disk", { abgo: "" });
  await tick();
  assert.deepEqual(posted, [["/api/action/resolve", { target: "disk", pr: "o/r#7", confirm: true }]]);
  run("AB.rows = null");
});

test("a failed read of the action table says so once in the head, where every button needs it; a good read takes it off", () => {
  run("AB.rows = null; AB.err = 'Could not read action (HTTP 502): gone'");
  const h = show(data());
  assert.equal((h.match(/Actions not read: Could not read action \(HTTP 502\): gone/g) || []).length, 1, "said once, never per row");
  assert.match(h.slice(0, h.indexOf('<div id="al-stale">')), /Actions not read/, "in the head, seen on every inner tab, not only over Watches");
  assert.doesNotMatch(h, /data-abn="recheck"/, "no button without its row");
  // NEGATIVE CONTROL: with the rows read, nothing is said.
  ctx.actionRowsSet = ACTION_ROWS;
  run("AB.rows = actionRowsSet; AB.err = null");
  assert.doesNotMatch(show(data()), /Actions not read/);
  run("AB.rows = null");
});

// A watch's pause (an actBar) and quarantine (posted to /api/alerts/{quarantine,unquarantine}): each row's last cell.
const pressW = (attrs) => {
  const b = { disabled: false, dataset: {}, hasAttribute: (k) => k in attrs };
  for (const [k, v] of Object.entries(attrs)) b.dataset[k.slice(5).replace(/-(.)/g, (_, c) => c.toUpperCase())] = v;
  fire("click", { target: { closest: (sel) => (sel.includes("[data-wk]") ? b : null), dataset: {} } });
};
const typeW = (field, value) => fire("input", { target: { dataset: { wf: field }, value, hasAttribute: () => false } });
const watchPosts = () => {
  const posted = [];
  ctx.fetch = async (url, o) => {
    if (o?.method === "POST") posted.push([url, JSON.parse(o.body)]);
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (o?.method === "POST" ? {} : data()) };
  };
  return posted;
};
const settleW = () => new Promise((r) => setTimeout(r, 0)).then(settle);

test("a watch's pause asks on its bar first and its resume does not, each posting its row with the watch's name", async () => {
  freshBars();
  const was = ctx.fetch, posted = watchPosts();
  try {
    const h = show(data({ watches: [wrow("disk"), wrow("lag", "OK", { paused: true })], watchesSays: "1 paused" }), "watches");
    assert.match(h, /paused \(was OK\)/, "a paused watch shows the state it froze at");
    assert.match(h, /1 paused/);
    assert.match(h, /data-abar="alw:lag"><button class="btn sm" data-abn="watch-resume"/);
    assert.match(h, /data-abar="alw:disk"><button class="btn sm" data-abn="watch-pause"/);
    abPress("alw:disk", { abn: "watch-pause" });
    await settleW();
    assert.deepEqual(posted, [], "the first click only asks");
    assert.match(run('abInner("alw:disk")'), /Pause\? This will Stop probing the watch\..*data-abgo[^>]*>Yes, pause</);
    abPress("alw:disk", { abgo: "" });
    await settleW();
    assert.deepEqual(posted.shift(), ["/api/action/watch-pause", { target: "disk", confirm: true }]);
    abPress("alw:lag", { abn: "watch-resume" });
    await settleW();
    assert.deepEqual(posted.shift(), ["/api/action/watch-resume", { target: "lag", confirm: true }]);
  } finally { ctx.fetch = was; run("AB.rows = null"); }
});

test("a red watch takes a quarantine with a span and a reason, a quarantined one ends it, and a blank reason posts nothing", async () => {
  run("Object.assign(alHold, { qopen: '', qHours: '24', qWhy: '', msg: {} })");
  const was = ctx.fetch, posted = watchPosts();
  try {
    const rows = [wrow("disk"), wrow("lag", "TRIP", { quarantine: { until: "Tue 1 Dec 14:30", owner: "human", why: "waits on the vendor" } }), wrow("ok-one", "OK")];
    let h = show(data({ watches: rows }), "watches");
    assert.equal(h.match(/data-wq="disk"/g).length, 1, "the red, unquarantined watch offers one");
    assert.doesNotMatch(h, /data-wq="ok-one"|data-wq="lag"/);
    assert.match(h, /until Tue 1 Dec 14:30 by human <span class="muted">waits on the vendor<\/span>/);
    assert.match(h, /TRIP\/Q/, "a quarantined red is marked");
    assert.match(h, /data-wk="unquarantine" data-wn="lag"/);
    pressW({ "data-wq": "disk" });
    h = box.innerHTML;
    assert.match(h, /<option value="168">7 days<\/option>/);
    assert.match(h, /data-wf="qWhy"/);
    // A blank reason is refused in place, the form left open.
    typeW("qWhy", "   ");
    pressW({ "data-wk": "quarantine", "data-wn": "disk" });
    await settleW();
    assert.deepEqual(posted, []);
    assert.match(box.innerHTML, /Say what the red waits on\./);
    assert.equal(run("alHold.qopen"), "disk");
    typeW("qHours", "72");
    typeW("qWhy", "  waits on the upstream fix ");
    pressW({ "data-wk": "quarantine", "data-wn": "disk" });
    await settleW();
    assert.deepEqual(posted.shift(), ["/api/alerts/quarantine", { name: "disk", hours: 72, why: "waits on the upstream fix" }]);
    assert.equal(run("alHold.qopen"), "", "the form closes once it was taken");
    pressW({ "data-wk": "unquarantine", "data-wn": "lag" });
    await settleW();
    assert.deepEqual(posted.shift(), ["/api/alerts/unquarantine", { name: "lag" }]);
  } finally { ctx.fetch = was; }
});

test("every old Settings link to the watches opens Alerts' Watches", () => {
  for (const old of ["watches", "settings-watches"]) assert.deepEqual([...run(`MOVED["settings/${old}"]`)], ["alerts", "watches"], old);
  assert.equal(run("route('#settings/watches').tab"), "alerts");
  assert.equal(run("route('#settings/watches').arg"), "watches");
});
