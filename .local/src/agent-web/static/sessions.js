"use strict";
// Sessions' Sessions inner tab, with no session open: the overview tiles, the capacity header, the
// table and the folds under it. Rows, counts and the header come from hub-core (`session_table`, `capacity`)
// through /api/sessions/*, and the server filters and sorts by the view in the URL (table.js). Any
// row opens that session's conversation, `#sessions/sessions/<id>` (hub_core::links Kind::Session); its Details page is hub-core's
// `session_page` through /api/sessions/page, and a session on a pane here also has its Screen.

const sst = tblTab({
  tab: "sessions", id: "sessions", el: "ov-sessions", on: "scroll", api: "/api/sessions/table", hint: "search, or project:dotfiles pr:open item:none",
  wait: "Loading the sessions.", state: { cap: null, capErr: null, confirm: null, snap: null, snapErr: null, page: null },
  // With a session open beside the list and no page asked for, the server sends the page holding it.
  params: (p) => { if (st.sel && SPLIT.matches && !p.has("pg")) p.set("sel", sessionId(st.sel)); },
  shown: () => !st.sel && sessShows("sessions"), got: (t) => setBuckets(t.data.buckets), after: () => renderSide(), open: () => wst.open,
  head: () => sessionsHead(), body: (t) => sessionsBody(t.data), tail: () => overviewFolds(),
});

const SESSION_COLS = { bucket: ["bucket"], activity: ["activity"], project: ["project"], task: ["task"], by: ["started by"], pr: ["PR/CI"], phases: ["phases", "n"], idle: ["idle", "n"], ctx: ["ctx", "n"], acct: ["acct"], harness: ["harness"], close: ["close"], machine: ["machine"] };

const refreshCapacity = coalesce(async () => {
  try { sst.cap = await api("/api/sessions/capacity"); sst.capErr = null; } catch (e) { sst.capErr = e.message; }
  sst.render();
});
// The spin-down marker moves only on a spin-down or up, so it is read when the inner tab shows and
// after a spin here, never on the table's events (each read runs `session-snapshot status`).
const refreshSnap = coalesce(async () => {
  try { sst.snap = await api("/api/sessions/snapshot"); sst.snapErr = null; } catch (e) { sst.snapErr = e.message; }
  if (!actT.rows.length) actLoad();
  sst.render();
});
actBar("fleet", () => sst.render(), () => { refreshSnap(); refreshCapacity(); });

// Whether the fleet is spun down for a reboot (`session-snapshot status`), with the action that
// flips it: Spin down asks twice and takes an optional reason, Spin up asks once.
function snapLine() {
  const v = sst.snap;
  if (!actT.rows.length) return actUnread();
  // Never read: both, so a fleet left down can still be brought up (snapErr says why in the head).
  if (!v) return sst.snapErr ? `<div class="capline"><span class="capwarn">Spin state unread</span> ${actBtn("fleet", "spin-down", {}, { ask: "reason" })} ${actBtn("fleet", "spin-up")}</div>` + actSaid("fleet") : "";
  const btn = v.down ? actBtn("fleet", "spin-up") : actBtn("fleet", "spin-down", {}, { ask: "reason" });
  return `<div class="capline"><span class="${v.down ? "capwarn" : "muted"}" title="${esc(v.text)}">${esc(v.down ? "Spun down for a reboot" : "Fleet up")}</span> ${btn}</div>` + actSaid("fleet");
}
// The table's sources move only with what is on screen, so a session open reads only its page.
function refreshSessions() {
  if (st.sel) { if (st.view === "page") loadPage(); if (SPLIT.matches) sst.refresh(); return; }
  sst.refresh();
  refreshCapacity();
}

function capPart(p) {
  const asked = sst.confirm === p.start;
  const start = !p.start ? "" : asked
    ? ` <span class="capask">${esc(p.confirm)} <button class="btn sm" data-go="${esc(p.start)}">Start</button> <button class="btn sm" data-keep>Cancel</button></span>`
    : ` <button class="btn sm" data-start="${esc(p.start)}">Start</button>`;
  return `<span class="${p.warn ? "capwarn" : ""}">${esc(p.text)}</span>${start}`;
}

