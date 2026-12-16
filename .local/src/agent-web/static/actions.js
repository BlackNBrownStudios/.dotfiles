"use strict";
// Log's Actions section: what the fleet's machinery did (shepherd nudges, skips and escalations,
// dispatch starts and reaps, pages, failed runs, queue adds and finishes), newest first.
// /api/actions reads the ledgers each writer already keeps, through the same reader as `hub
// actions`. The list is the shared table (table.js): the server filters and sorts by the view in
// Log's URL query, which also holds the window (`#log?q=actor:shepherd&hours=72`).

const ACTION_WINDOWS = [["12", "12h"], ["", "24h"], ["72", "3d"], ["168", "7d"]];
const ACTION_HOURS = 24;
const ast = tblTab({
  tab: "log", id: "actions", api: "/api/actions", hint: "search, or actor:shepherd verb:nudge -actor:dispatch",
  shown: () => logShows("actions"),
  wait: "Loading.",
  params: (p) => p.set("hours", actionHours()),
  days: () => ({ key: "hours", on: actionHours() === ACTION_HOURS ? "" : String(actionHours()), windows: ACTION_WINDOWS }),
  head: (t) => actionsHead(t.data), body: (t) => actionsBody(t.data),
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

const ACTION_COLS = { when: ["when", "n"], actor: ["actor"], verb: ["verb"], prio: ["prio"], source: ["source"], text: ["text"] };

const actionRow = (a) => `<tr><td class="n" title="${esc(new Date(a.at * 1e3).toISOString())}">${stamp(a.at)}</td>` +
  `<td>${esc(a.actor)}</td><td><b>${esc(a.verb)}</b></td><td>${esc(a.priority || "")}</td>` +
  `<td class="muted">${esc(a.source)}</td><td class="wrap">${esc(shownFull(a.text))}${triageLine(a.triage)}</td></tr>`;

// A Sentinel trip's triage under its text, so it reads trigger -> triage -> fix: the route, the board
// row, the fix item (linked to its queue record) with its outcome, and its PR. The server words it.
function triageLine(t) {
  const word = shownFull(t?.word);
  if (!word) return "";
  const links = [t.item && tblLink(t.item, "item"), t.pr_url && tblLink(t.pr_url, "PR")].filter(Boolean).join(" ");
  return `<div class="muted">triage: ${esc(word)}${links ? " " + links : ""}</div>`;
}

// The Actions page's head and count, then what could not be read.
function actionsHead(d) {
  return pageHead("", "Actions", tblCount(d.table)) + errPanels(d.errors.map((e) => `unread: ${errText(e)}`));
}

function actionsBody(d) {
  return d.actions.length
    ? tblPanel(tblHead(d.table, ACTION_COLS), d.actions.map(actionRow))
    : `<div class="empty">${d.table.total ? "No action matches." : "Nothing recorded in the window."}</div>`;
}

// The shepherd's log and agent-notify's push "actions"; the run ledger and dispatch verdicts
// arrive as "fleet", the queue as "queue", the chain event log (intake and dispatch) as "outbox".
const actionsQ = tblReads(ast, { tab: "log-actions", kinds: ["actions", "fleet", "queue", "outbox"] });
LOG_PARTS.push({ sec: "actions", show: () => actionsQ.show(), onEvent: actionsQ.onEvent });
