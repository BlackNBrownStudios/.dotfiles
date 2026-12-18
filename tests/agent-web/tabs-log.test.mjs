// Log's inner tabs (Day, Work, Actions, Intake), Daily's note and Projects' Sprints and Ladder
// on query.js, run by `node --test` from tests/unit/agent_web_queue.bats: each draws what this
// browser kept at once, reads each of its paths once on a show, and (but Daily) a show again
// within the stale time reads nothing. The page is tabkit.mjs's.
import { test } from "node:test";
import assert from "node:assert/strict";
import { keptAndOnce, page } from "./tabkit.mjs";

const col = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
const table = (keys, o = {}) => ({ q: "", state: "", sort: "", dir: "", total: 1, shown: 1, states: [{ name: "all", n: 1 }], columns: keys.map(col), facets: [], ...o });

const rec = {
  date: "2026-11-05", live: true, gathered_at: null, waiting_total: 0, usage: [], projects: [], timeline: [],
  counts: { merged: 7, repos: 1, open: 0, nightly: 0, asks: 0 }, hours: { hours: [], rows: [] },
  bench: { headline: "kept-day-headline", sessions: [] },
};
const hist = [{ date: "2026-11-05", live: true, merged: 7, areas: {}, repos: 1, sessions: null, ci: null }];

test("Log's Day draws the kept record at once and reads the day and its history once", async () => {
  await keptAndOnce({
    tab: "log", arg: "day", shows: "log-day", want: "kept-day-headline",
    kept: { "/api/log": rec, "/api/log/history": { path: "/api/log/history?days=120", v: hist } },
    reads: ["/api/log", "/api/log/bench", "/api/log/history"],
    fresh: { "/api/log": rec, "/api/log/history": hist },
  });
});

test("Log's Day keeps the drawn record over a failed re-read and says so above it", async () => {
  const p = page({ kept: { "/api/log": rec, "/api/log/history": { path: "/api/log/history?days=120", v: hist } } });
  await p.show("log", "day");
  await p.answer({ "/api/log": 502, "/api/log/history": hist });
  const html = p.el("log-day").innerHTML;
  assert.match(html, /kept-day-headline/, "the kept record stays");
  assert.match(html, /Last read kept/, "the failed re-read is said above it");
});

test("Log's Work draws the kept rows at once and reads once", async () => {
  const work = { rows: [{ status: "ok", at: "2026-11-05T09:30", project: "notes", title: { role: "title", text: "kept-work-row" }, type: "fix", pr_label: null, cost: null }], errors: [], today: "2026-11-05", table: table(["type", "title", "project", "pr", "status", "plan", "cost", "finished"]) };
  await keptAndOnce({ tab: "log", arg: "work", shows: "log-work", want: "kept-work-row", kept: { "/api/tasks/work": work }, reads: ["/api/tasks/work"], fresh: { "/api/tasks/work": work } });
});

test("Log's Actions draws the kept ledger at once and reads once", async () => {
  const acts = { actions: [{ at: 1793942659, actor: "shepherd", verb: "nudge", text: { role: "note", text: "kept-action" }, priority: null, source: "shepherd" }], errors: [], table: table(["when", "actor", "verb", "prio", "source", "text"]) };
  await keptAndOnce({ tab: "log", arg: "actions", shows: "actions", want: "kept-action", kept: { "/api/actions": { path: "/api/actions?hours=24", v: acts } }, reads: ["/api/actions"], fresh: { "/api/actions": acts } });
});

test("Log's Intake draws the kept trace at once and reads once", async () => {
  const intake = { rows: [{ when: 1764500000, state: "landed", reached: "pr", project: "notes", line: { role: "note", text: "kept-intake-line" }, steps: [] }], errors: [], table: table(["when", "state", "reached", "project", "line"]) };
  await keptAndOnce({ tab: "log", arg: "intake", shows: "log-intake", want: "kept-intake-line", kept: { "/api/log/intake": intake }, reads: ["/api/log/intake"], fresh: { "/api/log/intake": intake } });
});