function sessionsHead() {
  const c = sst.cap;
  const line = c ? c.parts.map(capPart).join(" | ") : '<span class="muted">Reading capacity.</span>';
  const bad = [sst.err, sst.capErr, sst.snapErr, ...(sst.data?.errors || []), ...(c?.errors || [])].filter(Boolean);
  const unlinked = c && c.unlinked ? `<div class="capline muted">${c.unlinked} of ${c.live} live sessions have no queue item <button class="btn sm" data-unlinked>Show</button></div>` : "";
  return `<div class="capline">${line}</div>${unlinked}` + snapLine() + bad.map((e) => errPanel(e, { card: true })).join("");
}

// New output: a session that wrote since this browser last had it open carries an accent dot. Per
// browser by design: when each session was last seen sits in localStorage, and a session never
// opened here has none, so the dot says "moved since you looked", not "is busy". The last write is
// the agent's transcript mtime (`wrote`, /api/agents), kept current between reads by the stream's
// transcript events.
const SEEN_K = "agent-web:seen", SEEN_MS = 7 * 86400000;
// Milliseconds, the browser's clock, except `wrote`, the server's mtime in seconds.
const readSeen = () => { try { return JSON.parse(localStorage.getItem(SEEN_K) || "{}"); } catch { return {}; } };
const seen = Object.fromEntries(Object.entries(readSeen()).filter(([, v]) => v > Date.now() - SEEN_MS));
const wroteAt = {};
// Being seen: open, on Sessions, in a tab in view. One left open behind another tab is not.
const viewing = (id) => !!st.sel && st.sel.session === id && st.tab === "sessions" && !document.hidden;
// Another browser tab's marks are merged in first, so neither drops the other's.
function markSeen(id) {
  if (!id) return;
  for (const [k, v] of Object.entries(readSeen())) if (!(seen[k] >= v)) seen[k] = v;
  seen[id] = Date.now();
  try { localStorage.setItem(SEEN_K, JSON.stringify(seen)); } catch { /* storage off: the dots last the page */ }
}
function hasNew(a) {
  if (!a || !seen[a.session] || viewing(a.session)) return false;
  return Math.max((a.wrote || 0) * 1000, wroteAt[a.session] || 0) > seen[a.session];
}
// A transcript event: the session in view is being seen; another one seen before gets its dot,
// drawn once, when it turns on.
function noteWrite(id) {
  if (viewing(id)) return markSeen(id);
  if (!seen[id]) return;
  const a = st.agents.find((x) => x.session === id), was = hasNew(a);
  wroteAt[id] = Date.now();
  if (a && !was) { sst.render(); renderSide(); }
}
const newDot = (a) => (hasNew(a) ? '<span class="newdot" title="new output since you last opened it"></span>' : "");

// What the row is beyond its columns: the human's own session, parked, a pending ask, no session
// here, and where an ended row came from.
function sessionTags(r, a) {
  const p = [];
  if (a && a.attached) p.push('<span class="pill here">you are here</span>');
  if (a && a.parked) p.push('<span class="pill parked">parked</span>');
  if (a && a.ask) p.push(`<span class="pill ask" title="pending ask">ask ${esc(a.ask)}</span>`);
  if (!a && r.source === "live") p.push('<span class="pill">no session</span>');
  if (r.source !== "live") p.push(`<span class="pill" title="where this row came from">${esc(r.source)}</span>`);
  return p.join(" ");
}

function sessionPr(r) {
  if (!r.pr) return "-";
  const ci = r.ci ? ` <b class="ci ${esc(r.ci.toLowerCase())}">${esc(r.ci)}</b>` : "";
  return `#${esc(r.pr)}${r.pr_state ? " " + esc(r.pr_state.toLowerCase()) : ""}${ci}`;
}

