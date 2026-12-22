"use strict";
// Sessions' Lanes inner tab: each harness and model's canary grade beside its real work, as the
// hub TUI's Lanes shows it. The rows, their words and each lane's link come from hub-core
// (`agent_lanes`, through /api/lanes); this file only lays them out. A lane's model opens the
// Sessions table on that harness and model, and so does the rest of its row, except on a phone,
// where a tap on the row shows the columns it hides.

const LANES_PRE = "l";

// Each column's header, its class, and whether a phone row names it.
const LANE_COLS = {
  harness: ["harness"], model: ["model"], effort: ["effort"], context: ["context"],
  runs: ["runs", "n", true], pass: ["pass", "n", true], claude: ["claude", "n", true], vs_claude: ["vs claude", "", true], min_run: ["min/run", "n", true],
  items: ["items", "n", true], landed: ["landed", "n", true], redo: ["redo", "n", true], per_pr: ["$/PR", "n", true],
};
const LANE_CELLS = Object.fromEntries(Object.entries(LANE_COLS).map(([k, [, cls = ""]]) =>
  [k, (r, links) => td(r.below ? `${cls} bad`.trim() : cls, tblLink(links[k], r.cells[k]))]));

// The window of the real-work columns, then each source that could not be read.
const lanesHead = (d) => (d ? `${d.work_days ? `<div class="cline muted">Real work over ${esc(d.work_days)}d.</div>` : ""}${errPanels(d.errors)}` : "");

const laneT = tblTab({
  tab: "sessions", id: "lanes", el: "ov-lanes", on: "scroll", pre: LANES_PRE, api: "/api/lanes",
  hint: "search, or harness:codex vs_claude:below", wait: "Loading the lanes.",
  shown: () => !st.sel && sessShows("lanes"), chips: true,
  wrap: (h) => `<div data-tbl="${LANES_PRE}">${h}</div>`,
  head: (t) => lanesHead(t.data),
  body: (t) => tableRows(t.data, LANE_COLS, LANE_CELLS, "No lane in either read.", (_, i) => {
    const href = tblLinks(t.data.table, i).model;
    return href ? ` class="lnr" data-href="${esc(href)}"` : "";
  }),
});
const laneQ = tblReads(laneT);

$("scroll").addEventListener("click", (e) => {
  if (isPhone() || e.target.closest("a, button, select, input, summary")) return;
  const row = e.target.closest("#ov-lanes tr.lnr");
  if (row) location.hash = row.dataset.href;
});