test("Daily draws the kept note at once, reads it once a show, and again on every show (nothing watches ~/.notes)", async () => {
  const lane = (name, markdown) => ({ name, markdown, items: [], open: 0, done: 0, line: 0, lines: [] });
  const note = {
    note: { target: "daily", profile: "personal", path: "/n/d.md", rel: "journal/daily/2026-11-05", title: { role: "title", text: "2026-11-05" }, exists: true, date: "2026-11-05", prev: null, next: null, hash: "aa", markdown: "# 2026-11-05\n", links: [] },
    focus: { lanes: [lane("Urgent", "- [ ] kept-focus-row"), lane("Done", "")], rollup: "", open: 1, done: 0 }, sections: [],
  };
  const p = page({ kept: { "/api/focus": { path: "/api/focus?t=daily", v: note } } });
  const from = p.sent.length;
  await p.show("daily");
  assert.match(p.el("d-note").innerHTML, /kept-focus-row/, "the kept note draws at once");
  assert.deepEqual(p.reads(from).filter((x) => x.startsWith("/api/focus")), ["/api/focus?t=daily"], "one read of the note");
  await p.answer({ "/api/focus": note });
  await p.show("schedules");
  await p.answer({});
  const back = p.sent.length;
  await p.show("daily");
  assert.deepEqual(p.reads(back).filter((x) => x.startsWith("/api/focus")), ["/api/focus?t=daily"], "a show again reads the note again, once");
});

test("Projects' Sprints draws the kept windows at once and reads them once a show", async () => {
  const cols = ["project", "version"].map((key) => ({ key, role: key === "project" ? "lead" : "" }));
  // A hub_core::table Summary with no view applied: the windows (`table`) and the last scores (`last_table`).
  const sum = (n) => ({ q: "", state: "", sort: "", dir: "desc", total: n, shown: n, states: [{ name: "all", n }], facets: [] });
  const row = { profile: "bnb", project: "demo", version: "v9.9.9", queued: false, late: false, build: "none" };
  const spr = { rows: [row], table: { ...sum(1), columns: cols, links: [{ version: "#projects/bnb%2Fdemo/sprint/v9.9.9" }] }, heads: { project: "PROJECT", version: "VERSION" }, last: [], last_table: { ...sum(0), columns: [] }, past_heads: {}, last_heads: { project: "PROJECT", version: "VERSION", line: "SCORE" }, group_head: "AREA" };
  // Projects' show calls refreshSprints, which reads the windows again on every show.
  const p = page({ kept: { "/api/sprints": spr } });
  const from = p.sent.length;
  await p.show("projects", "sprints");
  assert.match(p.el("p-sw-all").innerHTML, /v9\.9\.9/, "the kept windows draw at once, into their shared table");
  assert.deepEqual(p.reads(from).filter((x) => x.startsWith("/api/sprints")), ["/api/sprints"], "one read of the windows");
});

test("Projects' Ladder draws the kept Coverage grid at once and reads its three tables once", async () => {
  const cov = {
    rows: [{ key: "bnb/keptcov", profile: "bnb", name: "keptcov", type: "game", stage: "beta", cells: { legal: "red" }, tones: { legal: "bad" } }],
    head: "1 red cell", says: [], red: 1, amber: 0, off: 0, failing: 1, departments: [["legal", "Legal"]],
    table: table(["project", "type", "stage", "legal"], { links: [{}] }),
  };
  // hub_core::stages' two tables with no rows, as /api/stages and /api/stages/requirements send them.
  const note = (text) => ({ role: "note", text });
  const none = (keys) => table(keys, { total: 0, shown: 0, states: [{ name: "all", n: 0 }] });
  const stages = { rows: [], says: note(""), gate_says: note(""), gate_level: "", filer_says: note(""), filer_level: "", kinds_says: note(""), kinds_level: "", failing: 0, doc: "stages.md", filer_href: "", table: none(["project", "type", "stage", "next", "met", "failing", "filed"]) };
  const reqs = { rows: [], says: note(""), table: none(["stage", "applies", "requirement", "check", "by"]) };
  const fresh = { "/api/coverage": cov, "/api/stages/requirements": reqs, "/api/stages": stages };
  await keptAndOnce({ tab: "projects", arg: "ladder", shows: "p-cov", want: "keptcov", kept: { "/api/coverage": cov }, reads: ["/api/coverage", "/api/stages", "/api/stages/requirements"], fresh });
});