// How full the session's context window is: hub-core's rounded percent (SessionRow context_pct)
// as a meter and its number, "-" when the model's window is unknown, never 0%.
function ctxCell(r) {
  if (r.context_pct == null) return '<td class="n">-</td>';
  return `<td class="n" title="${kfmt(r.context_tokens || 0)} of ${kfmt(r.context_window)} tokens">${meter(r.context_pct / 100, "var(--accent)")} ${r.context_pct}%</td>`;
}

// The task at most two lines (ui.md rule 9), its tags first so a long task never hides them.
function sessionRow(r) {
  const a = r.agent, tags = sessionTags(r, a);
  const idle = r.ended ? esc(r.ended) : r.idle_min == null ? "-" : dur(r.idle_min);
  const phases = r.phases_total ? `${r.phases_done}/${r.phases_total}` : "-";
  return `<tr class="click" data-key="${esc(r.key)}"><td>${newDot(a)}<span class="chip sm" style="--c:${bucketColor(r.bucket)}">${esc(pillWord(r.bucket))}</span></td><td class="muted">${esc(r.activity || "-")}</td>` +
    `<td>${esc(r.project)}</td><td class="wrap">${clamp2(`${tags ? tags + " " : ""}${esc(r.task)}`, r.task)}</td><td class="muted">${esc(r.by || "-")}</td><td>${sessionPr(r)}</td><td class="n">${phases}</td>` +
    `<td class="n">${idle}</td>${ctxCell(r)}<td>${esc(r.account || "-")}</td><td>${esc(r.harness || "-")}</td><td>${esc(r.close || "-")}</td><td class="muted">${esc(r.runs_on || "-")}</td></tr>`;
}

// A day's ended sessions run to hundreds, so the server sends one page (Sessions' size in
// hub_core::layout) and tblTab draws the pager under it; the chips, search and filters reach every row.
function sessionsBody(d) {
  const t = d.table, rows = d.rows || [];
  return rows.length
    ? `<div class="panel scroll"><table class="tbl">${tblHead(t, SESSION_COLS)}${rows.map(sessionRow).join("")}</table></div>`
    : `<div class="panel">${t.total ? "No sessions match." : "No sessions, live or ended today."}</div>`;
}

async function startTimer(name) {
  sst.confirm = null;
  try { await post(`/api/sessions/timer/${encodeURIComponent(name)}/start`, {}); sst.capErr = null; } catch (e) { sst.capErr = e.message; }
  refreshCapacity();
}

const sessionId = (a) => a.session || a.target;

// A row is a link, so Back returns to the table as it was left.
// The link carries the Sessions table's own view (its plain keys), never Runners' `r` or the
// verdicts' `v` keys that share the URL.
function sessionClick(r) {
  const a = r.agent, q = tblParams(st.views.sessions).toString();
  location.hash = withQuery(hrefTo("session", a ? sessionId(a) : r.session_id || r.key), q);
}

// Open a session from another tab: the URL names it, and the tab opens what the URL names.
function openAgent(a) {
  openSessionId(sessionId(a));
}

// What `#sessions/sessions/<id>` names: its session on a pane here, else one with no pane (it ended, or
// runs where this page cannot reach), which has its page and transcript and nothing to type into.
async function openSession(id) {
  if (st.sel && (sessionId(st.sel) === id || st.sel.target === id)) return;
  if (!st.agents.length) {
    await refreshAgents();
    if (sessArg() !== id) return;
  }
  // An item's link names its session by the item (hub_core::queue Item::links), as session_page::find resolves it.
  const a = st.agents.find((x) => x.session === id || x.target === id) || st.agents.find((x) => (x.items || []).includes(id));
  select(a || { target: id, session: id, paneless: true, status: "", summary: { text: "" }, actions: [] });
  sideShow(true);
}

// From 900px an open session keeps the list beside it (app.css): the same rows as the table, under
// the same view, one compact line each, so the human moves between sessions without going Back.
// Under 900px the list is not drawn and not read.
const SPLIT = matchMedia("(min-width: 900px)");
const isSel = (r) => !!st.sel && ((r.target && r.target === st.sel.target) || (r.session_id && r.session_id === st.sel.session));

