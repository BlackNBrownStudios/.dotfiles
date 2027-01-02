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
// (`intake-change` with lane human, the pipeline's `to-sheet` exit), Apply files the approved ones
// (`intake-apply`), Move routes an outbox line (`outbox-move`, `notes outbox move`), and Drop takes
// any line out filing nothing: an outbox line by `outbox-drop` (`notes outbox drop`), a project's
// line by `inbox-drop` (`notes ptask <p> --exact inbox drop`, from its sheet's owner; no why stamps `none given`). Each project with lines or switched off carries its `#inbox/off`
// switch, written by the action table's row project-switch, the writer Settings uses. A line with no kept answer
// changes only after Propose keeps one; a line no dry run or apply reads (its project switched off,
// or on an agent sheet) still permits Edit and Drop. Dropped lists the saved entries, the
// captures' too (`captures-restore`, `notes inbox restore`), and restores them through the same CLI action table.
// A click on a line opens it in place (triOpened): its whole words, who wrote it, where it waits and
// since when, the kept answer, its steps in the intake record and the open rows it comes close to,
// the last two read only when it opens; a line the record says was filed links to its row's page.

// The quiet wait before a pushed event re-reads the review: a UI debounce, not a poll. The outbox
// autosaves every 1.5s while typing and each save is an event. A resync reads at once (flowQ).
const TRI_EVENT_IDLE_MS = 5000;
// The kinds that drop the server's copy: outbox.rs REVIEW_KINDS, written here by agent-web's
// the_mirrored_declarations test (`AGENT_WEB_REGEN=1`), which fails when this drifts.
const TRI_EVENT_KINDS = ["outbox", "settings"];
const TRI_API = "/api/tasks/inbox";
// An opened line's steps: Flow's intake record (intake.js's read, queue.js INTAKE_TRACE_API) narrowed to its trace id, over the
// window the review joins it in, hub_core intake_trace::DAYS_MAX, written here by assets.rs's
// the_mirrored_declarations test (`AGENT_WEB_REGEN=1`).
const TRI_TRACE_DAYS = 7;
// Each read keeps its own key (query.js queryKey: the `#` part), so it never takes the intake panel's.
const triTracePath = (l) => `${INTAKE_TRACE_API}?itdays=${TRI_TRACE_DAYS}&itq=${encodeURIComponent(`id:="${l.trace}"`)}#tri-trace`;
// An opened project line's twins (agent-web intake.rs `twins`, `notes ptask <p> similar --epic`).
const triTwinsPath = (l) => `/api/intake/twins?${new URLSearchParams({ profile: l.profile, p: l.from, t: shownFull(l.text) })}#tri-twins`;
const triMode = () => new URLSearchParams(st.views.flow || "").get("iview") === "dropped" ? "dropped" : "waiting";
function triSelect(mode) {
  const q = new URLSearchParams(st.views.flow || "");
  if (mode === "dropped") q.set("iview", mode); else q.delete("iview");
  setQuery(q.toString());
}

// The inbox is a table on the shared table (table.js `tblTab`, docs/dashboards.md rule 7): the
// server applies the view under the `i` keys (`iq is isort idir ipg`) and sends one page with its
// summary, so search, `key:value` filters, the facets, sort, state tiles and the pager are the
// same as every other table's, and a filtered inbox is a link. A ticked line (select.js) is an
// approved one, so a filter or a page change keeps it, and the selection's Apply files them. Only a
// line still waiting with a kept answer stays approved, by the server's `live`, every such line
// whether this view shows it or not. One write runs at a time: every control locks on `tri` while
// one is pending (triPend), and only the clicked one spins.
// The bar Apply asks on, drawn in the selection's own; a selection changed under it drops the question,
// which names the lines approved before.
const TRI_APPLY = "tri:apply";
const tri = tblTab({
  tab: "flow", id: "qi", el: "q-inbox", on: "flow", pre: "i", api: TRI_API,
  table: () => { const t = triInboxTable(); return t && viewSummary(t); },
  get hint() { return triInboxTable()?.hint || ""; },
  shown: () => st.tab === "flow" && !!$("q-inbox") && triMode() !== "dropped",
  state: { said: null, built: false, timer: null, open: null },
  got: () => pickPrune("qi-body"),
  pick: {
    scope: () => "triage", lock: "tri", rows: () => triRows(),
    ask: TRI_APPLY, changed: () => abForget(TRI_APPLY),
    off: (l) => (l.off ? "No dry run reads this line: its project's inbox is off, or it waits on an agent sheet." : l.hash ? "" : "No kept answer yet: Propose makes one."),
    keep: (l) => (tri.data?.live || []).includes(l.hash),
    acts: (picked) => [{ id: TRI_APPLY, label: `Apply ${picked.size} approved`, run: () => triApply([...picked.values()].map(({ row }) => row.hash)) }],
  },
  wrap: (h) => `<div data-tbl="i">${h}</div>`,
  head: () => viewParts((tri.data?.page?.[0]?.parts || []).filter((p) => p.kind !== "table")) + triSaid(),
  body: () => triBody(),
  render: () => triRender(),
});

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
// A line's question (actbar.js), drawn in a row of its own under the line.
const triAskKey = (l) => `tri:${triMode()}:${triKey(l)}`;
const triAskRow = (l, n) => { const k = triAskKey(l); return AB.armed[k] || AB.msg[k] ? `<tr class="wdet"><td colspan="${n}">${actSlot(k)}</td></tr>` : ""; };
const triSaid = () => tri.said ? (tri.said.ok ? `<div class="cline muted">${esc(tri.said.text)}</div>` : errPanel(tri.said.text)) : "";
// Where a project's line waits; a blank one is still given, so its question has no input for it.
const triPlace = (l) => l.owner == null ? {} : { project: l.from, owner: l.owner || "", profile: l.profile || "" };

