// The status tabs on static/query.js (tabkit.mjs), run by `node --test` from
// tests/unit/agent_web_queue.bats: Overview, Reports, Settings,
// Sessions' inner tabs, Reports' Rundowns and Log's Changes each draw what this browser kept at
// once, read each of their paths once on a show, and read nothing on a show again within the stale
// time.
import { test } from "node:test";
import assert from "node:assert/strict";
import { keptAndOnce, page } from "./tabkit.mjs";

const table = { q: "", state: "", sort: "", dir: "", total: 0, shown: 0, states: [{ name: "all", n: 0 }], facets: [], columns: [] };

// Overview's sections (overview.rs as served): one per site, its title only the kept copy has.
const secs = (word) => ({strip: [], sections: ["agents", "ops", "kblab"].map((site) => ({ site, title: `${word}-${site}`, cards: [] }))});
const vitals = { error: null, rows: [] };

// Settings (settings_page) and its live switches (settings_live): an error only the kept copy has.
const settingsPage = (error) => ({
  error, tally: { total: 0, overridden: 0, windows: 0, next_end: null, next_end_text: { role: "sub", text: "" }, stale: 0, unreadable: 0, stale_days: 14, window_max_days: 7 },
  groups: [], projects: { error: null, rows: [] },
});
const live = (error) => ({
  holds: { error, hours: [1, 4], held: [], on_flow: [] },
  // settings_view::switches: an unread holds store is its section's one line.
  page: [{ id: "settings-holds", head: { name: { role: "title", text: "Holds" }, tone: "bad" }, parts: [{ kind: "line", runs: [{ text: { role: "note", text: `Holds: ${error}` }, tone: "bad" }] }] }],
  mode: { error: null, mode: "full", level: "high", by: "clock", part: "day", window: "08:00-22:00", clock_mode: "full", off_clock: false, modes: [{ name: "full", level: "high" }] },
});

// Sessions (sessions.rs): the table, the header's capacity, the spin-down marker, the watch feed.
const sessTable = (word) => ({ rows: [], errors: [word], table });
const cap = { parts: [], unlinked: 0, errors: [] };
const watch = (word) => ({ state: { sessions: [] }, transitions: [{ ts: new Date().toISOString(), kind: "note", target: "hub/a:1", text: word, fields: [] }], lanes: { t0: 0, until: 1, lanes: [] } });
// Log's Changes (hub_core::changes::feed as /api/log/changes serves it): one line holding the word.
const changes = (word) => ({ page: [{ id: "changes", parts: [{ kind: "line", runs: [{ text: { role: "note", text: word }, tone: "plain" }] }] }] });
// The fleet (hub_core::fleet::page as fleet.rs serves it: an error line over the table) and the shepherd (shepherd.rs) as Runners, Shepherd and Rundowns read them.
const fleet = (word) => ({ page: [{ id: "runners", parts: [{ kind: "line", runs: [{ text: { role: "note", text: word }, tone: "warn" }] },
  { kind: "table", pre: "r", id: "runners", hint: "", cols: [{ key: "who", name: "who" }], rows: [], view: table }] }] });
const shep = (word) => ({
  target: word, status: "idle", pass: null, stats: null, ledger: { due: [] },
  rundowns: [{ file: "r1.md", title: { role: "title", text: word }, stamp: "2026-11-12 12:00 UTC", body: "a sum-up" }], rundowns_table: { shown: 1, pager: { page: 1, pages: 1, per: 30 } },
});

const CASES = [
  { tab: "kblab", shows: "kblab", key: "/api/opening", kept: (word) => ({path: "/api/opening?site=kblab", v: secs(word)}), reads: ["/api/opening", "/api/vitals", "/api/directory"], fresh: { "/api/vitals": vitals, "/api/directory": { rows: [], skipped: [], unlisted: [], table } } },
  { tab: "settings", arg: "fleet", shows: "settings", key: "/api/settings", kept: settingsPage, reads: ["/api/settings"] },
  { tab: "settings", arg: "switches", shows: "settings", key: "/api/settings/live", kept: live, reads: ["/api/settings/live"] },
  { tab: "sessions", arg: "sessions", shows: "ov-sessions", key: "/api/sessions/table", kept: sessTable,
    reads: ["/api/sessions/table", "/api/sessions/capacity", "/api/sessions/snapshot", "/api/watch"],
    fresh: { "/api/sessions/capacity": cap, "/api/sessions/snapshot": { down: false, text: { role: "note", text: "up" } }, "/api/watch": watch("") } },
  { tab: "sessions", arg: "runners", shows: "ov-runners", key: "/api/fleet", kept: fleet, reads: ["/api/fleet"] },
  { tab: "sessions", arg: "shepherd", shows: "ov-shepherd", key: "/api/shepherd", kept: shep, reads: ["/api/shepherd"] },
  { tab: "sessions", arg: "lanes", shows: "ov-lanes", key: "/api/lanes", kept: (word) => ({ rows: [], errors: [word], work_days: 7, table }), reads: ["/api/lanes"] },
  { tab: "log", arg: "changes", shows: "log-changes", key: "/api/log/changes", kept: changes, reads: ["/api/log/changes"] },
  // Reports draws its inner tabs once its head is kept (the load's read, the test below).
  { tab: "reports", arg: "rundowns", shows: "reports", key: "/api/shepherd", kept: shep, reads: ["/api/shepherd", "/api/reports/today", "/api/reports/archive"],
    also: { "/api/reports": { today: "2026-11-12", moved: 0, unread: 0 } } },
];