// The fleet worker a target runs on (`<host>@<server>/<session>:<window>`, remote.rs split), or "".

function sideRow(r) {
  const idle = r.ended ? esc(r.ended) : r.idle_min == null ? "" : dur(r.idle_min);
  const pr = r.pr ? sessionPr(r) : "";
  const host = r.agent?.host || "";
  return `<button class="srow${isSel(r) ? " on" : ""}" data-key="${esc(r.key)}"><span class="chip sm" style="--c:${bucketColor(r.bucket)}">${esc(pillWord(r.bucket))}</span>` +
    `<span class="sn">${newDot(r.agent)}${esc(r.task || r.target)}</span><span class="sx">${esc(r.project)}${host ? " @" + esc(host) : ""}${pr ? " " + pr : ""}${idle ? " | " + idle : ""}</span></button>`;
}

function renderSide(scroll = false) {
  const el = $("side");
  if (!st.sel || !SPLIT.matches) { el.innerHTML = ""; return; }
  const d = sst.data;
  if (!d || !d.table) { el.innerHTML = `<div class="empty">${esc(sst.err || "Loading the sessions.")}</div>`; return; }
  // The list scrolls in its own column over the table's page, with the table's pager under it.
  const rows = d.rows || [];
  paint(el, `<div class="seg fseg">${tblChips(d.table)}</div>` + (rows.length ? rows.map(sideRow).join("") + tblPager(d.table) : '<div class="muted">No sessions match.</div>'));
  if (scroll) el.querySelector(".srow.on")?.scrollIntoView({ block: "nearest" });
}

// A session just opened, or the screen crossed 900px: draw the list, reading it if it is not read
// or its page lacks that session (the read then asks for the page holding it, `sel`).
function sideShow(scroll) {
  if (!st.sel || !SPLIT.matches) return renderSide();
  if (sst.data && (sst.data.rows || []).some(isSel)) renderSide(scroll);
  else sst.refresh();
}
SPLIT.addEventListener("change", () => sideShow(true));

$("side").addEventListener("click", (e) => {
  const patch = tblPatch(e);
  if (patch) return sst.view(patch);
  const b = e.target.closest(".srow");
  const r = b && sst.data && sst.data.rows.find((x) => x.key === b.dataset.key);
  if (r) sessionClick(r);
});

// The Details view. The parts are hub-core's; what is drawn here is the card for a session still in
// the state document, and the folds, each open until the reader folds it.
function pageHtml(p) {
  const s = sessionsOf().find((x) => (p.session_id && x.session_id === p.session_id) || (p.target && x.target === p.target));
  const outcome = p.outcome ? ovFold("page-outcome", "Outcome card", `<pre class="joblog">${esc(p.outcome)}</pre>`) : pageRow("Outcome card", "after it ends");
  return `<div class="pghead"><span class="chip" style="--c:${bucketColor(p.bucket)}">${esc(pillWord(p.bucket))}</span> <span class="muted">${esc(p.idle)}</span> ${esc(p.task)}</div>` +
    p.errors.map((e) => errPanel(e, { card: true })).join("") +
    p.parts.map(pagePart).join("") +
    outcome + (s ? ovFold("page-state", "Fleet state", card(s, Date.now())) : "") + pageActs(p);
}

