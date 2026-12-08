"use strict";
// The Settings tab, in its inner tabs, each drawn and read only while it shows. Fleet is the
// registry, from /api/settings (hub_core::settings_page, the page the hub TUI draws
// too): every setting, its value in force, where that came from, and the one place to change it.
// Each group is a collapsible section holding one table of setting rows (setrow.js `setRow`: the
// input, how long it lasts, Set and End on the row; a click on the label opens its detail). Each
// write posts /api/settings/set or /end, which audit it as agent-web; the server's own words come
// back on a refusal. A standing override older than the page's stale days is flagged, and Promote
// (the action table's `promote`) opens the PR that makes it the default. Recent changes at the foot
// is every key's history, read when asked.
// Intake's gates (the daily cap, the admission window, each project's intake and inbox) are drawn on
// Flow's intake link (flow-intake.js), and dispatch's settings with each project's dispatch, share
// and focus on Flow's dispatch link (flow-dispatch.js), both from this page's read, with these
// editors; each panel's projects are a shared table with its own view keys, which this read
// carries. While Flow shows, settingsRender repaints them. A project switch posts
// /api/settings/project, which `notes projects` writes. The app flags moved to Releases, Flags.
// Switches and Watches are settings-live.js.

// The overrides file pushes (watcher.rs SETTINGS_EVENT), so the timed re-read (queryTab ms) is only the stale-days clock.
const SETTINGS_REFRESH_MS = 300e3;
// The inner tabs each source feeds: the registry, and settings-live.js's switches.
const SETTINGS_REG = ["fleet"], SETTINGS_LIVE = ["switches", "watches"];
const settingsPart = () => innerOf("settings", st.arg)[0];
const settingsShows = (parts) => st.tab === "settings" && parts.includes(settingsPart());

