"use strict";
// The Alerts tab. /api/alerts answers the page hub-core describes (hub_core::alerts::page, the one
// the hub TUI draws too): Health, Firing with its opened row, Fixes, Watches and History, each in
// its inner tab (app.js INNER_TABS). page.js draws it, and this file only wires it: the strip and
// the head, Firing's own table, each other table's bar under its prefix (Fixes' `f`, Watches' `w`,
// History's `h`, the spooled pages' `p`), a firing row's click turned into the `sel` view key in the
// URL, and the controls the page marks (VIEW_CTL). A source that could not be read is an error
// line, never an empty section.
// Sentinel's and the pager's controls are rows of hub_core::action_table, each an actBar (actbar.js):
// Recheck and Resolve on each watch and each firing watch, Recheck tripped and Run a pass on
// Watches, and Resend now beside the pages ntfy has not taken. A watch's Pause and Quarantine post
// their own routes (/api/alerts/{watch,quarantine,unquarantine}).

// A watch's state change and a queue change push (main.rs classify); Prometheus does not, so the
// open tab also re-reads on its rules' cadence, as Infra does.
const ALERTS_REFRESH_MS = 60e3;
// Each section's fold, kept across the redraw on every read; a section with no entry is open.
const alertsOpen = {};

// The tab's tone as its head words it, hub_core::alerts::head_word by tone in lower case, written
// by agent-web's `the_mirrored_declarations_are_what_hub_core_writes`.
const ALERT_WORD = { "ok": "none firing", "warn": "warn", "bad": "firing", "neutral": NO_DATA };

// The page split around Firing, the section of the tab's own table (prefix ""): the sections
// before it, Firing, its table, and the sections after it.
function alertSplit(d) {
  const page = d?.page || [], at = page.findIndex((s) => s.id === "firing");
  if (at < 0) return { before: page, firing: null, table: null, after: [] };
  const firing = page[at], table = firing.parts.find((p) => p.kind === "table" && !p.pre) || null;
  return { before: page.slice(0, at), firing, table, after: page.slice(at + 1) };
}

const alst = tblTab({
  tab: "alerts", id: "al", el: "alerts", api: "/api/alerts",
  get hint() { return alertSplit(alst.data).table?.hint || ""; },
  open: () => alertsOpen,
  // Every view key in the URL goes to the server: each table's under its prefix and the opened row.
  params: (p) => { for (const [k, x] of new URLSearchParams(st.views.alerts || "")) if (!p.has(k)) p.set(k, x); },
  table: (t) => alertSplit(t.data).table?.view,
  lead: () => innerStrip("alerts") + pageHead("", "Alerts"),
  head: (t) => alertsHead(t.data) + viewPage("alerts", alertSplit(t.data).before, alertsOpen),
  // Firing's head, its says line and the parts around its table: the opened row under it.
  wrap: (html) => { const f = alertSplit(alst.data).firing; return f ? innerWrap("alerts", "firing", viewSection(f, alertsOpen, html)) : html; },
  body: (t) => { const m = alertSplit(t.data).table; return m ? viewRows(m) : ""; },
  tail: (t) => viewPage("alerts", alertSplit(t.data).after, alertsOpen),
  // Each other table under its prefix, made the first time a page holds it.
  got: (t) => viewTables(t.data.page || []).forEach(alertsTable),
  // A search or dropdown in use in any table keeps its focus: that table's rows repaint around it
  // and every other table's rows, tiles, head and tail redraw (tblAround). Firing's section head and
  // says line catch up on the next read after the box loses focus.
  tables: () => [...ALERT_TABLES.values()],
  // A PR being typed into Resolve, or a quarantine's reason, keeps its box: the next read after it
  // loses focus draws.
  draw: (html) => {
    const typing = document.activeElement;
    if (typing?.dataset?.abin || typing?.dataset?.wf === "qWhy") return;
    paint($("alerts"), html, alertsOpen);
  },
});

// The other tables of the one read, by prefix: each table's bar events and its repaint.
const ALERT_TABLES = new Map();
const alertFind = (id) => viewTables(alst.data?.page || []).find((x) => x.id === id);
function alertsTable(x) {
  if (ALERT_TABLES.has(x.pre)) return;
  ALERT_TABLES.set(x.pre, tblTab({
    tab: "alerts", id: x.id, el: "alerts", pre: x.pre, open: () => alertsOpen, refresh: () => alst.refresh(), render: () => alst.render(),
    table: () => alertFind(x.id)?.view, body: () => { const f = alertFind(x.id); return f ? viewRows(f) : ""; },
  }));
}