// The Details page's Labels and ledger fold: the action table's session rows (act.js). A live session takes
// labels, a mark or page on the fact this page read (the server refuses one the state has moved
// past) and a park that cancels its CI; an ended one with a transcript reopens.
function pageActs(p) {
  if (!actT.rows.length) return actUnread();
  const t = { target: p.target };
  const labels = (p.labels || []).map((l) => `<span class="chip">${esc(l)} ${actBtn("page", "label-clear", { ...t, label: l }, { text: "x" })}</span>`).join(" ");
  const body = p.live
    ? `<div class="actrow">${labels} ${actBtn("page", "label-add", t, { ask: "label" })}</div>` +
      `<div class="actrow">${p.fact ? `<span class="muted">${esc(p.fact)}</span> ${actBtn("page", "mark", { ...t, fact: p.fact })} ${actBtn("page", "escalate", { ...t, fact: p.fact })}` : ""} ${actBtn("page", "park-cancel-ci", t)}</div>`
    : p.session_id ? `<div class="actrow">${actBtn("page", "resume", { session_id: p.session_id })}</div>` : "";
  return body ? ovFold("page-acts", "Labels and ledger", body + actSaid("page")) : "";
}

const loadPage = coalesce(async () => {
  const a = st.sel;
  if (!a || st.view !== "page") return;
  const id = sessionId(a);
  const still = () => st.sel && sessionId(st.sel) === id && st.view === "page";
  let html;
  try {
    const p = await api(`/api/sessions/page?t=${encodeURIComponent(id)}`);
    if (still() && st.sel.paneless) {
      Object.assign(st.sel, { name: p.name, summary: { text: p.task }, target: p.session_id || st.sel.target });
      renderHead();
    }
    if (still()) { if (sst.page?.id !== id) actForget("page"); sst.page = { id, p }; }
    html = pageHtml(p);
  } catch (e) { html = `<div class="empty">${esc(e.message)}</div>`; if (still()) sst.page = null; }
  if (!actT.rows.length) actLoad();
  if (still()) paint($("scroll"), html, wst.open);
});
// An action's arming and answer repaint the page as read; once it ran, the page is read again.
actBar("page", () => {
  const pg = sst.page;
  if (pg && st.sel && sessionId(st.sel) === pg.id && st.view === "page") paint($("scroll"), pageHtml(pg.p), wst.open);
}, () => loadPage());

$("scroll").addEventListener("click", (e) => {
  const d = e.target.dataset || {};
  if (st.sel) return;
  if (d.start) { sst.confirm = d.start; sst.render(); }
  else if (d.keep !== undefined) { sst.confirm = null; sst.render(); }
  else if (d.go) startTimer(d.go);
  else if (d.unlinked !== undefined) sst.view({ q: "item:none", s: "" });
  else {
    const tr = e.target.closest("tr[data-key]");
    const r = tr && sst.data && sst.data.rows.find((x) => x.key === tr.dataset.key);
    if (r) sessionClick(r);
  }
});

// The inner tab shown: an inner id, or Sessions while a session's record is open.
const sessInner = () => innerOf("sessions", st.arg)[0];
const sessShows = (id) => st.tab === "sessions" && sessInner() === id;
// The session `#sessions/sessions/<id>` names; "" on an inner tab.
const sessArg = () => pageId("sessions", "sessions");

// fleet-state writes every minute and the shepherd on each pass; only the inner tab shown reads
// its own (rule 10), once when it first shows and again only after an event marked it stale: a
// session's record, under the Sessions inner tab, reads the table's for its side list and facts.
const watchFeed = pushed("sessions", ["watch"], refreshWatch, () => sessShows("sessions"));
const tableFeed = pushed("sessions", ["watch", "queue"], refreshSessions, () => sessShows("sessions"));
const shepFeed = pushed("sessions", ["shepherd", "sessions"], refreshShepherd, () => sessShows("shepherd"));
TABS.sessions = {
  show() {
    if (sessArg()) openSession(sessArg()); else overview();
    this.inner(sessInner());
  },
  inner(id) {
    if (id === "sessions") { sst.render(); refreshSnap(); watchFeed.show(!wst.data); tableFeed.show(!sst.data); }
    else if (id === "runners") runnersShow();
    else if (id === "shepherd") { renderShepherd(); shepFeed.show(!shst.data); }
  },
  onEvent(ev) { watchFeed.onEvent(ev); shepFeed.onEvent(ev); tableFeed.onEvent(ev); runnersEvent(ev); },
};
