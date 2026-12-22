// Unit tests for the Alerts tab (.local/src/agent-web/static/alerts.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. What fires, its owner, the order and every count are
// hub_core::alerts, tested in Rust; this checks that the page draws them, each in its inner tab.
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
const doc = { getElementById: (id) => (id === "alerts" ? box : el()), addEventListener() {}, querySelector: el, querySelectorAll: (sel) => (sel === "[data-pending]" ? drawn : []), createElement: el, body: el(), activeElement: null };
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
  setInterval: () => 0,
  clearInterval() {},
  location: { pathname: "/", hash: "" },
  history: { replaceState() {} },
  fetch: async (url) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => rowRead(url) || {}, text: async () => "" }),
});
// The server's firing rows whole, the last `show`'s: the list sends them slim (alerts::FiringRow),
// and an opened row reads its own, /api/alerts/row (alerts::row).
let served = [];
function rowRead(url) {
  const [path, qs] = String(url).split("?");
  if (path !== "/api/alerts/row") return null;
  const q = new URLSearchParams(qs);
  return { at: NOW, row: served.find((a) => a.source === q.get("source") && a.what.text === q.get("what") && a.place === q.get("place")) || null };
}
const slim = ({ about, action, evidence, pages, ...a }) => ({ ...a, ...(pages?.length ? { alerts: pages.length } : {}), ...(pages?.length === 1 ? { page: pages[0].what } : {}) });
const settle = async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r)); };
// The open row's read in flight (alerts.js `alertFull`); the tab redraws in its own reaction,
// attached first, so the row is drawn once this resolves.
const rowLanded = () => Promise.resolve(run('QUERY.get("/api/alerts/row")?.fetching')).catch(() => {});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "alerts.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const alst = run("alst");

const NOW = Math.floor(Date.now() / 1e3);
const fix = (slug, outcome, o = {}) => ({ slug, red: `watch ${slug}`, outcome, level: { "came back": "bad", queued: "neutral", fixed: "ok", cancelled: "ok" }[outcome] || "ok", queued: new Date(Date.now() - 3 * 3600e3).toISOString(), pr: null, pr_url: null, ...o });
const openFixes = [fix("ar-3", "came back", { slug: "red-x-1124", row: "ar-3", pr: "Kblack0610-lab/.dotfiles#1170 988", pr_url: "https://github.com/Kblack0610-lab/.dotfiles/pull/1170", links: [
    { what: "row", text: { role: "sub", text: "ar-3" }, href: "#tasks?q=id:=ar-3" }, { what: "item", text: { role: "sub", text: "red-x-1124" }, href: "#queue/red-x-1124" },
    { what: "pr", text: { role: "sub", text: ".dotfiles#1170" }, href: "https://github.com/Kblack0610-lab/.dotfiles/pull/1170" }, { what: "ci", text: { role: "sub", text: "CI runs of Kblack0610-lab/.dotfiles#1170" }, href: "#infra/runs?bq=pr:=Kblack0610-lab%2F.dotfiles%231170" }] }),
    fix("ar-2", "queued", { pr: "986", links: [{ what: "item", text: { role: "sub", text: "ar-2" }, href: "#queue/ar-2" }] })];
const fixes = { open: [], settled: [], summary: "2 open: 1 came back, 1 queued | 1 fixed, 1 cancelled in 7d, fix p50 34m" };
// sev_level and state_level are hub-core's (`Alert::settle`): urgent and high are bad, a missing owner is bad, fixing and queued are warn.
// about and action are display::Shown on the wire (hub-core alerts.rs); the fixtures write their words.
const shownAlert = (a) => ({ ...a, about: { role: "note", text: a.about }, action: { role: "next", text: a.action } });
const alert = (what, o = {}) => shownAlert({ sev_level: ["urgent", "high"].includes(o.sev || "high") ? "bad" : "neutral", state_level: { error: "bad", "no owner": "bad", unfixed: "bad", fixing: "warn", queued: "warn" }[o.state || "no owner"] || "ok", sev: "high", what: { role: "note", text: what }, project: "", source: "sentinel", since: NOW - 3600, owner: "-", state: "no owner", about: "", place: "", action: "", evidence: "", ...o });
const col = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
const table = { q: "", state: "", sort: "", dir: "", total: 2, shown: 2, states: [{ name: "all", n: 2 }, { name: "trip", n: 1 }, { name: "error", n: 1 }, { name: "no owner", n: 1 }],
  columns: ["sev", "what", "project", "system", "source", "since", "owner", "state"].map(col), facets: [] };
const watch = (name, state) => ({ name, state, level: { TRIP: "bad", ERROR: "bad", OK: "ok" }[state] || "neutral", severity: "normal", since: NOW - 60, lastrun: NOW - 30, lasttrip: null, place: "GitHub", what: "", action: "", evidence: "" });
const firing = [
  alert("playground-nightly", { project: "unity-core-playground", owner: "ar-9 fixing", state: "fixing", slug: "ar-9", owner_href: "#queue/ar-9", about: "the nightly on main", place: "GitHub, unity", action: "read the run", evidence: "PlayMode 2 failed" }),
  alert("dream", { state: "error", sev: "normal" }),
];
const counts = { firing: 2, tripped: 1, errors: 1, no_owner: 0, fixes_open: 2, fixes_settled: 2, history: 1, history_older: 3, watches: 3, watches_tripped: 1, watches_error: 1, watches_ok: 1, watches_new: 0, alertmanager: 0, alertmanager_alerts: 0 };
const strip = { firing: 2, fixes: 2, watches: 2 };
// Watches' and History's summaries (hub_core::table over Watch and Action), each table's own.
const watchesTable = { q: "", state: "", sort: "", dir: "", total: 3, shown: 3,
  states: [{ name: "all", n: 3 }, { name: "trip", n: 1, tone: "bad" }, { name: "error", n: 1, tone: "bad" }, { name: "new", n: 0 }, { name: "ok", n: 1, tone: "ok" }],
  columns: ["name", "state", "severity", "project", "system", "since", "lastrun", "place", "quarantine"].map(col), facets: [] };
