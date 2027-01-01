"use strict";
// The Tasks tab: every task at every stage as one list, from /api/tasks (hub_core::tasks::all, ar-8178).
// The table is the shared one (table.js): the server filters and sorts by the view in the URL, so
// `stage:running project:dotfiles type:fix` is the same query on every list that reads it. A row
// opens under itself with the facts its stage gives it and, when a queue item works it, the
// actions the pipeline names for that stage (the server's `actions`), each on the item's slug. The
// board's own verbs (start, move, edit, done) and the inbox's stay on an opened project's Rows
// (board.js) until the Tasks table carries them by stage.

// The board feed behind the list is kept 30 s (agent-web board.rs KEPT_SECS) and `notes` pushes
// no event, so a read on a timer is the freshness bound; the queue's and the inbox's events and
// Refresh read sooner.
const TASKS_REFRESH_MS = 30e3;
const TASKS_KINDS = ["queue", "outbox"];

const tkt = tblTab({
  tab: "tasks", id: "tasks", el: "tasks", api: "/api/tasks",
  hint: "search, or stage:running project:dotfiles type:fix priority:high -tag:ai",
  head: (t) => tasksHead(t.data), body: (t) => tasksBody(t),
});

// Cells run in hub-core's COLUMNS order, as tblHead draws them.
const TASKS_COLS = { type: ["type"], area: ["area"], title: ["title"], epic: ["epic"], priority: ["priority"], when: ["when"], project: ["project"], owner: ["owner"], id: ["id"], stage: ["stage"], source: ["source"], worker: ["worker"] };
const TASKS_SPAN = Object.keys(TASKS_COLS).length;
const tkDash = (v) => esc(v == null || v === "" ? "-" : v);

function tasksHead(d) {
  return pageHead("tasks", "Tasks", null, `<button type="button" class="btn" id="tasks-refresh">Refresh</button>`) +
    errPanels((d.errors || []).map((e) => `unread: ${errText(e)}`));
}

// An opened row: what the stage knows of it, then its stage's actions on its item. item-reopen
// is left out: only Flow knows a close failed, which is when it applies.
function tasksOpen(r, L) {
  const meta = [
    `<span class="qprio ${esc(r.priority)}">${esc(r.priority)}</span>`, "owner " + esc(r.owner), esc(r.stage),
    r.since ? "since " + esc(r.since) : "", r.started ? "started " + esc(r.started) : "",
    r.id ? `<code>${tblLink(L.id, r.id)}</code>` : "", r.item ? `item <code>${tblLink(hrefTo("row", r.item), r.item)}</code>` : "",
    r.pr ? "PR " + esc(r.pr) : "", r.account ? "account " + esc(r.account) : "",
  ].filter(Boolean).join(", ");
  const tags = [r.version, r.tier && "tier " + r.tier, r.size && "size " + r.size, ...(r.tags || []).map((t) => `#${t}`)]
    .filter(Boolean).map((t) => `<span class="qtag">${esc(t)}</span>`).join("");
  const blocked = (r.blocked || []).map((b) => `<span class="cchip warn">${esc(shownFull(b))}</span>`).join(" ");
  const why = [r.why && `<div class="cline muted">${esc(shownFull(r.why))}</div>`, r.verdict && `<div class="cline muted">verdict: ${esc(r.verdict)}</div>`, blocked && `<div class="cline">${blocked}</div>`].filter(Boolean).join("");
  const names = (r.actions || []).filter((n) => n !== "item-reopen");
  const bar = r.item && names.length ? `<div class="opts">${actBar(`task:${r.key}`, names, { target: r.item }, tkt.refresh, { on: "item" })}</div>` : "";
  return `<div class="kb-card qitem brow"><div class="meta">${meta} ${tags}</div><div class="q">${esc(r.text)}</div>${why}${bar}</div>`;
}

function tasksRow(r, i, t) {
  const open = r.key === tkt.sel;
  const L = tblLinks(t, i);
  const epic = r.epic || r.parent ? tblLink(L.epic, r.epic || r.parent) : "-";
  const line = `<tr class="jr${open ? " sel" : ""}" data-key="${esc(r.key)}">` +
    `<td>${tkDash(r.type)}</td><td>${tkDash(r.area)}</td><td class="btitle"${r.depth ? ` style="--d:${r.depth}"` : ""}><div class="bt">${esc(shownFull(r.title))}</div></td>` +
    `<td class="bepic">${epic}</td><td><span class="qprio ${esc(r.priority)}">${esc(r.priority)}</span></td><td class="bwhen">${L.when ? tblLink(L.when, r.when) : tkDash(r.when)}</td>` +
    `<td>${tkDash(r.project)}</td><td>${tkDash(r.owner)}</td><td><code>${tblLink(L.id, r.id || r.item)}</code></td>` +
    `<td><b>${tkDash(r.stage)}</b></td><td>${tkDash(r.source)}</td><td>${tkDash(r.worker)}</td></tr>`;
  return open ? line + `<tr class="bopen"><td colspan="${TASKS_SPAN}">${tasksOpen(r, L)}</td></tr>` : line;
}

function tasksBody(t) {
  const d = t.data, v = d.table;
  return d.rows.length ? tblPanel(tblHead(v, TASKS_COLS), d.rows.map((r, i) => tasksRow(r, i, v))) : tblEmpty(v, "No tasks.");
}

$("tasks").addEventListener("click", (e) => {
  const t = e.target;
  if (t.closest("#tasks-refresh")) { tkt.refresh(); return; }
  if (t.closest("a, button, .bopen")) return;
  const tr = t.closest("tr.jr");
  if (!tr) return;
  tkt.sel = tkt.sel === tr.dataset.key ? null : tr.dataset.key;
  tkt.render();
});

TABS.tasks = tblReads(tkt, { ms: TASKS_REFRESH_MS, kinds: TASKS_KINDS });