function triDroppedBody(d) {
  if (!d.rows.length) return tblEmpty(d.table, "No dropped lines remain in the outbox, the project inboxes or the captures.");
  const cols = d.table.columns.map((c) => c.key).filter((k) => TRI_DROPPED_COLS[k]);
  const rows = d.rows.map((l, i) => {
    const cell = { text: `${esc(shownFull(l.text))} <button type="button" class="btn sm" data-t="restore" data-i="${i}"${triPend(`restore:${l.raw}`)}>Restore</button>`, from: triFrom(l), profile: esc(l.profile), owner: esc(l.owner || ""), day: esc(l.day || ""), why: esc(shownFull(l.why)), by: esc(l.by) };
    return `<tr>${cols.map((k) => `<td>${cell[k]}</td>`).join("")}</tr>${triAskRow(l, cols.length)}`;
  });
  return tblPanel(tblHead(d.table, TRI_DROPPED_COLS), rows);
}
// Each row's line (hub_core::intake_review `Line`) is its `detail`.
const triRows = () => (tri.data?.rows || []).map((r) => r.detail).filter(Boolean);

// An outbox or captures line has no owner, and its `from` is the store; a project's line names the
// owner of the sheet it waits on (hub_core intake_review `owner`), so a project that happens to be
// named `outbox` is still a project. The store leads the action's name (`captures-restore`).
const triStore = (l) => l.owner == null ? l.from : "inbox";
const triWhere = (l) => l.owner == null ? `the ${l.from}` : `${l.from}'s inbox`;
const triPend = (id, off = false) => pendingAttrs(`tri:${id}`, { lock: "tri", off });
const triFrom = (l) => (l.owner == null ? `<span class="muted">${esc(l.from)}</span>` : `<a class="wl" href="${hrefTo("project", l.from)}">${esc(l.from)}</a>`);

const triInboxTable = () => (tri.data?.page?.[0]?.parts || []).find((p) => p.kind === "table");

// A line's identity across reads: where it waits and its words byte for byte, as Drop names it.
const triKey = (l) => [l.profile, l.from, l.owner || "", l.raw].join("\t");
// The table's rows, each keyed by its line so a click opens it, the opened one marked as the pick
// with its detail under it across the table. Row i is line i:
// the controls' targets index the same page.
function triBody() {
  const t = triInboxTable(), lines = triRows();
  if (!t) return "";
  const rows = t.rows.map((r, i) => {
    const key = lines[i] && triKey(lines[i]);
    return key ? { ...r, key, kind: key === tri.open ? "sel" : r.kind } : r;
  });
  const opened = (r, n) => {
    const l = r.key && lines.find((x) => triKey(x) === r.key);
    return !l ? "" : triAskRow(l, n) + (r.key === tri.open ? `<tr class="wdet"><td colspan="${n}">${triOpened(l)}</td></tr>` : "");
  };
  return viewRows({ ...t, rows }, opened);
}

// What a read on open holds now: its answer, or words for its wait or failure.
function triLoaded(path, draw, what) {
  const e = queryPeek(path);
  if (e?.data && e.path === path) return draw(e.data);
  if (e?.err && e.errPath === path) return `<span class="bad">${esc(what)} unread: ${esc(e.err)}</span>`;
  return `<span class="muted">Reading ${esc(what)}...</span>`;
}

// The opened line's steps, from the intake record (intake.js draws each step).
function triTrace(l) {
  if (!l.trace) return `<span class="muted">The intake record's last ${TRI_TRACE_DAYS} days hold no step of it: it came in before them, or was written into its sheet by hand.</span>`;
  return triLoaded(triTracePath(l), (d) => {
    const steps = d.rows?.[0]?.steps || [];
    return steps.length ? `<span class="trail">${steps.map(intakeStep).join(" ")}</span>` : `<span class="muted">No step of it in the record's last ${TRI_TRACE_DAYS} days.</span>`;
  }, "its steps");
}

