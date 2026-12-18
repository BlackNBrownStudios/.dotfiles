"use strict";
// Projects' Board inner tab (every project's rows) and the rows under an opened project: the
// shared table (table.js) over the rows from `notes board --json` (/api/board, which filters and
// sorts by the view in the showing tab's URL query): the human sheet and the agent board,
// open ones under their sheet sections (each row's `label`) then the closed ones, each row's
// `when` its queue state and forecast or its close day and PRs, the hub's words for both; each
// profile's Focus is a count linking to the Daily tab. A row opens under itself with its actions.
// Add, start, done, drop, move (to a project or a version, an epic saying where its open children
// go), a release sooner or later, edit (new text or words added to the end, and a detail line),
// priority and tags go through `notes ptask --exact` with the row's raw line (POST /api/board), so
// a row changed elsewhere since this page read it fails the write, and the page says so and
// re-reads. Add and each action that asks for words (done, drop, move, edit, priority, tags,
// reopen) open a dialog (ui.md rule 7); start and a release sooner or later write at once. A
// closed row's one action is Reopen, by its id with why the close was false; notes refuses a row
// that is no longer closed. Nothing watches the notes vault, so the tab reads when shown, after
// each write, on resync, and on Refresh.

const B_OWNERS = ["human", "agent"];
const B_PRIORITIES = ["urgent", "high", "normal", "low"];
// One view serves both places, both on Projects, so what it reads follows the one showing.
const bOnBoard = () => st.tab === "projects" && !pst.open && pTab() === "all";
const bScope = () => (bOnBoard() ? "all" : pst.open);
// The view's head carries its one action, New row, which opens the add dialog (bDialog): a form
// never sits above the tiles (ui.md rule 7).
const bst = tblTab({
  tab: "projects", scroller: "projects",
  id: "board", el: "b-tbl", on: "b-root", refresh: () => refreshBoard(), table: (t) => t.feed?.table,
  shown: () => bOnBoard() || (st.tab === "projects" && !!pst.open), head: () => bHead(), lead: () => bHead(), hint: "search, or area:ui type:fix owner:agent priority:high -tag:ai",
  state: {
    // `msg` is the last row action's outcome under the head, `bad` when it failed.
    feed: null, msg: "", bad: false,
    draft: { key: "", owner: "human", priority: "normal", to: "", text: "" },
    // `sel` is the opened row (bSel); `form` the row action whose dialog is open: { kind, r }, the
    // row as it was read. `controlsKey` is what the add dialog's fields were drawn for.
    form: null, controlsKey: "",
  },
  body: () => bBody(),
});

// The view moves to the place that shows it; rows read for the other scope go with the move.
function bMount(parent) {
  if ($("b-root").parentNode !== $(parent)) $(parent).appendChild($("b-root"));
  if (bst.scope === bScope()) return;
  bst.scope = bScope();
  if (bst.form) dialogClose(B_FORMS[bst.form.kind].id);
  bst.feed = null; bst.err = null; bst.msg = ""; bst.sel = null; bst.form = null; bst.controlsKey = "";
}

// `feed.rows` is the page of the view the server sent (hub_core::table::page, Board's size in
// hub_core::layout); a row's action index is into that list, which the drawn table always is. An answer for a scope no longer showing is dropped, and whatever
// opened the new one reads it. The Projects list has no rows to read.
// The read the shown scope asks for (null when none shows), and its answer as Projects' reads
// (projects.js projQ) hand it over: the scope is the path's.
function bPath() {
  const scope = bScope();
  if (!scope) return null;
  const p = tblParams(st.views.projects);
  if (scope !== "all") p.set("scope", scope);
  const q = p.toString();
  return "/api/board" + (q ? "?" + q : "");
}
function bTake(p) {
  const scope = new URLSearchParams(p.path.split("?")[1] || "").get("scope") || "all";
  if (scope !== bScope()) return;
  if (p.data !== undefined) { bst.feed = p.data; bst.scope = scope; pCountSet("all", p.data?.totals?.agent); }
  bst.err = p.err;
}
// The rows read again (after a write, Refresh, a view change).
const refreshBoard = () => {
  const path = bPath();
  if (!path) return Promise.resolve();
  queryStale(path);
  return query(path, { stale: 0, keep: true }).catch(() => null);
};

