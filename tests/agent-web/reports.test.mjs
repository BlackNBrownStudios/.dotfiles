// Unit tests for the Reports tab (.local/src/agent-web/static/reports.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. Which row is in which list and what a filter keeps is
// hub_core::reports and hub_core::table, tested in Rust; this checks that the page draws the two
// tables it is sent, reads each under its own view keys, opens what a link names and marks an
// opened report read once.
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
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const box = Object.assign(part(), { addEventListener: (ev, f) => { (on[ev] ||= []).push(f); } });
const fire = (ev, e) => (on[ev] || []).forEach((f) => f(e));
const badge = part();
const doc = { getElementById: (id) => (id === "reports" ? box : id === "reports-badge" ? badge : el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };

const row = (id, state, o = {}) => ({
  id, kind: "report", date: id.slice(0, 10), title: { role: "title", text: `Title ${id}` }, summary: { role: "sub", text: "the lead" }, from: "dotfiles",
  at: "2026-11-24T09:00:00-08:00", state, level: state === "needs you" ? "warn" : "", unread: state === "needs you" || state === "unread",
  target: `journal/refs/${id.slice(0, 10)}/${id.slice(11)}`, link: `#reports/${id}`, ...o,
});
const head = (unread = true) => ({ today: "2026-11-24", moved: 1, unread: unread ? 2 : 1 });
const col = (key) => ({ key, sort: "", next_sort: key, next_dir: "desc", role: key === "report" ? "lead" : key === "state" || key === "when" ? "glance" : "" });
const list = (rows, q = "") => ({
  rows,
  table: {
    q, state: "all", sort: "", dir: "desc", total: rows.length, shown: rows.length,
    states: [{ name: "all", n: rows.length }, { name: "needs you", n: rows.filter((r) => r.state === "needs you").length, tone: "warn" }],
    columns: ["report", "from", "state", "when", "day"].map(col), facets: [],
  },
});
const TODAY = (unread) => [row("2026-11-24-ups-switch", "needs you"), row("2026-11-24-board-cleanup", unread ? "unread" : "read", { unread, from: "" }), row("2026-11-24-briefing", "digest", { kind: "digest", from: "" })];
const ARCHIVE = [row("2026-11-20-old-thing", "unread")];
// What the fake server answers a table under its view keys: `id:=<id>` pins one record.
// A report in `srv.hide` is past the first page: only that pin finds it.
const pinned = (rows, qs, key) => {
  const q = new URLSearchParams(qs).get(key) || "";
  const id = /^id:=(.+)$/.exec(q)?.[1];
  return list(id ? rows.filter((r) => r.id === id) : rows.filter((r) => r.id !== srv.hide), q);
};

const asked = [];
const loc = { pathname: "/", hash: "" };
// The fake server keeps the one stamp: after a mark-read, a read answers with it.
const srv = { read: false, hide: "" };
const answer = (url) => {
  const [path, qs = ""] = url.split("?");
  if (path === "/api/reports/read") { srv.read = true; return head(false); }
  if (path === "/api/reports/today") return pinned(TODAY(!srv.read), qs, "tq");
  if (path === "/api/reports/archive") return pinned(ARCHIVE, qs, "aq");
  return path.startsWith("/api/focus") ? { note: {}, sections: [{ title: { role: "title", text: "" }, markdown: "Load fell 76% -> 41%" }] } : head(!srv.read);
};
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: loc,
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url, opts = {}) => {
    asked.push([opts.method || "GET", url, opts.body]);
    // Answered when asked, as a server would, not when the page reads the body.
    const body = answer(url);
    return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body, text: async () => "" };
  },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "app.js", "table.js", "select.js", "shepherd.js", "reports.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const rps = run("rps");
const open = async (arg) => {
  // show() resolves once its three reads have landed: the head and both tables.
  await run(`st.tab = "reports"; st.arg = ${JSON.stringify(arg)}; TABS.reports.show()`);
  // The body read and the mark-read post each settle after the view.
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
};
const reset = () => {
  srv.read = false; srv.hide = ""; asked.length = 0;
  Object.assign(rps, { sel: null, body: {}, open: {}, asked: null, pending: true });
  rps.marked.clear();
  run(`QUERY.clear(); st.views.reports = ""; rptToday.data = null; rptArchive.data = null; rps.data = null; rps.err = null`);
};

