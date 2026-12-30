"use strict";
// The inbox's panel on Flow (`#flow/inbox`, queue.js draws it under the rail when the inbox is
// picked): one row per line waiting in the outbox and in each project's `## Inbox`, the lines the
// rail counts (notes-cli `board --json` `inbox`), with who put it there, how long it has waited,
// why it is held and the answer a triage dry run kept for it (hub_core::intake_review). It is the
// shared table (tblTab, view keys under `i`): GET /api/tasks/inbox is the inbox stage of the tasks
// list, one tasks row per line with the line itself as its `detail`, and sends the page of rows
// with their summary. Every button is a row of the action table, so the page writes nothing
// itself: Propose is `intake-propose` (the dry run that keeps answers), File as, Dup of and Skip
// change a kept answer (`intake-change`), To sheet sets it to file the line on the human's sheet
// (`intake-change` with lane human, QUEUE.md's `to-sheet` exit), Apply files the approved ones
// (`intake-apply`), Move routes an outbox line (`outbox-move`, `notes outbox move`), and Drop takes
// any line out filing nothing: an outbox line by `outbox-drop` (`notes outbox drop`), a project's
// line by `inbox-drop` (`notes ptask <p> --exact inbox drop`, from its sheet's owner; no why stamps `none given`). Each project with lines or switched off carries its `#inbox/off`
// switch, written by the action table's row project-switch, the writer Settings uses. A line with no kept answer
// changes only after Propose keeps one; a line no dry run or apply reads (its project switched off,
// or on an agent sheet) still permits Edit and Drop. Dropped lists the saved entries, the
// captures' too (`captures-restore`, `notes inbox restore`), and restores them through the same CLI action table.

// The quiet wait before a pushed event re-reads the review: a UI debounce, not a poll. The outbox
// autosaves every 1.5s while typing and each save is an event. A resync reads at once (flowQ).
const TRI_EVENT_IDLE_MS = 5000;
// The kinds that drop the server's copy: outbox.rs REVIEW_KINDS, written here by agent-web's
// the_mirrored_declarations test (`AGENT_WEB_REGEN=1`), which fails when this drifts.
const TRI_EVENT_KINDS = ["outbox", "settings"];
// The columns drawn, by the tasks row's keys (hub_core::tasks::Row): `title` is the line, `since`
// its day, `hold` why it is held and `answer` the kept answer; `owner` is not drawn, so its facet
// sits in the bar. The approve box leads the line, the buttons follow the answer.
const TRI_COLS = { title: ["line"], project: ["project"], source: ["source"], since: ["age", "n"], hold: ["why held"], answer: ["kept answer"] };
const TRI_API = "/api/tasks/inbox";
const triMode = () => new URLSearchParams(st.views.flow || "").get("iview") === "dropped" ? "dropped" : "waiting";
function triSelect(mode) {
  const q = new URLSearchParams(st.views.flow || "");
  if (mode === "dropped") q.set("iview", mode); else q.delete("iview");
  setQuery(q.toString());
}

// The inbox is a table on the shared table (table.js `tblTab`, docs/dashboards.md rule 7): the
// server applies the view under the `i` keys (`iq is isort idir ipg`) and sends one page with its
// summary, so search, `key:value` filters, the facets, sort, state tiles and the pager are the
// same as every other table's, and a filtered inbox is a link. `approved` holds kept-answer hashes,
// so a filter or a page change keeps them. One write runs at a time: every control locks on `tri`
// while one is pending (triPend), and only the clicked one spins.
const tri = tblTab({
  tab: "flow", id: "qi", el: "q-inbox", on: "flow", pre: "i", api: TRI_API,
  hint: "search, or project:dotfiles source:red -owner:agent",
  shown: () => st.tab === "flow" && !!$("q-inbox") && triMode() !== "dropped",
  state: { approved: new Set(), said: null, built: false, timer: null },
  got: () => triKeep(),
  wrap: (h) => `<div data-tbl="i">${h}</div>`,
  head: () => triHead(tri.data), body: () => triBody(tri.data),
  render: () => triRender(),
});

// The approvals the page holds: only lines still waiting with a kept answer stay approved, by
// the server's `live`, every such line whether this view shows it or not.
function triKeep() {
  const live = new Set(tri.data?.live || []);
  for (const h of [...tri.approved]) if (!live.has(h)) tri.approved.delete(h);
}