// An opened row with an id stays open through a write that rewrites its line; one with no id
// closes, its line being all that names it.
const bSel = (r) => r.sheet + "\n" + (r.id || r.raw);
const bProjKey = (p) => p.profile + "/" + p.project;
const bOpt = (list, cur, label) => list.map((v) => {
  const [val, text] = Array.isArray(v) ? v : [v, v];
  return `<option value="${esc(val)}"${val === cur ? " selected" : ""}>${esc(label ? label(text) : text)}</option>`;
}).join("");

const B_DLG = "b-new";

// The head: Board, over every project's rows or an opened project's, one name for one view. Its
// count is the line under it (hub-core `tasks::count::words`), never a second one here. Refresh
// sits beside New row: nothing watches the notes vault (dashboards.md rule 9), so a row another
// session wrote shows only on a read.
const bHead = () => pageHead(bOnBoard() ? "board" : "p-rows", "Board", null,
  `<button type="button" class="btn" id="b-refresh">Refresh</button>` + dialogButton(B_DLG, "New row") + bWaveHead());

// The projects a row can go to: none until the board is read, so New row opens before the read
// lands (or when it fails) and fills its Project list once it does. A draft is none: dispatch
// never starts its rows past `chore(stage)` (stages.md).
const bTakesWork = (p) => p.stage !== "draft";
const bProjKeys = () => (bst.feed ? bst.feed.projects.filter(bTakesWork).map(bProjKey) : []);

// The add dialog's fields: the row, then where it goes.
function bFields() {
  const d = bst.draft, keys = bProjKeys();
  return `<label>Row<input id="b-text" placeholder="One line" value="${esc(d.text)}" autocomplete="off" enterkeyhint="done" autofocus></label>` +
    `<div class="kb-dlg-row">` +
    `<label>Project<select id="b-proj"><option value="">Pick one</option>${bOpt(keys, d.key)}</select></label>` +
    `<label>Owner<select id="b-owner">${bOpt(B_OWNERS, d.owner)}</select></label>` +
    `<label>Priority<select id="b-prio">${bOpt(B_PRIORITIES, d.priority)}</select></label></div>` +
    `<label>Release<input id="b-to" placeholder="vX.Y.Z, optional" value="${esc(d.to)}" autocomplete="off"></label>`;
}

// Mount the dialog once, and draw its fields again when the projects or the default project
// change, never while it is open (that would eat what is being typed); a change that came while
// it was open is drawn when it closes.
function bDialog() {
  const dlg = dialogMount(B_DLG, "New row", "", { submit: "Add row" });
  if (!dlg.dataset.wired) {
    dlg.dataset.wired = "1";
    $(B_DLG + "-form").addEventListener("submit", (e) => { e.preventDefault(); bAdd(); });
    for (const ev of ["input", "change"]) dlg.addEventListener(ev, bSaveDraft);
    dlg.addEventListener("close", bDialog);
  }
  const key = bst.draft.key + "|" + bst.draft.to + "|" + bProjKeys().join(",");
  if (key === bst.controlsKey || dlg.open) return;
  bst.controlsKey = key;
  $(B_DLG + "-body").innerHTML = bFields();
}

// A row action's outcome, under the head: done in muted text, refused in the error hue.
function bSay(msg, bad = false) { bst.msg = msg; bst.bad = bad; renderBoard(); }