test("Today and Archive are each a table on the shared table, Archive in its own group", async () => {
  reset();
  await open("");
  const html = box.innerHTML;
  assert.match(html, /<div data-tbl="t">/);
  assert.match(html, /<div data-tbl="a">/);
  assert.match(html, /<h2 class="sec warn" id="sec-reports">Reports/, "Needs you hues the head");
  assert.match(html, /data-href="#reports\/2026-11-24-ups-switch"/, "a row's link is the server's");
  assert.match(html, /<div data-in="archive" hidden>/, "Archive waits behind its strip button");
  assert.match(html, /<a class="kb-tile" href="#reports\/archive" title="unread" data-tone="warn"><span class="tl">moved to archive<\/span><span class="tv">1<\/span><span class="ts1">unread<\/span><\/a>/, "the moved count is a tile into Archive, never a muted line");
  assert.match(html, /<td class="muted rfrom" title="dotfiles">dotfiles<\/td>/, "From is the filer, whole on hover");
  assert.ok(!/>report<\/td>/.test(html), "a report with no filer has a blank From, never its kind");
  assert.match(html, /<td class="muted rfrom" title="digest">digest<\/td>/, "a digest has no filer, so its kind says what it is");
  assert.match(html, /id="sec-r-2026-11-20-old-thing"/, "an Archive row is drawn");
  assert.equal(badge.innerHTML, `<span class="kb-badge">2</span>`);
  assert.deepEqual([...new Set(asked.map(([, u]) => u))].sort(), ["/api/reports", "/api/reports/archive", "/api/reports/today"]);
  assert.ok(!asked.some(([m]) => m === "POST"), "nothing is marked read before it is opened");
});

test("each table reads only its own view keys", async () => {
  reset();
  run(`st.views.reports = "ts=unread&apg=2&tq=dotfiles"`);
  await open("");
  assert.ok(asked.some(([, u]) => u === "/api/reports/today?tq=dotfiles&ts=unread"));
  assert.ok(asked.some(([, u]) => u === "/api/reports/archive?apg=2"));
});

test("opening an unread report reads its body and marks it read once, and the badge follows", async () => {
  reset();
  await open("2026-11-24-board-cleanup");
  assert.ok(asked.some(([, u]) => u === "/api/focus?t=journal%2Frefs%2F2026-11-24%2Fboard-cleanup"));
  const posts = asked.filter(([m]) => m === "POST");
  assert.deepEqual(posts.map(([, u, b]) => [u, JSON.parse(b)]), [["/api/reports/read", { id: "2026-11-24-board-cleanup" }]]);
  assert.match(box.innerHTML, /<tr class="wr sel"[^>]*id="sec-r-2026-11-24-board-cleanup"/);
  assert.match(box.innerHTML, /Load fell 76% -&gt; 41%|Load fell 76% -> 41%/);
  assert.equal(badge.innerHTML, `<span class="kb-badge">1</span>`);
  // A re-read never posts again or pulls the reader back.
  asked.length = 0;
  await run("rpsQ.refresh()");
  assert.ok(!asked.some(([m]) => m === "POST"));
});

test("marking a report read keeps its row drawn and does not re-read the tables", async () => {
  reset();
  await open("");
  asked.length = 0;
  // openArg is what show() calls; show() also starts the poll, whose own read is not the mark-read's.
  run(`st.tab = "reports"; st.arg = "2026-11-24-board-cleanup"; openArg()`);
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  const post = asked.findIndex(([m]) => m === "POST");
  assert.ok(post >= 0);
  assert.ok(!asked.slice(post).some(([, u]) => u.startsWith("/api/reports/today") || u.startsWith("/api/reports/archive")), "a read under a state:unread view would drop the open row");
  const row = /<tr class="wr sel"[^>]*id="sec-r-2026-11-24-board-cleanup".*?<\/tr>/s.exec(box.innerHTML)?.[0] || "";
  assert.ok(row, "the open row is still drawn");
  assert.ok(!/unread/.test(row.split(">")[0]), "and no longer unread");
});