const sset = {
  data: null, err: null,
  // Flow's two project tables, read apart from the registry (/api/settings/projects): null, or its answer; `projectsErr` is its last failed read.
  projects: null, projectsErr: null,
  open: {},
  // Per key: the editor's draft and the last refusal. A key's writes (Set, End, Promote) are mutate's
  // pending under `set:<key>`, a project's switches under `p:<profile/name>` (setPend, projPend).
  draft: {}, msg: {},
  // Per key: its row opened to its detail.
  row: {},
  // Every key's newest changes, read on demand: null, "loading", { err } or { rows }.
  recent: null,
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

// What every setting row on a surface draws from (setrow.js `setRow`).
const settingsRowOpts = () => ({ open: sset.row, draft: settingsDraft, msg: sset.msg, said: sset.said, maxDays: sset.data?.tally.window_max_days });

// Every key's newest changes, read when asked; a write that lands reads them again once they were read.
function settingsRecent() {
  const r = sset.recent;
  const body = !r ? `<div class="panel"><button type="button" class="btn sm" data-recent="">Read recent changes</button></div>`
    : r === "loading" ? `<div class="muted">Reading the changes...</div>`
    : r.err ? errPanel(r.err)
    : !r.rows.length ? `<div class="muted">No change has been made with settings.</div>`
    : tblPanel(`<tr><th class="n" data-role="glance">when</th><th data-role="lead">setting</th><th>by</th><th>what</th></tr>`,
      r.rows.map((e) => `<tr><td class="n">${esc(e.at)}</td><td>${esc(e.key)}</td><td class="muted">${esc(e.by)}</td><td class="wrap">${esc(shownFull(e.what))}</td></tr>`));
  return cfold("settings-recent", secHead("", "Recent changes", r?.rows ? r.rows.length : null, "", "span"), body, sset.open, true);
}

// Fleet draws the groups whose inner (hub_core::settings_page::inner_of) is fleet, each a section that
// folds over one table; intake's and dispatch's are Flow's link panels (flow-intake.js, flow-dispatch.js).
function settingsBody(d) {
  return settingsTally(d) + d.groups.filter((g) => g.inner === "fleet").map((g) =>
    cfold("settings-" + g.id, secHead("settings-" + g.id, g.title.text, g.items.length, "", "span"), setTable(g.items, settingsRowOpts()), sset.open, true)).join("") +
    settingsRecent();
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

// /api/settings/projects with the views of Flow's two project tables (flow-intake.js, flow-dispatch.js).
// Their view keys carry these prefixes (gbq, dpq, ...) in the URL and in /api/settings (settings.rs
// INTAKE_PRE, DISPATCH_PRE). Declared here, not in those scripts: every landing read asks each tab
// for its reads, and one that lands while the page still fetches a later script would find no name.
const GATES_PRE = "gb";
const CONTROLS_PRE = "dp";
const settingsPath = () => "/api/settings";
const settingsProjectsPath = () => {
  const p = new URLSearchParams([GATES_PRE, CONTROLS_PRE].flatMap((pre) => [...tblParams(st.views.flow, pre)])).toString();
  return "/api/settings/projects" + (p ? "?" + p : "");
};

// Read again now (after a write or a view change), on whichever tab shows the registry (here, or
// Flow's panels); a reader of the key already out shares the read.
async function settingsRefresh() {
  const flow = st.tab === "flow";
  await Promise.all([
    queryFresh(settingsPath()).then((d) => { sset.data = d; sset.err = null; }, (e) => { sset.err = e.message; }),
    flow && queryFresh(settingsProjectsPath()).then((d) => { sset.projects = d; sset.projectsErr = null; }, (e) => { sset.projectsErr = e.message; }),
  ]);
  settingsRender();
}

async function settingsRecentLoad() {
  sset.recent = "loading";
  settingsRender();
  try { sset.recent = { rows: await query("/api/settings/history", { stale: 0 }) }; } catch (e) { sset.recent = { err: e.message }; }
  settingsRender();
}

// One key's fresh item (the answer of a Set or End) put in its place in the read the page holds.
function settingsPatch(item) {
  if (!item?.key || !sset.data) return;
  for (const g of sset.data.groups) {
    const i = g.items.findIndex((x) => x.key === item.key);
    if (i >= 0) { g.items[i] = item; return; }
  }
}

// A write: pending for its span, then the draft is dropped and the registry is read again (mutate's
// invalidates: whichever tab shows it, here or Flow's panels), and Recent changes too once it was read.
async function settingsAct(key, path, body, done, pending = `set:${key}:set`) {
  if (mutating(`set:${key}`)) return;
  sset.msg[key] = "";
  if (document.activeElement) document.activeElement.blur();
  settingsRender();
  let wrote = false;
  try {
    // The answer is the key's item as the store now holds it: the row shows that at once, and the page is read again behind it.
    const item = await mutate({ route: path, params: body, pending, invalidates: ["/api/settings"], throws: true });
    settingsPatch(item);
    if (done) done();
    wrote = true;
  }
  catch (e) { sset.msg[key] = e.message; }
  settingsRender();
  if (wrote && sset.recent) settingsRecentLoad();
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
    if (field === "prio") await mutate({ route: "/api/projects/prio", params: { profile, name, ...settingsPrioBody(value) }, pending, invalidates: ["/api/settings/projects", "/api/projects"], throws: true });
    else await mutate({ route: "/api/settings/project", params: { profile, name, field, value }, pending, invalidates: ["/api/settings/projects"], throws: true });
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

// A field of a key's draft; a pick that changes what the row shows (the span's own fields, a switch's word) repaints it.
function settingsDraftSet(key, field, value, repaint) {
  const it = settingsItemOf(key);
  if (!it) return;
  const f = (sset.draft[key] ||= { ...settingsDraft(it) });
  f[field] = value;
  if (repaint) settingsRender();
}

const settingsOnEdit = (e) => {
  const t = e.target, key = t.dataset?.sk;
  if (t.dataset?.pp && e.type === "change") { settingsProjectSet(t.dataset.pp, t.dataset.pf, t.value, t.dataset.pending); return; }
  if (key) settingsDraftSet(key, t.dataset.sf, t.value, t.dataset.sf === "lasts");
};
$("settings").addEventListener("input", settingsOnEdit);
$("settings").addEventListener("change", settingsOnEdit);
// Flow's intake and dispatch panels take these same handlers, bound once on the Flow tab.
function settingsOnClick(e) {
  const t = e.target, b = t.closest?.("button");
  if (!b) return;
  if (b.dataset.pp) settingsProjectSet(b.dataset.pp, b.dataset.pf, b.dataset.pv, b.dataset.pending);
  else if (b.dataset.so) { sset.row[b.dataset.so] = !sset.row[b.dataset.so]; settingsRender(); }
  else if (b.dataset.sk && b.dataset.sv) settingsDraftSet(b.dataset.sk, "value", b.dataset.sv, true);
  else if (b.dataset.set) settingsSend(b.dataset.set);
  else if (b.dataset.end) settingsAct(b.dataset.end, "/api/settings/end", b.dataset.from ? { key: b.dataset.end, from: Number(b.dataset.from) } : { key: b.dataset.end }, null, b.dataset.pending);
  else if (b.dataset.recent != null) settingsRecentLoad();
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
