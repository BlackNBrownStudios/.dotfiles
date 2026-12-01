"use strict";
// The Settings tab: every registry setting, its value in force, where that came from, and the one
// place to change it, from /api/settings (hub_core::settings_page, the page the hub TUI draws too).
// A locked row (a safety switch) opens to its reason, file and rule with no editor; a who: human row
// carries a human pill. A row opens to its editor (typed by the registry: a number in its range, a bool or enum pick, a
// list), how long it lasts (until ended, a span, or a window), its schedule with an End on each
// window and the standing override, and its history, read when asked. Each write posts
// /api/settings/set or /end, which audit it as agent-web; the server's own words come back on a
// refusal. A standing override older than the page's stale days is a second default: it is flagged,
// and Promote (the action table's `promote`, `settings promote KEY`) opens the PR that makes it the default.
// The Intake group holds every gate on new agent rows: the fleet switch (the setting intake.open, one
// click closes every board, one reopens), the daily cap and the queue cap, and a table of each project's
// own intake and inbox picks with the rows its cap admitted and refused today (hub_core::settings_page
// IntakeGroup, `notes ingest cap`). The Projects group is a table of each project's other switches
// (dispatch, share, focus); a project's intake and inbox are tags on its page: a pick posts
// /api/settings/project, which `notes projects` writes.
//
// Switches and Watches are the live state that has a writer of its own, from /api/settings/live
// (hub_core::settings_live): the fleet pause, the machine mode, the dispatch hold and every hold in
// force, and each Sentinel watch with its pause. Each button posts its route (hold, release, pause,
// resume, mode, watch, quarantine), which calls that writer and audits the click. What stops work (pause, a
// release, a watch's pause) asks a second click first, since the page has no confirm dialog.
// A mode, hold or Resume click that went through shows a toast with what it was and what it is now,
// and an Undo that posts the opposite (a mode's goes through `machine-mode undo`, which refuses once
// the mode has moved since). The machine mode row links Infra and CI, where its pace shows.

// The overrides file pushes (main.rs SETTINGS_EVENT), so the poll is only the stale-days clock.
const SETTINGS_REFRESH_MS = 300e3;
// The switches are files and a CLI no event follows, so they are read again at the cadence the server keeps them (LIVE_SECS in settings.rs).
const SETTINGS_LIVE_MS = 15e3;
// How long the toast of a click stays, in ms: a UI timer, there is no event to end it.
const SETTINGS_TOAST_MS = 10e3;
// Spans a setting may last from now, in seconds; "" is a standing override and "until" opens the from and until fields.
const SETTINGS_LASTS = [["", "until I end it"], ["3600", "1 hour"], ["14400", "4 hours"], ["86400", "1 day"], ["259200", "3 days"], ["604800", "7 days"], ["until", "from and until..."]];
const SETTINGS_SOURCE = { override: "ok", window: "warn", unreadable: "bad", default: "muted" };

// The Apps group: the flags of home-config's apps on Forgejo master (/api/settings/apps). A flip is a
// commit that Flux rolls out, so its row says pending until the cluster holds the value; a flag that
// guards auth or compliance asks to be confirmed first. PMP's own in-app flags are a link.
const sapps = { data: null, err: null, msg: {}, busy: "" };

const sset = {
  data: null, err: null,
  open: {},
  // Per key: the editor's draft, the last refusal, and the one write in flight.
  draft: {}, msg: {}, busy: "",
  // Per key: the history read on demand: "loading", { err } or { rows }.
  hist: {},
  // The live switches from /api/settings/live, the last refusal per section, the action waiting on its second click ("kind:arg"), the one write in flight, and the hold and pause forms.
  live: null, liveErr: null, lmsg: {}, ask: "", lbusy: "",
  // Per key, what its Promote printed (the PR); the fleet lease's Renew: in flight, what it printed, its refusal.
  said: {}, lease: { busy: false, out: "", err: "" },
  ldraft: { hours: "4", holdReason: "", pauseReason: "", qHours: "24", qWhy: "" },
  // The watch whose quarantine form is open.
  qopen: "",
  // The toast of the last mode, hold or Resume click: its words and the write that undoes it.
  toast: null,
};
let settingsToastTimer = 0;

const settingsEpoch = (minute) => (minute ? `@${Math.floor(new Date(minute).getTime() / 1000)}` : "");
const settingsItemOf = (key) => sset.data?.groups.flatMap((g) => g.items).find((i) => i.key === key);
// What the editor shows: the draft while one is being typed, else the value now in force. Drawing never stores one, so a refresh shows the fresh value.
const settingsDraft = (it) => sset.draft[it.key] || { value: it.kind === "bool" ? it.value_text : it.value_text === "-" ? "" : it.value_text, lasts: "", from: "", until: "" };

function settingsTally(d) {
  const t = d.tally, bits = [`${t.total} settings`, `${t.overridden} changed from the default`];
  if (t.windows) bits.push(`${t.windows} window${t.windows === 1 ? "" : "s"}${t.next_end_text ? `, next ends ${esc(t.next_end_text)}` : ""}`);
  const warn = [];
  if (t.stale) warn.push(`<span class="warn">${t.stale} standing override${t.stale === 1 ? "" : "s"} older than ${t.stale_days} days: promote or end ${t.stale === 1 ? "it" : "each"}</span>`);
  if (t.unreadable) warn.push(`<span class="bad">${t.unreadable} unreadable: a bad row stops its readers</span>`);
  return `<div class="panel"><div>${bits.map(esc).join(", ")}</div>${warn.map((w) => `<div>${w}</div>`).join("")}` +
    `<div class="muted fold">Precedence: a window in force, then the standing override, then the default in the registry. An override can last a span or a window; a standing one lasts until it is ended. <code>settings</code> on the command line is the same store.</div></div>`;
}

