"use strict";
// The Schedules tab. /api/schedules answers the page hub-core describes (hub_core::schedules::page,
// the one the hub TUI draws too); page.js draws it, and this file only wires it: the table through
// the shared tblTab, and a row's click turned into the view key `open` in the URL, or an agentctl
// row's runner page on Sessions' Runners.

// Nothing here pushes to a browser, and a schedule changes by the hour.
const SCHEDULES_REFRESH_MS = 60e3;
const schst = tblTab({
  tab: "schedules", id: "sched", el: "schedules", api: "/api/schedules",
  get hint() { return viewSplit(schst.data).table?.hint || ""; },
  // Every view key in the URL goes to the server, the opened row's included.
  params: (p) => { for (const [k, x] of new URLSearchParams(st.views.schedules || "")) if (!p.has(k)) p.set(k, x); },
  head: (t) => {
    const s = viewSplit(t.data);
    return pageHead("schedules", "Schedules", tblCount(t.data.table)) + viewPage("schedules", s.before) + viewParts(s.lead);
  },
  body: (t) => { const m = viewSplit(t.data).table; return m ? viewRows(m) : ""; },
  tail: (t) => {
    const s = viewSplit(t.data);
    return viewParts(s.rest) + viewPage("schedules", s.after) + readLine(t.data?.at);
  },
});

$("schedules").addEventListener("click", (e) => {
  const c = viewClick(e, new URLSearchParams(st.views.schedules || ""));
  if (!c) return;
  if ("runner" in c.patch) { location.hash = hrefTo("runner", c.patch.runner); return; }
  // The opened row's detail draws under the table, so the paint scrolls down to it (seekSection).
  if (c.patch.open) st.section = "detail";
  schst.view(c.patch);
});

TABS.schedules = tblReads(schst, { ms: SCHEDULES_REFRESH_MS });