// Fixes' summary (hub_core::table over Red): it opens on the open ones; `settled` holds the rest.
const fixesTable = { q: "", state: "", sort: "", dir: "", total: 4, shown: 2, states: [{ name: "open", n: 2 }, { name: "settled", n: 2 }, { name: "all", n: 4 }],
  columns: ["outcome", "row", "red", "project", "queued"].map(col), facets: [] };
// The spooled pages' summary (hub_core::table over Pending).
const pendingTable = (n) => ({ q: "", state: "", sort: "", dir: "", total: n, shown: n, states: [{ name: "all", n }], columns: ["at", "priority", "title"].map(col), facets: [] });
const historyTable = { q: "", state: "", sort: "", dir: "", total: 1, shown: 1, states: [{ name: "all", n: 1 }, { name: "loud", n: 0 }, { name: "failed", n: 0 }],
  columns: ["when", "actor", "verb", "prio", "source", "text"].map(col), facets: [] };
const data = (o = {}) => ({
  at: NOW, tone: "bad", health: [{ name: "ci", tone: "ok" }, { name: "k3s", tone: "bad" }],
  rows: firing, table, fixes, history: [{ at: NOW - 600, actor: "sentinel", verb: "tripped", text: { role: "note", text: "Sentinel: playground-nightly" }, source: "agent-notify" }],
  watches: [watch("playground-nightly", "TRIP"), watch("dream", "ERROR"), watch("disk", "OK")], counts, strip, errors: [],
  fix_rows: openFixes, fixes_table: fixesTable, pending: [], pending_table: pendingTable(0),
  watches_table: watchesTable, history_table: historyTable, ...o,
});
const show = (d, inner = "") => { served = d.rows; d = { ...d, rows: d.rows.map(slim) }; run(`st.tab = 'alerts'; st.arg = ${JSON.stringify(inner)}`); Object.assign(alst, { data: d, err: null, sel: null }); ctx.__shown = d; run("querySet(alst.path(), __shown)"); for (const k of Object.keys(run("alertsOpen"))) delete run("alertsOpen")[k]; run("alst.render()"); return box.innerHTML; };

