"use strict";
// Release windows (/api/sprints, hub_core::tasks::SprintRow with its times read on the server,
// and hub_core::project_sprints for the scored past), on two surfaces that share this table:
// Projects' Sprints inner tab (every project's open and queued windows, then each project's last
// score) and an opened project's Sprint inner tab (its open window, the ones queued behind it,
// its Past sprints and By area across sprints, read on its own from /api/sprints/across). A version in any of them links to that window's own page (/api/sprints/page,
// hub_core::sprint_page): its dates and score, a By area rollup and every row with its outcome on
// the shared table, shown in place of the list while `pst.sprint` names it. Read only while
// shown, on resync and on a queue change.

const sprShown = () => st.tab === "projects" && (pst.open ? pst.inner === "sprint" && !pst.sprint : pTab() === "sprints");
const sprScope = () => pst.open || "";
const sprst = { data: null, err: null, scope: null, across: null, acrossScope: null };

// One window's page: its view keys carry the `sp` prefix, so they never read the Board tab's.
const spgShown = () => st.tab === "projects" && !!pst.open && pst.inner === "sprint" && !!pst.sprint;
// The rows' tblHead labels: each column's word is the page's `heads` (hub_core::sprint_page::ROW_HEADS);
// only PTS is a number column.
const spgCols = (heads) => Object.fromEntries(Object.entries(heads).map(([k, h]) => [k, [h, k === "pts" ? "n" : "", false]]));
const SPG_CELL = { type: "kind" };
const spg = tblTab({
  tab: "projects", id: "spg", el: "p-spg", on: "projects", pre: "sp", api: "/api/sprints/page", hint: "search, or group:engineering outcome:carried -type:chore",
  shown: spgShown, wait: "Reading the sprint...",
  table: (t) => (t.data && t.data.asked === pst.sprint ? t.data.table : null),
  params: (p) => { const [profile, project] = pst.open.split("/"); p.set("profile", profile); p.set("project", project); p.set("version", pst.sprint); },
  wrap: (html) => `<div data-tbl="sp">${html}</div>`,
  head: (t) => spgHead(t.data), body: (t) => spgRows(t.data),
});

// The By area columns the phone row shows: the area leads, three counts glance, the rest wait in the row.
const AREA_ROLE = { group: "lead", rows: "glance", delivered: "glance", pts: "glance" };

// The version page's top: the way back and to the neighbours, its dates and score, then the By area
// rollup; a row of it narrows the rows below to that group (a click on the bar's clear gives them back).
function spgHead(d) {
  const g = d.page, heads = d.area_heads, keys = Object.keys(heads);
  const near = (href, text) => (href ? tblLink(href, text) : `<span class="muted">${esc(text)}</span>`);
  const quote = (v) => (/\s/.test(v) ? `"${v}"` : v);
  const area = (a) => `<tr class="jr" data-tqc="${esc("group:" + quote(a.group))}" title="rows of ${esc(a.group)}">${keys.map((k) => `<td${k === "group" ? "" : ` class="n"`}>${esc(a[k])}</td>`).join("")}</tr>`;
  return `<nav class="crumb" aria-label="breadcrumb"><a href="#" id="spg-back">All sprints</a> <span class="muted">&gt;</span> <b>${esc(g.version)}</b>` +
    ` ${near(g.prev, "previous")} ${near(g.next, "next")}</nav>` +
    secHead("p-sprint-page", `Sprint ${g.version}`, null) +
    `<div class="kb-card">${g.head.map((l) => `<div class="cline">${esc(l)}</div>`).join("")}</div>` +
    errPanels(g.errors) +
    secHead("p-sprint-areas", "By area", g.by_area.length) +
    (g.by_area.length
      ? tblPanel(`<tr>${keys.map((k) => `<th${k === "group" ? "" : ` class="n"`}${AREA_ROLE[k] ? ` data-role="${AREA_ROLE[k]}" data-named` : ""}>${esc(heads[k])}</th>`).join("")}</tr>`, g.by_area.map(area), "", { data: { tbl: "sp" } })
      : `<div class="kb-card muted">No row in this window.</div>`) +
    secHead("p-sprint-rows", "Rows", d.table.total);
}

