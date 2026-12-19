// The status tabs on static/query.js (tabkit.mjs), run by `node --test` from
// tests/unit/agent_web_queue.bats: Overview and its Agents and Ops pages, Reports, Settings,
// Sessions' inner tabs, Reports' Rundowns and Log's Changes each draw what this browser kept at
// once, read each of their paths once on a show, and read nothing on a show again within the stale
// time.
import { test } from "node:test";
import assert from "node:assert/strict";
import { keptAndOnce, page } from "./tabkit.mjs";

const table = { q: "", state: "", sort: "", dir: "", total: 0, shown: 0, states: [{ name: "all", n: 0 }], facets: [], columns: [] };

// Overview's sections (overview.rs as served): one per site, its title only the kept copy has.
const secs = (word) => ["agents", "ops", "kblab"].map((site) => ({ site, title: `${word}-${site}`, cards: [] }));
const vitals = { error: null, rows: [] };

// Settings (settings_page) and its live switches (settings_live): an error only the kept copy has.
const settingsPage = (error) => ({
  error, tally: { total: 0, overridden: 0, windows: 0, next_end: null, next_end_text: { role: "sub", text: "" }, stale: 0, unreadable: 0, stale_days: 14, window_max_days: 7 },
  groups: [], projects: { error: null, rows: [] },
});
const live = (error) => ({
  holds: { error, hours: [1, 4], rows: [], held: [], on_flow: [], table },
  mode: { error: null, mode: "full", level: "high", by: "clock", part: "day", window: "08:00-22:00", clock_mode: "full", off_clock: false, modes: [{ name: "full", level: "high" }] },
  watches: { error, tripped: 0, paused: 0, quarantined: 0, hours: [4, 24], rows: [], table },
});

// Sessions (sessions.rs): the table, the header's capacity, the spin-down marker, the watch feed.
const sessTable = (word) => ({ rows: [], errors: [word], table });
const cap = { parts: [], live: 0, unlinked: 0, errors: [] };
const watch = (word) => ({ state: { sessions: [] }, transitions: [{ ts: new Date().toISOString(), kind: "note", target: "hub/a:1", text: word, fields: [] }], lanes: { t0: 0, until: 1, lanes: [] } });
// The fleet (fleet.rs) and the shepherd (shepherd.rs) as Runners, Shepherd and Rundowns read them.
const fleet = (word) => ({ at: 1793942659, errors: [word], judge: null, workers: [], dispatch: { counts_24h: {}, counts_7d: {}, log_24h: {}, recent: [], partial: false, table } });
const shep = (word) => ({
  target: word, status: "idle", pass: null, stats: null, ledger: { due: [] },
  rundowns: [{ file: "r1.md", title: { role: "title", text: word }, stamp: "2026-11-12 12:00 UTC", body: "a sum-up" }], rundowns_table: { shown: 1, pager: { page: 1, pages: 1, per: 30 } },
});

const CASES = [
  { tab: "kblab", shows: "kblab", key: "/api/overview", kept: secs, reads: ["/api/vitals", "/api/overview", "/api/directory"], fresh: { "/api/vitals": vitals, "/api/directory": { rows: [], skipped: [], unlisted: [], table } } },
  { tab: "agents", shows: "agents", key: "/api/overview", kept: secs, reads: ["/api/overview", "/api/vitals"], fresh: { "/api/vitals": vitals } },
  { tab: "ops", shows: "ops", key: "/api/overview", kept: secs, reads: ["/api/overview"] },
  { tab: "settings", arg: "fleet", shows: "settings", key: "/api/settings", kept: settingsPage, reads: ["/api/settings"] },
  { tab: "settings", arg: "switches", shows: "settings", key: "/api/settings/live", kept: live, reads: ["/api/settings/live"] },
  { tab: "settings", arg: "watches", shows: "settings", key: "/api/settings/live", kept: live, reads: ["/api/settings/live"] },
  { tab: "sessions", arg: "sessions", shows: "ov-sessions", key: "/api/sessions/table", kept: sessTable,
    reads: ["/api/sessions/table", "/api/sessions/capacity", "/api/sessions/snapshot", "/api/watch"],
    fresh: { "/api/sessions/capacity": cap, "/api/sessions/snapshot": { down: false, text: { role: "note", text: "up" } }, "/api/watch": watch("") } },
  { tab: "sessions", arg: "runners", shows: "ov-runners", key: "/api/fleet", kept: fleet, reads: ["/api/fleet"] },
  { tab: "sessions", arg: "shepherd", shows: "ov-shepherd", key: "/api/shepherd", kept: shep, reads: ["/api/shepherd"] },
  { tab: "log", arg: "changes", shows: "log-changes", key: "/api/watch", kept: watch, reads: ["/api/watch"] },
  // Reports draws its inner tabs once its head is kept (the load's read, the test below).
  { tab: "reports", arg: "rundowns", shows: "reports", key: "/api/shepherd", kept: shep, reads: ["/api/shepherd", "/api/reports/today", "/api/reports/archive"],
    also: { "/api/reports": { today: "2026-11-12", moved: null, unread: 0 } } },
];

for (const c of CASES) {
  const name = c.tab + (c.arg ? "/" + c.arg : "");
  test(`${name} draws the kept answer at once and reads ${c.reads.join(" and ")} once`, async () => {
    const want = `KEPT-${name.replace("/", "-").toUpperCase()}`;
    await keptAndOnce({ tab: c.tab, arg: c.arg, kept: { ...c.also, [c.key]: c.kept(want) }, shows: c.shows, want, reads: c.reads, fresh: { ...c.fresh, [c.key]: c.kept("fresh") } });
  });
}

// Reports' head read starts at page load for the tab button's badge: the show shares it, so the
// page reads /api/reports once in all, and the kept copy draws the tab and the badge before it
// lands. The two tables are the show's own reads.
test("reports draws the kept answer and badge at once and the load's read is the show's", async () => {
  const day = (word, unread) => ({ today: "2026-11-24", moved: { role: "note", text: word }, unread });
  const p = page({ kept: { "/api/reports": day("KEPT-REPORTS", 3) } });
  assert.match(p.el("reports-badge").innerHTML, /kb-badge">3</, "the badge draws from the kept copy at load");
  const from = p.sent.length;
  await p.show("reports");
  assert.match(p.el("reports").innerHTML, /KEPT-REPORTS/, "the kept answer draws at once");
  assert.deepEqual(p.reads(0).filter((x) => x === "/api/reports"), ["/api/reports"], "one head read in all, the load's");
  assert.deepEqual(p.reads(from).map((x) => x.split("?")[0]).sort(), ["/api/reports/archive", "/api/reports/today"], "the show sends the two tables' reads");
  await p.answer({ "/api/reports": day("fresh", 0) });
  assert.doesNotMatch(p.el("reports").innerHTML, /KEPT-REPORTS/, "the answer redraws the tab");
  assert.equal(p.el("reports-badge").innerHTML, "", "and the badge");
  await p.show("schedules");
  await p.answer({});
  const back = p.sent.length;
  await p.show("reports");
  assert.deepEqual(p.reads(back), [], "a show again within the stale time reads nothing");
});
