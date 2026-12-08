"use strict";
// The Settings tab, in its inner tabs, each drawn and read only while it shows. Fleet is the
// registry, from /api/settings (hub_core::settings_page, the page the hub TUI draws
// too): every setting, its value in force, where that came from, and the one place to change it. A
// locked row (a safety switch) opens to its reason, file and rule with no editor; a who: human row
// carries a human pill. A row opens to its editor (typed by the registry), how long it lasts (until
// ended, a span, or a window), its schedule with an End on each window, and its history, read when
// asked. Each write posts /api/settings/set or /end, which audit it as agent-web; the server's own
// words come back on a refusal. A standing override older than the page's stale days is flagged, and
// Promote (the action table's `promote`) opens the PR that makes it the default.
// Intake's gates (the backlog mark, the admission window, each project's intake and inbox) are drawn on
// Flow's intake link (flow-intake.js), and dispatch's settings with each project's dispatch, share
// and focus on Flow's dispatch link (flow-dispatch.js), both from this page's read, with these
// editors; each panel's projects are a shared table with its own view keys, which this read
// carries. While Flow shows, settingsRender repaints them. A project switch posts
// /api/settings/project, which `notes projects` writes. The app flags moved to Releases, Flags.
// Switches and Watches are settings-live.js.

// The overrides file pushes (watcher.rs SETTINGS_EVENT), so the timed re-read (queryTab ms) is only the stale-days clock.
const SETTINGS_REFRESH_MS = 300e3;
// Spans a setting may last from now, in seconds; "" is a standing override and "until" opens the from and until fields.
const SETTINGS_LASTS = [["", "until I end it"], ["3600", "1 hour"], ["14400", "4 hours"], ["86400", "1 day"], ["259200", "3 days"], ["604800", "7 days"], ["until", "from and until..."]];
const SETTINGS_SOURCE = { override: "ok", window: "warn", unreadable: "bad", default: "muted" };
// The inner tabs each source feeds: the registry, and settings-live.js's switches.
const SETTINGS_REG = ["fleet"], SETTINGS_LIVE = ["switches", "watches"];
const settingsPart = () => innerOf("settings", st.arg)[0];
const settingsShows = (parts) => st.tab === "settings" && parts.includes(settingsPart());

const sset = {
  data: null, err: null,
  open: {},
  // Per key: the editor's draft and the last refusal. A key's writes (Set, Promote) are mutate's
  // pending under `set:<key>`, a project's switches under `p:<profile/name>` (setPend, projPend).
  draft: {}, msg: {},
  // Per key: the history read on demand: "loading", { err } or { rows }.
  hist: {},
  // Per key, what its Promote printed (the PR).
  said: {},
};

// A control of a key's writes, or of a project's switches: the clicked one spins, the rest of its
// group are off until it answers.
const setPend = (key, what) => pendingAttrs(`set:${key}:${what}`, { lock: `set:${key}` });
const projPend = (key, field, v = "") => pendingAttrs(`p:${key}:${field}${v ? `:${v}` : ""}`, { lock: `p:${key}` });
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
  const f = settingsDraft(it), k = esc(it.key);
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
    `<button class="btn primary" data-set="${k}"${setPend(it.key, "set")}>Set</button></div>` +
    errPanel(sset.msg[it.key], { id: `set-msg-${k}` }) +
    `<div class="muted fold">${hint}Times are on this browser's clock${zone ? ` (${esc(zone)})` : ""}.${days ? ` A window is at most ${days} days.` : ""}</div></div>`;
}

function settingsSchedule(it) {
  const rows = it.schedule.map((r) => {
    const end = r.can_end ? `<button class="btn" data-end="${esc(it.key)}"${r.start != null ? ` data-from="${r.start}"` : ""}${setPend(it.key, `end:${r.start ?? ""}`)}>End</button>` : "";
    return `<tr><td class="n">${esc(r.value)}</td><td>${esc(r.from)}</td><td>${esc(r.until)}</td><td>${esc(r.by)}</td>` +
      `<td class="${r.state === "In force" ? "ok" : "muted"}">${esc(r.state)}</td><td>${end}</td></tr>`;
  }).join("");
  return tblPanel(`<tr><th class="n" data-role="lead">value</th><th data-role="glance">from</th><th data-role="glance">until</th><th>by</th><th data-role="glance">state</th><th></th></tr>`, rows);
}

