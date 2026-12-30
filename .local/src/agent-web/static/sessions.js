"use strict";
// Sessions' Sessions inner tab, with no session open: the capacity header, the table and the folds
// under it. Rows, counts and the header come from hub-core (`session_table`, `capacity`)
// through /api/sessions/*, and the server filters and sorts by the view in the URL (table.js). Any
// row opens that session's conversation, `#sessions/sessions/<id>` (hub_core::links Kind::Session); its Details page is hub-core's
// `session_page` through /api/sessions/page, and a session on a pane here also has its Screen.

const sst = tblTab({
  tab: "sessions", id: "sessions", el: "ov-sessions", on: "scroll", api: "/api/sessions/table", hint: "search, or project:dotfiles pr:open item:none",
  wait: "Loading the sessions.", state: { cap: null, capErr: null, snap: null, snapErr: null },
  // With a session open beside the list and no page asked for, the server sends the page holding it.
  params: (p) => { if (sideWanted() && !p.has("pg")) p.set("sel", sessionId(st.sel)); },
  shown: () => !st.sel && sessShows("sessions"), got: (t) => setBuckets(t.data.buckets), after: () => renderSide(), open: () => wst.open,
  chips: true, head: () => sessionsHead(), body: (t) => sessionsBody(t.data), tail: () => overviewFolds(),
});

const SESSION_COLS = { bucket: ["bucket"], activity: ["activity"], project: ["project"], task: ["task"], by: ["started by"], pr: ["PR/CI"], phases: ["phases", "n"], idle: ["idle", "n"], ctx: ["ctx", "n"], acct: ["acct"], harness: ["harness"], model: ["model"], close: ["close"], machine: ["machine"] };

// Read again (after an action on the header): the shown inner tab reads the key at once.
const refreshCapacity = () => { queryStale("/api/sessions/capacity"); return sessQ.read(); };
// The spin-down marker moves only on a spin-down or up, so it is read when the inner tab shows and
// after a spin here, never on the table's events (each read runs `session-snapshot status`).
const refreshSnap = () => { queryStale("/api/sessions/snapshot"); return sessQ.read(); };

// Whether the fleet is spun down for a reboot (`session-snapshot status`), with the action that
// flips it: Spin down asks twice and takes an optional reason, Spin up asks once.
function snapLine() {
  const v = sst.snap;
  if (!v && !sst.snapErr) return "";
  // Never read: both, so a fleet left down can still be brought up (snapErr says why in the head).
  const names = !v ? ["spin-down", "spin-up"] : v.down ? ["spin-up"] : ["spin-down"];
  const said = !v ? "Spin state unread" : v.down ? "Spun down for a reboot" : "Fleet up";
  names.push("fleet-hold", "fleet-release");   // the fleet's pause (kblab fleet hold), beside the reboot's spin
  const bar = actBar("fleet", names, {}, () => { refreshSnap(); refreshCapacity(); });
  return `<div class="capline"><span class="captext ${v && !v.down ? "muted" : "capwarn"}"${v ? ` title="${esc(shownFull(v.text))}"` : ""}>${esc(said)}</span> ${bar}</div>`;
}
// One header line per part with something to act on (hub_core::capacity::Part, `quiet` false): a
// held dispatch, a stuck shepherd, a stopped or unread timer. A quiet part is left out: the live
// split asks for nothing, a timer that is on says nothing. A part with an action (a stopped
// timer's Reload) carries its action-table row and the confirm's words; its bar is keyed by the
// part's place, since its text moves with the timer's last run. A line is one row (README, captions):
// a long one (dispatch held, with its load reason) ends in an ellipsis, its whole words on hover,
// and Flow's Dispatch now panel holds the held reason in full.
function capPart(p, i) {
  if (p.quiet) return "";
  const act = p.action ? " " + actBar(`cap:${i}`, [p.action], {}, refreshCapacity, { ask: shownFull(p.confirm) }) : "";
  const words = esc(shownFull(p.text));
  return `<div class="capline"><span class="captext ${p.warn ? "capwarn" : "muted"}" title="${words}">${words}</span>${act}</div>`;
}