// A row button's pending id: its verb on the row (bSel, which a re-read keeps; the index does not).
const bPend = (verb, r) => `board:${verb}:${bSel(r)}`;
// The opened row, under its line in the table: its whole text and tags, then its actions.
function bRow(r, i) {
  const tags = [r.version, r.tier && "tier " + r.tier, r.worker && "worker " + r.worker,
    r.size && "size " + r.size, r.ask && "#ask", ...(r.tags || []).map((t) => "#" + t)]
    .filter(Boolean).map((t) => `<span class="qtag">${esc(t)}</span>`).join("");
  const meta = [
    `<span class="qprio ${esc(r.priority)}">${esc(r.priority)}</span>`,
    "owner " + esc(r.owner), r.state === "doing" ? "<b>in progress</b>" : "",
    r.since ? "since " + esc(r.since) : "", r.id ? `<code>${esc(r.id)}</code>` : "",
    r.epic || r.parent ? "epic " + bEpic(r, i) : "",
  ].filter(Boolean).join(", ");
  let acts = "";
  if (r.state === "done") {
    // A closed row is the record: its one action is a reopen, when hub-core gives it one.
    acts = (r.actions || []).includes("reopen") ? `<div class="opts"><button class="btn sm" data-reopen="${i}">Reopen...</button></div>` : "";
  } else {
    // The buttons hub-core's `Row::actions` gives this row.
    const can = (a) => (r.actions || []).includes(a);
    acts = `<div class="opts">` +
      (can("start") ? `<button class="btn sm" data-start="${i}"${pendingAttrs(bPend("start", r))}>Start</button>` : "") +
      (can("done") ? `<button class="btn sm" data-done="${i}">Done...</button>` : "") +
      (can("promote") ? `<button class="btn sm" data-promote="${i}" title="one release sooner"${pendingAttrs(bPend("promote", r))}>Sooner</button>` : "") +
      (can("demote") ? `<button class="btn sm" data-demote="${i}" title="one release later"${pendingAttrs(bPend("demote", r))}>Later</button>` : "") +
      (can("move") ? `<button class="btn sm" data-move="${i}">Move...</button>` : "") +
      (can("edit") ? `<button class="btn sm" data-edit="${i}">Edit...</button>` : "") +
      (can("prio") ? `<button class="btn sm" data-prio="${i}">Priority...</button>` : "") +
      (can("tag") ? `<button class="btn sm" data-tag="${i}">Tags...</button>` : "") +
      (can("lane") ? `<button class="btn sm" data-lane="${i}" title="onto the agent board, not started"${pendingAttrs(bPend("lane", r))}>To AI lane</button>` : "") +
      (can("drop") ? `<button class="btn sm" data-drop="${i}">Drop...</button>` : "") + `</div>`;
  }
  return `<div class="kb-card qitem brow"><div class="meta">${meta} ${tags}</div>` +
    `<div class="q">${esc(r.text)}</div>${acts}</div>`;
}

// What a row is leads (its type and area, each its own filterable column), then the epic it
// serves, then what to do about it. Version, size, tier, since and the whole line are the opened
// row's (bRow), so the table fits the screen. Cells run in hub-core's COLUMNS order, as tblHead draws.
const B_COLS = { section: ["section"], type: ["type"], area: ["area"], title: ["title"], epic: ["epic"], priority: ["priority"], state: ["state"], when: ["when"], project: ["project"], owner: ["owner"], id: ["id"], pts: ["pts", "n"] };
const B_SPAN = Object.keys(B_COLS).length;
// The epics chip lists epics only (hub-core `Row::in_default` keeps them out of every other chip but an `id:=` link's),
// each with what hangs under it: the epic, its rows (a count that opens them), priority, project, id.
const E_COLS = { title: ["epic"], rows: ["rows", "n"], priority: ["priority"], project: ["project"], id: ["id"] };
const E_ORDER = Object.keys(E_COLS);
const bEpics = () => bst.feed?.table?.state === "epics";
// The table with its columns in the epics chip's order: hub-core lists `rows` last, so the head
// and the cells below it (bEpicLine) would otherwise disagree.
const bEpicTable = (t) => ({ ...t, columns: E_ORDER.map((k) => t.columns.find((c) => c.key === k)) });
// A column the feed lacks (a hub older than this page) would shift the head over the cells: say so instead.
const bEpicGap = (t) => E_ORDER.find((k) => !t.columns.some((c) => c.key === k));
const bDash = (v) => esc(v == null || v === "" ? "-" : v);
// The row's epic as a link to that row, its parent's id when that row is not on the board,
// or "" when it is under none.
const bEpic = (r, i) => r.epic || r.parent ? tblLink(tblLinks(bst.feed.table, i).epic, r.epic || r.parent) : "";