const TRI_DROPPED_API = "/api/intake/dropped";
const TRI_DROPPED_COLS = { text: ["line"], from: ["project"], profile: ["profile"], owner: ["owner"], day: ["dropped"], why: ["why"], by: ["by"] };
const triDropped = tblTab({
  tab: "flow", id: "qd", el: "q-inbox", on: "flow", pre: "d", api: TRI_DROPPED_API,
  hint: "search, or from:dotfiles why:stale",
  shown: () => st.tab === "flow" && !!$("q-inbox") && triMode() === "dropped",
  wrap: (h) => `<div data-tbl="d">${h}</div>`,
  head: (t) => errPanels(t.data?.errors || []) + triSaid(),
  body: (t) => triDroppedBody(t.data),
  render: () => triRender(),
});
const triTable = () => triMode() === "dropped" ? triDropped : tri;
const triRead = () => triTable().refresh();
const triSaid = () => tri.said ? (tri.said.ok ? `<div class="cline muted">${esc(tri.said.text)}</div>` : errPanel(tri.said.text)) : "";
const triPlace = (l) => l.owner == null ? {} : { project: l.from, owner: l.owner || "", ...(l.profile ? { profile: l.profile } : {}) };

function triDroppedBody(d) {
  if (!d.rows.length) return tblEmpty(d.table, "No dropped lines remain in the outbox, the project inboxes or the captures.");
  const cols = d.table.columns.map((c) => c.key).filter((k) => TRI_DROPPED_COLS[k]);
  const rows = d.rows.map((l, i) => {
    const cell = { text: `${esc(shownFull(l.text))} <button type="button" class="btn sm" data-t="restore" data-i="${i}"${triPend(`restore:${l.raw}`)}>Restore</button>`, from: triFrom(l), profile: esc(l.profile), owner: esc(l.owner || ""), day: esc(l.day || ""), why: esc(shownFull(l.why)), by: esc(l.by) };
    return `<tr>${cols.map((k) => `<td>${cell[k]}</td>`).join("")}</tr>`;
  });
  return tblPanel(tblHead(d.table, TRI_DROPPED_COLS), rows);
}
// Each row's line (hub_core::intake_review `Line`) is its `detail`.
const triRows = () => (tri.data?.rows || []).map((r) => r.detail).filter(Boolean);

// An outbox or captures line has no owner, and its `from` is the store; a project's line names the
// owner of the sheet it waits on (hub_core intake_review `owner`), so a project that happens to be
// named `outbox` is still a project. The store leads the action's name (`captures-restore`).
const triStore = (l) => l.owner == null ? l.from : "inbox";
const triOutbox = (l) => triStore(l) === "outbox";
const triWhere = (l) => l.owner == null ? `the ${l.from}` : `${l.from}'s inbox`;
const triPend = (id, off = false) => pendingAttrs(`tri:${id}`, { lock: "tri", off });
const triFrom = (l) => (l.owner == null ? `<span class="muted">${esc(l.from)}</span>` : `<a class="wl" href="${hrefTo("project", l.from)}">${esc(l.from)}</a>`);

function triLine(l, i, opts, cols = Object.keys(TRI_COLS)) {
  const says = l.off ? `${shownFull(l.held) || "inbox off"}: no sweep reads it` : shownFull(l.says) || "no kept answer yet: Propose keeps one";
  const can = !l.off;
  const kept = can && l.hash;
  const at = (t, on) => triPend(`${t}:${l.hash || l.raw}`, !on);
  const box = `<input type="checkbox" data-t="approve" data-i="${i}" aria-label="approve"${tri.approved.has(l.hash) ? " checked" : ""}${at("approve", kept)}>`;
  const acts = [
    `<button type="button" class="btn sm" data-t="file" data-i="${i}"${at("file", kept)}>File as...</button>`,
    `<button type="button" class="btn sm" data-t="dup" data-i="${i}"${at("dup", kept)}>Dup of...</button>`,
    `<button type="button" class="btn sm" data-t="skip" data-i="${i}"${at("skip", kept)}>Skip: why</button>`,
    `<button type="button" class="btn sm" data-t="sheet" data-i="${i}"${at("sheet", kept)}>To sheet</button>`,
  ];
  // `notes outbox move` takes outbox lines; a project's inbox line moves on its board. Drop needs no
  // sweep, so it works on every line, one switched off or on an agent sheet too.
  if (triOutbox(l)) {
    acts.push(`<select class="sm" data-t="move" data-i="${i}" aria-label="move to"${at("move", can)}><option value="">Move to...</option>${opts}</select>`);
  }
  acts.push(`<button type="button" class="btn sm" data-t="edit" data-i="${i}"${at("edit", true)}>Edit</button>`);
  acts.push(`<button type="button" class="btn sm" data-t="drop" data-i="${i}"${at("drop", true)}>Drop</button>`);
  const cell = {
    title: `${box} ${esc(shownFull(l.text))}`, project: triFrom(l), source: esc(l.source || ""), since: l.since != null ? ago(l.since) : "-",
    hold: l.held ? `<span class="warn">${esc(shownFull(l.held))}</span>` : "", answer: `<div class="muted">${esc(says)}</div><div class="cline">${acts.join(" ")}</div>`,
  };
  // The cells in the server's column order, as tblHead draws the headers.
  return `<tr${l.off ? ' class="muted"' : ""}>${cols.map((k) => `<td>${cell[k] ?? ""}</td>`).join("")}</tr>`;
}

