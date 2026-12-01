"use strict";
// Settings' Switches and Watches inner tabs: the live state that has a writer of its own, from
// /api/settings/live (hub_core::settings_live): the fleet pause, the machine mode, the dispatch hold
// and every hold in force, the fleet lease, and each Sentinel watch with its pause and quarantine.
// Each button posts its route (hold, release, pause, resume, mode, watch, quarantine), which calls
// that writer and audits the click. What stops work (pause, a release, a watch's pause) asks a
// second click first, since the page has no confirm dialog. A mode, hold or Resume click that went
// through shows a toast with what it was and what it is now, and an Undo that posts the opposite (a
// mode's goes through `machine-mode undo`, which refuses once the mode has moved since). The machine
// mode row links Infra and CI, where its pace shows. settings.js owns the tab and draws these parts
// into it; this file reads them only while one of them shows.

// The switches are files and a CLI no event follows, so they are read again at the cadence the server keeps them (LIVE_SECS in settings.rs).
const SETTINGS_LIVE_MS = 15e3;
// How long the toast of a click stays, in ms: a UI timer, there is no event to end it.
const SETTINGS_TOAST_MS = 10e3;

const slive = {
  // The switches, the last refusal per section, the action waiting on its second click ("kind:arg") and the one write in flight.
  data: null, err: null, msg: {}, ask: "", busy: "",
  // The hold, pause and quarantine forms' drafts, and the watch whose quarantine form is open.
  draft: { hours: "4", holdReason: "", pauseReason: "", qHours: "24", qWhy: "" },
  qopen: "",
  // The fleet lease's Renew: in flight, what it printed, its refusal.
  lease: { busy: false, out: "", err: "" },
  // The toast of the last mode, hold or Resume click: its words and the write that undoes it.
  toast: null,
};
let settingsToastTimer = 0;

// A hold and its release are rows of the typed action table (hub_core::action_table), not routes of
// their own: `/api/action/<LIVE_ACTIONS[kind]>`.
const LIVE_ACTIONS = { hold: "hold-set", release: "hold-release", "stage-hold": "hold-set", "stage-release": "hold-release" };
const LIVE_ROUTES = { pause: "pause", resume: "resume", mode: "mode", "watch-pause": "watch", "watch-resume": "watch", quarantine: "quarantine", unquarantine: "unquarantine" };
// What stops work or silences a check asks twice.
const LIVE_ASKS = new Set(["pause", "release", "stage-hold", "stage-release", "watch-pause"]);
const liveReq = (kind, arg) => ({
  hold: () => ({ target: (slive.draft.holdResource || "").trim() || "dispatch", hours: String(slive.draft.hours), reason: slive.draft.holdReason.trim() }),
  release: () => ({ target: arg }),
  // A stage's Hold takes the hours and reason from the Hold form under Holds.
  "stage-hold": () => ({ target: arg, hours: String(slive.draft.hours), reason: slive.draft.holdReason.trim() }),
  "stage-release": () => ({ target: arg }),
  pause: () => ({ reason: slive.draft.pauseReason.trim() }),
  resume: () => ({}),
  mode: () => ({ mode: arg }),
  "watch-pause": () => ({ name: arg, paused: true }),
  "watch-resume": () => ({ name: arg, paused: false }),
  quarantine: () => ({ name: arg, hours: Number(slive.draft.qHours), why: slive.draft.qWhy.trim() }),
  unquarantine: () => ({ name: arg }),
})[kind]();
// The section a write's refusal shows under.
const liveSection = (kind) => (kind.startsWith("watch") || kind.endsWith("quarantine") ? "watch" : kind.startsWith("stage") ? "stage" : kind === "release" ? "hold" : kind === "resume" ? "pause" : kind);

// A button, or for a dangerous one its second click: "Sure?" with a way out.
function liveButton(kind, arg, label, cls = "btn") {
  const key = `${kind}:${arg || ""}`, busy = slive.busy === key;
  const a = ` data-lk="${kind}" data-la="${esc(arg || "")}"`;
  if (LIVE_ASKS.has(kind) && slive.ask === key) {
    return `<span class="capask">Sure? <button class="btn sm primary"${a} data-yes>Yes</button> <button class="btn sm" data-keep>Keep it</button></span>`;
  }
  return `<button class="${cls}"${a}${busy ? " disabled" : ""}>${busy ? "Working..." : label}</button>`;
}