function settingsEditor(it) {
  const f = settingsDraft(it), k = esc(it.key), busy = sset.busy === it.key;
  const attr = (n) => `data-sk="${k}" data-sf="${n}"`;
  let input;
  if (it.kind === "bool") {
    input = `<select ${attr("value")}>${["true", "false"].map((v) => `<option${f.value === v ? " selected" : ""}>${v}</option>`).join("")}</select>`;
  } else if (it.kind === "enum") {
    input = `<select ${attr("value")}>${it.values.map((v) => `<option${f.value === v ? " selected" : ""}>${esc(v)}</option>`).join("")}</select>`;
  } else if (it.kind === "int" || it.kind === "float") {
    const min = it.min != null ? ` min="${it.min}"` : "", max = it.max != null ? ` max="${it.max}"` : "";
    input = `<input type="number"${min}${max} step="${it.kind === "int" ? 1 : "any"}" ${attr("value")} value="${esc(f.value)}">`;
  } else {
    input = `<input type="text" ${attr("value")} value="${esc(f.value)}" placeholder="comma-separated">`;
  }
  const lasts = `<select ${attr("lasts")}>${SETTINGS_LASTS.map(([v, l]) => `<option value="${v}"${f.lasts === v ? " selected" : ""}>${l}</option>`).join("")}</select>`;
  // datetime-local is the browser's clock; the hint says so, since the server's may differ.
  const when2 = f.lasts === "until"
    ? `<label class="muted">from <input type="datetime-local" ${attr("from")} value="${esc(f.from)}"></label>` +
      `<label class="muted">until <input type="datetime-local" ${attr("until")} value="${esc(f.until)}"></label>` : "";
  const zone = (() => { try { return Intl.DateTimeFormat().resolvedOptions().timeZone || ""; } catch { return ""; } })();
  const days = sset.data.tally.window_max_days;
  const hint = it.range ? `Range: ${esc(it.range)}. ` : "";
  return `<div class="panel set-form"><div class="set-row">${input}<label class="muted">lasts ${lasts}</label>${when2}` +
    `<button class="btn primary" data-set="${k}"${busy ? " disabled" : ""}>${busy ? "Setting..." : "Set"}</button></div>` +
    errPanel(sset.msg[it.key], { id: `set-msg-${k}` }) +
    `<div class="muted fold">${hint}Times are on this browser's clock${zone ? ` (${esc(zone)})` : ""}.${days ? ` A window is at most ${days} days.` : ""}</div></div>`;
}

function settingsSchedule(it) {
  const rows = it.schedule.map((r) => {
    const end = r.can_end ? `<button class="btn" data-end="${esc(it.key)}"${r.start != null ? ` data-from="${r.start}"` : ""}>End</button>` : "";
    return `<tr><td class="n">${esc(r.value)}</td><td>${esc(r.from)}</td><td>${esc(r.until)}</td><td>${esc(r.by)}</td>` +
      `<td class="${r.state === "In force" ? "ok" : "muted"}">${esc(r.state)}</td><td>${end}</td></tr>`;
  }).join("");
  return `<div class="panel scroll"><table class="tbl"><tr><th class="n" data-role="lead">value</th><th data-role="glance">from</th><th data-role="glance">until</th><th>by</th><th data-role="glance">state</th><th></th></tr>${rows}</table></div>`;
}

function settingsHistory(it) {
  const h = sset.hist[it.key];
  if (!h) return `<div><button class="btn" data-hist="${esc(it.key)}">History</button></div>`;
  if (h === "loading") return `<div class="muted">Reading the history...</div>`;
  if (h.err) return errPanel(h.err);
  if (!h.rows.length) return `<div class="muted">No change has been made to ${esc(it.key)} with settings.</div>`;
  return `<div class="panel scroll"><table class="tbl"><tr><th data-role="lead">when</th><th>by</th><th>what</th></tr>` +
    h.rows.map((e) => `<tr><td class="n">${esc(e.at)}</td><td class="muted">${esc(e.by)}</td><td class="wrap">${esc(shownFull(e.what))}</td></tr>`).join("") + `</table></div>`;
}

// Who may set a key, as its registry row says (settings.md, "Who may set a key").
const SETTINGS_WHO = { human: "the human, here: the CLI refuses an agent session", any: "anyone: this page, the CLI or an agent session" };

// A locked row: a safety switch with no value to set. It shows why, the file a PR changes and its rule.
function settingsLocked(it) {
  const sum = `<span class="sname">${esc(it.label)}</span> <span class="muted">${esc(it.key)}</span> ${statePill("locked")}`;
  const inner = (it.description ? `<div>${esc(it.description)}</div>` : "") +
    kvLine("Why locked", esc(it.reason)) + kvLine("Changed by", `a PR to <code>${esc(it.file)}</code>`) + kvLine("Rule", `<code>${esc(it.rule)}</code>`) +
    kvLine("Read by", esc(it.reader)) + kvLine("Scope", esc(it.scope)) + settingsHistory(it);
  return cfold("set:" + it.key, sum, `<div class="sdet">${inner}</div>`, sset.open);
}