// The open rows the line comes close to, each a link to its task page. An outbox line has no
// project until triage routes it, so there are no rows to check it against yet.
function triTwins(l) {
  if (l.owner == null) return `<span class="muted">None checked: an outbox line has no project until triage routes it (Move to... picks one).</span>`;
  return triLoaded(triTwinsPath(l), (d) => {
    const t = d.twins || [];
    if (!t.length) return `<span class="muted">No open row in ${esc(l.from)} comes close.</span>`;
    return t.map((w) => `<div>${w.id ? tblLink(hrefTo("row", w.id), w.id, "wl") : `<span class="muted">no id</span>`} <span class="muted">${esc(w.percent)}%, ${esc(w.owner)}</span> ${esc(shownFull(w.text))}</div>`).join("");
  }, "its twins");
}

// One opened line in full (docs/flow.md, the inbox panel).
function triOpened(l) {
  const fact = (k, v) => `<div class="cline"><span class="muted">${k}</span> ${v}</div>`;
  const filed = l.row ? fact("filed as", `<a class="wl" href="${hrefTo("row", l.row)}">${esc(l.row)}</a>`) : "";
  const age = l.since ? `${esc(ago(l.since))} ago, since ${stamp(l.since)}` : `<span class="muted">not in the record's last ${TRI_TRACE_DAYS} days</span>`;
  const says = shownFull(l.says);
  return `<div class="wrap">${esc(l.written || shownFull(l.text))}</div>` + filed +
    fact("writer", `${esc(l.writer || "not recorded")} <span class="muted">(${esc(l.source)})</span>`) +
    fact("origin", `${triFrom(l)}${l.owner ? ` <span class="muted">${esc(l.owner)} sheet</span>` : ""}${l.held ? ` <span class="warn">${esc(shownFull(l.held))}</span>` : ""}`) +
    fact("age", age) +
    fact("kept answer", says ? esc(says) : `<span class="muted">none yet: Propose keeps one</span>`) +
    fact("trace", triTrace(l)) +
    fact("twins", triTwins(l));
}

// Opens a line, or shuts the open one, and reads what it shows on open; each read repaints.
function triToggle(key) {
  tri.open = tri.open === key ? null : key;
  triRender();
  const l = tri.open && triRows().find((x) => triKey(x) === key);
  if (!l) return;
  const paths = [l.trace && triTracePath(l), l.owner != null && triTwinsPath(l)].filter(Boolean);
  for (const p of paths) query(p).catch(() => {}).finally(triRender);
}
// The view's own `inbox-approve` box is the terminal hub's; this page's is the shared selection's.
VIEW_CTL["inbox-actions"] = (c) => {
  const i = Number(c.target), l = triRows()[i];
  const opts = (tri.data.projects || []).map((p) => `<option value="${esc(p)}">${esc(p)}</option>`).join("");
  const acts = c.intake.map((v) => {
    const pending = triPend(`${v.key}:${l.hash || l.raw}`, !!v.off);
    if (v.key === "move") return `<select class="sm" data-t="move" data-i="${i}" aria-label="move to"${pending}><option value="">${esc(v.label)}</option>${opts}</select>`;
    return `<button type="button" class="btn sm" data-t="${v.key}" data-i="${i}"${pending}>${esc(v.label)}</button>`;
  });
  return `<div class="cline">${acts.join(" ")}</div>`;
};
VIEW_CTL["inbox-review"] = () => `<div class="cline"><button type="button" class="btn" data-t="propose"${triPend("propose")}>Propose</button></div>${actSlot(TRI_REVIEW)}`;
VIEW_CTL["inbox-switches"] = () => `<div class="cline">${tri.data.inboxes.map((b) => {
  const key = `${b.profile}/${b.project}`, to = b.off ? "on" : "off";
  return `<button type="button" class="btn sm" data-t="inbox" data-p="${esc(key)}" data-v="${to}" title="${esc(b.project)} inbox ${b.off ? "off" : "on"}: click for ${to}"${triPend(`inbox:${key}`)}>${esc(b.project)} ${b.off ? `<span class="warn">off</span>` : "on"}</button>`;
}).join(" ")}</div>`;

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
  if (el) abKeep(() => { if (!triTable().repaint()) paint(el, triHtml()); });
}