// One line of the table, and the opened record under it. The title cell holds the row's title
// and what the title leaves out (hub_core::text::title); the epic cell opens the epic. The
// opened row has the whole line.
function bLine(r, i) {
  const open = bSel(r) === bst.sel;
  const s = shownFull(r.summary);
  const sum = s ? `<div class="bsum muted">${esc(s)}</div>` : "";
  // A task under no epic says so, for triage.
  const epic = bEpic(r, i) || `<span class="muted">no epic</span>`;
  const line = `<tr class="jr${open ? " sel" : ""}" data-row="${i}">` +
    `<td><b>${esc(r.label || "")}</b></td><td>${bDash(r.type)}</td><td>${bDash(r.area)}</td>` +
    `<td class="btitle"${r.depth ? ` style="--d:${r.depth}"` : ""}><div class="bt">${bWavePick(r, i)}${esc(shownFull(r.title))}</div>${sum}</td>` +
    `<td class="bepic">${epic}</td>` +
    `<td><span class="qprio ${esc(r.priority)}">${esc(r.priority)}</span></td>` +
    `<td>${r.state === "doing" ? "<b>doing</b>" : esc(r.state)}</td><td class="bwhen">${bDash(r.when)}</td>` +
    `<td>${bDash(r.project)}</td><td>${esc(r.owner)}</td><td><code>${bDash(r.id)}</code></td><td class="n">${bDash(r.points)}</td></tr>`;
  return open ? line + `<tr class="bopen"><td colspan="${B_SPAN}">${bRow(r, i)}</td></tr>` : line;
}

// An epic's line on the epics chip: its title, then its rows as `12 open / 4 done`, linked to
// them (hub-core `Kind::Children`), then priority, project and id. The opened record is bLine's.
function bEpicLine(r, i) {
  const open = bSel(r) === bst.sel;
  const s = shownFull(r.summary);
  const sum = s ? `<div class="bsum muted">${esc(s)}</div>` : "";
  const c = r.children;
  const rows = c ? tblLink(tblLinks(bst.feed.table, i).rows, `${c.open} open / ${c.done} done`) : "-";
  const line = `<tr class="jr${open ? " sel" : ""}" data-row="${i}">` +
    `<td class="btitle"><div class="bt">${esc(shownFull(r.title))}</div>${sum}</td><td class="n">${rows}</td>` +
    `<td><span class="qprio ${esc(r.priority)}">${esc(r.priority)}</span></td>` +
    `<td>${bDash(r.project)}</td><td><code>${bDash(r.id)}</code></td></tr>`;
  return open ? line + `<tr class="bopen"><td colspan="${E_ORDER.length}">${bRow(r, i)}</td></tr>` : line;
}

