// The ops tabs on static/query.js (tabkit.mjs): Schedules, Stack, Costs, Scorecard, Alerts and Releases each
// draw what this browser kept at once, read each of their paths once on a show, and read nothing on
// a show again within the stale time.
import test from "node:test";
import { keptAndOnce } from "./tabkit.mjs";

// A table answer with no rows whose read error only the kept copy draws.
const table = { q: "", state: "", sort: "", dir: "", total: 0, shown: 0, states: [{ name: "all", n: 0 }], facets: [], columns: [] };
const keptTable = (word, o = {}) => ({ at: 0, rows: [], errors: [word], table, ...(typeof o === "function" ? o(word) : o) });

// What each tab's renderer reads past a table answer's (costs.rs, alerts.rs as served), empty; Costs'
// read errors are a warn line of its page (hub_core::costs::page), as costs.rs serves them.
// Schedules' summary is the first line of its page (hub_core::schedules::page), as schedules.rs serves it.
const SCHEDULES = (word) => ({ page: [{ id: "table", parts: [{ kind: "line", runs: [{ text: { role: "note", text: word }, tone: "head" }] }] }] });
const COSTS = (word) => ({ amber: [], page: [{ id: "totals", parts: [{ kind: "line", runs: [{ text: { role: "note", text: word }, tone: "warn" }] }] }] });
// Scorecard's page (hub_core::scorecard::page) with its front page alone, as scorecard.rs serves it.
const SCORECARD = (word) => ({ page: [{ id: "front", parts: [{ kind: "line", runs: [{ text: { role: "note", text: word }, tone: "plain" }] }] }] });
// Alerts' page (hub_core::alerts::page) with Firing's table alone, empty.
const ALERTS = { tone: "ok", counts: { firing: 0 }, strip: { firing: 0, fixes: 0, watches: 0 }, quarantine_hours: [], page: [{ id: "firing", parts: [{ kind: "table", pre: "", id: "al", hint: "search", view: table, cols: [], rows: [] }] }] };

for (const [tab, arg, path, extra, reads] of [
  ["schedules", "", "/api/schedules", SCHEDULES, ["/api/schedules"]],
  ["costs", "", "/api/costs", COSTS, ["/api/costs"]],
  ["scorecard", "", "/api/scorecard", SCORECARD, ["/api/scorecard"]],
  ["alerts", "", "/api/alerts", ALERTS, ["/api/alerts"]],
  ["releases", "apps", "/api/releases", {}, ["/api/releases"]],
  ["releases", "flow", "/api/releases", {}, ["/api/releases", "/api/releases/lanes"]],
  ["releases", "flags", "/api/releases", {}, ["/api/releases", "/api/settings/apps"]],
]) {
  // Every other read the show sent answers as its source serves it empty.
  const others = { "/api/action": [], "/api/releases/lanes": {}, "/api/settings/apps": { error: null, repo: "o/home-config", git_ref: "master", apps: [], links: [] } };
  test(`${tab}${arg ? "/" + arg : ""} draws the kept answer at once and reads ${reads.join(" and ")} once`, async () => {
    const want = `KEPT-${tab.toUpperCase()}`;
    await keptAndOnce({ tab, arg, kept: { [path]: keptTable(want, extra) }, shows: tab, want, reads, fresh: { ...others, [path]: keptTable("fresh", extra) } });
  });
}