// The inner tabs, the tab's level, then each source it could not read, the action table included
// (every Recheck, Resolve and Resend button needs it).
function alertsHead(d) {
  const tone = d.tone || "neutral";
  return innerStrip("alerts", [], d.strip) + pageHead("", "Alerts", null, cchip(toneClass(tone), ALERT_WORD[tone]), tone) + abErr() + errPanels(d.errors);
}

// The controls the page marks, by kind (hub_core::alerts::page): a watch's Recheck and Resolve (its
// fix PR to fill Resolve in `pr`), its pause and quarantine (`hold`), a standing hold's Release,
// Sentinel's own, and Resend now (`count` waiting pages; with none, nothing).
Object.assign(VIEW_CTL, {
  watch: (c, cell) => alWatchActs(c.target, c.pr || "", cell),
  "watch-hold": (c) => alWatchHold(c.target, c.hold, alst.data?.quarantine_hours || []),
  "hold-release": (c) => holdRelease(c.target),
  sentinel: () => alertsSentinel(),
  flush: (c) => alFlush(c.count),
});

// Resend now while pages wait; once none do, only what its last run said stays.
function alFlush(count) {
  if (count) return `<div class="set-row">${alBar("alerts:flush", ["flush"], {}, alAfter, { invalidates: ["/api/alerts"] })}</div>`;
  const m = AB.msg["alerts:flush"];
  if (!m) return "";
  return m.err ? errPanel(m.text, { cls: "msg" }) : `<div class="msg">${esc(m.text)}</div>${m.out ? `<pre class="joblog">${esc(m.out)}</pre>` : ""}`;
}

// A standing hold's one control (hub_core::action_table `hold-release`), on its opened row.
function holdRelease(r) {
  const said = alst.rel?.target === r && alst.rel.err ? errPanel(alst.rel.err) : "";
  return `<div class="cline"><button class="btn sm" data-hrel="${esc(r)}"${pendingAttrs(`hold:${r}`)}>Release</button></div>${said}`;
}

// Release, through mutate: the button stays busy until the page is read again (15 s and more), so
// the released row never offers it twice, and a refusal says why under it.
function holdGo(btn) {
  const r = btn.dataset.hrel;
  alst.rel = null;
  return mutate({
    action: "hold-release", params: { target: r }, ask: `Release the hold on ${r}? Its work is done.`, pending: btn.dataset.pending,
    after: () => alst.refresh(),
    say: (m) => { alst.rel = { target: r, err: m }; alst.render(); },
  });
}
// ---- Sentinel's and the pager's controls: hub_core::action_table rows, each the CLI the human would run ----

// Each watch's Recheck and Resolve, over its own bar (actbar.js): Resolve asks for the merged fix PR
// in place, drafted from the one the page names. Firing's row and the Watches table each have their
// own bar (`f`, `w`), so typing in one never half-fills the other.
function alWatchActs(name, pr, inTable = false) {
  return ` <span class="set-row">${alBar(`alert:${inTable ? "w" : "f"}:${name}`, ["recheck", "resolve"], { target: name }, alAfter, { draft: { pr }, invalidates: ["/api/alerts"] })}</span>`;
}

// Sentinel as a whole, over the Watches table: its rows take no target.
function alertsSentinel() {
  if (!abRow("sentinel-run")) return "";
  return `<div class="panel"><div class="set-row"><b>Sentinel</b> ${alBar("alerts:sentinel", ["recheck", "sentinel-run"], { target: "" }, alAfter,
    { label: { recheck: "Recheck tripped" }, invalidates: ["/api/alerts"] })}</div></div>`;
}

// A bar once the table is read: a failed read is said once, in the head (abErr), not at every row.
const alBar = (...a) => (AB.rows ? actBar(...a) : "");

// Alerts reads again once a control's run ends.
const alAfter = () => alst.refresh();

// ---- A watch's pause and quarantine: POST /api/alerts/{watch,quarantine,unquarantine} (hub_core::settings_live's checks) ----

// The watch whose quarantine form is open with its drafts, the pause waiting on its "Sure?", and each watch's last refusal.
const alHold = { qopen: "", qHours: "24", qWhy: "", ask: "", msg: {} };
// Each control's route under /api/alerts and its body.
const alHoldReq = (kind, name) => ({
  pause: () => ["watch", { name, paused: true }],
  resume: () => ["watch", { name, paused: false }],
  quarantine: () => ["quarantine", { name, hours: Number(alHold.qHours), why: alHold.qWhy.trim() }],
  unquarantine: () => ["unquarantine", { name }],
})[kind]();
const alHoldPend = (kind, name) => `alw:${kind}:${name}`;

