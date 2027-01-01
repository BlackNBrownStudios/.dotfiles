"use strict";
// Release windows on the shared table, on two surfaces. Projects' Sprints inner tab draws every
// project's open and queued windows (`sw`, hub_core::tasks::SprintRow with its times read on the
// server) and each project's last score (`sl`). An opened project's Sprint inner tab draws its own
// windows (`sw` again, its open and queued chips splitting them), its scored past (`sh`,
// hub_core::project_sprints::Past) and By area across sprints (`sa`, read on its own from
// /api/sprints/across). Each table keeps its view keys under its prefix in the Projects URL, so the
// server filters, sorts and pages it. A version in any of them links to that window's own page
// (/api/sprints/page, hub_core::sprint_page): its dates and score, its By area rollup (`sb`) and
// every row with its outcome (`sp`), shown in place of the tables while `pst.sprint` names it. Read
// only while shown, on resync and on a queue change.

const sprShown = () => st.tab === "projects" && (pst.open ? pst.inner === "sprint" && !pst.sprint : pTab() === "sprints");
const sprScope = () => pst.open || "";
const sprst = { data: null, err: null, scope: null };

// A table's tblHead labels from the heads a read sends ({key: word}, hub-core's words); `num`
// names the number columns.
const sprLabels = (heads, num = []) => Object.fromEntries(Object.entries(heads).map(([k, h]) => [k, [h, num.includes(k) ? "n" : "", false]]));
// A group as a query term: one with spaces is quoted.
const sprQuote = (v) => (/\s/.test(v) ? `"${v}"` : v);

// One window's page: its rows' view keys carry the `sp` prefix and its By area's `sb`, so they
// never read the Board tab's.
const spgShown = () => st.tab === "projects" && !!pst.open && pst.inner === "sprint" && !!pst.sprint;
const spgData = () => (spg.data && spg.data.asked === pst.sprint ? spg.data : null);
const SPG_CELL = { type: "kind" };
const spg = tblTab({
  tab: "projects", id: "spg", el: "p-spg", on: "projects", pre: "sp", api: "/api/sprints/page", hint: "search, or group:engineering outcome:carried -type:chore",
  shown: spgShown, wait: "Reading the sprint...",
  table: () => spgData()?.table,
  params: (p) => {
    const [profile, project] = pst.open.split("/");
    p.set("profile", profile); p.set("project", project); p.set("version", pst.sprint);
    for (const [k, x] of tblParams(st.views.projects, "sb")) p.set(k, x);
  },
  wrap: (html) => `<div data-tbl="sp">${html}</div>`,
  head: (t) => spgHead(t.data), body: (t) => spgRows(t.data),
  // A By area search keeps its box: only that table's rows repaint around it.
  draw: (html) => { if (spa.repaint()) return; paint($("p-spg"), html); },
});

// The version page's By area rollup, read with the page: a row narrows the page's rows below to
// that group (a click on their bar's clear gives them back).
const spa = tblTab({
  tab: "projects", id: "spg-area", el: "p-spg", on: "projects", pre: "sb", shown: spgShown,
  refresh: () => spg.refresh(), render: () => spg.render(),
  table: () => spgData()?.area_table, body: () => spgAreas(spgData()),
});

function spgAreas(d) {
  const t = d.area_table, labels = sprLabels(d.area_heads, ["rows", "delivered", "pending", "dropped", "pts"]), cols = tblCols(t, labels);
  const row = (a) => `<tr class="jr" data-spgroup="${esc("group:" + sprQuote(a.group))}" title="rows of ${esc(a.group)}">${cols.map((c) => `<td${c.key === "group" ? "" : ` class="n"`}>${esc(c.key === "pts" ? shownFull(a.pts) : a[c.key])}</td>`).join("")}</tr>`;
  return d.areas.length ? tblPanel(tblHead(t, labels), d.areas.map(row)) : tblEmpty(t, "No row in this window.");
}

// The window's counts as tiles (ui.md rule 8); its committed rows still open are carried once it is cut.
const spgCounts = (g) => `<div class="kb-tiles roomy">` + [[TILE_WORD.committed, g.committed], [TILE_WORD.delivered, g.delivered],
  [g.state === "closed" ? TILE_WORD.carried : TILE_WORD.open, g.open], [TILE_WORD.dropped, g.dropped], [TILE_WORD.interrupts, g.interrupted]]
  .map(([l, n]) => tile(l, n == null ? "-" : String(n), "var(--c-other)")).join("") + `</div>`;