for (const c of CASES) {
  const name = c.tab + (c.arg ? "/" + c.arg : "");
  test(`${name} draws the kept answer at once and reads ${c.reads.join(" and ")} once`, async () => {
    const want = `KEPT-${name.replace("/", "-").toUpperCase()}`;
    await keptAndOnce({ tab: c.tab, arg: c.arg, kept: { ...c.also, [c.key]: c.kept(want) }, shows: c.shows, want, reads: c.reads, fresh: { ...c.fresh, [c.key]: c.key === "/api/opening" ? secs("fresh") : c.kept("fresh") } });
  });
}

// Reports' head read starts at page load for the tab button's badge: the show shares it, so the
// page reads /api/reports once in all, and the kept copy draws the tab and the badge before it
// lands. The two tables are the show's own reads.
test("reports draws the kept answer and badge at once and the load's read is the show's", async () => {
  // The kept copy's moved count (7) is its mark on the page: the fresh answer moved none.
  const day = (moved, unread) => ({ today: "2026-11-24", moved, unread });
  const kept = /<span class="tv">7<\/span>/;
  const p = page({ kept: { "/api/reports": day(7, 3) } });
  assert.match(p.el("reports-badge").innerHTML, /kb-badge">3</, "the badge draws from the kept copy at load");
  const from = p.sent.length;
  await p.show("reports");
  assert.match(p.el("reports").innerHTML, kept, "the kept answer draws at once");
  assert.deepEqual(p.reads(0).filter((x) => x === "/api/reports"), ["/api/reports"], "one head read in all, the load's");
  assert.deepEqual(p.reads(from).map((x) => x.split("?")[0]).sort(), ["/api/reports/archive", "/api/reports/today"], "the show sends the two tables' reads");
  await p.answer({ "/api/reports": day(0, 0) });
  assert.doesNotMatch(p.el("reports").innerHTML, kept, "the answer redraws the tab");
  assert.equal(p.el("reports-badge").innerHTML, "", "and the badge");
  await p.show("schedules");
  await p.answer({});
  const back = p.sent.length;
  await p.show("reports");
  assert.deepEqual(p.reads(back), [], "a show again within the stale time reads nothing");
});

// Sessions' Lanes: the cells and the link are the server's (agent_lanes.rs); the page lays them out
// and opens the lane's sessions from its model and, off a phone, from anywhere on its row.
const laneHref = "#sessions/sessions?q=harness%3A%3Dcodex%20model%3A%3Dsol&s=all";
const laneCells = { harness: "codex", model: "sol", items: "4", landed: "75%", redo: "1", per_pr: "-" };
const lanesAnswer = {
  rows: [{ cells: laneCells }, { cells: { ...laneCells, harness: "opencode-go", model: "glm", items: "-", landed: "-" } }],
  errors: [], work_days: 7, table: { ...table, total: 2, shown: 2, columns: Object.keys(laneCells).map((key) => ({ key, sort: "", next_sort: key, next_dir: "asc" })), links: [{ model: laneHref }, {}] },
};
test("a lane draws the server's cells, and its model links to its sessions", async () => {
  const p = page();
  await p.show("sessions", "lanes");
  await p.answer({ "/api/lanes": lanesAnswer });
  const html = p.el("ov-lanes").innerHTML;
  assert.match(html, /Real work over 7d\./);
  assert.match(html, /75%/);
  const rows = html.split("<tr").filter((r) => r.includes("<td"));
  assert.equal(rows.length, 2);
  const esc = laneHref.replaceAll("&", "&amp;");
  assert.ok(rows[0].includes(`data-href="${esc}"`) && rows[0].includes(`href="${esc}"`), rows[0]);
  assert.equal(rows[0].match(/>-</g).length, 1, "a cell the read lacks says -, never 0");
  assert.equal(rows[1].match(/>-</g).length, 3, "a lane with no real work says -, never 0");
  assert.doesNotMatch(rows[1], /data-href/, "a row the server links nowhere opens nothing");
});

test("a click on a lane's row opens its sessions; a link in it, another tab's row and a phone tap do not", () => {
  const p = page();
  const click = (hits) => {
    p.ctx.location.hash = "";
    for (const f of p.el("scroll").on.click) f({ target: { dataset: {}, closest: (sel) => hits[sel] || null }, preventDefault() {} });
    return p.ctx.location.hash;
  };
  const lane = { "#ov-lanes tr.lnr": { dataset: { href: laneHref } } };
  assert.equal(click(lane), laneHref);
  assert.equal(click({ ...lane, "a, button, select, input, summary": {} }), "", "a link is the browser's");
  assert.equal(click({}), "", "another tab's row is its own");
  p.ctx.matchMedia = () => ({ matches: true, addEventListener() {} });
  assert.equal(click(lane), "", "on a phone the tap shows the hidden columns");
});