function settingsHistory(it) {
  const h = sset.hist[it.key];
  if (!h) return `<div><button class="btn" data-hist="${esc(it.key)}">History</button></div>`;
  if (h === "loading") return `<div class="muted">Reading the history...</div>`;
  if (h.err) return errPanel(h.err);
  if (!h.rows.length) return `<div class="muted">No change has been made to ${esc(it.key)} with settings.</div>`;
  return tblPanel(`<tr><th data-role="lead">when</th><th data-role="glance">by</th><th data-role="glance">what</th></tr>`,
    h.rows.map((e) => `<tr><td class="n">${esc(e.at)}</td><td class="muted">${esc(e.by)}</td><td class="wrap">${esc(shownFull(e.what))}</td></tr>`));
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
    ? kvLine("Make it the default", `<button class="btn sm" data-promote="${esc(it.key)}"${setPend(it.key, "promote")}>Promote</button> opens the PR (one per repo that holds its default: its conf, or its registry row and the fixture), and the override ends once the last merges`) +
      (said ? `<div class="muted wrap">${esc(said)}</div>` : "") : "";
  const inner = (it.description ? `<div>${esc(it.description)}</div>` : "") +
    (it.note?.text ? `<div class="${levelClass(it.level)}">${esc(shownFull(it.note))}</div>` : "") +
    kvLine("Default", esc(it.default_text)) + kvLine("Range", esc(it.range)) + kvLine("Read by", esc(it.reader)) + kvLine("Scope", esc(it.scope)) +
    (it.who ? kvLine("Who sets it", esc(SETTINGS_WHO[it.who] || it.who) + (it.rule ? ` (rule <code>${esc(it.rule)}</code>)` : "")) : "") +
    (it.source === "default" ? "" : kvLine("Set by", `${esc(it.by)} (${esc(it.since)})`)) + promote +
    settingsEditor(it) + settingsSchedule(it) + settingsHistory(it);
  return cfold("set:" + it.key, sum, `<div class="sdet">${inner}</div>`, sset.open);
}

// A project's share: a percent pick; a change posts at once.
function settingsSwitch(r, field, words) {
  const key = `${r.profile}/${r.name}`, v = r[field];
  const pick = `<select data-pp="${esc(key)}" data-pf="${field}"${projPend(key, field)}>${words.map(([w, l]) => `<option value="${w}"${String(v) === w ? " selected" : ""}>${l}</option>`).join("")}</select>`;
  return `<td>${pick}</td>`;
}
// A two-state switch (ui.md rule 7): one button that reads the state in force, warn when it is not
// the default `[on, off]`, and a click posts the other.
function settingsToggle(r, field, [on, off]) {
  const key = `${r.profile}/${r.name}`, v = String(r[field]), to = v === on ? off : on;
  return `<td><button class="btn sm" data-pp="${esc(key)}" data-pf="${field}" data-pv="${to}" title="${field} ${esc(v)}: click for ${to}"${projPend(key, field)}>${v === on ? esc(v) : `<span class="warn">${esc(v)}</span>`}</button></td>`;
}
// A pick of three that posts on its click (ui.md rule 7): a segmented group, the state in force
// pressed and marked when it is not the default, the first of `words`.
function settingsSeg(r, field, words) {
  const key = `${r.profile}/${r.name}`, v = String(r[field]);
  const b = words.map((w) => `<button${w === v ? ' class="on"' : ""} data-pp="${esc(key)}" data-pf="${field}" data-pv="${esc(w)}" aria-pressed="${w === v}"${projPend(key, field, w)}>` +
    (w === v && w !== words[0] ? `<span class="warn">${esc(w)}</span>` : esc(w)) + `</button>`).join("");
  return `<td><div class="seg" role="group" aria-label="${field}">${b}</div></td>`;
}
// A project's focus: normal, or focus for a length; a pick posts the Projects tab's own route (/api/projects/prio), which `notes projects --prio` writes. A focus in force reads as its end.
function settingsPrio(r, hours) {
  const key = `${r.profile}/${r.name}`, on = r.prio === "focus";
  const opts = [["normal", "normal"], [on ? "keep" : "focus", on ? `focus until ${r.focus_until || "?"}` : "focus"], ...hours.map((h) => [`focus:${h}`, `focus ${h}h`])];
  return `<td><select data-pp="${esc(key)}" data-pf="prio"${projPend(key, "prio")}>${opts.map(([w, l]) => `<option value="${w}"${(w === "normal" && !on) || w === "keep" ? " selected" : ""}>${esc(l)}</option>`).join("")}</select></td>`;
}
const SETTINGS_SHARES = [["none", "no cap"], ...[10, 20, 25, 30, 40, 50, 60, 70, 75, 80, 90, 100].map((n) => [String(n), `${n}%`])];