// The toast of a write that went through, from the switches as they were before it, or null when it changed nothing.
const LIVE_TOAST = {
  mode: (w, arg) => {
    const m = w?.mode;
    if (!m || m.error || (arg === "auto" ? m.by !== "hand" : m.by === "hand" && m.mode === arg)) return null;
    const was = `was ${m.mode}, set ${m.by === "hand" ? "by hand" : "by the clock"}`;
    return { text: arg === "auto" ? `Machine mode back on the clock (${was}).` : `Machine mode ${arg} (${was}).`, undo: { kind: "mode", body: { mode: "undo", at: "" } } };
  },
  hold: (w, arg, req) => (w?.holds?.error ? null : { text: `${req.target === "dispatch" ? "Dispatch" : req.target} held for ${req.hours} hours (was ${req.target === "dispatch" ? "running" : "free"}).`, undo: { kind: "release", arg: req.target, body: { target: req.target } } }),
  "stage-hold": (w, arg, req) => (w?.stages?.error ? null : { text: `Stage ${arg} held for ${req.hours} hours (was running).`, undo: { kind: "stage-release", arg, body: { target: arg } } }),
  resume: (w) => {
    const p = w?.pause;
    if (!p || p.error || !p.paused) return null;
    return { text: `Fleet resumed (was paused since ${p.since}${p.reason ? `: ${shownFull(p.reason)}` : ""}).`, undo: { kind: "pause", body: { reason: shownFull(p.reason) } } };
  },
};

function settingsShowToast(t) {
  clearTimeout(settingsToastTimer);
  slive.toast = t;
  if (t) settingsToastTimer = setTimeout(() => { slive.toast = null; settingsRender(); }, SETTINGS_TOAST_MS);
}

const settingsToast = () => slive.toast
  ? `<div class="toast" role="status"><span>${esc(slive.toast.text)}</span> ${slive.toast.undo ? `<button class="btn sm primary" data-undo>Undo</button> ` : ""}<button class="btn sm" data-toast-x>Dismiss</button></div>`
  : "";

const liveMsg = (sec) => errPanel(slive.msg[sec], { id: `live-msg-${sec}` });

function liveRead(what, err) {
  return `<div class="panel down">${NOT_READ}: ${what}: ${esc(err)}</div>`;
}

function settingsPause(p) {
  if (p.error) return liveRead("the pause flag", p.error);
  const reason = shownFull(p.reason);
  const state = p.paused
    ? `<span class="${levelClass(p.level) || "warn"}">Paused since ${esc(p.since)}${reason ? `: ${esc(reason)}` : ""}</span> <span class="muted">No runner starts a session; running ones continue.</span>`
    : `<span class="ok">Running</span>`;
  const act = p.paused
    ? liveButton("resume", "", "Resume")
    : `<input type="text" data-lf="pauseReason" value="${esc(slive.draft.pauseReason)}" placeholder="reason (optional)" maxlength="200"> ${liveButton("pause", "", "Pause the fleet")}`;
  return `<div class="panel set-form"><div class="set-row"><b>Fleet pause</b> ${state}</div><div class="set-row">${act}</div>${liveMsg("pause")}` +
    `<div class="muted fold">The same flag as <code>agentctl pause</code> and <code>agentctl resume</code>.</div></div>`;
}

function settingsMode(m) {
  if (m.error) return liveRead("the machine mode", m.error);
  const pick = (name, label, on) => `<button class="${on ? "on" : ""}" data-lk="mode" data-la="${esc(name)}" aria-pressed="${on}"${slive.busy === `mode:${name}` ? " disabled" : ""}>${esc(label)}</button>`;
  const modes = m.modes.map((r) => pick(r.name, r.name, m.by === "hand" && r.name === m.mode)).join("") + pick("auto", "auto", m.by !== "hand");
  const off = m.off_clock ? `<div class="warn">Set by hand: the clock wants ${esc(m.clock_mode)} in the ${esc(m.part)} (${esc(m.window)}). Auto gives it back.</div>` : "";
  return `<div class="panel set-form"><div class="set-row"><b>Machine mode</b> <span>${esc(m.mode)}</span> <span class="muted">${esc(m.level)} load, ${m.by === "hand" ? "set by hand" : "by the clock"}</span></div>` +
    `<div class="seg fseg" role="group" aria-label="Machine mode">${modes}</div>${off}${liveMsg("mode")}` +
    `<div class="muted fold">The same switch as <code>machine-mode</code>; auto returns to the clock. It paces how fast work starts: see <a href="${hrefTo("section", "infra/machines")}">Infra</a> and <a href="${hrefTo("tab", "ci")}">CI</a>.</div></div>`;
}