function sessionsHead() {
  const c = sst.cap;
  const line = c ? c.parts.map(capPart).join("") : '<div class="capline muted">Reading capacity.</div>';
  const bad = [sst.capErr, sst.snapErr, ...(sst.data?.errors || []), ...(c?.errors || [])];
  const unlinked = c && c.unlinked ? `<div class="capline muted">${c.unlinked} ${c.unlinked === 1 ? "session has" : "sessions have"} no queue item <button class="btn sm" data-unlinked>Show</button></div>` : "";
  return `${line}${unlinked}` + snapLine() + errPanels(bad);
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
  return `<tr class="click" data-key="${esc(r.key)}"><td>${newDot(a)}<span class="chip sm" style="--c:${bucketColor(r.bucket)}">${esc(pillWord(r.bucket))}</span></td><td class="muted">${esc(r.activity.text || "-")}</td>` +
    `<td>${esc(r.project)}</td><td class="wrap">${clamp2(`${tags ? tags + " " : ""}${esc(r.task.text)}`, shownFull(r.task))}</td><td class="muted">${esc(r.by || "-")}</td><td>${sessionPr(r)}</td><td class="n">${phases}</td>` +
    `<td class="n">${idle}</td>${ctxCell(r)}<td>${esc(r.account || "-")}</td><td>${esc(r.harness || "-")}</td><td>${esc(r.model || "-")}</td><td>${esc(r.close || "-")}</td><td class="muted">${esc(r.runs_on || "-")}</td></tr>`;
}

// A day's ended sessions run to hundreds, so the server sends one page (Sessions' size in
// hub_core::layout) and tblTab draws the pager under it; the chips, search and filters reach every row.
function sessionsBody(d) {
  const t = d.table, rows = d.rows || [];
  // A phone draws the side list's compact rows; the table's facets and sort then sit in the bar.
  return rows.length
    ? (isPhone() ? `<div>${rows.map(sideRow).join("")}</div>` : tblPanel(tblHead(t, SESSION_COLS), rows.map(sessionRow)))
    : `<div class="panel">${t.total ? "No sessions match." : "No sessions, live or ended this week."}</div>`;
}

const sessionId = (a) => a.session || a.target;
// Crossing the phone width swaps the table and the compact rows.
matchMedia(PHONE_WIDTH).addEventListener("change", () => sst.render());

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
// Under 900px the list is a drawer over the open session, opened by a swipe from the left edge or
// the head's Sessions button, and is read only while it is open.
const SPLIT = matchMedia("(min-width: 900px)");
const side = { drawer: false };
const sideWanted = () => !!st.sel && (SPLIT.matches || side.drawer);
const isSel = (r) => !!st.sel && ((r.target && r.target === st.sel.target) || (r.session_id && r.session_id === st.sel.session));

// The fleet worker a target runs on (`<host>@<server>/<session>:<window>`, remote.rs split), or "".

function sideRow(r) {
  const idle = r.ended ? esc(r.ended) : r.idle_min == null ? "" : dur(r.idle_min);
  const pr = r.pr ? sessionPr(r) : "";
  const host = r.agent?.host || "";
  return `<button class="srow kb-rowcard${isSel(r) ? " on" : ""}" data-key="${esc(r.key)}"><span data-role="status"><span class="chip sm" style="--c:${bucketColor(r.bucket)}">${esc(pillWord(r.bucket))}</span></span>` +
    `<span class="sn" data-role="lead">${newDot(r.agent)}${esc(r.task.text || r.target)}</span><span class="sx" data-role="glance" data-last><span class="sxp">${esc(r.project)}${host ? " @" + esc(host) : ""}</span> ${pr || idle ? `<span class="sxr" data-whole>${pr}${pr && idle ? " | " : ""}${idle}</span>` : ""}</span></button>`;
}

function renderSide(scroll = false) {
  const el = $("side");
  if (side.drawer && (!st.sel || SPLIT.matches)) sideSet(false);
  if (!sideWanted()) { el.innerHTML = ""; return; }
  const d = sst.data;
  if (!d || !d.table) { el.innerHTML = readPanel(sst.err, "Loading the sessions."); return; }
  // The list scrolls in its own column over the table's page, with the table's pager under it.
  const rows = d.rows || [];
  paint(el, tblChipRow(d.table) + (rows.length ? rows.map(sideRow).join("") + tblPager(d.table) : '<div class="muted">No sessions match.</div>'));
  if (scroll) el.querySelector(".srow.on")?.scrollIntoView({ block: "nearest" });
}