// Promote: the action table's `promote` (`settings promote KEY`), which opens a PR; its words (the PR) show on the key.
async function settingsPromote(key) {
  const it = settingsItemOf(key);
  if (!it || mutating(`set:${key}`)) return;
  sset.msg[key] = "";
  settingsRender();
  try {
    const r = await mutate({ action: "promote", params: { target: key }, ask: `Open the PR that makes ${key} ${it.value_text} its conf default?`, pending: `set:${key}:promote`, invalidates: ["/api/settings"], throws: true });
    if (r) sset.said[key] = r.output || "Promote ran.";
  } catch (e) { sset.msg[key] = e.message; }
  settingsRender();
}

// Fleet draws the groups whose inner (hub_core::settings_page::inner_of) is fleet; intake's and
// dispatch's are Flow's link panels (flow-intake.js, flow-dispatch.js).
function settingsBody(d) {
  return settingsTally(d) + d.groups.filter((g) => g.inner === "fleet").map((g) =>
    secHead("settings-" + g.id, g.title.text, g.items.length) + `<div class="panel">${g.items.map((i) => settingsItem(i)).join("")}</div>`).join("");
}

// The field in use keeps focus through a repaint: a timed re-read or a pushed event redraws the tab.
const settingsFocus = () => {
  const a = document.activeElement;
  if (a?.dataset?.lf) return [`[data-lf="${a.dataset.lf}"]`];
  // A project's switch keeps its key and field; a toggle's data-pv flips with the write, a seg group's
  // button keeps its own (three share the key and field).
  if (a?.dataset?.pp) return [`[data-pp="${a.dataset.pp}"][data-pf="${a.dataset.pf}"]` + (a.closest?.(".seg") ? `[data-pv="${a.dataset.pv}"]` : "")];
  return a?.dataset?.sk ? [`[data-sk="${a.dataset.sk}"][data-sf="${a.dataset.sf}"]`] : null;
};

// The strip, the toast, and the one inner tab that shows; the others are drawn when they show.
// A table's search or dropdown in use (settings-live.js's Holds and Watches) repaints only its rows.
function settingsRender() {
  if (st.tab === "flow") { intakePaint(); dispatchPaint(); return; }
  const el = $("settings");
  if (!el || st.tab !== "settings" || liveHoldT.repaint() || liveWatchT.repaint()) return;
  const f = settingsFocus();
  const reg = (draw) => (!sset.data ? readPanel(sset.err, "Reading the settings...")
    : stalePanel(sset.err) + (sset.data.error ? errPanel(sset.data.error, { card: true }) : draw(sset.data)));
  const parts = {
    fleet: () => innerWrap("settings", "settings", reg(settingsBody)),
    switches: () => innerWrap("settings", "switches", settingsLiveBody(settingsSwitches)),
    watches: () => innerWrap("settings", "watches", settingsLiveBody(settingsWatches)),
  };
  paint(el, innerStrip("settings") + pageHead("", "Settings") + settingsToast() + parts[settingsPart()](), sset.open);
  if (f) el.querySelector(f[0])?.focus();
}

// /api/settings with the views of Flow's two project tables (flow-intake.js, flow-dispatch.js).
// Their view keys carry these prefixes (gbq, dpq, ...) in the URL and in /api/settings (settings.rs
// INTAKE_PRE, DISPATCH_PRE). Declared here, not in those scripts: every landing read asks each tab
// for its reads, and one that lands while the page still fetches a later script would find no name.
const GATES_PRE = "gb";
const CONTROLS_PRE = "dp";
const settingsPath = () => {
  const p = new URLSearchParams([GATES_PRE, CONTROLS_PRE].flatMap((pre) => [...tblParams(st.views.flow, pre)])).toString();
  return "/api/settings" + (p ? "?" + p : "");
};

// Read again now (after a write or a view change), on whichever tab shows the registry (here, or
// Flow's panels); a reader of the key already out shares the read.
async function settingsRefresh() {
  try { sset.data = await queryFresh(settingsPath()); sset.err = null; } catch (e) { sset.err = e.message; }
  settingsRender();
}

