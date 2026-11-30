"use strict";
// The Settings tab: every registry setting, its value in force, where that came from, and the one
// place to change it, from /api/settings (hub_core::settings_page, the page the hub TUI draws too).
// A row opens to its editor (typed by the registry: a number in its range, a bool or enum pick, a
// list), how long it lasts (until ended, a span, or a window), its schedule with an End on each
// window and the standing override, and its history, read when asked. Each write posts
// /api/settings/set or /end, which audit it as agent-web; the server's own words come back on a
// refusal. A standing override older than the page's stale days is a second default: it is flagged,
// and `settings promote KEY` makes it the default.
// The Projects group is a table of each project's switches (intake, inbox, dispatch, share), tags on
// its page: a pick posts /api/settings/project, which `notes projects` writes.

// The overrides file pushes (main.rs SETTINGS_EVENT), so the poll is only the stale-days clock.
const SETTINGS_REFRESH_MS = 300e3;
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
};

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

function settingsItem(it) {
  const cls = SETTINGS_SOURCE[it.source] || "muted";
  const sum = `<span class="sname">${esc(it.label)}</span> <span class="muted">${esc(it.key)}</span> ` +
    `<b>${esc(it.value_text)}</b> <span class="${cls}">${esc(it.source_text)}</span>` +
    (it.stale ? ` <span class="pill warn">stale</span>` : "");
  const promote = it.source === "override"
    ? kvLine("Make it the default", `<code>settings promote ${esc(it.key)}</code> opens the PR that writes it into its conf default (a key whose default is a registry row is refused)`) : "";
  const inner = (it.description ? `<div>${esc(it.description)}</div>` : "") +
    (it.note?.text ? `<div class="${levelClass(it.level)}">${esc(shownFull(it.note))}</div>` : "") +
    kvLine("Default", esc(it.default_text)) + kvLine("Range", esc(it.range)) + kvLine("Read by", esc(it.reader)) + kvLine("Scope", esc(it.scope)) +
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
const SETTINGS_SHARES = [["none", "no cap"], ...[10, 20, 25, 30, 40, 50, 60, 70, 75, 80, 90, 100].map((n) => [String(n), `${n}%`])];

function settingsProjects(g) {
  if (g.error) return secHead("settings-projects", "Projects", 0) + errPanel(g.error, { card: true });
  const rows = g.rows.map((r) => {
    const key = `${r.profile}/${r.name}`;
    // A share the pick does not list (set by hand, 33) stays shown as it is.
    const shares = r.share == null || SETTINGS_SHARES.some(([w]) => w === String(r.share)) ? SETTINGS_SHARES : [...SETTINGS_SHARES, [String(r.share), `${r.share}%`]];
    const share = { ...r, share: r.share == null ? "none" : r.share };
    return `<tr><td class="n">${esc(key)}</td><td class="muted">${esc(r.stage || "-")}</td>` +
      settingsSwitch(r, "intake", [["open", "open"], ["paused", "paused"]]) +
      settingsSwitch(r, "inbox", [["on", "on"], ["off", "off"]]) +
      settingsSwitch(r, "dispatch", [["on", "on"], ["off", "off"]]) +
      settingsSwitch(share, "share", shares) + `</tr>`;
  }).join("");
  const msg = sset.msg["p:"];
  return secHead("settings-projects", "Projects", g.rows.length) +
    `<div class="panel scroll">${errPanel(msg, { id: "set-msg-projects" })}<table class="tbl"><tr><th data-role="lead">project</th><th data-role="glance">stage</th>` +
    `<th title="paused: the board takes no new agent row, only your own words">intake</th>` +
    `<th title="off: inbox-triage leaves its inbox lines waiting">inbox</th>` +
    `<th title="off: dispatch starts none of its rows">dispatch</th>` +
    `<th title="the most of the starts dispatch gives it">share</th></tr>${rows}</table>` +
    `<div class="muted fold">Each switch is a tag on the project's page (<code>#intake/paused</code>, <code>#inbox/off</code>, <code>#dispatch/off</code>, <code>#dispatch/share/N</code>); <code>notes projects --switches</code> lists them.</div></div>`;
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
  return settingsTally(d) + d.groups.map((g) =>
    secHead("settings-" + g.id, g.title.text, g.items.length) + `<div class="panel">${g.items.map(settingsItem).join("")}</div>`).join("") +
    settingsProjects(d.projects) + appsBody(sapps.data);
}

// The field in use keeps focus through a repaint: a poll or a pushed event redraws the tab.
const settingsFocus = () => {
  const a = document.activeElement;
  return a?.dataset?.sk ? [a.dataset.sk, a.dataset.sf] : null;
};

function settingsRender() {
  const el = $("settings");
  if (!el || st.tab !== "settings") return;
  const f = settingsFocus();
  const html = sset.data ? innerStrip("settings") + innerWrap("settings", "settings", settingsBody(sset.data)) + (sset.err ? errPanel(sset.err, { card: true }) : "")
    : innerStrip("settings") + readPanel(sset.err, "Reading the settings...");
  paint(el, html, sset.open);
  if (f) el.querySelector(`[data-sk="${f[0]}"][data-sf="${f[1]}"]`)?.focus();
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

// A project switch: busy for its write, then the page is read again; a refusal is shown above the table.
async function settingsProjectSet(key, field, value) {
  const [profile, name] = key.split("/");
  sset.busy = "p:" + key; sset.msg["p:"] = "";
  settingsRender();
  try { await post("/api/settings/project", { profile, name, field, value }); }
  catch (e) { sset.msg["p:"] = `${key} ${field}: ${e.message}`; }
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
  if (b.dataset.flip) appsFlip(b.dataset.flip, b.dataset.to);
  else if (b.dataset.set) settingsSend(b.dataset.set);
  else if (b.dataset.end) settingsAct(b.dataset.end, "/api/settings/end", b.dataset.from ? { key: b.dataset.end, from: Number(b.dataset.from) } : { key: b.dataset.end });
  else if (b.dataset.hist) settingsHistoryLoad(b.dataset.hist);
});

const pollSettings = poll("settings", settingsRefresh, SETTINGS_REFRESH_MS);
TABS.settings = {
  show() { settingsRender(); pollSettings(); },
  onEvent(ev) { if (st.tab === "settings" && (ev.kind === "settings" || ev.kind === "resync")) settingsRefresh(); },
};