// What a run that worked says: the last line the CLI printed, then the review read again.
function triDone(name, r) {
  tri.said = { ok: true, text: String(r?.output || "").trim().split("\n").pop() || `${name}: done.` };
  return triRead().then(triRender);
}
const TRI_DROPS = [TRI_API, TRI_DROPPED_API];
// The bar Propose asks on; Apply's is TRI_APPLY, a line's triAskKey.
const TRI_REVIEW = "tri:review";
// A question can sit in the panel or in the selection's bar, which a panel drawn the same leaves as it is.
const triAskDraw = () => { triRender(); pickDraw(); };
// An action-table row that asks first, on bar `key` (actbar.js), which also says why it was refused.
// `pending` is the id of the control it was asked from; `draft` what an input starts with.
function triAsk(key, name, params, ask, pending, draft) {
  if (mutating("tri")) return;
  tri.said = null;
  actAsk(key, name, params, null, { ask, draft, pending, lock: "tri", draw: triAskDraw, invalidates: TRI_DROPS, done: (r) => triDone(name, r) });
}

// A kept answer's change, which asks nothing: the review is read again (mutate's invalidates) and
// the panel says what the CLI printed or why it refused.
async function triRun(name, params, pending) {
  if (mutating("tri")) return;
  tri.said = null;
  triRender();
  try {
    await triDone(name, await mutate({ action: name, params, pending, invalidates: TRI_DROPS, throws: true }));
  } catch (e) { tri.said = { ok: false, text: e.message }; }
  triRender();
}

const triApply = (only) => triAsk(TRI_APPLY, "intake-apply", { only: only.join(",") }, `File the ${only.length} approved line${only.length === 1 ? "" : "s"} as their kept answers say?`, TRI_APPLY);

// A project's inbox switched through Settings' writer, `notes projects` under it; the review and the
// registry are read again.
async function triSet(key, value) {
  const [profile, name] = key.split("/");
  if (mutating("tri")) return;
  tri.said = null;
  triRender();
  try {
    await actSend({ action: "project-switch", pending: `tri:inbox:${key}`, params: { profile, target: name, field: "inbox", value }, invalidates: [TRI_API, "/api/settings/projects"], throws: true });
    tri.said = { ok: true, text: `${name} inbox ${value}.` };
  } catch (e) { tri.said = { ok: false, text: `${name} inbox: ${e.message}` }; }
  triRender();
}

// The row buttons that ask first, each [row, params, ask, draft]: an edit's new words and a drop's
// why are the bar's own inputs.
const TRI_ASKS = {
  edit(l) {
    return [`${triStore(l)}-edit`, { target: l.raw, ...triPlace(l) }, "Edit the line:", { to: l.written || shownFull(l.text) }];
  },
  restore(l) {
    return [`${triStore(l)}-restore`, { target: l.raw, ...triPlace(l) }, `Restore "${shownFull(l.text)}" to ${triWhere(l)}?`];
  },
  drop(l) {
    return [`${triStore(l)}-drop`, { target: l.raw, ...triPlace(l) }, `Drop "${shownFull(l.text)}" from ${triWhere(l)}?`];
  },
};
// The row buttons that change a kept answer, each [row, params]; a prompt left is no change (null).
// An empty value is an absent param (action_table), so an optional field is sent as typed.
const TRI_ACTS = {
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
};

// The listeners sit on the Flow tab, since a redraw of its table replaces the panel.
function triClick(e) {
  const b = e.target.closest("#q-inbox [data-t]");
  if (!b) {
    // A click on a line, not on one of its links or controls, opens it in place.
    const row = !e.target.closest("a, input, button, select") && e.target.closest("#q-inbox tr[data-key]");
    if (row) triToggle(row.dataset.key);
    return;
  }
  if (b.disabled || mutating("tri") || b.tagName === "SELECT") return;
  const t = b.dataset.t;
  if (t === "view") {
    triSelect(b.dataset.v);
    tri.said = null;
    triRender();
    return triRead();
  }
  const l = (triMode() === "dropped" ? triDropped.data?.rows || [] : triRows())[Number(b.dataset.i)];
  if (t === "inbox") return triSet(b.dataset.p, b.dataset.v);
  if (t === "propose") return triAsk(TRI_REVIEW, "intake-propose", { project: "" }, "Propose: run a triage dry run over every waiting line and keep its answers?", b.dataset.pending);
  const asked = l && TRI_ASKS[t]?.(l);
  if (asked) { const [name, params, ask, draft] = asked; return triAsk(triAskKey(l), name, params, ask, b.dataset.pending, draft); }
  const run = l && TRI_ACTS[t]?.(l);
  if (run) return triRun(run[0], run[1], b.dataset.pending);
}

function triChange(e) {
  const s = e.target.closest("#q-inbox select[data-t='move']");
  if (!s || !s.value || mutating("tri")) return;
  const l = triRows()[Number(s.dataset.i)], to = s.value;
  s.value = "";
  if (l) triAsk(triAskKey(l), "outbox-move", { target: l.raw, project: to }, `Move "${shownFull(l.text)}" to ${to}'s inbox?`, s.dataset.pending);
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