function settingsHolds(h) {
  if (h.error) return liveRead("the holds", h.error);
  const rows = h.rows.map((r) => {
    const act = r.can_release ? liveButton("release", r.resource, "Release") : `<span class="muted">its holder releases it</span>`;
    return `<tr>${labelCell("resource", esc(r.resource), "n")}${labelCell("kind", esc(r.kind), "muted")}${labelCell("by", esc(r.by), "muted")}` +
      `${labelCell("since", esc(r.since), "n")}${labelCell("until", esc(r.until), "n")}${labelCell("why", esc(shownFull(r.reason)), `wrap ${r.level === "warn" ? "warn" : ""}`)}${labelCell("", act)}</tr>`;
  }).join("");
  const table = h.rows.length
    ? `<div class="panel scroll"><table class="tbl"><tr><th class="n" data-role="lead">resource</th><th data-role="glance">kind</th><th>by</th><th data-role="glance">since</th><th data-role="glance">until</th><th>why</th><th></th></tr>${rows}</table></div>`
    : `<div class="panel muted">Nothing is held.</div>`;
  const form = `<div class="set-row"><b>Hold</b><input type="text" data-lf="holdResource" value="${esc(slive.draft.holdResource || "")}" placeholder="dispatch" maxlength="100" size="14" aria-label="resource to hold"><label class="muted">for <select data-lf="hours">${h.hours.map((n) => `<option value="${n}"${String(n) === slive.draft.hours ? " selected" : ""}>${n} hour${n === 1 ? "" : "s"}</option>`).join("")}</select></label>` +
    `<input type="text" data-lf="holdReason" value="${esc(slive.draft.holdReason)}" placeholder="reason (optional)" maxlength="200">${liveButton("hold", "", "Hold")}</div>`;
  return `<div class="panel set-form">${form}${liveMsg("hold")}<div class="muted fold">A hold you set here ends on its own and is the same file as <code>agent-hold</code>. A claim is one session's and only it releases it.</div></div>${table}`;
}

// Each pipeline stage's switch (hub_core::stage_switch): one row per stage of the registry, held or
// running. Hold and Release write the stage's agent-hold resource, the one `stage_held` reads.
function settingsStages(s) {
  if (!s.rows.length) return liveRead("the stage registry", s.error || "it lists no stage");
  const rows = s.rows.map((r) => {
    const h = r.held;
    const state = s.error ? `<span class="bad">unknown</span>` : h ? `<span class="warn">held</span>` : "running";
    const act = s.error ? "" : !h ? liveButton("stage-hold", r.hold, "Hold") : h.can_release ? liveButton("stage-release", r.hold, "Release") : `<span class="muted">its holder releases it</span>`;
    return `<tr>${labelCell("stage", esc(r.stage), "n")}${labelCell("from -> to", esc(r.path), "muted")}${labelCell("state", state)}` +
      `${labelCell("by", esc(h?.by || "-"), "muted")}${labelCell("since", esc(h?.since || "-"), "n")}${labelCell("until", esc(h?.until || "-"), "n")}` +
      `${labelCell("why", esc(h ? shownFull(h.reason) : ""), "wrap")}${labelCell("", act)}</tr>`;
  }).join("");
  return (s.error ? `<div class="panel down">${esc(s.error)}: every stage reads as stopped.</div>` : "") +
    `<div class="panel scroll"><table class="tbl"><tr><th class="n" data-role="lead">stage</th><th>from -&gt; to</th><th data-role="glance">state</th><th>by</th><th data-role="glance">since</th><th>until</th><th>why</th><th></th></tr>${rows}</table></div>` +
    liveMsg("stage") + `<div class="muted fold">A stage's Hold lasts the hours, with the reason, set in the Hold form under Holds; the same resource as <code>agent-hold set &lt;stage&gt;</code>.</div>`;
}

