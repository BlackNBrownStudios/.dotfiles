"use strict";
// Settings' Switches inner tab: the live state that has a writer of its own, from
// /api/settings/live (hub_core::settings_live): the machine mode, every hold in force (the runners
// hold stops every runner) and the fleet lease; a Sentinel watch's pause and quarantine are on
// Alerts' Watches (alerts.js). Each button posts its route (hold, release, mode), which calls that
// writer and audits the click. What stops work (a release) asks a second click first, since
// the page has no confirm dialog. A mode or hold click that went
// through shows a toast with what it was and what it is now, and an Undo that posts the opposite (a
// mode's goes through `machine-mode undo`, which refuses once the mode has moved since). The machine
// mode row links Infra and CI, where its pace shows. The holds are a shared table
// (hub_core::settings_rows) with its own view keys. settings.js owns the tab and draws these
// parts into it; this file reads them only while one of them shows. Every row here is a setrow.js
// row (`setRowOf`), and the mode pick its `setSeg`.

// The switches are files and a CLI no event follows, so they are read again at the cadence the server keeps them (LIVE_SECS in settings.rs).
const SETTINGS_LIVE_MS = 15e3;

const slive = {
  // The switches, the last refusal per section, and the action waiting on its second click ("kind:arg"); a write in flight is mutating("live").
  data: null, err: null, msg: {}, ask: "",
  // The hold form's draft.
  draft: { hours: "4", holdReason: "" },
  // The fleet lease's Renew: what it printed, its refusal (in flight is mutating("live:renew")).
  lease: { out: "", err: "" },
  // The toast of the last mode or hold click: its words and the write that undoes it.
  toast: null,
};
let settingsToastTimer = 0;

// The view keys' prefix of Holds, the same in the URL and in /api/settings/live (settings.rs HOLDS_PRE).
const LIVE_HOLDS_PRE = "h";
const LIVE_HOLD_COLS = { resource: ["resource", "n"], kind: ["kind"], by: ["by"], since: ["since", "n"], until: ["until", "n", true], why: ["why"] };

// /api/settings/live as the URL's Holds view asks for it.
const settingsLivePath = () => {
  const p = new URLSearchParams([...tblParams(st.views.settings, LIVE_HOLDS_PRE)]).toString();
  return "/api/settings/live" + (p ? "?" + p : "");
};

// A Settings table, drawn by settingsRender from its source's one read (`src`, a getter of its
// {rows, table}); it keeps its view and its repaints around a search or dropdown in use. Fleet's and
// Bars' (settings.js) take it too.
const settingsTbl = (id, pre, hint, src, refresh, body) => tblTab({
  tab: "settings", id, el: "settings", pre, hint, refresh, table: () => src()?.table,
  open: () => sset.open, wrap: (h) => `<div data-tbl="${pre}">${h}</div>`, body: () => body(src()), render: () => settingsRender(),
});
const liveTable = (id, pre, part, hint, body) => settingsTbl(id, pre, hint, () => slive.data?.[part], () => settingsLiveRefresh(), body);
const liveHoldT = liveTable("set-holds", LIVE_HOLDS_PRE, "holds", "search, or kind:claim", (h) => liveHoldsBody(h));

// A hold and its release are rows of the typed action table (hub_core::action_table), not routes of
// their own: `/api/action/<LIVE_ACTIONS[kind]>`.
const LIVE_ACTIONS = { hold: "hold-set", release: "hold-release" };
const LIVE_ROUTES = { mode: "mode" };
// What stops work asks twice.
const LIVE_ASKS = new Set(["release"]);
const liveReq = (kind, arg) => ({
  hold: () => ({ target: (slive.draft.holdResource || "").trim(), hours: String(slive.draft.hours), reason: slive.draft.holdReason.trim() }),
  release: () => ({ target: arg }),
  mode: () => ({ mode: arg }),
})[kind]();
// The section a write's refusal shows under.
const liveSection = (kind) => (kind === "release" ? "hold" : kind);

// A write's pending id: the control it was sent from spins until it answers.
const livePend = (kind, arg) => `live:${kind}:${arg || ""}`;