function settingsItem(it, extra = "") {
  if (it.kind === "locked") return settingsLocked(it);
  const cls = SETTINGS_SOURCE[it.source] || "muted";
  const sum = `<span class="sname">${esc(it.label)}</span> <span class="muted">${esc(it.key)}</span> ` +
    `<b>${esc(it.value_text)}</b> <span class="${cls}">${esc(it.source_text)}</span>` +
    (it.stale ? ` <span class="pill warn">stale</span>` : "") + (it.who === "human" ? ` ${statePill("human")}` : "") + extra;
  const said = sset.said[it.key];
  const promote = it.source === "override"
    ? kvLine("Make it the default", `<button class="btn sm" data-promote="${esc(it.key)}"${sset.busy === it.key ? " disabled" : ""}>Promote</button> opens the PR (one per repo that holds its default: its conf, or its registry row and the fixture), and the override ends once the last merges`) +
      (said ? `<div class="muted wrap">${esc(said)}</div>` : "") : "";
  const inner = (it.description ? `<div>${esc(it.description)}</div>` : "") +
    (it.note?.text ? `<div class="${levelClass(it.level)}">${esc(shownFull(it.note))}</div>` : "") +
    kvLine("Default", esc(it.default_text)) + kvLine("Range", esc(it.range)) + kvLine("Read by", esc(it.reader)) + kvLine("Scope", esc(it.scope)) +
    (it.who ? kvLine("Who sets it", esc(SETTINGS_WHO[it.who] || it.who) + (it.rule ? ` (rule <code>${esc(it.rule)}</code>)` : "")) : "") +
    (it.source === "default" ? "" : kvLine("Set by", `${esc(it.by)} (${esc(it.since)})`)) + promote +
    settingsEditor(it) + settingsSchedule(it) + settingsHistory(it);
  return cfold("set:" + it.key, sum, `<div class="sdet">${inner}</div>`, sset.open);
}

// One project's switch: a pick of its words, or for the share a percent; a change posts at once.
function settingsSwitch(r, field, words) {
  const key = `${r.profile}/${r.name}`, v = r[field], busy = sset.busy === "p:" + key;
  const pick = `<select data-pp="${esc(key)}" data-pf="${field}"${busy ? " disabled" : ""}>${words.map(([w, l]) => `<option value="${w}"${String(v) === w ? " selected" : ""}>${l}</option>`).join("")}</select>`;
  return `<td>${pick}</td>`;
}
// A project's focus: normal, or focus for a length; a pick posts the Projects tab's own route (/api/projects/prio), which `notes projects --prio` writes. A focus in force reads as its end.
function settingsPrio(r, hours) {
  const key = `${r.profile}/${r.name}`, busy = sset.busy === "p:" + key, on = r.prio === "focus";
  const opts = [["normal", "normal"], [on ? "keep" : "focus", on ? `focus until ${r.focus_until || "?"}` : "focus"], ...hours.map((h) => [`focus:${h}`, `focus ${h}h`])];
  return `<td><select data-pp="${esc(key)}" data-pf="prio"${busy ? " disabled" : ""}>${opts.map(([w, l]) => `<option value="${w}"${(w === "normal" && !on) || w === "keep" ? " selected" : ""}>${esc(l)}</option>`).join("")}</select></td>`;
}
const SETTINGS_SHARES = [["none", "no cap"], ...[10, 20, 25, 30, 40, 50, 60, 70, 75, 80, 90, 100].map((n) => [String(n), `${n}%`])];

function settingsProjects(g) {
  if (g.error) return secHead("settings-projects", "Projects", 0) + errPanel(g.error, { card: true });
  const rows = g.rows.map((r) => {
    const key = `${r.profile}/${r.name}`;
    // A share the pick does not list (set by hand, 33) stays shown as it is.
    const shares = r.share == null || SETTINGS_SHARES.some(([w]) => w === String(r.share)) ? SETTINGS_SHARES : [...SETTINGS_SHARES, [String(r.share), `${r.share}%`]];
    const share = { ...r, share: r.share == null ? "none" : r.share };
    return `<tr><td class="n">${esc(key)}</td><td class="muted">${esc(r.stage || "-")}</td>` +
      settingsSwitch(r, "dispatch", [["on", "on"], ["off", "off"]]) +
      settingsSwitch(share, "share", shares) + settingsPrio(r, g.focus_hours || []) + `</tr>`;
  }).join("");
  const msg = sset.msg["p:"];
  return secHead("settings-projects", "Projects", g.rows.length) +
    `<div class="panel scroll">${errPanel(msg, { id: "set-msg-projects" })}<table class="tbl"><tr><th data-role="lead">project</th><th data-role="glance">stage</th>` +
    `<th title="off: dispatch starts none of its rows">dispatch</th>` +
    `<th title="the most of the starts dispatch gives it">share</th><th title="a project on focus runs its release windows as sprints until it ends">focus</th></tr>${rows}</table>` +
    `<div class="muted fold">Each switch is a tag on the project's page (<code>#dispatch/off</code>, <code>#dispatch/share/N</code>; intake and inbox are under Intake above); <code>notes projects --switches</code> lists them. Focus (<code>#prio/focus</code>) is the Projects tab's own control, posted to the same route.</div></div>`;
}

// ---- Intake: every gate on new agent rows ----

// The registry groups the Intake section draws: the daily cap (intake) and the queue cap (queue).
const INTAKE_GROUPS = new Set(["intake", "queue"]);
const INTAKE_KEY = "intake.open";
const intakeCounts = (n) => `${n.admitted} admitted, ${n.refused} refused`;