function bBody() {
  const t = bst.feed.table, rows = bst.feed.rows, one = bScope() !== "all";
  // Lines still in an inbox are rows the triager has not filed: the Filed today chip is the ones it has.
  const waiting = bst.feed.inbox || 0;
  // Focus rows are the Daily tab's (hub_core::tasks counts them): All says how many and links there.
  const focus = one ? [] : bst.feed.focus || [];
  const daily = focus.length ? tblLink(hrefTo("tab", "daily"), `Daily ${focus.map((c) => `${c.profile} ${c.open}`).join(", ")}`) : "";
  // One line, one separator: the chip's count, the tiers (hub-core Tiers::words, `|` already), the
  // inboxes, the Daily link.
  const parts = [esc(bst.feed.count || ""), esc(bst.feed.tiers || ""), waiting ? `${waiting} waiting in inboxes` : "", daily].filter(Boolean);
  const said = bst.msg ? (bst.bad ? errPanel(bst.msg, { id: "b-msg" }) : `<div class="cline muted" id="b-msg">${esc(bst.msg)}</div>`) : "";
  return said + `<div class="muted qstats">${parts.join(" | ")}</div>` +
    errPanels((bst.feed.errors || []).map((e) => `no forecast or queue state: ${errText(e)}`)) +
    (rows.length
      ? bEpics() && bEpicGap(t)
        ? errPanel(`The board feed has no ${bEpicGap(t)} column: restart agent-web to match this page.`, { card: true })
        : tblPanel(bEpics() ? tblHead(bEpicTable(t), E_COLS) : tblHead(t, B_COLS), rows.map(bEpics() ? bEpicLine : bLine))
      : tblEmpty(t, "No rows."));
}

function renderBoard() {
  bWaveSync();
  if (!$("b-tbl")) $("b-root").innerHTML = `<div id="b-tbl"></div>`;
  bDialog();
  bst.render();
}

function bSaveDraft() {
  if (!$("b-text")) return;
  const d = bst.draft;
  d.text = $("b-text").value; d.key = $("b-proj").value; d.priority = $("b-prio").value;
  d.to = $("b-to").value; d.owner = $("b-owner").value;
}

// What a board write changes on the row at once, before notes answers (mutate's patch): a start
// is doing, a done is closed, a drop leaves, a priority takes its pick, a lane move is the
// agent's. hub-core's Row::actions decides the buttons, so the patched row offers what the
// read one will.
const B_PATCH = {
  start: (x) => Object.assign(x, { state: "doing", actions: (x.actions || []).filter((a) => a !== "start") }),
  lane: (x) => Object.assign(x, { owner: "agent", actions: (x.actions || []).filter((a) => a !== "lane") }),
  done: (x) => Object.assign(x, { state: "done", actions: x.id ? ["reopen"] : [] }),
  priority: (x, b) => Object.assign(x, { priority: b.priority }),
};
// The keys a board write moves: the rows, the project cards' counts, the task list, Flow's backlog
// and the up next a start feeds.
const B_WRITES = ["/api/board", "/api/projects", "/api/tasks", "/api/tasks/backlog", "/api/tasks/queued"];
// One board write through mutate: the row shows its new state at once, and a failure (a stale row
// most often) puts it back and is said as notes said it, by `say` (bSay for a row action, the
// dialog's line for an add). The answer, or null.
function bMutate(body, say, pending) {
  const same = (x) => x.raw === body.raw && x.profile === body.profile && x.project === body.project && x.owner === body.owner;
  const one = B_PATCH[body.verb], gone = body.verb === "drop";
  const patch = one || gone ? { "/api/board": (d) => {
    if (!Array.isArray(d?.rows)) return d;
    if (gone) d.rows = d.rows.filter((x) => !same(x)); else d.rows.filter(same).forEach((x) => one(x, body));
    return d;
  } } : null;
  return mutate({ route: "/api/board", params: body, pending, patch, invalidates: B_WRITES, say: (m) => say(m, true) });
}

// Add from the dialog: a refusal stays in it with the draft, a success closes it and says so
// under the head.
async function bAdd() {
  if (mutating(B_DLG)) return;
  bSaveDraft();
  const d = bst.draft;
  if (!d.text.trim()) { dialogSay(B_DLG, "Type the row."); $("b-text").focus(); return; }
  if (!d.key) { dialogSay(B_DLG, "Pick a project."); $("b-proj").focus(); return; }
  const [profile, project] = d.key.split("/");
  dialogSay(B_DLG, "");
  const body = { verb: "add", profile, project, owner: d.owner, text: d.text.trim(), priority: d.priority, to: d.to.trim() };
  const ok = await bMutate(body, (msg) => dialogSay(B_DLG, msg), B_DLG);
  if (!ok) return;
  bSay(`Added to ${d.key} (${d.owner}).`);
  d.text = ""; $("b-text").value = "";
  dialogClose(B_DLG);
}