test("a re-read sent before a mark-read never lands over its answer", async () => {
  reset();
  await open("");
  let release;
  const held = new Promise((r) => { release = r; });
  const real = ctx.fetch;
  ctx.fetch = async (url, opts = {}) => {
    if (url === "/api/reports") { await held; ctx.fetch = real; }
    return real(url, opts);
  };
  const stale = run("rpsQ.refresh()");
  // The read is held, so the open goes through show() alone (a refresh would wait on it).
  run(`st.tab = "reports"; st.arg = "2026-11-24-board-cleanup"; TABS.reports.show()`);
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  assert.equal(badge.innerHTML, `<span class="kb-badge">1</span>`);
  release();
  await stale;
  assert.equal(rps.data.unread, 1, "the older read is dropped");
});

test("a read report opens without a post", async () => {
  reset();
  await open("2026-11-24-ups-switch");
  assert.equal(asked.filter(([m]) => m === "POST").length, 1, "needs you is unread: marked");
  reset();
  await open("");
  rps.marked.clear();
  asked.length = 0;
  run("rptToday.data.rows[0].unread = false");
  run(`st.arg = "2026-11-24-ups-switch"; TABS.reports.show()`);
  assert.equal(asked.filter(([m]) => m === "POST").length, 0);
});

test("a past day filters Archive to it; today's date is Today's top", async () => {
  reset();
  await open("2026-11-20");
  assert.equal(run("st.arg"), "archive");
  assert.ok(asked.some(([, u]) => u === "/api/reports/archive?aq=day%3A2026-11-20"), "the day is the archive's search");
  reset();
  await open("2026-11-24");
  assert.equal(run("st.arg"), "today");
  assert.equal(rps.sel, null);
  assert.ok(!asked.some(([, u]) => u.includes("day%3A")));
});

test("a report that left Today opens on Archive", async () => {
  reset();
  await open("2026-11-20-old-thing");
  assert.equal(run("st.arg"), "archive");
  assert.equal(rps.sel, "2026-11-20-old-thing");
});

test("a report past the first page is asked for by id", async () => {
  reset();
  srv.hide = "2026-11-24-ups-switch";
  await open("2026-11-24-ups-switch");
  assert.ok(asked.some(([, u]) => u === "/api/reports/today?tq=id%3A%3D2026-11-24-ups-switch"));
  assert.equal(rps.sel, "2026-11-24-ups-switch");
  assert.equal(run("st.arg"), "today");
});

test("a click opens a row through its link; a click on the open row shuts it", async () => {
  reset();
  await open("");
  const tr = (cls, href) => ({ classList: { contains: (c) => cls.includes(c) }, dataset: { href } });
  const target = (t) => ({ target: { closest: (sel) => (sel === "tr.wr" ? t : null) } });
  fire("click", target(tr(["wr"], "#reports/2026-11-24-ups-switch")));
  assert.equal(loc.hash, "#reports/2026-11-24-ups-switch");
  rps.sel = "2026-11-24-ups-switch";
  fire("click", target(tr(["wr", "sel"], "#reports/2026-11-24-ups-switch")));
  assert.equal(rps.sel, null);
});

test("a report body that failed to read says so, and is read again on the next open", async () => {
  reset();
  const real = ctx.fetch;
  ctx.fetch = async (url, opts = {}) => (url.startsWith("/api/focus")
    ? { ok: false, status: 502, statusText: "", headers: { get: () => "text/plain" }, text: async () => "notes down" } : real(url, opts));
  try { await open("2026-11-24-board-cleanup"); } finally { ctx.fetch = real; }
  assert.match(box.innerHTML, /Report not read: Could not read focus \(HTTP 502\): notes down\./);
  await open("2026-11-24-board-cleanup");
  assert.match(box.innerHTML, /Load fell 76%/, "the second open read it again");
});