function spgRows(d) {
  const t = d.table, labels = spgCols(d.heads), cols = t.columns.filter((c) => labels[c.key]);
  const cell = (r, i, k) => {
    if (k === "pts") return `<td class="n">${r.pts}</td>`;
    if (k === "interrupt") return `<td>${r.interrupt ? `<span class="qtag">interrupt</span>` : "-"}</td>`;
    if (k === "title") return `<td class="wrap">${esc(r.title)}</td>`;
    if (k === "outcome") return `<td${r.outcome === "dropped" ? ` class="warn"` : ""}>${pDash(r.outcome)}</td>`;
    const v = r[SPG_CELL[k] || k];
    return `<td>${k === "id" ? tblLink(tblLinks(t, i).id, v) : pDash(v)}</td>`;
  };
  return d.rows.length
    ? tblPanel(tblHead(t, labels), d.rows.map((r, i) => `<tr>${cols.map((c) => cell(r, i, c.key)).join("")}</tr>`))
    : tblEmpty(t, "No row in this window.");
}

// The page shows in place of the list; the way back drops the version from the URL.
function sprBack() { if (pst.open) pInner("sprint"); }

const sprPath = () => "/api/sprints" + (sprScope() ? "?scope=" + encodeURIComponent(sprScope()) : "");
// By area across sprints reads every window, so it is its own read (/api/sprints/across) and the
// open window never waits on it; a failed read is the table's one error.
const sprAcrossPath = () => sprScope() && "/api/sprints/across?scope=" + encodeURIComponent(sprScope());

// The pane's reads: one window's page while it shows, else the windows for the shown scope and,
// under an opened project, By area across them. What this browser kept for the same scope draws
// at once; another scope's answer is not this pane's. The server's caches mark them stale
// (QUERY_READY), so a queue change reads them again.
const sprQ = tblReads(spg, {
  tab: "projects-sprints",
  shown: () => spgShown() || sprShown(),
  reads: () => (spgShown() ? [spg.path()] : [sprPath(), sprAcrossPath()]),
  keys: ["/api/sprints", "/api/sprints/across"],
  got(p, path) {
    const mine = p.data !== undefined && p.path === path, failed = !!p.err && p.errPath === path;
    if (p.key === "/api/sprints") {
      if (mine) {
        sprst.data = p.data; sprst.scope = sprScope();
        if (!sprScope()) pCountSet("sprints", p.data.rows.length);
      }
      if (mine || failed) sprst.err = failed ? p.err : null;
      return;
    }
    if (!mine && !failed) return;
    const got = mine ? p.data : { heads: [], lines: [], errors: [] };
    sprst.across = failed ? { ...got, errors: [...(got.errors || []), p.err] } : got;
    sprst.acrossScope = sprScope();
  },
  draw() { if (spgShown()) spg.render(); else if (st.tab === "projects") renderProjects(); },
});
// The shown sprint pane, drawn at once from what is held: sprShow reads what is stale or old (a
// show, an open, an inner tab), refreshSprints reads it again whatever its age (an event).
const sprShow = () => sprQ.show();
const refreshSprints = () => { queryStale(["/api/sprints", "/api/sprints/across", "/api/sprints/page"]); return sprQ.show(); };

// What the pane draws is the read for its own scope; another's is stale and waits for the next. A
// failed re-read keeps this scope's last read, and the pane says so above it (stalePanel).
const sprData = () => (sprst.data && sprst.scope === sprScope() ? sprst.data : null);
const sprAcrossData = () => (sprst.across && sprst.acrossScope === sprScope() ? sprst.across : null);