// The fleet lease: Renew is the action table's `renew` (`fleet-lease renew`, then `fleet-lease
// status`, whose words show here). fleet-lease.timer renews it every minute on every machine, so
// this is for a lease that lapsed or a machine that should take it now.
function settingsLease() {
  const l = slive.lease;
  return `<div class="panel set-form"><div class="set-row"><b>Fleet lease</b> <button class="btn" data-renew${l.busy ? " disabled" : ""}>${l.busy ? "Working..." : "Renew lease"}</button></div>` +
    (l.out ? `<div class="muted wrap">${l.out.split("\n").map(esc).join("<br>")}</div>` : "") + errPanel(l.err) +
    `<div class="muted fold">The machine holding it runs the singleton lanes (agent-web, Sentinel, inbox-triage). Renew keeps it when held, takes it when free, and starts or stops the singletons to match: the same verb as <code>fleet-lease renew</code>.</div></div>`;
}

async function settingsRenew() {
  const l = slive.lease;
  l.busy = true; l.err = "";
  settingsRender();
  try {
    const r = await actRun("renew", {}, "Renew the fleet lease from this machine? It takes the lease when free, and starts or stops the singletons here to match.");
    if (r) l.out = r.output || "Renewed.";
  } catch (e) { l.err = e.message; }
  l.busy = false;
  settingsRender();
}

function settingsSwitches(d) {
  const warn = d.pause.paused || d.mode.off_clock || d.holds.rows.some((r) => r.level === "warn") || d.stages.rows.some((r) => r.held);
  const bad = [d.pause.error, d.mode.error, d.holds.error, d.stages.error].some(Boolean);
  const head = secHead("settings-switches", "Switches", null, bad ? "bad" : warn ? "warn" : "");
  return head + settingsPause(d.pause) + settingsMode(d.mode) + settingsLease() +
    secHead("settings-stages", "Stages", d.stages.rows.length || null, d.stages.error ? "bad" : d.stages.rows.some((r) => r.held) ? "warn" : "", "h3") + settingsStages(d.stages) +
    secHead("settings-holds", "Holds", d.holds.error ? null : d.holds.rows.length, d.holds.error ? "bad" : "", "h3") + settingsHolds(d.holds);
}

// A red watch's quarantine, held by its owner until a time, or the form to take one: how long, and what the red waits on (the CLI refuses one with no reason).
function watchQuarantine(r, hours) {
  const q = r.quarantine;
  if (q) {
    return `<span class="warn">quarantined until ${esc(q.until)} by ${esc(q.owner)}</span> <span class="muted">${esc(shownFull(q.why))}</span> ${liveButton("unquarantine", r.name, "End quarantine")}`;
  }
  if (!r.can_quarantine) return "";
  if (slive.qopen !== r.name) return `<button class="btn" data-qopen="${esc(r.name)}">Quarantine</button>`;
  return `<span class="set-row"><label class="muted">for <select data-lf="qHours">${hours.map((n) => `<option value="${n}"${String(n) === slive.draft.qHours ? " selected" : ""}>${n < 48 ? `${n} hours` : `${n / 24} days`}</option>`).join("")}</select></label>` +
    `<input type="text" data-lf="qWhy" value="${esc(slive.draft.qWhy)}" placeholder="what the red waits on" maxlength="200">${liveButton("quarantine", r.name, "Quarantine")} <button class="btn" data-qopen="">Cancel</button></span>`;
}