$("b-root").addEventListener("click", (e) => {
  const t = e.target, rows = bst.feed ? bst.feed.rows : [];
  if (t.id === "b-refresh") { bst.msg = ""; refreshBoard(); return; }
  const d = t.dataset;
  if (t.id === "b-wave-dispatch") { bWaveDispatch(); return; }
  if (t.id === "b-wave-clear") { if (!mutating(B_WAVE)) { bWave.rows.clear(); bst.render(); } return; }
  if (d.wave !== undefined) { bWaveSelect(rows[d.wave]); return; }
  const r = rows[d.start || d.done || d.drop || d.promote || d.demote || d.move || d.edit || d.prio || d.tag || d.reopen || d.lane];
  if (!r) {
    if (t.closest("a")) return;
    const line = t.closest("tr[data-row]");
    if (!line) return;
    const k = bSel(rows[line.dataset.row]);
    bst.sel = bst.sel === k ? null : k;
    bst.render();
    return;
  }
  if (d.start) { bRowWrite(t, { verb: "start" }, r, "Queued: it starts when you are away."); return; }
  if (d.lane) { bRowWrite(t, { verb: "lane", id: r.id }, r, `${r.id} is on the AI lane, not started.`); return; }
  if (d.promote || d.demote) {
    bRowWrite(t, { verb: d.promote ? "promote" : "demote" }, r, d.promote ? "One release sooner." : "One release later.");
    return;
  }
  const kind = d.done ? "done" : d.drop ? "drop" : d.move ? "move" : d.prio ? "priority" : d.tag ? "tag" : d.reopen ? "reopen" : d.edit ? "edit" : "";
  if (kind) bFormOpen(kind, r);
});

// A row button's write (Start, Sooner, Later, To AI lane): pending on the button in the click, said under the head.
async function bRowWrite(button, body, r, okMsg) {
  const a = await bMutate(Object.assign(body, rowTarget(r)), bSay, button.dataset.pending);
  if (a) bSay(okMsg || a.out || "");
}

// A row action that asks for words opens its own dialog (ui.md rule 7), mounted once at the end of
// <body>, so a re-read of the board under it never wipes what is being typed, and a refusal stays
// in it with the words. Each is { id, title, submit }.
const B_FORMS = {
  reopen: { id: "b-reopen", title: "Reopen row", submit: "Reopen" },
  done: { id: "b-done", title: "Mark done", submit: "Mark done" },
  drop: { id: "b-drop", title: "Drop row", submit: "Drop" },
  move: { id: "b-move", title: "Move row", submit: "Move" },
  priority: { id: "b-priority", title: "Set priority", submit: "Set priority" },
  tag: { id: "b-tag", title: "Tags", submit: "Save tags" },
  edit: { id: "b-edit", title: "Edit row", submit: "Save" },
};