function triBody(d) {
  const rows = triRows();
  if (!rows.length) return tblEmpty(d.table, "Nothing waits in the outbox or a project's inbox.");
  const opts = (d.projects || []).map((p) => `<option value="${esc(p)}">${esc(p)}</option>`).join("");
  const cols = d.table.columns.map((c) => c.key).filter((k) => TRI_COLS[k]);
  return tblPanel(tblHead(d.table, TRI_COLS), rows.map((l, i) => triLine(l, i, opts, cols)));
}

// A project's `#inbox/off` switch: its state, a click flips it.
function triSwitch(b) {
  const key = `${b.profile}/${b.project}`, to = b.off ? "on" : "off";
  return `<button type="button" class="btn sm" data-t="inbox" data-p="${esc(key)}" data-v="${to}" title="${esc(b.project)} inbox ${b.off ? "off" : "on"}: click for ${to}"${triPend(`inbox:${key}`)}>` +
    `${esc(b.project)} ${b.off ? `<span class="warn">off</span>` : "on"}</button>`;
}

// Over the bar: the runner, Propose and Apply, each project's switch, what the review could not
// read and what the last action said.
function triHead(d) {
  const runner = d && d.runner_on != null ? (d.runner_on ? "on" : "off") : NOT_READ;
  const n = tri.approved.size;
  const btn = (t, label, on) => `<button type="button" class="btn" data-t="${t}"${triPend(t, !on)}>${esc(label)}</button>`;
  const sw = (d?.inboxes || []).map(triSwitch).join(" ");
  // A failed re-read over kept rows is tblTab's stale part; these are the parts the review could not read.
  const errs = errPanels((d?.errors || []).map((e) => `${NOT_READ}: ${errText(e)}`));
  const said = triSaid();
  return `<div class="cline"><span class="muted">runner <a class="wl" href="${hrefTo("runner", "inbox-triage")}">inbox-triage</a>: ${runner}</span> ` +
    `${btn("propose", "Propose", true)} ${btn("apply", `Apply ${n} approved`, n > 0)}</div>` +
    (sw ? `<div class="cline"><span class="muted">#inbox/off:</span> ${sw} <span class="muted">every project in <a class="wl" href="${hrefTo("section", "flow/gates")}">Flow, intake</a></span></div>` : "") +
    errs + said;
}

// The panel's html: queue.js puts it under the rail, and triRender repaints it in place.
function triHtml() {
  const t = triTable();
  const tabs = `<div class="cline seg" role="group" aria-label="Intake lines">${[["waiting", "Inbox"], ["dropped", "Dropped"]].map(([key, label]) => `<button type="button" class="btn sm${triMode() === key ? " on" : ""}" data-t="view" data-v="${key}" aria-pressed="${triMode() === key}"${triPend(`view:${key}`)}>${label}</button>`).join(" ")}</div>`;
  return tabs + (t.data ? t.html() : readPanel(t.err, "Reading the intake lines..."));
}

// A read repaints the panel alone, so the queue's search box and a reply half typed in an answer
// card are left as they are; with focus in the inbox's own bar, only around it.
function triRender() {
  const el = $("q-inbox");
  if (!el || triTable().repaint()) return;
  paint(el, triHtml());
}

// One action-table row through mutate, after `ask` when the row asks first; the review is read again
// (mutate's invalidates) and the panel says what the CLI printed or why it refused.
// `pending` is the id of the control it was sent from.
async function triRun(name, params, ask, pending) {
  if (mutating("tri")) return;
  tri.said = null;
  triRender();
  try {
    const r = await mutate({ action: name, params, ask, pending, invalidates: [TRI_API, TRI_DROPPED_API], throws: true });
    if (r) { tri.said = { ok: true, text: String(r.output || "").trim().split("\n").pop() || `${name}: done.` }; await triRead(); }
  } catch (e) { tri.said = { ok: false, text: e.message }; }
  triRender();
}