async function settingsHistoryLoad(key) {
  sset.hist[key] = "loading";
  settingsRender();
  try { sset.hist[key] = { rows: await query(`/api/settings/history?key=${encodeURIComponent(key)}`, { stale: 0 }) }; }
  catch (e) { sset.hist[key] = { err: e.message }; }
  settingsRender();
}

// A write: pending for its span, then the draft and history are dropped and the registry is read
// again (mutate's invalidates: whichever tab shows it, here or Flow's panels).
async function settingsAct(key, path, body, done, pending = `set:${key}:set`) {
  if (mutating(`set:${key}`)) return;
  sset.msg[key] = "";
  if (document.activeElement) document.activeElement.blur();
  settingsRender();
  try { await mutate({ route: path, params: body, pending, invalidates: ["/api/settings"], throws: true }); if (done) done(); delete sset.hist[key]; }
  catch (e) { sset.msg[key] = e.message; }
  settingsRender();
}

// The pick's words as the route takes them: `normal` clears the focus, `focus` takes notes' default length, `focus:H` sets H hours.
const settingsPrioBody = (v) => (v === "normal" ? { prio: "normal" } : v.startsWith("focus:") ? { prio: "focus", hours: Number(v.slice(6)) } : { prio: "focus" });

// A project switch: pending for its write, then the registry is read again (and Projects' list, which a
// prio moves); a refusal is shown above the table.
async function settingsProjectSet(key, field, value, pending) {
  if (field === "prio" && value === "keep") return;
  const [profile, name] = key.split("/");
  const sec = field === "intake" || field === "inbox" ? "p:intake" : "p:";
  if (mutating(`p:${key}`)) return;
  sset.msg[sec] = "";
  settingsRender();
  try {
    if (field === "prio") await mutate({ route: "/api/projects/prio", params: { profile, name, ...settingsPrioBody(value) }, pending, invalidates: ["/api/settings", "/api/projects"], throws: true });
    else await mutate({ route: "/api/settings/project", params: { profile, name, field, value }, pending, invalidates: ["/api/settings"], throws: true });
  } catch (e) { sset.msg[sec] = `${key} ${field}: ${e.message}`; }
  settingsRender();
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
  if (t.dataset?.pp && e.type === "change") { settingsProjectSet(t.dataset.pp, t.dataset.pf, t.value, t.dataset.pending); return; }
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
// Flow's intake and dispatch panels take these same handlers, bound once on the Flow tab.
function settingsOnClick(e) {
  const t = e.target, b = t.closest?.("button");
  if (!b) return;
  if (b.dataset.pp) settingsProjectSet(b.dataset.pp, b.dataset.pf, b.dataset.pv, b.dataset.pending);
  else if (b.dataset.set) settingsSend(b.dataset.set);
  else if (b.dataset.end) settingsAct(b.dataset.end, "/api/settings/end", b.dataset.from ? { key: b.dataset.end, from: Number(b.dataset.from) } : { key: b.dataset.end }, null, b.dataset.pending);
  else if (b.dataset.hist) settingsHistoryLoad(b.dataset.hist);
  else if (b.dataset.promote) settingsPromote(b.dataset.promote);
}
$("settings").addEventListener("click", settingsOnClick);
// Flow's panels call this when they show. One binding for both: a second would post every write twice.
let settingsFlowBound = false;
function settingsOnFlow() {
  if (settingsFlowBound) return;
  settingsFlowBound = true;
  $("flow").addEventListener("input", settingsOnEdit);
  $("flow").addEventListener("change", settingsOnEdit);
  $("flow").addEventListener("click", settingsOnClick);
}

// Each source is read while an inner tab it feeds shows, at its own cadence, and its tick stops
// once none does; the overrides file pushes its event.
const settingsQ = queryTab("settings", {
  shown: () => settingsShows(SETTINGS_REG),
  reads: () => [settingsPath()],
  got(p) { if (p.data !== undefined) sset.data = p.data; sset.err = p.err; },
  draw: settingsRender,
  kinds: ["settings"],
  ms: SETTINGS_REFRESH_MS,
});
TABS.settings = {
  show() { return (settingsShows(SETTINGS_LIVE) ? settingsLiveQ : settingsQ).show(); },
  inner() { return this.show(); },
  onEvent(ev) { settingsQ.onEvent(ev); settingsLiveQ.onEvent(ev); },
};