// A dialog's fields, the row's text first. Every close says how: done with a proof or why it has
// none, or dropped with why or the id of the row it duplicates (a dropped row stays on the sheet,
// ticked, with its reason). A move goes to a project, a version or both, and an epic's open
// children stay behind on a move to another project: closed, or under another row. A row has one
// priority and one size, so picking another replaces its tag; a release is Move's. An edit is new
// text or words added to the end (notes leaves the rest of the line as it is), and a detail line.
function bFormFields(kind, r) {
  const id = B_FORMS[kind].id, kids = r.children ? r.children.open : 0;
  const input = (name, label, ph, v = "", focus = false) =>
    `<label>${label}<input id="${id}-${name}" value="${esc(v)}" placeholder="${esc(ph)}" autocomplete="off"${focus ? " autofocus" : ""}></label>`;
  const row = `<div class="muted">${esc(r.text)}</div>`;
  if (kind === "reopen") return row + input("in", "Why the close was false", "the PR was reverted", "", true);
  if (kind === "done" || kind === "drop") {
    const done = kind === "done";
    return row + `<label>How<select id="${id}-how">${bOpt(CLOSE_HOW[kind], CLOSE_HOW[kind][0][0])}</select></label>` +
      input("in", done ? "Proof, or why it has none" : "Why, or the row it duplicates", done ? "pr:123, a URL, or why it is unverified" : "stale, superseded, moved: ideas.md, or ar-142", "", true);
  }
  if (kind === "move") {
    const names = [...new Set(bst.feed.projects.filter(bTakesWork).map((p) => p.project))].filter((p) => p !== r.project).sort();
    return row + `<label>Project<select id="${id}-dest" autofocus><option value="">this project</option>${bOpt(names, "")}</select></label>` +
      input("in", "Version", "vX.Y.Z, optional with a project") +
      (kids ? input("kids", `Its ${kids} open children`, "drop, or the row id they go under") : "");
  }
  if (kind === "priority") return row + `<label>Priority<select id="${id}-prio" autofocus>${bOpt(B_PRIORITIES, r.priority)}</select></label>`;
  if (kind === "tag") return row + input("in", "Add", "size/s requested", "", true) + input("rm", "Remove", "ai");
  return row + `<label>How<select id="${id}-how">${bOpt([["text", "New text"], ["append", "Add to the end"]], "text")}</select></label>` +
    input("in", "Words", "", r.text, true) + input("detail", "Detail line", "optional");
}

function bFormOpen(kind, r) {
  const f = B_FORMS[kind], dlg = dialogMount(f.id, f.title, "", { submit: f.submit });
  if (!dlg.dataset.wired) {
    dlg.dataset.wired = "1";
    $(f.id + "-form").addEventListener("submit", (e) => { e.preventDefault(); bFormGo(); });
    dlg.addEventListener("close", () => { if (bst.form && bst.form.kind === kind) bst.form = null; });
    if (kind === "edit") dlg.addEventListener("change", bEditHow);
  }
  bst.form = { kind, r };
  $(f.id + "-body").innerHTML = bFormFields(kind, r);
  dialogOpen(f.id);
}

// Switching the edit between new text and words to add swaps the untouched box (the text, or
// empty); typed words stay.
function bEditHow(e) {
  const r = bst.form && bst.form.r, box = $("b-edit-in");
  if (!r || e.target.id !== "b-edit-how" || !box) return;
  const toText = e.target.value === "text";
  if (box.value === (toText ? "" : r.text)) box.value = toText ? r.text : "";
  box.focus();
}

// The open dialog's write: what is missing, and a refusal, are said in it with what was typed
// kept; a write that went through closes it and says so under the head.
async function bFormGo() {
  const form = bst.form;
  if (!form) return;
  const { kind, r } = form, id = B_FORMS[kind].id;
  if (mutating(id)) return;
  const val = (n) => String($(`${id}-${n}`)?.value ?? "").trim();
  const v = val("in");
  let body, ok;
  if (kind === "priority") {
    const priority = val("prio");
    body = { verb: "priority", priority }; ok = `Priority ${priority}.`;
  } else if (kind === "reopen") {
    if (!v) { dialogSay(id, "Say what made the close false."); return; }
    body = { verb: "reopen", id: r.id, why: v }; ok = `Reopened ${r.id}.`;
  } else if (kind === "done" || kind === "drop") {
    const how = val("how");
    if (!v) { dialogSay(id, CLOSE_NEED[how]); return; }
    body = { verb: kind, [how]: v }; ok = kind === "done" ? "Done." : "Dropped.";
  } else if (kind === "move") {
    const dest = val("dest"), kids = r.children ? r.children.open : 0, children = kids ? val("kids") : "";
    if (!dest && !v) { dialogSay(id, "Pick a project, a version, or both."); return; }
    if (kids && dest && !children) { dialogSay(id, "Say where its open children go: drop, or a row id."); return; }
    if (children && !dest) { dialogSay(id, "Open children stay behind only on a move to another project."); return; }
    body = { verb: "move", dest, to: v, children }; ok = dest ? `Moved to ${dest}.` : `Moved to ${v}.`;
  } else if (kind === "tag") {
    const rm = val("rm");
    if (!v && !rm) { dialogSay(id, "Type a tag to add or remove."); return; }
    body = { verb: "tag", add: v, remove: rm }; ok = "Tags saved.";
  } else {
    const how = val("how"), detail = val("detail");
    // The text as it was is no change: send only the detail line.
    const words = how === "text" && v === r.text ? "" : v;
    if (!words && !detail) { dialogSay(id, how === "text" ? "Type the new text or a detail line." : "Type words to add or a detail line."); return; }
    body = { verb: "edit", [how]: words, detail }; ok = "Edited.";
  }
  dialogSay(id, "");
  // Closing the dialog leaves the write running; a refusal that comes back after it closed is said
  // under the head, since the dialog is gone.
  const done = await bMutate(Object.assign(body, rowTarget(r)), (msg) => (bst.form === form ? dialogSay(id, msg) : bSay(msg, true)), id);
  if (done) bSay(ok);
  if (done && bst.form === form) { bst.form = null; dialogClose(id); }
}

