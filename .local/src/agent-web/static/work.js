"use strict";
// Log's Work table: the finished work across every project, live items being Flow's. /api/tasks/work
// answers the section hub-core describes (hub_core::worklog::page, the one the hub TUI draws too);
// page.js draws it on the shared table (table.js). The server applies the day window and the view,
// failed first and then the newest until a header says otherwise; `wday` in Log's URL is the one day
// parameter (the stepper, the keys and the chart bars write it too), so a filtered view is a link.

const WORK_WINDOWS = [["today", "Today"], ["", "7d"], ["30d", "30d"], ["all", "All"]];

const wrk = tblTab({
  tab: "log", id: "work", el: "log-work", pre: "w", api: "/api/tasks/work", wait: "Loading.",
  shown: () => logShows("work"),
  get hint() { return viewSplit(wrk.data, "work").table?.hint || ""; },
  params: (p) => { if (workDay()) p.set("wday", workDay()); },
  days: () => ({ key: "day", on: workDay(), windows: WORK_WINDOWS, date: true }),
  reset: () => syncDay(),
  head: (t) => pageHead("work", "Work", tblCount(t.data.table)) + viewParts(viewSplit(t.data, "work").lead),
  body: (t) => { const m = viewSplit(t.data, "work").table; return m ? viewRows(m) : ""; },
});

const workQ = tblReads(wrk, { tab: "log-work", kinds: ["queue", "log"] });
LOG_PARTS.push({ sec: "work", show: () => workQ.show(), onEvent: workQ.onEvent });