// A button, or for a dangerous one its second click: "Sure?" with a way out.
function liveButton(kind, arg, label, cls = "btn") {
  const key = `${kind}:${arg || ""}`;
  const a = ` data-lk="${kind}" data-la="${esc(arg || "")}"`;
  if (LIVE_ASKS.has(kind) && slive.ask === key) {
    return `<span class="capask">Sure? <button class="btn sm primary"${a} data-yes>Yes</button> <button class="btn sm" data-keep>Keep it</button></span>`;
  }
  return `<button class="${cls}"${a}${pendingAttrs(livePend(kind, arg))}>${label}</button>`;
}

// The toast of a write that went through, from the switches as they were before it, or null when it changed nothing.
const LIVE_TOAST = {
  mode: (w, arg) => {
    const m = w?.mode;
    if (!m || m.error || (arg === "auto" ? m.by !== "hand" : m.by === "hand" && m.mode === arg)) return null;
    const was = `was ${m.mode}, set ${m.by === "hand" ? "by hand" : "by the clock"}`;
    return { text: arg === "auto" ? `Machine mode back on the clock (${was}).` : `Machine mode ${arg} (${was}).`, undo: { kind: "mode", body: { mode: "undo", at: "" } } };
  },
  // A hold over one in force replaces it (agent-hold keeps one file per resource), so it has no Undo:
  // a release would drop the earlier hold as well. A stage's hold is not in rows but in on_flow.
  hold: (w, arg, req) => {
    if (!w?.holds || w.holds.error) return null;
    const held = w.holds.held.find((r) => r.resource === req.target);
    if (!held && (w.holds.on_flow || []).includes(req.target)) return { text: `${req.target} held for ${req.hours} hours (replaced its hold on the Flow tab).` };
    if (held) return { text: `${req.target} held for ${req.hours} hours (was held by ${held.by}${held.until === "-" ? "" : ` until ${held.until}`}).` };
    return { text: `${req.target} held for ${req.hours} hours (was free).`, undo: { kind: "release", arg: req.target, body: { target: req.target } } };
  },
};

function settingsShowToast(t) {
  clearTimeout(settingsToastTimer);
  slive.toast = t;
  if (t) settingsToastTimer = setTimeout(() => { slive.toast = null; settingsRender(); }, TOAST_MS);
}

const settingsToast = () => slive.toast
  ? `<div class="toast" role="status"><span>${esc(slive.toast.text)}</span> ${slive.toast.undo ? `<button class="btn sm primary" data-undo>Undo</button> ` : ""}<button class="btn sm" data-toast-x>Dismiss</button></div>`
  : "";

const liveMsg = (sec) => errPanel(slive.msg[sec], { id: `live-msg-${sec}` });

function liveRead(what, err) {
  return errPanel(`${NOT_READ}: ${what}: ${errText(err)}`, { card: true });
}

// The machine mode and the fleet lease, two setrow.js rows: the switch, its control, what is in force.
const LIVE_SWITCH_HEAD = `<tr><th data-role="lead">switch</th><th data-named>set</th><th data-role="glance">in force</th></tr>`;
function settingsModeRow(m) {
  if (m.error) return setRowOf("mode", "Machine mode", "", [{ html: liveRead("the machine mode", m.error), cls: "wrap" }, ""]);
  const c = { a: (w) => `data-lk="mode" data-la="${esc(w)}"`, pend: (w) => pendingAttrs(livePend("mode", w)) };
  const seg = setSeg(m.by === "hand" ? m.mode : "auto", [...m.modes.map((r) => r.name), "auto"], c, "Machine mode", null, "seg fseg");
  const sub = `${m.level} load, ${m.by === "hand" ? "set by hand" : "by the clock"}`;
  return setRowOf("mode", "Machine mode", "", [seg, rec2(`<b>${esc(m.mode)}</b>`, m.mode, esc(sub), sub)]);
}

// The holds the view keeps; a row's Release sits in its last cell, under its reason.
function liveHoldsBody(h) {
  if (!h.rows.length) return tblEmpty(h.table, "Nothing is held.", "panel muted");
  const rows = h.rows.map((r) => {
    const act = r.can_release ? liveButton("release", r.resource, "Release") : `<span class="muted">its holder releases it</span>`;
    return setRowOf(`hold:${r.resource}`, r.resource, "", [{ html: esc(r.kind), cls: "muted" }, { html: esc(r.by), cls: "muted" }, { html: esc(r.since), cls: "n" }, { html: esc(r.until), cls: "n" },
      { html: `<div${r.level === "warn" ? ' class="warn"' : ""}>${esc(shownFull(r.reason))}</div><div class="cline">${act}</div>`, cls: "wrap" }]);
  });
  return tblPanel(tblHead(h.table, LIVE_HOLD_COLS), rows, "setrows");
}