const B_WAVE = "board:wave";
const bWave = { key: "", version: "", rows: new Map() };
const bWaveVersion = () => /^version:=(v[0-9]+\.[0-9]+\.[0-9]+)$/.exec(tblParams(st.views.projects).get("q") || "")?.[1] || "";

function bWaveSync() {
  const version = pst.open ? bWaveVersion() : "";
  const key = version ? pst.open + "/" + version : "";
  if (mutating(B_WAVE) || key === bWave.key) return;
  if (bst.draft.to === bWave.version) bst.draft.to = "";
  bWave.key = key; bWave.version = version; bWave.rows.clear();
  if (version) { bst.draft.key = pst.open; bst.draft.to = version; }
}

const bWaveHere = () => bWave.key && bWave.key === pst.open + "/" + bWaveVersion();

function bWaveHead() {
  if (!bWaveHere()) return "";
  return `<span class="muted">Wave ${esc(bWave.version)}: ${bWave.rows.size} selected</span>` +
    `<button type="button" class="btn" id="b-wave-clear"${pendingAttrs("board:wave-clear", { lock: B_WAVE, off: !bWave.rows.size })}>Clear selection</button>` +
    `<button type="button" class="btn" id="b-wave-dispatch"${pendingAttrs(B_WAVE, { off: !bWave.rows.size })}>Dispatch to AI</button>`;
}

const bWaveCan = (r) => bWaveHere() && bProjKey(r) === pst.open && r.version === bWave.version && r.type !== "epic" && r.state === "open" && (r.actions || []).includes("start");

function bWavePick(r, i) {
  if (!bWaveCan(r)) return "";
  return `<input type="checkbox" data-wave="${i}" aria-label="Select ${esc(shownFull(r.title))} for wave"${bWave.rows.has(bSel(r)) ? " checked" : ""}${pendingAttrs("board:wave-select:" + bSel(r), { lock: B_WAVE })}> `;
}

function bWaveSelect(r) {
  if (!r || mutating(B_WAVE) || !bWaveCan(r)) return;
  const key = bSel(r);
  if (bWave.rows.has(key)) bWave.rows.delete(key); else bWave.rows.set(key, { ...r });
  bst.render();
}

async function bWaveDispatch() {
  if (!bWaveHere() || mutating(B_WAVE) || !bWave.rows.size) return;
  let sent = 0;
  try {
    // Keep the exact lines selected: a changed task must be refused by promote.
    for (const [key, r] of bWave.rows) {
      const ok = await bMutate({ verb: "start", ...rowTarget(r) }, bSay, B_WAVE);
      if (!ok) return;
      bWave.rows.delete(key);
      sent++;
    }
    if (bWaveHere()) bSay(`Queued ${sent} tasks for AI in ${bWave.version}.`);
  } finally {
    renderBoard();
  }
}
