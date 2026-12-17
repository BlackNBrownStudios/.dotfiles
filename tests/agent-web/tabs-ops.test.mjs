// The ops tabs on static/query.js (tabkit.mjs): Schedules, Stack, Costs, Alerts and Releases each
// draw what this browser kept at once, read each of their paths once on a show, and read nothing on
// a show again within the stale time.
import test from "node:test";
import { keptAndOnce } from "./tabkit.mjs";

// A table answer with no rows whose read error only the kept copy draws.
const table = { q: "", state: "", sort: "", dir: "", total: 0, shown: 0, states: [{ name: "all", n: 0 }], facets: [], columns: [] };
const keptTable = (word, o = {}) => ({ at: 0, rows: [], errors: [word], table, ...o });

const part = { rows: [], table };
// What each tab's renderer reads past a table answer's (stack.rs, costs.rs, alerts.rs as served), empty.
const STACK = { flows: part, agents: part, hooks: part, rules: part };
const COSTS = {
  by: "model", window: "7d", cuts: ["model"], windows: ["7d"], totals: [], live: {}, direct: { usd: 0, unpriced: 0, note: "" }, sources: [], columns: ["model"], shown_usd: 0, unpriced: null,
  burn: { no_data: { role: "note", text: "" }, at: 0, level: "ok", head: { role: "note", text: "" }, drip_line: { role: "note", text: "" }, accounts: [], fleet: { live: 0, burn: 0, sustain: 0, over: 0, rate: 0, carries: 0 }, drip: { hour: 0, day: 0, held: null }, pace: { on_pace: true, at_burn: [], idle_all_by: null, idle_rest_after_reset: false }, legend: [] },
  pace: { error: null, allowance: null },
};
const zero = { firing: 0, tripped: 0, errors: 0, no_owner: 0, fixes_open: 0, fixes_settled: 0, history: 0, history_older: 0, watches: 0, watches_tripped: 0, watches_error: 0, watches_ok: 0, watches_new: 0, alertmanager: 0, alertmanager_alerts: 0 };
const ALERTS = { tone: "ok", health: [], rows: [], fixes: { open: [], settled: [] }, fixes_table: table, history: [], watches: [], counts: zero, strip: { firing: 0, fixes: 0, watches: 0 }, watches_table: table, history_table: table };

for (const [tab, arg, path, extra, reads] of [
  ["schedules", "", "/api/schedules", {}, ["/api/schedules"]],
  ["stack", "", "/api/stack", STACK, ["/api/stack"]],
  ["costs", "", "/api/costs", COSTS, ["/api/costs"]],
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