// The fleet switch: its state, today's counts, and the one button that closes every board or reopens them.
function settingsIntakeSwitch(it, ik) {
  if (!it) return errPanel(`${INTAKE_KEY} is not in the settings registry, so the fleet switch cannot be drawn: run settings get ${INTAKE_KEY}`, { card: true });
  const closed = it.value_text === "paused", busy = sset.busy === it.key;
  const state = it.source === "unreadable" ? `<span class="bad">unreadable</span>`
    : closed ? `<span class="bad">Closed: every board refuses new agent rows</span> <span class="muted">(story rows and plan phases already started still pass)</span>` : `<span class="ok">Open</span> <span class="muted">each board follows its own switch and the daily cap</span>`;
  const btn = `<button class="btn ${closed ? "primary" : "danger"}" data-intake="${closed ? "open" : "close"}"${busy ? " disabled" : ""}>${busy ? "Working..." : closed ? "Open intake" : "Close intake"}</button>`;
  const today = ik.error ? `<span class="bad">${NOT_READ}: today's counts: ${esc(ik.error)}</span>` : `<span class="muted">today${ik.date ? ` (${esc(ik.date)})` : ""}: ${esc(intakeCounts(ik))}</span>`;
  return `<div class="panel set-form"><div class="set-row"><b>Fleet intake</b> ${state}${it.source === "default" ? "" : ` <span class="muted">${esc(it.source_text)}, by ${esc(it.by)}</span>`}</div>` +
    `<div class="set-row">${btn} ${today}</div>${errPanel(sset.msg[it.key], { id: "set-msg-intake" })}` +
    `<div class="muted fold">${esc(it.description)} The same setting as <code>settings set ${INTAKE_KEY} paused</code>; Open ends the override. Only the person's own words (<code>--want</code>) and work already on the board pass while it is closed.</div></div>`;
}

// Each project's own intake and inbox picks beside the rows its cap admitted and refused today.
function settingsIntakeProjects(d, ik) {
  const g = d.projects;
  if (g.error) return errPanel(g.error, { card: true });
  const by = new Map((ik.rows || []).map((r) => [r.project, r]));
  const rows = g.rows.map((r) => {
    const n = by.get(r.name) || { admitted: 0, refused: 0 };
    return `<tr><td class="n">${esc(`${r.profile}/${r.name}`)}</td>` +
      settingsSwitch(r, "intake", [["open", "open"], ["paused", "paused"]]) +
      settingsSwitch(r, "inbox", [["on", "on"], ["off", "off"]]) +
      `<td class="n">${n.admitted}</td><td class="n${n.refused ? " warn" : ""}">${n.refused}</td></tr>`;
  }).join("");
  return `<div class="panel scroll">${errPanel(sset.msg["p:intake"], { id: "set-msg-intake-projects" })}<table class="tbl"><tr><th data-role="lead">project</th>` +
    `<th title="paused: the board takes no new agent row, only your own words">intake</th>` +
    `<th title="off: inbox-triage leaves its inbox lines waiting">inbox</th>` +
    `<th title="new agent rows its cap admitted today">admitted</th><th title="new agent rows its cap or its pause refused today">refused</th></tr>${rows}</table>` +
    `<div class="muted fold">Intake and inbox are tags on the project's page (<code>#intake/paused</code>, <code>#inbox/off</code>); <code>notes ingest cap</code> counts the rows.</div></div>`;
}

function settingsIntake(d) {
  const ik = d.intake || { error: null, rows: [], admitted: 0, refused: 0 };
  const items = d.groups.filter((g) => INTAKE_GROUPS.has(g.id)).flatMap((g) => g.items);
  const fleet = items.find((i) => i.key === INTAKE_KEY);
  const caps = items.filter((i) => i !== fleet).map((i) => settingsItem(i, i.key === "intake.daily_cap" && !ik.error ? ` <span class="muted">today ${esc(intakeCounts(ik))}</span>` : "")).join("");
  const sev = fleet?.value_text === "paused" ? "bad" : "";
  return secHead("settings-intake", "Intake", d.projects.error ? null : d.projects.rows.length, sev) + settingsIntakeSwitch(fleet, ik) +
    (caps ? `<div class="panel">${caps}</div>` : "") + settingsIntakeProjects(d, ik);
}

// ---- Switches and Watches: the live state, each through its own writer ----

// A hold and its release are rows of the typed action table (hub_core::action_table), not routes of
// their own: `/api/action/<LIVE_ACTIONS[kind]>`.
const LIVE_ACTIONS = { hold: "hold-set", release: "hold-release" };
const LIVE_ROUTES = { pause: "pause", resume: "resume", mode: "mode", "watch-pause": "watch", "watch-resume": "watch", quarantine: "quarantine", unquarantine: "unquarantine" };
// What stops work or silences a check asks twice.
const LIVE_ASKS = new Set(["pause", "release", "watch-pause"]);
const liveReq = (kind, arg) => ({
  hold: () => ({ target: (sset.ldraft.holdResource || "").trim() || "dispatch", hours: String(sset.ldraft.hours), reason: sset.ldraft.holdReason.trim() }),
  release: () => ({ target: arg }),
  pause: () => ({ reason: sset.ldraft.pauseReason.trim() }),
  resume: () => ({}),
  mode: () => ({ mode: arg }),
  "watch-pause": () => ({ name: arg, paused: true }),
  "watch-resume": () => ({ name: arg, paused: false }),
  quarantine: () => ({ name: arg, hours: Number(sset.ldraft.qHours), why: sset.ldraft.qWhy.trim() }),
  unquarantine: () => ({ name: arg }),
})[kind]();
// The section a write's refusal shows under.
const liveSection = (kind) => (kind.startsWith("watch") || kind.endsWith("quarantine") ? "watch" : kind === "release" ? "hold" : kind === "resume" ? "pause" : kind);