function settingsHolds(h) {
  if (h.error) return liveRead("the holds", h.error);
  const form = `<div class="set-row"><b>Hold</b><input type="text" data-lf="holdResource" value="${esc(slive.draft.holdResource || "")}" placeholder="resource" maxlength="100" size="14" aria-label="resource to hold"><label class="muted">for <select data-lf="hours">${h.hours.map((n) => `<option value="${n}"${String(n) === slive.draft.hours ? " selected" : ""}>${n} hour${n === 1 ? "" : "s"}</option>`).join("")}</select></label>` +
    `<input type="text" data-lf="holdReason" value="${esc(slive.draft.holdReason)}" placeholder="reason (optional)" maxlength="200">${liveButton("hold", "", "Hold")}</div>`;
  return `<div class="panel">${form}${liveMsg("hold")}<div class="muted fold">A hold you set here ends on its own and is the same file as <code>agent-hold</code>. A claim is one session's and only it releases it.</div></div>${liveHoldT.html()}`;
}

// A stage's switch sits on its connector in Flow (flow.js `railSwitch`), and so does its hold:
// hub-core leaves the stages' holds out of the Holds list (`Holds::on_flow`, ar-7723). Settings
// keeps the one line that says so and names the held ones.
function settingsStages(h) {
  const held = (h.on_flow?.length ? ` Held now: ${h.on_flow.map(esc).join(", ")}.` : "") + (h.human_in_loop ? " Human in loop: on." : "");
  return `<div class="panel muted">Each stage's switch and its hold are on its connector in <a href="${hrefTo("tab", "flow")}">Flow</a>.${held}</div>`;
}

// The fleet lease: Renew is the action table's `renew` (`fleet-lease renew`, then `fleet-lease
// status`, whose words show here). fleet-lease.timer renews it every minute on every machine, so
// this is for a lease that lapsed or a machine that should take it now.
function settingsLeaseRow() {
  const [head = "", ...rest] = slive.lease.out.split("\n"), more = rest.join(", ");
  return setRowOf("lease", "Fleet lease", "", [`<button class="btn sm" data-renew${pendingAttrs("live:renew")}>Renew lease</button>`,
    head ? rec2(esc(head), head, esc(more), more) : ""]);
}

// The two rows, then the mode's warning and either's refusal, and what each switch is.
function settingsSwitchTable(m) {
  const off = !m.error && m.off_clock ? `<div class="warn">Set by hand: the clock wants ${esc(m.clock_mode)} in the ${esc(m.part)} (${esc(m.window)}). Auto gives it back.</div>` : "";
  return setPanel(LIVE_SWITCH_HEAD, [settingsModeRow(m), settingsLeaseRow()]) +
    `<div class="panel">${off}${liveMsg("mode")}${errPanel(slive.lease.err)}` +
    `<div class="muted fold">Machine mode is the same switch as <code>machine-mode</code>; auto returns to the clock. It paces how fast work starts: see <a href="${hrefTo("section", "infra/machines")}">Infra</a> and <a href="${hrefTo("tab", "ci")}">CI</a>.</div>` +
    `<div class="muted fold">The machine holding the fleet lease runs the singleton lanes (agent-web, Sentinel, inbox-triage). Renew keeps it when held, takes it when free, and starts or stops the singletons to match: the same verb as <code>fleet-lease renew</code>.</div></div>`;
}

async function settingsRenew() {
  const l = slive.lease;
  if (mutating("live:renew")) return;
  l.err = "";
  try {
    const r = await mutate({ action: "renew", pending: "live:renew", ask: "Renew the fleet lease from this machine? It takes the lease when free, and starts or stops the singletons here to match.", throws: true });
    if (r) l.out = r.output || "Renewed.";
  } catch (e) { l.err = e.message; }
  settingsRender();
}

function settingsSwitches(d) {
  const warn = d.mode.off_clock || d.holds.held.some((r) => r.level === "warn");
  const bad = [d.mode.error, d.holds.error].some(Boolean);
  const head = secHead("settings-switches", "Switches", null, bad ? "bad" : warn ? "warn" : "");
  return head + settingsSwitchTable(d.mode) +
    secHead("settings-stages", "Stages", null, "", "h3") + settingsStages(d.holds) +
    secHead("settings-holds", "Holds", d.holds.error ? null : d.holds.table.total, d.holds.error ? "bad" : "", "h3") + settingsHolds(d.holds);
}

