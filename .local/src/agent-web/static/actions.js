"use strict";
// Log's Actions section: what the fleet's machinery did (shepherd nudges, skips and escalations,
// dispatch starts and reaps, pages, failed runs, queue adds and finishes), newest first.
// /api/actions answers the section hub-core describes (hub_core::actions::page, the one the hub TUI
// draws too); page.js draws it on the shared table (table.js). The server filters and sorts by the
// view in Log's URL query, which also holds the window (`#log?q=actor:shepherd&hours=72`).

const ACTION_WINDOWS = [["12", "12h"], ["", "24h"], ["72", "3d"], ["168", "7d"]];
const ACTION_HOURS = 24;
const ast = tblTab({
  tab: "log", id: "actions", api: "/api/actions",
  get hint() { return viewSplit(ast.data, "actions").table?.hint || ""; },
  shown: () => logShows("actions"),
  wait: "Loading.",
  params: (p) => p.set("hours", actionHours()),
  days: () => ({ key: "hours", on: actionHours() === ACTION_HOURS ? "" : String(actionHours()), windows: ACTION_WINDOWS }),
  head: (t) => pageHead("", "Actions", tblCount(t.data.table)) + viewParts(viewSplit(t.data, "actions").lead),
  body: (t) => { const m = viewSplit(t.data, "actions").table; return m ? viewRows(m) : ""; },
});

// The URL's window, when it is one of the buttons: what the server is asked for.
function actionHours() {
  const h = new URLSearchParams(st.views.log || "").get("hours");
  return h && ACTION_WINDOWS.some(([w]) => w === h) ? Number(h) : ACTION_HOURS;
}

// Open Log at its Actions section filtered to one actor (and verb), from another tab's link.
function showActions(actor, verb) {
  st.section = "actions";
  const q = [actor && `actor:${actor}`, verb && `verb:${verb}`].filter(Boolean).join(" ");
  setTab("log", "actions", tblSet(st.views.log, { q, s: "", sort: "", dir: "" }));
}

// The shepherd's log and agent-notify's push "actions"; the run ledger and dispatch verdicts
// arrive as "fleet", the queue as "queue", the chain event log (intake and dispatch) as "outbox".
const actionsQ = tblReads(ast, { tab: "log-actions", kinds: ["actions", "fleet", "queue", "outbox"] });
LOG_PARTS.push({ sec: "actions", show: () => actionsQ.show(), onEvent: actionsQ.onEvent });
