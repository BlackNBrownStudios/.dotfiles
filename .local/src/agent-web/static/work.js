"use strict";
// Log's Work table: the finished work across every project, live items being Flow's (the finished items of
// hub_core::tasks::finished, served by /api/tasks/work). The server applies the day window and the view,
// failed first and then the newest until a header says otherwise; `wday` in Log's URL is the one day
// parameter (the stepper, the keys and the chart bars write it too), so a filtered view is a link.

const WORK_WINDOWS = [["today", "Today"], ["", "7d"], ["30d", "30d"], ["all", "All"]];
// Cells run in hub-core's tasks::Row COLUMNS order, as tblHead draws them.
const WORK_COLS = { type: ["kind"], title: ["what"], project: ["project"], pr: ["pr"], status: ["state"], plan: ["plan"], cost: ["cost", "n"], finished: ["when", "n"] };
const WORK_COLOR = { failed: "var(--b-needs)", done: "var(--b-done)", cancelled: "var(--b-parked)" };

const wrk = tblTab({
  tab: "log", id: "work", el: "log-work", pre: "w", api: "/api/tasks/work", wait: "Loading.",
  shown: () => logShows("work"),
  hint: "search, or project:notes status:failed type:fix",
  params: (p) => { if (workDay()) p.set("wday", workDay()); },
  days: () => ({ key: "day", on: workDay(), windows: WORK_WINDOWS, date: true }),
  reset: () => syncDay(),
  head: (t) => workHead(t), body: (t) => workBody(t.data), tail: () => workTail(),
});

// A time today reads as its clock; an older one keeps its month and day. Today is the server's,
// the same day the windows are cut on, wherever the phone is.
function workWhen(w, today) {
  if (!w) return "";
  return w.startsWith(today) ? w.slice(11) : w.slice(5, 10) + " " + w.slice(11);
}

const workPr = (r) => (r.unproven ? qProof(r) : !r.pr_label ? "" : r.pr_url ? `<a href="${esc(r.pr_url)}" target="_blank" rel="noopener">${esc(r.pr_label)}</a>` : esc(r.pr_label));

// A finished item's status is ok, failed or cancelled; ok reads as done.
const workState = (r) => (r.status === "ok" || !r.status ? "done" : r.status);

const workRow = (r, today) => { const st = workState(r); return `<tr><td class="muted">${esc(r.type || "")}</td><td class="wrap">${((w) => clamp2(esc(w), w))(shownFull(r.title))}</td>` +
  `<td>${esc(r.project || "")}</td><td>${workPr(r)}</td><td><span class="chip sm" style="--c:${WORK_COLOR[st] || "var(--b-chat)"}">${esc(st)}</span></td>` +
  `<td class="muted">${r.plan ? clamp2(esc(r.plan), r.plan) : ""}</td><td class="n">${r.cost == null ? "" : usd(r.cost)}</td>` +
  `<td class="n" title="${esc(r.at || "")}">${esc(workWhen(r.at, today))}</td></tr>`; };

function workHead(t) {
  const d = t.data;
  return pageHead("work", "Work", tblCount(d.table)) + errPanels(d.errors.map((e) => `unread: ${errText(e)}`));
}

function workBody(d) {
  return d.rows.length
    ? tblPanel(tblHead(d.table, WORK_COLS), d.rows.map((r) => workRow(r, d.today)))
    : `<div class="empty">${d.table.total ? "No work matches." : "Nothing in this window."}</div>`;
}

// A live task is Flow's: the tail points at the backlog on the Tasks tab.
function workTail() {
  return `<div class="muted small">Not started yet lives on the <a href="#tasks?q=stage:backlog">Tasks</a> tab, under backlog.</div>`;
}

const workQ = tblReads(wrk, { tab: "log-work", kinds: ["queue", "log"] });
LOG_PARTS.push({ sec: "work", show: () => workQ.show(), onEvent: workQ.onEvent });