test("the sections come in the layout's order, each open: the strip, then one inner tab each, health with firing", () => {
  const h = show(data());
  const at = (k) => h.indexOf(`data-k="${k}" id="sec-${k}" open>`);
  const order = ["health", "firing", "fixes", "watches", "history"].map(at);
  assert.ok(order.every((i) => i >= 0), order.join(","));
  assert.deepEqual([...order].sort((a, b) => a - b), order);
  assert.ok(h.indexOf('class="seg fseg istrip kb-scroll"') < order[0], "the strip is the first row");
  assert.match(h, /cchip bad">firing<\/span>/);
  // Each fold's head is its title and count, toned by its own level; the state chips break the firing count down.
  assert.match(h, /<summary><h2 class="sec bad">Firing <span class="n">2<\/span><\/h2><\/summary>/);
  assert.match(h, /data-ts="trip"[^>]*><span class="tl">trip<\/span><span class="tv">1<\/span>/);
  assert.match(h, /<div class="kb-phead"><h2 class="sec bad">Alerts<\/h2><div class="kb-pact"><span class="cchip bad">firing<\/span><\/div><\/div>/, "the page head, hued by the tab's level, with the level chip");
  assert.match(show(data({ tone: "ok" })), /<summary><h2 class="sec">Firing <span class="n">2<\/span><\/h2>/);
  // Health and Firing show; the rest wait behind the strip.
  assert.match(h, /<div data-in="firing"><details class="sec-d" data-k="health" id="sec-health"/);
  assert.match(h, /<div data-in="firing"><details class="sec-d" data-k="firing" id="sec-firing"/);
  for (const k of ["fixes", "watches", "history"]) assert.match(h, new RegExp(`<div data-in="${k}" hidden><details class="sec-d" data-k="${k}" id="sec-${k}"`));
  // Each label carries the reader's count, History none.
  assert.match(h, /data-itab="firing"[^>]*>Firing <span class="pill warn">2<\/span>/);
  assert.match(h, /data-itab="watches"[^>]*>Watches <span class="pill warn">2<\/span>/);
  assert.match(h, /data-itab="history"[^>]*>History<\/button>/);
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
  assert.match(h, /<div data-in="history"><details class="sec-d" data-k="history" id="sec-history"/);
  assert.match(h, /<div data-in="firing" hidden><details class="sec-d" data-k="health" id="sec-health"/);
});

test("a rule firing in many places is one row with its count, and opens its alerts with their own text", async () => {
  const page = (img, sev) => alert(`CVEs in ${img}`, { source: "alertmanager", sev, state: "firing", place: `image=${img}`, about: `${img} has 3`, action: "routed to ntfy" });
  const rule = alert("HomelabCriticalVulnerability", { source: "alertmanager", state: "firing", about: "", action: "routed to ntfy", pages: [page("postgres", "high"), page("nginx", "normal")] });
  const c = { ...counts, firing: 1, alertmanager: 1, alertmanager_alerts: 2 };
  const h = show(data({ rows: [rule], counts: c }));
  assert.match(h, /<td class="wrap">HomelabCriticalVulnerability <span class="muted">\(2 alerts\)<\/span><\/td>/);
  assert.ok(!h.includes("image=nginx"), "its alerts start closed");
  const tr = { dataset: { key: "alertmanager|HomelabCriticalVulnerability|" } };
  fire("click", { target: { closest: (sel) => (sel === "tr.jr" ? tr : null), dataset: {} } });
  assert.match(box.innerHTML, /Reading\.\.\./, "its alerts are their own read");
  await rowLanded();
  const o = box.innerHTML;
  assert.ok(!o.includes("Reading..."), "read once opened");
  assert.match(o, /<b>What to do<\/b> routed to ntfy/);
  assert.ok(o.indexOf("image=postgres") < o.indexOf("image=nginx"), "the reader's order");
  assert.match(o, /<td class="wrap">CVEs in nginx<div class="muted">nginx has 3<\/div><\/td><td class="wrap muted">image=nginx<\/td>/);
  assert.ok(!o.includes("What it checks"), "the descriptions differ: none on the row");
  assert.equal(o.split("routed to ntfy").length, 2, "the shared action once, on the row");
});

test("a standing hold's row opens to Release, which runs the hold-release action for its resource after a confirm", async () => {
  const hold = alert("hold dispatch", { source: "hold", sev: "high", state: "firing", place: "~/.agent/holds/dispatch (by human)", about: "deploy", action: "release it" });
  const h = show(data({ rows: [hold], counts: { ...counts, firing: 1 } }));
  assert.ok(!h.includes("data-hrel"), "closed rows carry no button");
  const tr = { dataset: { key: "hold|hold dispatch|~/.agent/holds/dispatch (by human)" } };
  fire("click", { target: { closest: (sel) => (sel === "tr.jr" ? tr : null), dataset: {} } });
  assert.match(box.innerHTML, /<button class="btn sm" data-hrel="dispatch" data-pending="hold:dispatch">Release<\/button>/);
  const alertRow = alert("CVEs in nginx", { source: "alertmanager", state: "firing", place: "image=nginx", about: "x" });
  show(data({ rows: [alertRow], counts: { ...counts, firing: 1 } }));
  fire("click", { target: { closest: (sel) => (sel === "tr.jr" ? { dataset: { key: "alertmanager|CVEs in nginx|image=nginx" } } : null), dataset: {} } });
  assert.ok(!box.innerHTML.includes("data-hrel"), "only a hold has one");
  // The hold open again, its answer on query.js as a read leaves it (Release patches that), then
  // Release clicked through the tab's own listener.
  const withHold = data({ rows: [hold], counts: { ...counts, firing: 1 } });
  const held = () => { show(withHold); ctx.__d = withHold; run("querySet(alst.path(), __d)"); };
  held();
  fire("click", { target: { closest: (sel) => (sel === "tr.jr" ? tr : null), dataset: {} } });
  assert.match(box.innerHTML, /data-hrel="dispatch"/);
  // A write waits for reply(); a read of the list answers at once with what the server holds now.
  const asked = [], reads = [], was = { fetch: ctx.fetch, confirm: ctx.confirm };
  let answer = null, server = withHold;
  const json = (status, body) => ({ ok: status === 200, status, statusText: "", headers: { get: () => "application/json" }, json: async () => body, text: async () => (typeof body === "string" ? body : "") });
  ctx.fetch = (url, init) => {
    if (rowRead(url)) return Promise.resolve(json(200, rowRead(url)));
    if (!init?.method || init.method === "GET") { reads.push(url); return Promise.resolve(json(200, server)); }
    asked.push([url, init?.body]); return new Promise((done) => { answer = done; });
  };
  const reply = (status, body) => answer(json(status, body));
  const attrs = {};
  const btn = { dataset: { hrel: "dispatch", pending: "hold:dispatch" }, tagName: "BUTTON", disabled: false, getAttribute: (k) => attrs[k] ?? null, setAttribute: (k, v) => { attrs[k] = v; }, removeAttribute: (k) => { delete attrs[k]; }, insertAdjacentHTML() {}, querySelector: () => null };
  drawn.push(btn);
  const click = () => fire("click", { target: { closest: (sel) => (sel === "[data-hrel]" ? btn : null), dataset: {} } });
  ctx.confirm = () => false;
  click();
  await settle();
  assert.deepEqual(asked, [], "declined: nothing is posted");
  ctx.confirm = () => true;
  click();
  assert.equal(attrs["aria-busy"], "true", "pending in the click");
  assert.ok(btn.disabled, "the button is disabled while the write runs");
  assert.ok(!box.innerHTML.includes("data-hrel"), "the hold's row leaves the table before the action answers");
  assert.equal(withHold.rows.length, 1, "on a copy: the answer read keeps its row");
  assert.deepEqual(asked, [["/api/action/hold-release", JSON.stringify({ target: "dispatch", confirm: true })]]);
  assert.deepEqual(reads, [], "nothing is read before the write answers");
  server = data({ rows: [], counts: { ...counts, firing: 0 } });
  reply(200, { action: "hold-release", output: "" });
  await settle();
  assert.deepEqual(reads.map((u) => u.split("?")[0]), ["/api/alerts"], "the list is read again, behind");
  assert.ok(!box.innerHTML.includes("data-hrel"), "and the read agrees");
  assert.ok(!btn.disabled && !attrs["aria-busy"], "the button is free once it answers");
  // A refusal puts the row back and says why under it; the read after it still has the row.
  server = withHold;
  held();
  fire("click", { target: { closest: (sel) => (sel === "tr.jr" ? tr : null), dataset: {} } });
  click();
  assert.ok(!box.innerHTML.includes("data-hrel"), "gone in the click again");
  reply(409, "hold dispatch is not held");
  await settle();
  assert.match(box.innerHTML, /data-hrel="dispatch"/, "the row is back");
  assert.match(box.innerHTML, /hold dispatch is not held/, "and the refusal says why");
  Object.assign(ctx, { fetch: was.fetch, confirm: was.confirm });
});

test("a rule firing in one place keeps its row and names its alert's summary", () => {
  const one = alert("CVEs in nginx", { source: "alertmanager", state: "firing", place: "image=nginx", about: "nginx has 3" });
  const rule = alert("HomelabCriticalVulnerability", { source: "alertmanager", state: "firing", about: "nginx has 3", pages: [one] });
  const h = show(data({ rows: [rule], counts: { ...counts, firing: 1, alertmanager: 1, alertmanager_alerts: 1 } }));
  assert.doesNotMatch(h, /\(1 alerts?\)/, "rows and alerts agree: no second count");
  assert.match(h, /<td class="wrap">HomelabCriticalVulnerability <span class="muted">CVEs in nginx<\/span><\/td>/);
});

test("a firing row names its project, a fleet-wide one a dash, and the watches list carries it too", () => {
  const h = show(data({ watches: [{ ...watch("playground-nightly", "TRIP"), project: "unity-core-playground" }, watch("disk", "OK")] }));
  assert.match(h, /<td class="wrap">playground-nightly<\/td><td class="muted">unity-core-playground<\/td><td class="muted">-<\/td><td class="muted">sentinel<\/td>/);
  assert.match(h, /<td class="wrap">dream<\/td><td class="muted">-<\/td><td class="muted">-<\/td><td class="muted">sentinel<\/td>/);
  assert.match(h, /<td>playground-nightly<\/td><td><span class="cchip state bad">TRIP<\/span><\/td><td class="muted">normal<\/td><td class="muted">unity-core-playground<\/td>/);
});

test("health names every domain, the red first, and lists no component row", () => {
  const h = show(data());
  assert.ok(h.indexOf("k3s red") < h.indexOf("ci ok"), h);
  assert.match(h, /<h2 class="sec bad">Health <span class="n">2<\/span><\/h2>/, "a red domain tones the head");
  assert.match(show(data({ health: [{ name: "ci", tone: "ok" }] })), /<h2 class="sec">Health <span class="n">1<\/span><\/h2>/);
  const read = new RegExp(`<div class="cline"><b>read</b> ${run(`clock(${NOW} * 1e3)`)}</div></div>`);
  assert.match(h, read, "when it was read is a fact in Health's box");
  assert.ok(!h.includes("k3s/nodes"), "the domain chip says it; a component row repeated it");
  const none = show(data({ health: [] }));
  assert.match(none, /No health: Prometheus did not answer\./);
  assert.match(none, /<h2 class="sec">Health<\/h2>/);
  assert.match(none, read, "the read time stays with no health");
});

test("health opens on one line each for ntfy, agents and ci, each its level and why, above the other domains' chips", () => {
  const why = (text) => ({ role: "sub", text });
  const pulse = [
    { name: "ntfy", level: "red", tone: "bad", why: why("2 pages waiting, oldest 20m") },
    { name: "agents", level: "warn", tone: "warn", why: why("7 open, 2 stalled") },
    { name: "ci", level: "ok", tone: "ok", why: why("no red runs") },
  ];
  const h = show(data({ pulse, health: [{ name: "ci", tone: "ok" }, { name: "k3s", tone: "ok" }] }));
  const health = h.slice(h.indexOf('id="sec-health"'), h.indexOf('id="sec-firing"'));
  for (const name of ["ntfy", "agents", "ci"]) {
    assert.equal(health.split(`data-pulse="${name}"`).length - 1, 1, `one ${name} line: ${health}`);
  }
  assert.match(health, /data-pulse="ntfy"><span class="cchip bad">ntfy red<\/span> <span class="muted"[^>]*>2 pages waiting, oldest 20m<\/span>/);
  assert.match(health, /<span class="cchip warn">agents warn<\/span> <span class="muted"[^>]*>7 open, 2 stalled<\/span>/);
  assert.match(health, /<span class="cchip ok">ci ok<\/span> <span class="muted"[^>]*>no red runs<\/span>/);
  assert.ok(health.indexOf('data-pulse="ci"') < health.indexOf("k3s ok</span></div><div class=\"cline\"><b>read"), "the lines come above the chips");
  assert.match(h, /<h2 class="sec bad">Health <span class="n">2<\/span><\/h2>/, "a red line tones the head though every chip is green");
  const none = show(data({ pulse: [{ name: "ntfy", level: "nodata", tone: "neutral", why: why("agent-notify pending: timed out") }], health: [] }));
  assert.match(none, /data-pulse="ntfy"><span class="cchip ">ntfy no data<\/span>/, "no data, never ok, even with Prometheus down");
  assert.match(none, /<h2 class="sec">Health<\/h2>/, "a no data line is a fact in the box, not an amber head");
  assert.match(none, /No health: Prometheus did not answer\./);
});

test("a domain with its own line has no second chip under it, and still counts", () => {
  const why = { role: "sub", text: "" };
  const pulse = [{ name: "agents", level: "warn", tone: "warn", why }, { name: "ci", level: "red", tone: "bad", why }];
  const own = [{ name: "agents", tone: "warn" }, { name: "ci", tone: "warn" }];
  const box = (health) => {
    const h = show(data({ pulse, health }));
    return h.slice(h.indexOf('id="sec-health"'), h.indexOf('id="sec-firing"'));
  };
  const times = (h, s) => h.split(s).length - 1;
  const h = box([...own, { name: "k3s", tone: "ok" }]);
  assert.equal(times(h, "ci red"), 1, h);
  assert.equal(times(h, "ci warn"), 0, h);
  assert.equal(times(h, "agents warn"), 1, h);
  assert.equal(times(h, "k3s ok"), 1, h);
  assert.match(h, /<h2 class="sec bad">Health <span class="n">3<\/span><\/h2>/, "the count is every domain, the head the worst tone");
  assert.ok(!box(own).includes('<div class="cline"></div>'), "no empty row when every domain has a line");
});

test("a firing row shows its owner as a link to its queue item, and opens what the watch says", async () => {
  show(data());
  assert.match(box.innerHTML, /<a href="#queue\/ar-9">ar-9 fixing<\/a>/, "the owner opens hub-core's queue link, built by no JS");
  assert.match(box.innerHTML, /<span class="cchip state bad">Error<\/span>/);
  assert.ok(!box.innerHTML.includes("PlayMode 2 failed"), "the detail starts closed");
  const tr = { dataset: { key: "sentinel|playground-nightly|GitHub, unity" } };
  fire("click", { target: { closest: (sel) => (sel === "tr.jr" ? tr : null), dataset: {} } });
  assert.ok(!box.innerHTML.includes("PlayMode 2 failed"), "the list did not send the words");
  await rowLanded();
  const h = box.innerHTML;
  assert.match(h, /<b>What it checks<\/b> the nightly on main/);
  assert.match(h, /<b>Where<\/b> GitHub, unity/);
  assert.match(h, /<b>What to do<\/b> read the run/);
  assert.match(h, /<pre class="joblog">PlayMode 2 failed<\/pre>/);
  // The next list read re-reads the open row, and its words stay on while that read runs.
  alst.data = { ...alst.data, at: NOW + 60 };
  run("alst.render()");
  assert.match(box.innerHTML, /<pre class="joblog">PlayMode 2 failed<\/pre>/, "no flash of Reading...");
  assert.ok(!box.innerHTML.includes("Reading..."));
  await rowLanded();
});

test("a source that failed is an error line, and nothing firing says so", () => {
  const h = show(data({ tone: "neutral", rows: [], table: { ...table, total: 0, shown: 0 }, errors: ["watches: no such dir"] }));
  assert.match(h, /<div class="kb-card err">watches: no such dir<\/div>/);
  assert.match(h, /Nothing is firing\./);
  assert.match(h, /cchip ">no data<\/span>/);
});

test("fixes: a table of the open ones, each leading with its outcome and ticket, then red, run, PR, CI and age", () => {
  const h = show(data(), "fixes");
  assert.match(h, /<h2 class="sec">Fixes <span class="n">2<\/span><\/h2>/);
  const part = h.slice(h.indexOf('id="sec-fixes"'), h.indexOf('id="sec-watches"'));
  assert.match(part, /<div data-tbl="f">.*id="al-f-q"/s, "its own search, in the block its keys belong to");
  assert.match(part, /data-ts="settled"/, "the settled ones are a tile, no fold");
  assert.ok(part.indexOf("Came back") < part.indexOf("Queued"), "the server's order is kept");
  assert.match(part, /Came back<\/span><\/td><td><a class="tl" href="#tasks\?q=id:=ar-3">ar-3<\/a><\/td><td class="wrap">watch ar-3</, "the ticket leads");
  assert.match(part, /item <a class="tl" href="#queue\/red-x-1124">red-x-1124<\/a>/);
  assert.match(part, /pr <a class="tl" href="https:\/\/github.com\/Kblack0610-lab\/.dotfiles\/pull\/1170"[^>]*>.dotfiles#1170<\/a>/);
  assert.match(part, /<a class="tl" href="#infra\/runs\?bq=pr:=[^"]+">CI runs of Kblack0610-lab\/.dotfiles#1170<\/a>/);
  assert.equal(part.match(/#tasks\?/g).length, 1, "a fix with no row draws no ticket link");
  assert.match(part, /CI runs of Kblack0610-lab\/.dotfiles#1170<\/a><\/span><span class="by">PR 988<\/span>/, "a bare PR beside a linked one keeps its label");
  assert.match(part, /<span class="by">PR 986<\/span>/, "a PR with no repo is text, not a link");
  assert.match(part, /<td class="n">3h00m<\/td>/);
  assert.doesNotMatch(part, /fixes-settled/);
});

test("fixes: a failed read says so, never an empty list; a view that keeps none says which; the page sent draws its pager", () => {
  const failed = show(data({ fix_rows: [], fixes_table: { ...fixesTable, total: 0, shown: 0 }, errors: [{ role: "note", text: "fleet-bench reds: exit 1" }] }), "fixes");
  assert.match(failed, /<h2 class="sec bad">Fixes<\/h2><\/summary><div class="kb-card err">not read: the fixes\.<\/div>/);
  assert.ok(!failed.includes("No red was queued"));
  assert.match(show(data({ fix_rows: [], fixes_table: { ...fixesTable, total: 0, shown: 0 } }), "fixes"), /No red was queued as a fix this week\./);
  assert.match(show(data({ fix_rows: [], fixes_table: { ...fixesTable, shown: 0 } }), "fixes"), /No fix is open\./);
  assert.match(show(data({ fix_rows: [], fixes_table: { ...fixesTable, shown: 0, q: "project:x" } }), "fixes"), /No fix matches\./);
  // Page 2 of 2 of 53 open: the head counts every open fix, the rows are the page.
  const sent = Array.from({ length: 3 }, (_, i) => fix(`ar-${50 + i}`, "queued"));
  const many = show(data({ fix_rows: sent, counts: { ...counts, fixes_open: 53 }, fixes_table: { ...fixesTable, total: 53, shown: 53, pager: { page: 2, pages: 2, per: 50 } } }), "fixes");
  const part = many.slice(many.indexOf('id="sec-fixes"'), many.indexOf('id="sec-watches"'));
  assert.equal(part.match(/Queued/g).length, 3);
  assert.match(part, /Fixes <span class="n">53<\/span>/);
  assert.match(part, /<nav class="tpager".*rows 51-53 of 53<\/span><\/nav>/s);
  // Negative control: a list on one page draws no pager.
  assert.doesNotMatch(show(data(), "fixes"), /tpager/);
});

test("history counts the older pages and sends them to Log", () => {
  const h = show(data());
  assert.match(h, /<h2 class="sec">History <span class="n">4<\/span><\/h2>/);
  assert.match(h, /\+3 older on <a href="#log\/actions">Log<\/a>/);
});

test("watches open on their inner tab with nothing tripped, no count on the label, and a fold the reader set stays", () => {
  // The head is the title and every watch; one line says how many of them the tab's badge counts, and
  // the tiles say how many tripped and failed, so no line repeats those.
  const h0 = show(data());
  assert.match(h0, /<h2 class="sec warn">Watches <span class="n">3<\/span><\/h2><\/summary><div class="muted">2 of 3 need a look: tripped, failing or new \(the tab's badge\)<\/div>/);
  assert.doesNotMatch(h0, /1 tripped, 1 error/);
  const quiet = data({ counts: { ...counts, watches_tripped: 0, watches_error: 0 }, strip: { ...strip, watches: 0 } });
  const h = show(quiet, "watches");
  assert.doesNotMatch(h, /need a look: tripped/, "no badge, no line about it");
  assert.match(h, /data-k="watches" id="sec-watches" open>/);
  assert.match(h, /data-itab="watches"[^>]*>Watches<\/button>/);
  run("alertsOpen.watches = false; alst.render()");
  assert.match(box.innerHTML, /data-k="watches" id="sec-watches"><summary>/);
});

// One inner tab's section of the page.
const section = (h, k, next) => h.slice(h.indexOf(`id="sec-${k}"`), next ? h.indexOf(`<div data-in="${next}"`) : undefined);

test("watches are a shared table: state tiles in their hue, a search bar on the rows, every watch in the reader's order", () => {
  const sec = section(show(data(), "watches"), "watches", "history");
  assert.match(sec, /<div class="kb-tiles stiles kb-scroll"><button class="kb-tile" data-tone="bad" data-ts="trip"><span class="tl">trip<\/span><span class="tv">1<\/span><\/button>/);
  assert.match(sec, /<button class="kb-tile" data-tone="ok" data-ts="ok"><span class="tl">ok<\/span><span class="tv">1<\/span>/);
  assert.match(sec, /<button class="kb-tile zero" data-ts="new">/, "a state no watch is in is plain");
  assert.match(sec, /<div class="tqbar"><input id="al-w-q" data-tsearch/);
  assert.ok(sec.indexOf("tqbar") < sec.indexOf("<table"), "the bar sits on top of the table");
  const at = ["playground-nightly", "dream", "disk"].map((n) => sec.indexOf(`<td>${n}</td>`));
  assert.ok(at.every((i) => i >= 0) && at[0] < at[1] && at[1] < at[2], at.join(","));
  // The ok fold is gone: the OK tile filters to them.
  assert.doesNotMatch(sec, /watches-ok|\+1 ok/);
  const none = section(show(data({ watches: [], watches_table: { ...watchesTable, total: 3, shown: 0 } }), "watches"), "watches", "history");
  assert.match(none, /No watch matches\./);
  assert.match(section(show(data({ watches: [], watches_table: { ...watchesTable, total: 0, shown: 0 } }), "watches"), "watches", "history"), /No watch defined\./);
});

test("history is a shared table with its own search bar, and still sends the older pages to Log", () => {
  const sec = section(show(data(), "history"), "history");
  assert.match(sec, /<div data-tbl="h">/);
  assert.match(sec, /<div class="tqbar"><input id="al-h-q" data-tsearch/);
  assert.match(sec, /<td class="wrap">Sentinel: playground-nightly<\/td>/);
  assert.match(sec, /\+3 older on <a href="#log\/actions">Log<\/a>/);
  assert.match(section(show(data({ history: [], history_table: { ...historyTable, total: 1, shown: 0 } }), "history"), "history"), /No page matches\./);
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

test("a page pick or a search in Fixes or the spooled pages asks the server by their own keys, beside the other keys", async () => {
  const asked = [];
  ctx.fetch = async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => data() }; };
  show(data(), "fixes");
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

test("an error body with no counts shows its error, not a blank tab", () => {
  const h = show({ rows: [], errors: ["join panicked"] });
  assert.match(h, /<div class="kb-card err">join panicked<\/div>/);
});

// hub_core::action_table's rows as GET /api/action lists them (only what the page reads).
const ACTION_ROWS = [
  { name: "recheck", label: "Recheck", describe: "Probe the watch now.", confirm: "no", on: "watch" },
  { name: "resolve", label: "Resolve", describe: "Count from the fix's merge.", confirm: "once", on: "watch" },
  { name: "sentinel-run", label: "Run a pass", describe: "One Sentinel pass.", confirm: "once", on: "sentinel" },
  { name: "flush", label: "Resend now", describe: "Resend the spooled pages.", confirm: "no", on: "pager" },
];
// A click on the element `b` carries: its data-* as attributes and dataset, as the browser builds them.
const press = (attrs) => {
  const b = { disabled: false, dataset: {}, hasAttribute: (k) => k in attrs };
  for (const [k, v] of Object.entries(attrs)) b.dataset[k.slice(5).replace(/-(.)/g, (_, c) => c.toUpperCase())] = v;
  fire("click", { target: { closest: (sel) => (sel.includes("[data-act]") ? b : null), dataset: {} } });
};

test("Sentinel's and the pager's controls are the table's rows, each posted with its confirm after the asks it words", async () => {
  ctx.actionRowsSet = ACTION_ROWS;
  run("AB.rows = actionRowsSet; for (const k of Object.keys(alAct.msg)) delete alAct.msg[k]");
  const pending = [{ at: "2026-11-30T20:01:02-08:00", priority: "high", title: { role: "title", text: "Sentinel: spend" } }];
  const mine = [alert("playground-nightly", { pr_url: "https://github.com/Kblack0610-lab/.dotfiles/pull/1170" })];
  const page = data({ pending, pending_table: pendingTable(1), firing: mine, rows: mine });
  // Each run refreshes the page, so the read answers with the same alerts.
  const posted = [];
  ctx.fetch = async (url, o) => {
    if (o?.method === "POST") posted.push([url, JSON.parse(o.body)]);
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (o?.method === "POST" ? { output: "spend OK" } : page) };
  };
  let h = show(page);
  assert.match(h, /data-act="recheck" data-at="disk"/, "each watch has its Recheck");
  assert.match(h, /data-al-open="w:disk" data-pr="">Resolve</, "and its Resolve, which opens a form");
  assert.match(h, /Recheck tripped<\/button>/);
  assert.match(h, /data-act="sentinel-run" data-at=""/);
  assert.match(h, /1 page waiting for ntfy<\/span> <button class="btn sm" data-act="flush"/);
  assert.match(h, /Sentinel: spend/);

  // Recheck asks nothing: one click posts it.
  press({ "data-act": "recheck", "data-at": "disk" });
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(posted.shift(), ["/api/action/recheck", { target: "disk" }]);

  // Run a pass asks once: the first click only asks.
  press({ "data-act": "sentinel-run", "data-at": "" });
  assert.equal(posted.length, 0);
  h = box.innerHTML;
  assert.match(h, /Sure\? <span class="muted">One Sentinel pass.<\/span>/);
  press({ "data-act": "sentinel-run", "data-at": "" });
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(posted.shift(), ["/api/action/sentinel-run", { confirm: true }]);

  // A firing watch's Resolve fills the fix PR it knows; the form posts the PR typed or kept.
  run("alst.sel = alertKey(alst.data.rows[0])");
  run("alst.render()");
  assert.match(box.innerHTML, /data-al-open="f:playground-nightly" data-pr="Kblack0610-lab\/.dotfiles#1170"/);
  press({ "data-al-open": "f:playground-nightly", "data-pr": "Kblack0610-lab/.dotfiles#1170" });
  assert.match(box.innerHTML, /data-al-pr value="Kblack0610-lab\/.dotfiles#1170"/);
  assert.equal(box.innerHTML.match(/data-al-pr /g).length, 1, "Watches draws no second form for the same watch");
  press({ "data-act": "resolve", "data-at": "playground-nightly" });
  press({ "data-act": "resolve", "data-at": "playground-nightly" });
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(posted.shift(), ["/api/action/resolve", { target: "playground-nightly", pr: "Kblack0610-lab/.dotfiles#1170", confirm: true }]);
  assert.equal(run("alAct.open"), "", "a sent Resolve closes its form");
  run("alst.sel = null; AB.rows = null");
});

test("a refused action shows the server's words under its control, and Keep it drops an ask", async () => {
  ctx.actionRowsSet = ACTION_ROWS;
  run("AB.rows = actionRowsSet; for (const k of Object.keys(alAct.msg)) delete alAct.msg[k]");
  ctx.fetch = async (url, o) => (o?.method === "POST"
    ? { ok: false, status: 400, statusText: "Bad Request", headers: { get: () => "text/plain" }, text: async () => "watch-companion-loop: no watch named gone" }
    : { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => data() });
  show(data());
  press({ "data-act": "recheck", "data-at": "disk" });
  await new Promise((r) => setTimeout(r, 0));
  assert.match(run("alAct.msg['recheck:disk'].text"), /no watch named gone/);
  press({ "data-act": "sentinel-run", "data-at": "" });
  assert.equal(run("alAct.ask"), "sentinel-run:");
  press({ "data-al-keep": "" });
  assert.equal(run("alAct.ask"), "");
  // With the table unread, no control is drawn.
  run("AB.rows = null");
  assert.doesNotMatch(show(data()), /data-act=/);
});

test("Resolve with no PR typed neither asks nor posts: it says what to give and keeps the form open", async () => {
  ctx.actionRowsSet = ACTION_ROWS;
  run("AB.rows = actionRowsSet; for (const k of Object.keys(alAct.msg)) delete alAct.msg[k]");
  const posted = [];
  ctx.fetch = async (url, o) => {
    if (o?.method === "POST") posted.push([url, JSON.parse(o.body)]);
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => data() };
  };
  show(data());
  press({ "data-al-open": "w:disk", "data-pr": "" });
  run("alAct.pr = '   '");
  press({ "data-act": "resolve", "data-at": "disk" });
  assert.equal(run("alAct.ask"), "", "a blank PR is refused before the ask");
  press({ "data-act": "resolve", "data-at": "disk" });
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(posted, [], "nothing is posted");
  assert.equal(run("alAct.open"), "w:disk", "the form stays open");
  assert.match(run("alAct.msg['resolve:disk'].text"), /owner\/repo#N/);
  assert.match(box.innerHTML, /class="err">Give the merged fix PR as owner\/repo#N\./);
  // NEGATIVE CONTROL: a typed PR asks, then posts.
  run("alAct.pr = 'o/r#7'");
  press({ "data-act": "resolve", "data-at": "disk" });
  press({ "data-act": "resolve", "data-at": "disk" });
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(posted, [["/api/action/resolve", { target: "disk", pr: "o/r#7", confirm: true }]]);
  run("AB.rows = null; alAct.open = ''; alAct.pr = ''");
});

test("a failed read of the action table says so once in the head, where every button needs it; a good read takes it off", () => {
  const mine = [alert("playground-nightly")];
  run("AB.rows = null; AB.err = 'Could not read action (HTTP 502): gone'");
  const h = show(data({ firing: mine, rows: mine }));
  assert.equal((h.match(/Actions not read: Could not read action \(HTTP 502\): gone/g) || []).length, 1, "said once, never per row");
  assert.match(h.slice(0, h.indexOf('<div id="al-stale">')), /Actions not read/, "in the head, seen on every inner tab, not only over Watches");
  assert.doesNotMatch(h, /data-act="recheck"/, "no button without its row");
  // NEGATIVE CONTROL: with the rows read, nothing is said.
  ctx.actionRowsSet = ACTION_ROWS;
  run("AB.rows = actionRowsSet; AB.err = null");
  assert.doesNotMatch(show(data({ firing: mine, rows: mine })), /Actions not read/);
  run("AB.rows = null");
});

// A watch's pause and quarantine (moved from Settings' Watches, 2026-12-18): each row's last cell,
// posted to /api/alerts/{watch,quarantine,unquarantine}.
const pressW = (attrs) => {
  const b = { disabled: false, dataset: {}, hasAttribute: (k) => k in attrs };
  for (const [k, v] of Object.entries(attrs)) b.dataset[k.slice(5).replace(/-(.)/g, (_, c) => c.toUpperCase())] = v;
  fire("click", { target: { closest: (sel) => (sel.includes("[data-wk]") ? b : null), dataset: {} } });
};
const typeW = (field, value) => fire("input", { target: { dataset: { wf: field }, value, hasAttribute: () => false } });
const held = (name, o = {}) => ({ ...watch(name, "TRIP"), paused: false, quarantine: null, can_quarantine: true, ...o });
const watchPosts = () => {
  const posted = [];
  ctx.fetch = async (url, o) => {
    if (o?.method === "POST") posted.push([url, JSON.parse(o.body)]);
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => (o?.method === "POST" ? {} : data()) };
  };
  return posted;
};
const settleW = () => new Promise((r) => setTimeout(r, 0)).then(settle);

test("a watch's pause asks first and its resume does not, each posting the name and the state wanted", async () => {
  run("Object.assign(alHold, { qopen: '', qHours: '24', qWhy: '', ask: '', msg: {} })");
  const was = ctx.fetch, posted = watchPosts();
  try {
    let h = show(data({ watches: [held("disk"), held("lag", { state: "OK", level: "ok", paused: true, can_quarantine: false })], counts: { ...counts, watches_paused: 1 } }), "watches");
    assert.match(h, /paused \(was OK\)/i, "a paused watch shows the state it froze at");
    assert.match(h, /1 paused/);
    assert.match(h, /data-wk="resume" data-wn="lag"/);
    pressW({ "data-wk": "pause", "data-wn": "disk" });
    assert.deepEqual(posted, [], "the first click only asks");
    assert.match(box.innerHTML, /Sure\? <button class="btn sm primary" data-wk="pause" data-wn="disk" data-yes>/);
    pressW({ "data-wk": "pause", "data-wn": "disk", "data-yes": "" });
    await settleW();
    assert.deepEqual(posted.shift(), ["/api/alerts/watch", { name: "disk", paused: true }]);
    pressW({ "data-wk": "resume", "data-wn": "lag" });
    await settleW();
    assert.deepEqual(posted.shift(), ["/api/alerts/watch", { name: "lag", paused: false }]);
  } finally { ctx.fetch = was; }
});

test("a red watch takes a quarantine with a span and a reason, a quarantined one ends it, and a blank reason posts nothing", async () => {
  run("Object.assign(alHold, { qopen: '', qHours: '24', qWhy: '', ask: '', msg: {} })");
  const was = ctx.fetch, posted = watchPosts();
  try {
    const rows = [held("disk"), held("lag", { quarantine: { until: "Tue 1 Dec 14:30", owner: "human", why: { role: "note", text: "waits on the vendor" } } }), held("ok-one", { state: "OK", level: "ok", can_quarantine: false })];
    let h = show(data({ watches: rows, quarantine_hours: [4, 24, 72, 168] }), "watches");
    assert.equal(h.match(/data-wq="disk"/g).length, 1, "the red, unquarantined watch offers one");
    assert.doesNotMatch(h, /data-wq="ok-one"|data-wq="lag"/);
    assert.match(h, /until Tue 1 Dec 14:30 by human/);
    assert.match(h, /TRIP\/Q/i, "a quarantined red is marked");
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