const settingsLiveBody = (render) => (slive.data ? stalePanel(slive.err) + render(slive.data) : readPanel(slive.err, "Reading the switches..."));

// Read again now (after a write or a view change); a read of the switches already out shares it.
async function settingsLiveRefresh() {
  try { slive.data = await queryFresh(settingsLivePath()); slive.err = null; } catch (e) { slive.err = e.message; }
  settingsRender();
}

// A write: its control pending until it answers, the refusal under its section, then the switches are read again
// (mutate's invalidates).
// `undo` is the write an Undo posts: its own body, and no toast of its own.
async function settingsLiveAct(kind, arg, undo = null) {
  const sec = liveSection(kind), was = slive.data, pending = livePend(kind, arg);
  if (mutating(pending)) return;
  settingsShowToast(null);
  slive.msg[sec] = ""; slive.ask = "";
  if (document.activeElement) document.activeElement.blur();
  settingsRender();
  try {
    const body = undo ? undo.body : liveReq(kind, arg);
    const action = LIVE_ACTIONS[undo ? undo.kind : kind];
    const reread = ["/api/settings/live"];
    await mutate(action ? { action, params: body, ask: true, pending, invalidates: reread, throws: true } : { route: `/api/settings/${LIVE_ROUTES[kind]}`, params: body, pending, invalidates: reread, throws: true });
    const toast = undo ? null : LIVE_TOAST[kind]?.(was, arg, body) ?? null;
    // The Undo of a mode names the switch it was shown for, which only the machine mode knows once the write is done.
    if (toast && kind === "mode") {
      let unread = "";
      try { slive.data = await queryFresh(settingsLivePath()); } catch (e) { unread = e.message; }
      const at = !unread && slive.data?.mode?.undo_at;
      if (at) toast.undo.body.at = at; else delete toast.undo;
      if (unread) toast.text += ` No Undo: the mode was not read again: ${unread}`;
    }
    settingsShowToast(toast);
    if (kind === "hold") slive.draft.holdReason = "";
  }
  catch (e) { slive.msg[sec] = e.message; }
  settingsRender();
}

// The first click of a dangerous button asks, its Yes sends; any other click drops the ask.
function settingsLiveClick(b) {
  const kind = b.dataset.lk, arg = b.dataset.la || "";
  if (kind === "hold" && !liveReq("hold").target) {
    slive.msg.hold = "Name the resource to hold. A stage's switch is on its connector in Flow.";
    settingsRender();
    return;
  }
  if (b.dataset.yes !== undefined || !LIVE_ASKS.has(kind)) { settingsLiveAct(kind, arg); return; }
  slive.ask = `${kind}:${arg}`;
  settingsRender();
}

// The forms' drafts are kept as typed, so a repaint draws them back; settings.js handles every other field.
const settingsLiveEdit = (e) => { const f = e.target.dataset?.lf; if (f) slive.draft[f] = e.target.value; };
$("settings").addEventListener("input", settingsLiveEdit);
$("settings").addEventListener("change", settingsLiveEdit);
$("settings").addEventListener("click", (e) => {
  const b = e.target.closest?.("button");
  if (!b) return;
  if (b.dataset.undo !== undefined) { const u = slive.toast?.undo; settingsShowToast(null); if (u) settingsLiveAct(u.kind, u.arg || "", u); else settingsRender(); }
  else if (b.dataset.toastX !== undefined) { settingsShowToast(null); settingsRender(); }
  else if (b.dataset.lk) settingsLiveClick(b);
  else if (b.dataset.keep !== undefined) { slive.ask = ""; settingsRender(); }
  else if (b.dataset.renew !== undefined) settingsRenew();
});

// Read while Switches shows (settings.js SETTINGS_LIVE), its tick stopped once it does not.
const settingsLiveQ = queryTab("settings", {
  shown: () => settingsShows(SETTINGS_LIVE),
  reads: () => [settingsLivePath()],
  got(p) { if (p.data !== undefined) slive.data = p.data; slive.err = p.err; },
  draw: () => settingsRender(),
  ms: SETTINGS_LIVE_MS,
});