function settingsWatches(d) {
  const w = d.watches;
  if (w.error) return secHead("settings-watches", "Watches", null, "bad") + liveRead("the watches", w.error);
  const rows = w.rows.map((r) => {
    const act = liveButton(r.paused ? "watch-resume" : "watch-pause", r.name, r.paused ? "Resume" : "Pause");
    const state = r.paused ? `<span class="muted">paused (was ${esc(r.state)})</span>` : `<span class="${levelClass(r.level)}">${esc(r.state)}${r.quarantine ? "/Q" : ""}</span>`;
    return `<tr>${labelCell("watch", esc(r.name), "n")}${labelCell("state", state)}${labelCell("severity", esc(r.severity), "muted")}` +
      `${labelCell("system", esc(r.system), "muted")}${labelCell("checks", esc(shownFull(r.what)), "wrap")}${labelCell("quarantine", watchQuarantine(r, w.hours), "wrap")}${labelCell("", act)}</tr>`;
  }).join("");
  const table = w.rows.length
    ? `<div class="panel scroll"><table class="tbl"><tr><th class="n" data-role="lead">watch</th><th data-role="glance">state</th><th data-role="glance">severity</th><th data-role="glance">system</th><th>checks</th><th>quarantine</th><th></th></tr>${rows}</table></div>`
    : `<div class="panel muted">No watch is set.</div>`;
  const note = `<div class="panel"><div>${w.rows.length} watches, ${w.tripped} tripped, ${w.paused} paused, ${w.quarantined} quarantined</div>${liveMsg("watch")}` +
    `<div class="muted fold">A paused watch stays in its file and is skipped until it is resumed; it keeps the state it stopped at, so a tripped watch shows red again on resume if it still trips. The same verb as <code>watch-companion-loop pause NAME</code>. A quarantine parks a red its owner has taken on: it counts as a warning, not red, until it ends or the watch reads OK, and covers only the reds it was taken on (<code>watch-companion-loop quarantine</code>, <code>unquarantine</code>). Only the machine holding the fleet lease runs Sentinel.</div></div>`;
  return secHead("settings-watches", "Watches", w.rows.length, w.tripped ? "bad" : w.paused ? "warn" : "") + note + table;
}

const settingsLiveBody = (render) => (slive.data ? render(slive.data) : readPanel(slive.err, "Reading the switches..."));

const settingsLiveRefresh = coalesce(async () => {
  try { slive.data = await api("/api/settings/live"); slive.err = null; } catch (e) { slive.err = e.message; }
  settingsRender();
});

// A write: busy until it answers, the refusal under its section, then the switches are read again.
// `undo` is the write an Undo posts: its own body, and no toast of its own.
async function settingsLiveAct(kind, arg, undo = null) {
  const sec = liveSection(kind), was = slive.data;
  settingsShowToast(null);
  slive.busy = `${kind}:${arg || ""}`; slive.msg[sec] = ""; slive.ask = "";
  if (document.activeElement) document.activeElement.blur();
  settingsRender();
  try {
    const body = undo ? undo.body : liveReq(kind, arg);
    await (LIVE_ACTIONS[undo ? undo.kind : kind] ? actRun(LIVE_ACTIONS[undo ? undo.kind : kind], body, true) : post(`/api/settings/${LIVE_ROUTES[kind]}`, body));
    const toast = undo ? null : LIVE_TOAST[kind]?.(was, arg, body) ?? null;
    // The Undo of a mode names the switch it was shown for, which only the machine mode knows once the write is done.
    if (toast && kind === "mode") {
      try { slive.data = await api("/api/settings/live"); } catch (e) { /* the poll shows it */ }
      const at = slive.data?.mode?.undo_at;
      if (at) toast.undo.body.at = at; else delete toast.undo;
    }
    settingsShowToast(toast);
    if (kind === "hold") slive.draft.holdReason = ""; if (kind === "pause") slive.draft.pauseReason = ""; if (kind === "quarantine") { slive.draft.qWhy = ""; slive.qopen = ""; }
  }
  catch (e) { slive.msg[sec] = e.message; }
  slive.busy = "";
  settingsRender();
  settingsLiveRefresh();
}

// The first click of a dangerous button asks, its Yes sends; any other click drops the ask.
function settingsLiveClick(b) {
  const kind = b.dataset.lk, arg = b.dataset.la || "";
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
  else if (b.dataset.qopen !== undefined) { slive.qopen = b.dataset.qopen; slive.draft.qWhy = ""; settingsRender(); }
  else if (b.dataset.lk) settingsLiveClick(b);
  else if (b.dataset.keep !== undefined) { slive.ask = ""; settingsRender(); }
  else if (b.dataset.renew !== undefined) settingsRenew();
});

// Read while Switches or Watches shows (settings.js SETTINGS_LIVE), and stopped once neither does.
const pollSettingsLive = poll("settings", settingsLiveRefresh, SETTINGS_LIVE_MS, () => settingsShows(SETTINGS_LIVE));
