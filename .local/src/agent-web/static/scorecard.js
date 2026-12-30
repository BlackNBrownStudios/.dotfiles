"use strict";
// The Scorecard tab. /api/scorecard answers the page hub-core describes (hub_core::scorecard::page,
// the one the hub TUI draws and `hub scorecard --md` prints for the briefing); page.js draws it, and
// a section fleet-bench could not read says so in its own head.

// fleet-bench and Prometheus push nothing to a browser. The server keeps one read for 5 minutes
// (scorecard.rs SCORECARD_SECS) and refreshes it behind the request that finds it stale, so the open
// tab asks every minute: a stale answer is replaced within a minute, not a whole TTL later.
const SCORECARD_REFRESH_MS = 60e3;
const SCORECARD = "/api/scorecard";
// The last answer, the read's error, and each fold's open state across a refresh.
const scst = { data: null, err: null, open: {} };

function takeScorecard(p) {
  if (!p) return;
  if (p.data !== undefined) scst.data = p.data;
  scst.err = p.err || null;
}

function drawScorecard() {
  const d = scst.data;
  const body = d ? stalePanel(scst.err) + viewPage("scorecard", d.page || [], scst.open) + readLine(d.at) : readPanel(scst.err, "Reading...");
  paint($("scorecard"), pageHead("", "Scorecard") + body, scst.open);
}

const scQ = queryTab("scorecard", {
  reads: () => [SCORECARD],
  got: takeScorecard,
  draw: drawScorecard,
  ms: SCORECARD_REFRESH_MS,
});
TABS.scorecard = { show: scQ.show, onEvent: scQ.onEvent };