// The version page's top: the way back and to the neighbours, its counts, dates and score, then the By area
// table in its own block.
function spgHead(d) {
  const g = d.page, at = d.area_table;
  const near = (href, text) => (href ? tblLink(href, text) : `<span class="muted">${esc(text)}</span>`);
  return `<nav class="crumb" aria-label="breadcrumb"><a href="#" id="spg-back">All sprints</a> <span class="muted">&gt;</span> <b>${esc(g.version)}</b>` +
    ` ${near(g.prev, "previous")} ${near(g.next, "next")}</nav>` +
    secHead("p-sprint-page", `Sprint ${g.version}`, null) +
    (g.state === "open" ? `<div class="opts"><a class="btn" href="${esc(withQuery(hrefTo("project", pst.open + "/rows"), "q=" + encodeURIComponent("version:=" + g.version)))}">Compose wave</a></div>` : "") +
    `<div class="kb-card">${spgCounts(g)}${g.head.map((l) => `<div class="cline">${esc(shownFull(l))}</div>`).join("")}</div>` +
    errPanels(g.errors) +
    secHead("p-sprint-areas", "By area", at.total) +
    tblBlock("sb", "spg-area", at, "search, or group:Engine", () => spgAreas(d)) +
    secHead("p-sprint-rows", "Rows", d.table.total);
}

function spgRows(d) {
  const t = d.table, labels = sprLabels(d.heads, ["pts"]), cols = tblCols(t, labels);
  const cell = (r, i, k) => {
    if (k === "pts") return `<td class="n">${r.pts}</td>`;
    if (k === "interrupt") return `<td>${r.interrupt ? `<span class="qtag">interrupt</span>` : "-"}</td>`;
    if (k === "title") return `<td class="wrap">${tblLink(tblLinks(t, i).title, shownFull(r.title))}</td>`;
    if (k === "outcome") return `<td${r.outcome === "dropped" ? ` class="warn"` : ""}>${pDash(r.outcome)}</td>`;
    const v = r[SPG_CELL[k] || k];
    return `<td>${k === "id" ? tblLink(tblLinks(t, i).id, v) : pDash(v)}</td>`;
  };
  return d.rows.length
    ? tblPanel(tblHead(t, labels), d.rows.map((r, i) => `<tr>${cols.map((c) => cell(r, i, c.key)).join("")}</tr>`))
    : tblEmpty(t, "No row in this window.");
}

// The page shows in place of the tables; the way back drops the version from the URL.
function sprBack() { if (pst.open) pInner("sprint"); }

// What the pane draws is the read for its own scope; another's is stale and waits for the next. A
// failed re-read keeps this scope's last read, and the pane says so above it (stalePanel).
const sprData = () => (sprst.data && sprst.scope === sprScope() ? sprst.data : null);

// A table of the one /api/sprints read, drawn into its section's placeholder (projects.js) while
// `shown`; a view change re-reads them all.
const sprTable = (id, pre, shown, table, body, hint) => tblTab({
  tab: "projects", id, el: id, on: "projects", pre, hint, shown: () => sprShown() && shown(),
  refresh: () => sprShow(), table: () => sprData()?.[table], body: () => body(sprData()),
  wrap: (html) => `<div data-tbl="${pre}">${html}</div>`, wait: "Reading the sprints...",
});

// The windows: a version links to its page; a finish after the cut is late, a window past its cut
// is over, and a queued one (the next version's, locked while the open one runs) starts at the
// open one's cut.
function sprWindows(d) {
  const t = d.table, labels = sprLabels(d.heads), cols = tblCols(t, labels);
  const cell = (s, i, k) => {
    if (k === "version" || k === "project") return `<td>${tblLink(tblLinks(t, i)[k], s[k])}</td>`;
    if (k === "finish" && s.late) return `<td class="warn">${esc(shownFull(s.finish))} late</td>`;
    if (k === "left" && shownFull(s.left) === "over") return `<td class="warn">over</td>`;
    if (k === "left" && shownFull(s.left) === "queued") return `<td class="muted">queued</td>`;
    // left, done and finish are a Shown chip (an object); the rest of a window's cells are plain words.
    const v = s[k] && typeof s[k] === "object" ? shownFull(s[k]) : s[k];
    return `<td>${pDash(k === "build" && s.build === "none" ? "" : v)}</td>`;
  };
  return d.rows.length
    ? tblPanel(tblHead(t, labels), d.rows.map((s, i) => `<tr>${cols.map((c) => cell(s, i, c.key)).join("")}</tr>`))
    : tblEmpty(t, "No window is open or queued.");
}

// Each project's last scored window, unscoped only.
function sprLast(d) {
  const t = d.last_table, labels = sprLabels(d.last_heads), cols = tblCols(t, labels);
  const cell = (l, i, k) => (k === "line" ? `<td class="wrap muted">${esc(shownFull(l.line))}</td>` : `<td>${tblLink(tblLinks(t, i)[k], l[k])}</td>`);
  return d.last.length
    ? tblPanel(tblHead(t, labels), d.last.map((l, i) => `<tr>${cols.map((c) => cell(l, i, c.key)).join("")}</tr>`))
    : tblEmpty(t, "No project has a scored window.");
}

// A project's scored windows, newest first; the version links to its page and a late cut is marked.
function sprPast(d) {
  const t = d.past_table, labels = sprLabels(d.past_heads, ["committed", "delivered", "carried", "dropped", "interrupted"]), cols = tblCols(t, labels);
  const cell = (p, i, k) => {
    if (k === "version") return `<td>${tblLink(tblLinks(t, i).version, p.version)}</td>`;
    const late = k === "timing" && p.timing && p.timing !== "on time";
    const cls = late ? "warn" : labels[k][1];
    return `<td${cls ? ` class="${cls}"` : ""}>${pDash(p[k])}</td>`;
  };
  return d.past.length
    ? tblPanel(tblHead(t, labels), d.past.map((p, i) => `<tr>${cols.map((c) => cell(p, i, c.key)).join("")}</tr>`))
    : tblEmpty(t, "No window has been cut with a score yet.");
}