// A session just opened, or the screen crossed 900px: draw the list, reading it if it is not read
// or its page lacks that session (the read then asks for the page holding it, `sel`).
function sideShow(scroll) {
  if (!sideWanted()) return renderSide();
  if (sst.data && (sst.data.rows || []).some(isSel)) renderSide(scroll);
  else sst.refresh();
}
SPLIT.addEventListener("change", () => sideShow(true));

// The drawer under 900px: main's class shows it (app.css), and opening it reads the table at the
// page holding the open session, so its rows are live.
function sideSet(on) { side.drawer = on; $("main").classList.toggle("side-open", on); }
function sideDrawer(on) {
  if (!on || !st.sel || SPLIT.matches) { if (side.drawer) { sideSet(false); renderSide(); } return; }
  sideSet(true);
  sideShow(true);
  sst.refresh();
}
$("side-open").addEventListener("click", () => sideDrawer(!side.drawer));
$("side-scrim").addEventListener("click", () => sideDrawer(false));
document.addEventListener("keydown", (e) => { if (e.key === "Escape") sideDrawer(false); });

// A swipe from the left edge opens the drawer; a swipe left on it closes it. Only a mostly
// horizontal drag counts, so scrolling the conversation never opens it.
const SWIPE_EDGE_PX = 24, SWIPE_MIN_PX = 56;
let swipe = null;
document.addEventListener("touchstart", (e) => {
  const t = e.touches[0], inDrawer = !!e.target.closest?.("#side");
  const can = e.touches.length === 1 && sessShows("sessions") && st.sel && !SPLIT.matches && (side.drawer ? inDrawer : t.clientX <= SWIPE_EDGE_PX);
  swipe = can ? { x: t.clientX, y: t.clientY } : null;
}, { passive: true });
document.addEventListener("touchmove", (e) => {
  if (!swipe) return;
  const t = e.touches[0], dx = t.clientX - swipe.x, dy = Math.abs(t.clientY - swipe.y);
  if (Math.abs(dx) < SWIPE_MIN_PX || Math.abs(dx) < dy * 2) return;
  if (side.drawer === (dx < 0)) sideDrawer(!side.drawer);
  swipe = null;
}, { passive: true });
document.addEventListener("touchend", () => { swipe = null; }, { passive: true });

$("side").addEventListener("click", (e) => {
  const patch = tblPatch(e);
  if (patch) return sst.view(patch);
  const b = e.target.closest(".srow");
  const r = b && sst.data && sst.data.rows.find((x) => x.key === b.dataset.key);
  if (r) { sideDrawer(false); sessionClick(r); }
});

// The Details view. The parts are hub-core's; what is drawn here is the card for a session still in
// the state document, and the folds, each open until the reader folds it.
function pageHtml(p) {
  const s = sessionsOf().find((x) => (p.session_id && x.session_id === p.session_id) || (p.target && x.target === p.target));
  const outcome = p.outcome ? ovFold("page-outcome", "Outcome card", `<pre class="joblog">${esc(p.outcome)}</pre>`) : pageRow("Outcome card", "after it ends");
  return `<div class="pghead"><span class="chip" style="--c:${bucketColor(p.bucket)}">${esc(pillWord(p.bucket))}</span> <span class="muted">${esc(p.idle.text)}</span> ${esc(p.task.text)}</div>` +
    errPanels(p.errors) +
    p.parts.map(pagePart).join("") +
    outcome + (s ? ovFold("page-state", "Fleet state", card(s, Date.now())) : "") + pageActs(p);
}