// One of a watch's buttons; Pause, which silences a check, asks a second click first.
function alHoldButton(kind, name, label) {
  const a = ` data-wk="${kind}" data-wn="${esc(name)}"`;
  if (kind === "pause" && alHold.ask === name) {
    return `<span class="capask">Sure? <button class="btn sm primary"${a} data-yes>Yes</button> <button class="btn sm" data-wkeep>Keep it</button></span>`;
  }
  return `<button class="btn sm"${a}${pendingAttrs(alHoldPend(kind, name))}>${label}</button>`;
}

// A watch's quarantine cell, after the quarantine the page states: End quarantine, or the form to
// take one (how long, and what the red waits on: the CLI refuses one with no reason), then Pause or
// Resume. `hold` is what the watch holds now (hub_core::view `WatchHold`): paused, held
// (quarantined) and can (a live red a quarantine may take).
function alWatchHold(name, hold, hours) {
  let held = "";
  if (hold?.held) held = alHoldButton("unquarantine", name, "End quarantine");
  else if (hold?.can && alHold.qopen !== name) held = `<button class="btn sm" data-wq="${esc(name)}">Quarantine</button>`;
  else if (hold?.can) {
    held = `<span class="set-row"><label class="muted">for <select data-wf="qHours">${hours.map((n) => `<option value="${n}"${String(n) === alHold.qHours ? " selected" : ""}>${n < 48 ? `${n} hours` : `${n / 24} days`}</option>`).join("")}</select></label>` +
      `<input type="text" data-wf="qWhy" value="${esc(alHold.qWhy)}" placeholder="what the red waits on" maxlength="200">${alHoldButton("quarantine", name, "Quarantine")} <button class="btn sm" data-wq="">Cancel</button></span>`;
  }
  const pause = hold?.paused ? alHoldButton("resume", name, "Resume") : alHoldButton("pause", name, "Pause");
  const msg = alHold.msg[name] ? errPanel(alHold.msg[name]) : "";
  return ` ${held} ${pause}${msg}`;
}

// A pause or quarantine write: the button spins until it answers, then Alerts reads again (the
// server dropped its kept read: a pause renames a file and a quarantine writes the store, and
// neither pushes an event).
async function alHoldGo(kind, name) {
  const pending = alHoldPend(kind, name);
  if (mutating(pending)) return;
  const [route, params] = alHoldReq(kind, name);
  alHold.ask = ""; delete alHold.msg[name];
  alst.render();
  try {
    await mutate({ route: `/api/alerts/${route}`, params, pending, invalidates: ["/api/alerts"], throws: true });
    if (kind === "quarantine") { alHold.qopen = ""; alHold.qWhy = ""; }
  } catch (e) { alHold.msg[name] = e.message; }
  alst.render();
}

function alHoldClick(b) {
  if (b.hasAttribute("data-wkeep")) { alHold.ask = ""; alst.render(); return; }
  if (b.dataset.wq !== undefined) { alHold.qopen = b.dataset.wq; alHold.qWhy = ""; delete alHold.msg[b.dataset.wq]; alst.render(); return; }
  const kind = b.dataset.wk, name = b.dataset.wn || "";
  if (kind === "quarantine" && !alHold.qWhy.trim()) { alHold.msg[name] = "Say what the red waits on."; alst.render(); return; }
  if (kind === "pause" && b.dataset.yes === undefined) { alHold.ask = name; alst.render(); return; }
  alHoldGo(kind, name);
}

$("alerts").addEventListener("input", (e) => {
  const t = e.target;
  if (t?.dataset?.wf) alHold[t.dataset.wf] = t.value;
});
$("alerts").addEventListener("click", (e) => {
  const t = e.target;
  if (t.closest?.("[data-abar]")) return;
  const hold = t.closest?.("[data-wk], [data-wkeep], [data-wq]");
  if (hold) { if (!hold.disabled) alHoldClick(hold); return; }
  const rel = t.closest?.("[data-hrel]");
  if (rel) { holdGo(rel); return; }
  if (t.closest?.("input, select")) return;
  // A firing row opens or shuts under the `sel` key.
  const c = viewClick(e, new URLSearchParams(st.views.alerts || ""));
  if (c) alst.view(c.patch);
});

// The action rows (/api/action) draw its controls, so their answer redraws the tab too.
const alertsTab = tblReads(alst, { ms: ALERTS_REFRESH_MS, kinds: ["alerts", "actions", "queue"], keys: ["/api/action"] });
TABS.alerts = { ...alertsTab, show() { abLoad().then(() => alst.render()); return alertsTab.show(); } };