// A button, or for a dangerous one its second click: "Sure?" with a way out.
function liveButton(kind, arg, label, cls = "btn") {
  const key = `${kind}:${arg || ""}`, busy = sset.lbusy === key;
  const a = ` data-lk="${kind}" data-la="${esc(arg || "")}"`;
  if (LIVE_ASKS.has(kind) && sset.ask === key) {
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
  resume: (w) => {
    const p = w?.pause;
    if (!p || p.error || !p.paused) return null;
    return { text: `Fleet resumed (was paused since ${p.since}${p.reason ? `: ${shownFull(p.reason)}` : ""}).`, undo: { kind: "pause", body: { reason: shownFull(p.reason) } } };
  },
};

function settingsShowToast(t) {
  clearTimeout(settingsToastTimer);
  sset.toast = t;
  if (t) settingsToastTimer = setTimeout(() => { sset.toast = null; settingsRender(); }, SETTINGS_TOAST_MS);
}

const settingsToast = () => sset.toast
  ? `<div class="toast" role="status"><span>${esc(sset.toast.text)}</span> ${sset.toast.undo ? `<button class="btn sm primary" data-undo>Undo</button> ` : ""}<button class="btn sm" data-toast-x>Dismiss</button></div>`
  : "";

const liveMsg = (sec) => errPanel(sset.lmsg[sec], { id: `live-msg-${sec}` });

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
    : `<input type="text" data-lf="pauseReason" value="${esc(sset.ldraft.pauseReason)}" placeholder="reason (optional)" maxlength="200"> ${liveButton("pause", "", "Pause the fleet")}`;
  return `<div class="panel set-form"><div class="set-row"><b>Fleet pause</b> ${state}</div><div class="set-row">${act}</div>${liveMsg("pause")}` +
    `<div class="muted fold">The same flag as <code>agentctl pause</code> and <code>agentctl resume</code>.</div></div>`;
}

function settingsMode(m) {
  if (m.error) return liveRead("the machine mode", m.error);
  const pick = (name, label, on) => `<button class="${on ? "on" : ""}" data-lk="mode" data-la="${esc(name)}" aria-pressed="${on}"${sset.lbusy === `mode:${name}` ? " disabled" : ""}>${esc(label)}</button>`;
  const modes = m.modes.map((r) => pick(r.name, r.name, m.by === "hand" && r.name === m.mode)).join("") + pick("auto", "auto", m.by !== "hand");
  const off = m.off_clock ? `<div class="warn">Set by hand: the clock wants ${esc(m.clock_mode)} in the ${esc(m.part)} (${esc(m.window)}). Auto gives it back.</div>` : "";
  const held = m.dispatch_held_by ? `<div class="warn">Dispatch is held by ${esc(m.dispatch_held_by)}.</div>` : "";
  return `<div class="panel set-form"><div class="set-row"><b>Machine mode</b> <span>${esc(m.mode)}</span> <span class="muted">${esc(m.level)} load, ${m.by === "hand" ? "set by hand" : "by the clock"}</span></div>` +
    `<div class="seg fseg" role="group" aria-label="Machine mode">${modes}</div>${off}${held}${liveMsg("mode")}` +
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
  const note = h.dispatch_held
    ? `<div class="muted">${h.rows.some((r) => r.resource === "dispatch" && r.can_release) ? "Dispatch is held: release it above to start sessions again." : "Dispatch is held by a session's claim: its holder releases it."}</div>`
    : "";
  const form = note + `<div class="set-row"><b>Hold</b><input type="text" data-lf="holdResource" value="${esc(sset.ldraft.holdResource || "")}" placeholder="dispatch" maxlength="100" size="14" aria-label="resource to hold"><label class="muted">for <select data-lf="hours">${h.hours.map((n) => `<option value="${n}"${String(n) === sset.ldraft.hours ? " selected" : ""}>${n} hour${n === 1 ? "" : "s"}</option>`).join("")}</select></label>` +
    `<input type="text" data-lf="holdReason" value="${esc(sset.ldraft.holdReason)}" placeholder="reason (optional)" maxlength="200">${liveButton("hold", "", "Hold")}</div>`;
  return `<div class="panel set-form">${form}${liveMsg("hold")}<div class="muted fold">A hold you set here ends on its own and is the same file as <code>agent-hold</code>. A claim is one session's and only it releases it.</div></div>${table}`;
}

// The fleet lease: Renew is the action table's `renew` (`fleet-lease renew`, then `fleet-lease
// status`, whose words show here). fleet-lease.timer renews it every minute on every machine, so
// this is for a lease that lapsed or a machine that should take it now.
function settingsLease() {
  const l = sset.lease;
  return `<div class="panel set-form"><div class="set-row"><b>Fleet lease</b> <button class="btn" data-renew${l.busy ? " disabled" : ""}>${l.busy ? "Working..." : "Renew lease"}</button></div>` +
    (l.out ? `<div class="muted wrap">${l.out.split("\n").map(esc).join("<br>")}</div>` : "") + errPanel(l.err) +
    `<div class="muted fold">The machine holding it runs the singleton lanes (agent-web, Sentinel, inbox-triage). Renew keeps it when held, takes it when free, and starts or stops the singletons to match: the same verb as <code>fleet-lease renew</code>.</div></div>`;
}

async function settingsRenew() {
  const l = sset.lease;
  l.busy = true; l.err = "";
  settingsRender();
  try {
    const r = await actRun("renew", {}, "Renew the fleet lease from this machine? It takes the lease when free, and starts or stops the singletons here to match.");
    if (r) l.out = r.output || "Renewed.";
  } catch (e) { l.err = e.message; }
  l.busy = false;
  settingsRender();
}