const SPR_TABLES = [
  sprTable("p-sw-all", "sw", () => !sprScope(), "table", sprWindows, "search, or project:demo build:held"),
  sprTable("p-sw", "sw", () => !!sprScope(), "table", sprWindows, "search, or version:v0.3.1"),
  sprTable("p-sl", "sl", () => !sprScope(), "last_table", sprLast, "search, or project:demo"),
  sprTable("p-sh", "sh", () => !!sprScope(), "past_table", sprPast, "search, or version:v0.2.0"),
];

// By area across sprints (hub_core::sprint_page::Across) reads every window, so it is its own read
// and the open window never waits on it. One row per area, one column per window, oldest first; a
// cell is the PTS of that window's own By area table. The windows are columns only this table has
// and the server cannot name ahead, so its Row has one column, the area: the header is that
// column's tblHead cell, then one cell per window from the read's `heads`, and the view (search,
// sort, page) works on the area. The area's head is /api/sprints' `group_head`, By area's word.
const sprAcrossTable = () => (sprAcross.data && sprAcross.data.scope === sprScope() ? sprAcross.data.table : null);
const sprAcross = tblTab({
  tab: "projects", id: "p-sa", on: "projects", pre: "sa", api: "/api/sprints/across", hint: "search, or group:Engine",
  shown: () => sprShown() && !!sprScope(), wait: "Reading the sprints...",
  params: (p) => p.set("scope", sprScope()), table: () => sprAcrossTable(),
  wrap: (html) => `<div data-tbl="sa">${html}</div>`,
  head: (t) => errPanels(t.data.errors), body: (t) => sprAcrossRows(t.data),
  // The section's count above the table is this read's.
  after: () => { if (st.tab === "projects") renderProjects(); },
});
// The view keys of the tables /api/sprints answers in one read.
const SPR_KEYS = ["sw", "sl", "sh"];
const sprPath = () => {
  const p = new URLSearchParams();
  if (sprScope()) p.set("scope", sprScope());
  for (const pre of SPR_KEYS) for (const [k, x] of tblParams(st.views.projects, pre)) p.set(k, x);
  const q = p.toString();
  return "/api/sprints" + (q ? "?" + q : "");
};

// The pane's reads: one window's page while it shows, else the windows for the shown scope and,
// under an opened project, By area across them. What this browser kept for the same scope and view
// draws at once; another's answer is not this pane's. The server's caches mark them stale
// (QUERY_READY), so a queue change reads them again.
const sprQ = tblReads([spg, sprAcross], {
  tab: "projects-sprints",
  shown: () => spgShown() || sprShown(),
  reads: () => (spgShown() ? [spg.path()] : [sprPath(), sprScope() && sprAcross.path()]),
  keys: ["/api/sprints"],
  got(p, path) {
    const mine = p.data !== undefined && p.path === path, failed = !!p.err && p.errPath === path;
    if (mine) {
      sprst.data = p.data; sprst.scope = sprScope();
      if (!sprScope()) pCountSet("sprints", p.data.table.total);
    }
    if (mine || failed) sprst.err = failed ? p.err : null;
  },
  draw() { if (spgShown()) spg.render(); else if (st.tab === "projects") renderProjects(); },
});
// The shown sprint pane, drawn at once from what is held: sprShow reads what is stale, old or under
// another view (a show, an open, an inner tab, a view change), refreshSprints reads it again
// whatever its age (an event).
const sprShow = () => sprQ.show();
const refreshSprints = () => { queryStale(["/api/sprints", "/api/sprints/across", "/api/sprints/page"]); return sprQ.show(); };

function sprAcrossRows(a) {
  const t = a.table, d = sprData();
  const wins = a.heads.map((h) => `<th class="n" data-label="${esc(h.version)}">${tblLink(h.link, h.version)}</th>`).join("");
  const row = (l) => `<tr><td>${esc(l.group)}</td>${l.cells.map((c) => (c == null ? `<td class="n muted">-</td>` : `<td class="n">${esc(c)}</td>`)).join("")}</tr>`;
  // The window cells close the area column's header row (its Row has no facet, so no filter row follows).
  return a.lines.length
    ? tblPanel(tblHead(t, { group: [d ? d.group_head : "", "", false] }).replace("</tr>", wins + "</tr>"), a.lines.map(row))
    : tblEmpty(t, "No window has a row yet.");
}

// Every sprint table on screen draws into its placeholder; renderProjects calls this after it paints.
function sprRender() {
  for (const t of SPR_TABLES) t.render();
  sprAcross.render();
}

$("projects").addEventListener("click", (e) => {
  if (e.target.closest("#spg-back")) { e.preventDefault(); sprBack(); }
  const g = e.target.closest("[data-spgroup]");
  if (g && spgShown()) spg.view({ q: g.dataset.spgroup });
});