// The windows `rows` as one table; a version is the link to its page.
function sprTable(d, rows) {
  const keys = d.table.columns.map((c) => c.key);
  const role = Object.fromEntries(d.table.columns.map((c) => [c.key, c.role || ""]));
  const th = (k) => `<th data-role="${role[k] || ""}" data-label="${esc(d.heads[k] || k)}">${esc(d.heads[k] || k)}</th>`;
  const cell = (s, i, k) => {
    if (k === "version") return `<td>${tblLink(tblLinks(d.table, i).version, s.version)}</td>`;
    if (k === "finish" && s.late) return `<td class="warn">${esc(s.finish)} late</td>`;
    if (k === "left" && s.left === "over") return `<td class="warn">over</td>`;
    // The next version's sprint, locked while the open one runs: STARTED is the open one's cut.
    if (k === "left" && s.left === "queued") return `<td class="muted">queued</td>`;
    return `<td>${pDash(k === "build" && s.build === "none" ? "" : s[k])}</td>`;
  };
  const at = new Map(d.rows.map((s, i) => [s, i]));
  const body = rows.map((s) => `<tr>${keys.map((k) => cell(s, at.get(s), k)).join("")}</tr>`).join("");
  return tblPanel(`<tr>${keys.map(th).join("")}</tr>`, body);
}

// A header cell of a sprint table: `word` is the head /api/sprints sends (`.tbl th` uppercases it),
// `role` how a phone draws the column (lead, glance, or empty for one that waits for a tap).
const sprTh = (word, role = "", cls = "") => `<th${cls ? ` class="${cls}"` : ""} data-role="${role}" data-label="${esc(word)}">${esc(word)}</th>`;
// A row of header cells, one per key of `heads` ({key: word}), each with its phone role.
const sprHead = (heads, roles) => `<tr>${Object.entries(heads).map(([k, h]) => sprTh(h, roles[k])).join("")}</tr>`;

// Projects' Sprints inner tab: every project's open and queued windows, then each project's last score.
const SPR_LAST_ROLE = { project: "lead", version: "glance", line: "glance" };
function sprAll(d) {
  const last = d.last || [];
  return secHead("sprints", "Sprints", d.rows.length) +
    (d.rows.length ? sprTable(d, d.rows) : `<div class="kb-card muted">No window is open or queued.</div>`) +
    secHead("", "Last score", last.length) +
    (last.length ? tblPanel(sprHead(d.last_heads, SPR_LAST_ROLE),
      last.map((l) => `<tr><td>${esc(l.project)}</td><td>${esc(l.version)}</td><td class="wrap muted">${esc(l.line)}</td></tr>`))
      : `<div class="kb-card muted">No project has a scored window.</div>`);
}

// Past's columns are the keys of `d.past_heads` (hub_core::project_sprints::PAST_HEADS), each a
// field of the window; the phone leads with the version and glances at two.
const SPR_PAST_ROLE = { version: "lead", delivered: "glance", timing: "glance" };
// The scored windows, newest first; the version links to its page.
function sprPast(d, past) {
  if (!past.length) return `<div class="kb-card muted">No window has been cut with a score yet.</div>`;
  const keys = Object.keys(d.past_heads);
  const body = past.map((p) => `<tr>${keys.map((k) => k === "version" ? `<td>${tblLink(p.link, p.version)}</td>` :
    `<td${p.timing && p.timing !== "on time" && k === "timing" ? ` class="warn"` : ""}>${pDash(p[k])}</td>`).join("")}</tr>`).join("");
  return tblPanel(sprHead(d.past_heads, SPR_PAST_ROLE), body);
}

// By area across sprints (hub_core::sprint_page::Across): one row per area, one column per window,
// oldest first; a cell is the PTS of that window's own By area table, points delivered of the area's.
// The area column's head is `d.group_head`, the same word as By area's.
function sprAcross(d, a) {
  if (!a) return `<div class="muted">Reading the sprints...</div>`;
  const errs = errPanels(a.errors);
  if (!a.lines.length) return errs + `<div class="kb-card muted">No window has a row yet.</div>`;
  const head = `<tr>${sprTh(d.group_head, "lead")}${a.heads.map((h) => `<th class="n" data-label="${esc(h.version)}">${tblLink(h.link, h.version)}</th>`).join("")}</tr>`;
  const row = (l) => `<tr><td>${esc(l.group)}</td>${l.cells.map((c) => (c == null ? `<td class="n muted">-</td>` : `<td class="n">${esc(c)}</td>`)).join("")}</tr>`;
  return errs + tblPanel(head, a.lines.map(row));
}

$("projects").addEventListener("click", (e) => {
  if (e.target.closest("#spg-back")) { e.preventDefault(); sprBack(); }
});