// The Details page's Labels and ledger fold: the action table's session rows (actbar.js), each bar
// keyed by the session, so another session's page starts with nothing armed or said. A live
// session takes labels, a mark or page on the fact this page read (the server refuses one the
// state has moved past) and a park that cancels its CI; an ended one with a transcript reopens.
function pageActs(p) {
  const key = `page:${p.session_id || p.target}`, t = { target: p.target }, after = () => loadPage();
  const labels = (p.labels || []).map((l) => `<span class="chip">${esc(l)} ${actBar(`${key}:label:${l}`, ["label-clear"], { ...t, label: l }, after, { label: "x" })}</span>`).join(" ");
  const ledger = p.fact ? ["mark", "escalate", "park-cancel-ci"] : ["park-cancel-ci"];
  const body = p.live
    ? `<div class="actrow">${labels} ${actBar(`${key}:labels`, ["label-add"], t, after)}</div>` +
      `<div class="actrow">${p.fact ? `<span class="muted">${esc(p.fact)}</span> ` : ""}${actBar(`${key}:ledger`, ledger, { ...t, fact: p.fact }, after)}</div>`
    : p.session_id ? `<div class="actrow">${actBar(`${key}:resume`, ["resume"], { session_id: p.session_id }, after)}</div>` : "";
  return body ? ovFold("page-acts", "Labels and ledger", body) : "";
}

// The open session's Details page, the path its read is at ("" with none open).
const sessPagePath = () => (st.sel ? `/api/sessions/page?t=${encodeURIComponent(sessionId(st.sel))}` : "");
// Draws what the page's key holds for the open session, kept or read; a failed re-read keeps the
// last page under why.
function drawPage() {
  const path = sessPagePath(), p = path && st.view === "page" ? queryPeek(path) : null;
  if (!p) return;
  const mine = p.data !== undefined && p.path === path, err = p.err && p.errPath === path ? p.err : null;
  if (!mine && !err) return;
  if (mine && st.sel.paneless) {
    Object.assign(st.sel, { name: p.data.name, summary: p.data.task, target: p.data.session_id || st.sel.target });
    renderHead();
  }
  const html = mine ? stalePanel(err) + pageHtml(p.data) : `<div class="empty">${esc(err)}</div>`;
  abKeep(() => paint($("scroll"), html, wst.open));
}
// Opening the Details view (app.js load) and after a write on it: what is kept draws at once, then
// the page reads again.
function loadPage() {
  if (!sessPagePath() || st.view !== "page") return;
  drawPage();
  queryStale(sessPagePath());
  return sessQ.read();
}

$("scroll").addEventListener("click", (e) => {
  const d = e.target.dataset || {};
  if (st.sel) return;
  if (d.unlinked !== undefined) sst.view({ q: "item:none", s: "" });
  else {
    const tr = e.target.closest("tr[data-key], .srow[data-key]");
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
// its own (rule 10), when it shows and again after an event marked it stale. A session's record,
// under the Sessions inner tab, reads the table's for its side list (from 900px), the facts' watch
// and, on its Details view, its page; with none open the table reads beside the capacity header,
// the spin-down marker and the folds' watch.
const SESS_TABLE = "/api/sessions/table", SESS_PAGE = "/api/sessions/page";
const sessQ = tblReads(sst, {
  shown: () => sessShows("sessions"),
  reads: () => (st.sel
    ? [sideWanted() && sst.path(), "/api/watch", st.view === "page" && sessPagePath()]
    : [sst.path(), "/api/sessions/capacity", "/api/sessions/snapshot", "/api/watch"]),
  keys: ["/api/sessions/capacity", "/api/sessions/snapshot", "/api/watch", SESS_PAGE],
  got(p) {
    if (p.key === "/api/watch") return watchTake(p);
    if (p.key === "/api/sessions/capacity") { if (p.data !== undefined) sst.cap = p.data; sst.capErr = p.err; return; }
    if (p.key === "/api/sessions/snapshot") { if (p.data !== undefined) sst.snap = p.data; sst.snapErr = p.err; }
  },
  draw() {
    renderFacts();
    if (!st.sel) { sst.render(); sst.after(); return; }
    renderSide();
    drawPage();
  },
  kinds: { watch: [SESS_TABLE, "/api/sessions/capacity", "/api/watch", SESS_PAGE], queue: [SESS_TABLE, "/api/sessions/capacity", SESS_PAGE] },
});
TABS.sessions = {
  show() {
    if (sessArg()) openSession(sessArg()); else overview();
    this.inner(sessInner());
  },
  inner(id) {
    if (id === "sessions") return sessQ.show();
    if (id === "runners") return runnersShow();
    if (id === "shepherd") return shepSessQ.show();
    if (id === "lanes") return laneQ.show();
  },
  onEvent(ev) { sessQ.onEvent(ev); shepSessQ.onEvent(ev); laneQ.onEvent(ev); runnersEvent(ev); },
};
