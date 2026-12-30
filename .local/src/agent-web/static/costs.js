"use strict";
// The Costs tab. /api/costs answers the page hub-core describes (hub_core::costs::page, the one
// the hub TUI draws too); page.js draws it, and this file only wires it: the tab's own table, each
// section table's bar under its prefix, and a click turned into the view keys in the URL, so
// `#costs?by=model&w=7d&q=harness:codex` is a link to that view.

const COSTS_HEAD = pageHead("", "Costs");
// Every source is a file written nightly or per call; only the token snapshots and the chain record
// (Burn's drip) push (onEvent), so the open tab re-reads on the Infra cadence; the server folds
// reads inside two minutes into one.
const COSTS_REFRESH_MS = INFRA_REFRESH_MS;

// The page split around the tab's own table (prefix ""): the sections before it, the table
// section's parts over the bar (its switches), the table, the parts under its rows, and the rest.
function costSplit(d) {
  const page = d?.page || [], at = page.findIndex((s) => s.id === "table");
  if (at < 0) return { before: page, lead: [], table: null, rest: [], after: [] };
  const parts = page[at].parts, i = parts.findIndex((p) => p.kind === "table" && !p.pre);
  if (i < 0) return { before: page.slice(0, at), lead: parts, table: null, rest: [], after: page.slice(at + 1) };
  return { before: page.slice(0, at), lead: parts.slice(0, i), table: parts[i], rest: parts.slice(i + 1), after: page.slice(at + 1) };
}

const cost = tblTab({
  tab: "costs", id: "costs", api: "/api/costs",
  get hint() { return costSplit(cost.data).table?.hint || ""; },
  state: { open: {} }, open: () => cost.open,
  // Every view key in the URL goes to the server: each section table's under its prefix, the cut,
  // the window, the picked day and session, the tool table's window and its opened rows.
  params: (p) => { for (const [k, x] of new URLSearchParams(st.views.costs || "")) if (!p.has(k)) p.set(k, x); },
  head: (t) => {
    const s = costSplit(t.data);
    return innerStrip("costs", t.data.amber) + COSTS_HEAD + viewPage("costs", s.before, cost.open) +
      innerWrap("costs", "table", `<div id="sec-table">${viewParts(s.lead, cost.open)}</div>`);
  },
  lead: () => innerStrip("costs") + COSTS_HEAD,
  wrap: (html) => innerWrap("costs", "table", html),
  body: (t) => { const m = costSplit(t.data).table; return m ? viewRows(m) : ""; },
  tail: (t) => {
    const s = costSplit(t.data);
    return innerWrap("costs", "table", viewParts(s.rest, cost.open)) + viewPage("costs", s.after, cost.open);
  },
  // Each section table under its prefix, made the first time a page holds it.
  got: (t) => viewTables(t.data.page || []).forEach(costTable),
  // A poll repaints the whole tab, unless a section table's search or dropdown is in use: then
  // that table's rows repaint around it and every other table redraws (tblAround).
  draw: (html) => {
    if (tblAround([cost, ...COST_TABLES.values()])) return;
    paint($("costs"), html, cost.open);
  },
});

// The section tables of the one read, by prefix: each table's bar events and its repaint.
const COST_TABLES = new Map();
const costFind = (id) => viewTables(cost.data?.page || []).find((x) => x.id === id);
function costTable(x) {
  if (COST_TABLES.has(x.pre)) return;
  COST_TABLES.set(x.pre, tblTab({
    tab: "costs", id: x.id, el: "costs", pre: x.pre, refresh: () => cost.refresh(), render: () => cost.render(),
    table: () => costFind(x.id)?.view, body: () => { const f = costFind(x.id); return f ? viewRows(f) : ""; },
  }));
}

// A new cut has other columns, so its sort goes back to the cut's own; a new grouping has other
// groups, so the opened one and its session close; another group closes the session.
function costsView(patch) {
  if ("by" in patch) Object.assign(patch, { sort: "", dir: "" });
  if ("g" in patch) Object.assign(patch, { gv: "", sid: "" });
  if ("gv" in patch) Object.assign(patch, { sid: "" });
  cost.view(patch);
}

$("costs").addEventListener("click", (e) => {
  const c = viewClick(e, new URLSearchParams(st.views.costs || ""));
  if (!c) return;
  // The spend table sits above the chart, so the paint scrolls up to it (seekSection).
  if (c.seek) st.section = c.seek;
  costsView(c.patch);
});

// A new token snapshot (watcher.rs `COSTS_EVENT`), sent once the server's kept read is dropped, reads it again.
TABS.costs = tblReads(cost, { ms: COSTS_REFRESH_MS, kinds: ["costs"] });