// A project's inbox switched through Settings' writer, `notes projects` under it; the review and the
// registry are read again.
async function triSet(key, value) {
  const [profile, name] = key.split("/");
  if (mutating("tri")) return;
  tri.said = null;
  triRender();
  try {
    await mutate({ action: "project-switch", ask: true, pending: `tri:inbox:${key}`, params: { profile, target: name, field: "inbox", value }, invalidates: [TRI_API, "/api/settings/projects"], throws: true });
    tri.said = { ok: true, text: `${name} inbox ${value}.` };
  } catch (e) { tri.said = { ok: false, text: `${name} inbox: ${e.message}` }; }
  triRender();
}

// What each row button asks and runs, [row, params, ask]; a prompt said no to runs nothing (null).
// An empty value is an absent param (action_table), so an optional field is sent as typed.
const TRI_ACTS = {
  edit(l) {
    const to = prompt("Edit the line:", l.written || shownFull(l.text));
    if (to == null || !to.trim()) return null;
    return [`${triStore(l)}-edit`, { target: l.raw, ...triPlace(l), to: to.trim(), confirm: true }];
  },
  restore(l) {
    return [`${triStore(l)}-restore`, { target: l.raw, ...triPlace(l) }, `Restore "${shownFull(l.text)}" to ${triWhere(l)}?`];
  },
  file(l) {
    const rows = prompt("File as: the row's words with its tags (empty files the line as it reads).", l.written);
    if (rows == null) return null;
    return ["intake-change", { target: l.hash, action: "file", rows: rows.trim() }];
  },
  dup(l) {
    const id = (prompt("Duplicate of which row id?") || "").trim();
    return id ? ["intake-change", { target: l.hash, action: "dup", id }] : null;
  },
  skip(l) {
    const why = (prompt("Skip it: why?") || "").trim();
    return why ? ["intake-change", { target: l.hash, action: "skip", why }] : null;
  },
  // Filed as it reads on the human's sheet once applied; a changed answer asks nothing.
  sheet: (l) => ["intake-change", { target: l.hash, action: "file", lane: "human" }],
  drop(l) {
    // The prompt is the drop's one ask: OK with no words drops it with no why.
    const why = prompt(`Drop "${shownFull(l.text)}" from ${triWhere(l)}? Why (optional):`, "");
    if (why == null) return null;
    return [`${triStore(l)}-drop`, { target: l.raw, ...triPlace(l), why: why.trim(), confirm: true }];
  },
};

// The listeners sit on the Flow tab, since a redraw of its table replaces the panel.
function triClick(e) {
  const b = e.target.closest("#q-inbox [data-t]");
  if (!b || b.disabled || mutating("tri") || b.tagName === "SELECT") return;
  const t = b.dataset.t;
  if (t === "view") {
    triSelect(b.dataset.v);
    tri.said = null;
    triRender();
    return triRead();
  }
  const l = (triMode() === "dropped" ? triDropped.data?.rows || [] : triRows())[Number(b.dataset.i)];
  if (t === "approve") {
    if (l?.hash) b.checked ? tri.approved.add(l.hash) : tri.approved.delete(l.hash);
    triRender();
    return;
  }
  if (t === "inbox") return triSet(b.dataset.p, b.dataset.v);
  if (t === "propose") return triRun("intake-propose", {}, "Propose: run a triage dry run over every waiting line and keep its answers?", b.dataset.pending);
  if (t === "apply") {
    const only = [...tri.approved];
    return triRun("intake-apply", { only: only.join(",") }, `File the ${only.length} approved line${only.length === 1 ? "" : "s"} as their kept answers say?`, b.dataset.pending);
  }
  const run = l && TRI_ACTS[t] && TRI_ACTS[t](l);
  if (run) triRun(run[0], run[1], run[2], b.dataset.pending);
}

function triChange(e) {
  const s = e.target.closest("#q-inbox select[data-t='move']");
  if (!s || !s.value || mutating("tri")) return;
  const l = triRows()[Number(s.dataset.i)], to = s.value;
  s.value = "";
  if (l) triRun("outbox-move", { target: l.raw, project: to }, `Move "${shownFull(l.text)}" to ${to}'s inbox?`, s.dataset.pending);
}

// queue.js calls these: html under the rail, bind when the inbox shows (its listeners, once; Flow's
// reads read its lines), show to bind and read now, onEvent on the kinds that move a waiting line
// or a switch (a read once they go quiet).
const TRIAGE = {
  html: () => `<div id="q-inbox">${triHtml()}</div>`,
  bind() {
    if (tri.built) return;
    tri.built = true;
    $("flow").addEventListener("click", triClick);
    $("flow").addEventListener("change", triChange);
  },
  show() { TRIAGE.bind(); return triRead(); },
  onEvent(ev) {
    if (!TRI_EVENT_KINDS.includes(ev.kind)) return;
    clearTimeout(tri.timer); tri.timer = setTimeout(triRead, TRI_EVENT_IDLE_MS);
  },
};