// Promote: the action table's `promote` (`settings promote KEY`), which opens a PR; its words (the PR) show on the key.
async function settingsPromote(key) {
  const it = settingsItemOf(key);
  if (!it) return;
  sset.busy = key; sset.msg[key] = "";
  settingsRender();
  try {
    const r = await actRun("promote", { target: key }, `Open the PR that makes ${key} ${it.value_text} its conf default?`);
    if (r) sset.said[key] = r.output || "Promote ran.";
  } catch (e) { sset.msg[key] = e.message; }
  sset.busy = "";
  settingsRender();
  settingsRefresh();
}

function settingsSwitches(d) {
  const warn = d.pause.paused || d.mode.off_clock || d.holds.rows.some((r) => r.level === "warn");
  const bad = [d.pause.error, d.mode.error, d.holds.error].some(Boolean);
  const head = secHead("settings-switches", "Switches", null, bad ? "bad" : warn ? "warn" : "");
  return head + settingsPause(d.pause) + settingsMode(d.mode) + settingsLease() + secHead("settings-holds", "Holds", d.holds.error ? null : d.holds.rows.length, d.holds.error ? "bad" : "", "h3") + settingsHolds(d.holds);
}

// A red watch's quarantine, held by its owner until a time, or the form to take one: how long, and what the red waits on (the CLI refuses one with no reason).
function watchQuarantine(r, hours) {
  const q = r.quarantine;
  if (q) {
    return `<span class="warn">quarantined until ${esc(q.until)} by ${esc(q.owner)}</span> <span class="muted">${esc(shownFull(q.why))}</span> ${liveButton("unquarantine", r.name, "End quarantine")}`;
  }
  if (!r.can_quarantine) return "";
  if (sset.qopen !== r.name) return `<button class="btn" data-qopen="${esc(r.name)}">Quarantine</button>`;
  return `<span class="set-row"><label class="muted">for <select data-lf="qHours">${hours.map((n) => `<option value="${n}"${String(n) === sset.ldraft.qHours ? " selected" : ""}>${n < 48 ? `${n} hours` : `${n / 24} days`}</option>`).join("")}</select></label>` +
    `<input type="text" data-lf="qWhy" value="${esc(sset.ldraft.qWhy)}" placeholder="what the red waits on" maxlength="200">${liveButton("quarantine", r.name, "Quarantine")} <button class="btn" data-qopen="">Cancel</button></span>`;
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

const settingsLiveBody = (render) => (sset.live ? render(sset.live) : readPanel(sset.liveErr, "Reading the switches..."));

const settingsLiveRefresh = coalesce(async () => {
  try { sset.live = await api("/api/settings/live"); sset.liveErr = null; } catch (e) { sset.liveErr = e.message; }
  settingsRender();
});

// A write: busy until it answers, the refusal under its section, then the switches are read again.
// `undo` is the write an Undo posts: its own body, and no toast of its own.
async function settingsLiveAct(kind, arg, undo = null) {
  const sec = liveSection(kind), was = sset.live;
  settingsShowToast(null);
  sset.lbusy = `${kind}:${arg || ""}`; sset.lmsg[sec] = ""; sset.ask = "";
  if (document.activeElement) document.activeElement.blur();
  settingsRender();
  try {
    const body = undo ? undo.body : liveReq(kind, arg);
    await (LIVE_ACTIONS[undo ? undo.kind : kind] ? actRun(LIVE_ACTIONS[undo ? undo.kind : kind], body, true) : post(`/api/settings/${LIVE_ROUTES[kind]}`, body));
    const toast = undo ? null : LIVE_TOAST[kind]?.(was, arg, body) ?? null;
    // The Undo of a mode names the switch it was shown for, which only the machine mode knows once the write is done.
    if (toast && kind === "mode") {
      try { sset.live = await api("/api/settings/live"); } catch (e) { /* the poll shows it */ }
      const at = sset.live?.mode?.undo_at;
      if (at) toast.undo.body.at = at; else delete toast.undo;
    }
    settingsShowToast(toast);
    if (kind === "hold") sset.ldraft.holdReason = ""; if (kind === "pause") sset.ldraft.pauseReason = ""; if (kind === "quarantine") { sset.ldraft.qWhy = ""; sset.qopen = ""; }
  }
  catch (e) { sset.lmsg[sec] = e.message; }
  sset.lbusy = "";
  settingsRender();
  settingsLiveRefresh();
}

// The first click of a dangerous button asks, its Yes sends; any other click drops the ask.
function settingsLiveClick(b) {
  const kind = b.dataset.lk, arg = b.dataset.la || "";
  if (b.dataset.yes !== undefined || !LIVE_ASKS.has(kind)) { settingsLiveAct(kind, arg); return; }
  sset.ask = `${kind}:${arg}`;
  settingsRender();
}

const APPS_ROLLOUT = { ok: "ok", warn: "warn", muted: "" };

function appsFlag(a, f) {
  const key = `${a.app}/${f.name}`, busy = sapps.busy === key;
  const flip = f.on === null ? `<span class="muted">change it by a PR</span>`
    : `<button class="btn${f.confirm ? " danger" : ""}" data-flip="${esc(key)}" data-to="${f.on ? "false" : "true"}"${busy || sapps.busy ? " disabled" : ""}>${busy ? "Committing..." : f.on ? "Turn off" : "Turn on"}</button>`;
  return `<tr><td class="n" data-role="lead">${esc(f.name)}</td><td><b>${esc(f.value)}</b></td><td class="wrap">${esc(shownFull(f.gates))}</td><td>${flip}</td></tr>` +
    (sapps.msg[key] ? `<tr><td colspan="4">${errPanel(sapps.msg[key])}</td></tr>` : "");
}

function appsApp(a) {
  const sum = `<span class="sname">${esc(a.app)}</span> ${statePill(shownFull(a.rollout_text), APPS_ROLLOUT[a.level])} <span class="muted">${esc(a.commit_text)}</span>`;
  const inner = kvLine("File", `<code>${esc(a.path)}</code> on master: ${esc(shownFull(a.commit_what))}`) +
    `<div class="panel scroll"><table class="tbl"><tr><th data-role="lead">flag</th><th>value</th><th>gates</th><th></th></tr>${a.items.map((f) => appsFlag(a, f)).join("")}</table></div>`;
  return cfold("app:" + a.app, sum, `<div class="sdet">${inner}</div>`, sset.open);
}

function appsBody(d) {
  if (!d) return sapps.err ? errPanel(sapps.err, { card: true }) : "";
  const stale = sapps.err ? errPanel(`The last read failed, these are from an earlier one: ${sapps.err}`, { card: true }) : "";
  if (d.error) return secHead("settings-apps", "Apps", 0) + errPanel(d.error, { card: true });
  const links = d.links.map((l) => `<div class="cline"><a href="${esc(l.url)}" target="_blank" rel="noopener">${esc(l.label)}</a> <span class="muted">${esc(shownFull(l.note))}</span></div>`).join("");
  return secHead("settings-apps", "Apps", d.apps.length) + stale +
    `<div class="panel"><div class="muted fold">A flip commits <code>NAME=value</code> to <code>${esc(d.repo)}</code> ${esc(d.git_ref)}; Flux applies it and the app rolls. Revert the commit to undo it. <code>app-flags</code> on the command line is the same writer.</div>` +
    `${d.apps.map(appsApp).join("")}${links}</div>`;
}

function settingsBody(d) {
  if (d.error) return errPanel(d.error, { card: true });
  return settingsTally(d) + d.groups.filter((g) => !INTAKE_GROUPS.has(g.id)).map((g) =>
    secHead("settings-" + g.id, g.title.text, g.items.length) + `<div class="panel">${g.items.map((i) => settingsItem(i)).join("")}</div>`).join("") +
    settingsIntake(d) + settingsProjects(d.projects) + appsBody(sapps.data);
}

// The field in use keeps focus through a repaint: a poll or a pushed event redraws the tab.
const settingsFocus = () => {
  const a = document.activeElement;
  if (a?.dataset?.lf) return [`[data-lf="${a.dataset.lf}"]`];
  return a?.dataset?.sk ? [`[data-sk="${a.dataset.sk}"][data-sf="${a.dataset.sf}"]`] : null;
};

function settingsRender() {
  const el = $("settings");
  if (!el || st.tab !== "settings") return;
  const f = settingsFocus();
  const reg = sset.data ? settingsBody(sset.data) + (sset.err ? errPanel(sset.err, { card: true }) : "") : readPanel(sset.err, "Reading the settings...");
  const html = innerStrip("settings") + settingsToast() + innerWrap("settings", "settings", reg) +
    innerWrap("settings", "switches", settingsLiveBody(settingsSwitches)) + innerWrap("settings", "watches", settingsLiveBody(settingsWatches));
  paint(el, html, sset.open);
  if (f) el.querySelector(f[0])?.focus();
}

// Apart from the registry read: Forgejo and the cluster are slower than the overrides file, and a slow or failing one never holds the other.
const appsRefresh = coalesce(async () => {
  try { sapps.data = await api("/api/settings/apps"); sapps.err = null; } catch (e) { sapps.err = e.message; }
  settingsRender();
});
const settingsRefresh = coalesce(async () => {
  appsRefresh();
  try { sset.data = await api("/api/settings"); sset.err = null; } catch (e) { sset.err = e.message; }
  settingsRender();
});

// A flip: guarded flags ask first, then the commit is made and the page reads again (the row shows pending until Flux applies it).
async function appsFlip(key, to) {
  const [app, name] = key.split("/"), it = sapps.data?.apps.find((a) => a.app === app)?.items.find((f) => f.name === name);
  if (!it) return;
  if (it.confirm && !confirm(`${name} guards auth or compliance. Commit ${name}=${to} to ${app}'s flags on master?`)) return;
  sapps.busy = key; sapps.msg[key] = "";
  settingsRender();
  try { await post("/api/settings/apps/set", { app, name, value: to, confirm: !!it.confirm }); }
  catch (e) { sapps.msg[key] = e.message; }
  sapps.busy = "";
  appsRefresh();
}

async function settingsHistoryLoad(key) {
  sset.hist[key] = "loading";
  settingsRender();
  try { sset.hist[key] = { rows: await api(`/api/settings/history?key=${encodeURIComponent(key)}`) }; }
  catch (e) { sset.hist[key] = { err: e.message }; }
  settingsRender();
}

// A write: busy for its span, then the draft and history are dropped and the page is read again.
async function settingsAct(key, path, body, done) {
  sset.busy = key; sset.msg[key] = "";
  if (document.activeElement) document.activeElement.blur();
  settingsRender();
  try { await post(path, body); if (done) done(); delete sset.hist[key]; }
  catch (e) { sset.msg[key] = e.message; }
  sset.busy = "";
  settingsRender();
  settingsRefresh();
}

// The pick's words as the route takes them: `normal` clears the focus, `focus` takes notes' default length, `focus:H` sets H hours.
const settingsPrioBody = (v) => (v === "normal" ? { prio: "normal" } : v.startsWith("focus:") ? { prio: "focus", hours: Number(v.slice(6)) } : { prio: "focus" });

// A project switch: busy for its write, then the page is read again; a refusal is shown above the table.
async function settingsProjectSet(key, field, value) {
  if (field === "prio" && value === "keep") return;
  const [profile, name] = key.split("/");
  const sec = field === "intake" || field === "inbox" ? "p:intake" : "p:";
  sset.busy = "p:" + key; sset.msg[sec] = "";
  settingsRender();
  try {
    if (field === "prio") await post("/api/projects/prio", { profile, name, ...settingsPrioBody(value) });
    else await post("/api/settings/project", { profile, name, field, value });
  } catch (e) { sset.msg[sec] = `${key} ${field}: ${e.message}`; }
  sset.busy = "";
  settingsRender();
  settingsRefresh();
}

// The fleet switch: Close sets intake.open to paused until it is ended; Open ends every override of it (a window, the standing row), which returns it to open.
async function settingsIntakeFlip(to) {
  const it = settingsItemOf(INTAKE_KEY);
  if (!it) return;
  const key = it.key;
  sset.busy = key; sset.msg[key] = "";
  settingsRender();
  try {
    if (to === "close") await post("/api/settings/set", { key, value: "paused", from: "", until: "" });
    else {
      const rows = it.schedule.filter((x) => x.can_end), failed = [];
      for (const r of rows) {
        try { await post("/api/settings/end", r.start != null ? { key, from: r.start } : { key }); }
        catch (e) { failed.push(e.message); }
      }
      const hint = `end it by hand: settings end ${key}`;
      if (!rows.length) sset.msg[key] = `No override of ${key} can be ended here; ${hint}`;
      else if (failed.length) sset.msg[key] = `${failed.length} of ${rows.length} overrides were not ended (${failed.join("; ")}); the rest were; ${hint}`;
    }
    delete sset.hist[key];
  } catch (e) { sset.msg[key] = e.message; }
  sset.busy = "";
  settingsRender();
  settingsRefresh();
}

function settingsSend(key) {
  const it = settingsItemOf(key);
  if (!it) return;
  const f = settingsDraft(it);
  if (it.kind !== "list" && !String(f.value).trim()) { sset.msg[key] = "Type the value."; settingsRender(); return; }
  let from = "", until = "";
  if (f.lasts === "until") {
    from = settingsEpoch(f.from); until = settingsEpoch(f.until);
    if (!until) { sset.msg[key] = "Pick the until time, or choose until I end it."; settingsRender(); return; }
  } else if (f.lasts) {
    // The CLI measures the span on the server's clock, so a browser clock ahead of it would push the longest span past the limit: stay a minute inside it.
    const cap = (sset.data.tally.window_max_days || 0) * 86400 - 60;
    until = `@${Math.floor(Date.now() / 1000) + (cap > 0 ? Math.min(Number(f.lasts), cap) : Number(f.lasts))}`;
  }
  settingsAct(key, "/api/settings/set", { key, value: String(f.value).trim(), from, until }, () => { delete sset.draft[key]; });
}

const settingsOnEdit = (e) => {
  const t = e.target, key = t.dataset?.sk;
  if (t.dataset?.pp && e.type === "change") { settingsProjectSet(t.dataset.pp, t.dataset.pf, t.value); return; }
  if (t.dataset?.lf) { sset.ldraft[t.dataset.lf] = t.value; return; }
  if (!key) return;
  const it = settingsItemOf(key);
  if (!it) return;
  const f = (sset.draft[key] ||= { ...settingsDraft(it) });
  f[t.dataset.sf] = t.value;
  // The span's own fields appear and go with its pick.
  if (t.dataset.sf === "lasts") settingsRender();
};
$("settings").addEventListener("input", settingsOnEdit);
$("settings").addEventListener("change", settingsOnEdit);
$("settings").addEventListener("click", (e) => {
  const t = e.target, b = t.closest?.("button");
  if (!b) return;
  if (b.dataset.undo !== undefined) { const u = sset.toast?.undo; settingsShowToast(null); if (u) settingsLiveAct(u.kind, u.arg || "", u); else settingsRender(); }
  else if (b.dataset.toastX !== undefined) { settingsShowToast(null); settingsRender(); }
  else if (b.dataset.qopen !== undefined) { sset.qopen = b.dataset.qopen; sset.ldraft.qWhy = ""; settingsRender(); }
  else if (b.dataset.lk) settingsLiveClick(b);
  else if (b.dataset.keep !== undefined) { sset.ask = ""; settingsRender(); }
  else if (b.dataset.intake) settingsIntakeFlip(b.dataset.intake);
  else if (b.dataset.flip) appsFlip(b.dataset.flip, b.dataset.to);
  else if (b.dataset.set) settingsSend(b.dataset.set);
  else if (b.dataset.end) settingsAct(b.dataset.end, "/api/settings/end", b.dataset.from ? { key: b.dataset.end, from: Number(b.dataset.from) } : { key: b.dataset.end });
  else if (b.dataset.hist) settingsHistoryLoad(b.dataset.hist);
  else if (b.dataset.promote) settingsPromote(b.dataset.promote);
  else if (b.dataset.renew !== undefined) settingsRenew();
});

const pollSettings = poll("settings", settingsRefresh, SETTINGS_REFRESH_MS);
const pollSettingsLive = poll("settings-live", settingsLiveRefresh, SETTINGS_LIVE_MS);
TABS.settings = {
  show() { settingsRender(); pollSettings(); pollSettingsLive(); },
  onEvent(ev) { if (st.tab === "settings" && (ev.kind === "settings" || ev.kind === "resync")) { settingsRefresh(); settingsLiveRefresh(); } },
};
