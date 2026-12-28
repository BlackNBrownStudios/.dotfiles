"use strict";
// The one setting row (plan wher-is-my-human-tidy-charm): a registry key (hub_core::settings_page
// Item) as one table row, the same on every surface that sets one (Settings' Fleet and Bars tables,
// Flow's intake and dispatch panels). Its cells follow hub_core::settings_rows::SettingRow's columns:
// the label over its description (ui.md rule 9), its section on the Fleet and Bars tables, the value
// (the typed input, how long it lasts, Set and End), its source, who set it and since when. A locked
// row draws the same cells with a locked pill and no input. A click on the label opens the row's detail
// under it: default, range, readers, scope, who sets it, Promote, and each window of its schedule
// with its own End. This file only draws; the writes and the one delegated input and click handler
// per container, keyed by `data-sk`, are settings.js's.
// A row that is not a registry key (a project's switches, a hold, a watch, the machine mode, the
// lease) is the same row through `setRowOf`, and its controls that post on their own click or pick
// (ui.md rule 7) are drawn here too: `setToggle`, `setSeg`, `setPick`.

// Spans a setting may last from now, in seconds; "" is a standing override and "until" opens the from and until fields.
const SETTINGS_LASTS = [["", "until I end it"], ["3600", "1 hour"], ["14400", "4 hours"], ["86400", "1 day"], ["259200", "3 days"], ["604800", "7 days"], ["until", "from and until..."]];
// A source's pill hue; the default has none.
const SETTINGS_SOURCE = { override: "ok", window: "warn", unreadable: "bad", default: "" };
// Who may set a key, as its registry row says (settings.md, "Who may set a key").
const SETTINGS_WHO = { human: "the human, here: the CLI refuses an agent session", any: "anyone: this page, the CLI or an agent session" };
// A panel's fixed head over setRow's cells with no section (Flow's panels): SettingRow's columns, roles and labels.
const SETROW_COLS = 5;
const SETROW_HEAD = `<tr><th data-role="lead">setting</th><th data-role="glance" data-named>value</th><th data-role="glance">source</th><th data-named>by</th><th data-named>since</th></tr>`;

const setrowZone = () => { try { return Intl.DateTimeFormat().resolvedOptions().timeZone || ""; } catch { return ""; } };

// The typed input: a number in its range, a two-state switch as one button that reads the draft and
// picks the other (ui.md rule 7), an enum pick, a list or a model id as text.
function setrowInput(it, f, k) {
  const attr = (n) => `data-sk="${k}" data-sf="${n}"`;
  if (it.kind === "bool") {
    const other = f.value === "true" ? "false" : "true", off = f.value !== String(it.default);
    return `<button type="button" class="btn sm" ${attr("value")} data-sv="${other}" title="${esc(f.value)}: click for ${other}">${off ? `<span class="warn">${esc(f.value)}</span>` : esc(f.value)}</button>`;
  }
  if (it.kind === "enum") return `<select ${attr("value")}>${it.values.map((v) => `<option${f.value === v ? " selected" : ""}>${esc(v)}</option>`).join("")}</select>`;
  if (it.kind === "int" || it.kind === "float") {
    const min = it.min != null ? ` min="${it.min}"` : "", max = it.max != null ? ` max="${it.max}"` : "";
    return `<input type="number"${min}${max} step="${it.kind === "int" ? 1 : "any"}" ${attr("value")} value="${esc(f.value)}">`;
  }
  return `<input type="text" ${attr("value")} value="${esc(f.value)}" placeholder="${it.kind === "model" ? "claude-opus-5-5" : "comma-separated"}">`;
}

// How long it lasts; from-until shows its two fields (the browser's clock) beside the pick.
function setrowFor(f, k) {
  const attr = (n) => `data-sk="${k}" data-sf="${n}"`;
  const pick = `<select ${attr("lasts")} aria-label="lasts">${SETTINGS_LASTS.map(([v, l]) => `<option value="${v}"${f.lasts === v ? " selected" : ""}>${l}</option>`).join("")}</select>`;
  return f.lasts !== "until" ? pick : pick +
    ` <label class="muted">from <input type="datetime-local" ${attr("from")} value="${esc(f.from)}"></label>` +
    ` <label class="muted">until <input type="datetime-local" ${attr("until")} value="${esc(f.until)}"></label>`;
}

// End ends what is in force: the window by its start, else the standing override.
function setrowEnd(it) {
  if (it.source !== "override" && it.source !== "window") return "";
  const r = it.schedule.find((s) => s.state === "In force" && s.can_end);
  return ` <button type="button" class="btn sm" data-end="${esc(it.key)}"${r?.start != null ? ` data-from="${r.start}"` : ""}${setPend(it.key, `end:${r?.start ?? ""}`)}>End</button>`;
}

// Where the value in force came from: its pill, over the window's end when a window holds it.
function setrowSource(it) {
  if (it.kind === "locked") return statePill("locked");
  const pill = statePill(it.source, SETTINGS_SOURCE[it.source] || "");
  if (it.source !== "window") return pill;
  const t = shownFull(it.source_text);
  return rec2(pill, t, esc(t), t);
}

// The text an opened row opens with: the one-line description, then the longer detail when the registry has one.
const setrowText = (it, s = shownFull(it.description), d = shownFull(it.detail)) => (s ? `<div>${esc(s)}</div>` : "") + (d ? `<div>${esc(d)}</div>` : "");

// The detail under an opened row: the description, its detail and why its default is what it is (settings why),
// the facts, Promote, the time hint, and the schedule, a window a line.
function setrowDetail(it, o) {
  const k = esc(it.key);
  if (it.kind === "locked") {
    return setrowText(it) +
      kvLine("Why locked", esc(shownFull(it.reason))) + kvLine("Changed by", `a PR to <code>${esc(it.file)}</code>`) + kvLine("Rule", `<code>${esc(it.rule)}</code>`) +
      kvLine("Read by", esc(it.reader)) + kvLine("Scope", esc(it.scope));
  }
  const said = o.said?.[it.key];
  const promote = it.source === "override"
    ? kvLine("Make it the default", `<button type="button" class="btn sm" data-promote="${k}"${setPend(it.key, "promote")}>Promote</button> opens the PR (one per repo that holds its default: its conf, or its registry row and the fixture), and the override ends once the last merges`) +
      (said ? `<div class="muted wrap">${esc(said)}</div>` : "") : "";
  const zone = setrowZone(), days = o.maxDays;
  const sched = it.schedule.map((r) => {
    const end = r.can_end ? ` <button type="button" class="btn sm" data-end="${k}"${r.start != null ? ` data-from="${r.start}"` : ""}${setPend(it.key, `end:${r.start ?? ""}`)}>End</button>` : "";
    const when = r.from === "-" ? "" : r.until === "-" ? ` from ${esc(r.from)}` : ` from ${esc(r.from)} until ${esc(r.until)}`;
    return `<div class="cline"><b>${esc(r.value)}</b>${when}, by ${esc(r.by)} ${statePill(r.state, r.state === "In force" ? "ok" : "")}${end}</div>`;
  }).join("");
  const why = shownFull(it.why);
  return setrowText(it) +
    kvLine("Why", why ? `<span class="why">${esc(why)}</span>` : "") +
    (it.note?.text ? `<div class="${levelClass(it.level)}">${esc(shownFull(it.note))}</div>` : "") +
    kvLine("Default", esc(it.default_text)) + kvLine("Range", esc(shownFull(it.range))) + kvLine("Read by", esc(it.reader)) + kvLine("Scope", esc(it.scope)) +
    (it.who ? kvLine("Who sets it", esc(SETTINGS_WHO[it.who] || it.who) + (it.rule ? ` (rule <code>${esc(it.rule)}</code>)` : "")) : "") +
    promote + kvLine("Schedule", sched) +
    `<div class="muted">Times are on this browser's clock${zone ? ` (${esc(zone)})` : ""}.${days ? ` A window is at most ${days} days.` : ""}</div>`;
}

// One setting as its row, then its detail when opened and its last refusal when there is one. In `o`:
// open (key -> true), draft(it) (the input's value and span), msg (key -> refusal), said (key -> what
// Promote printed), maxDays (the longest window), section (draw the row's section cell: the Fleet and
// Bars tables). A write's controls are settings.js's setPend: the clicked one spins and the key's
// others are off until it answers.
function setRow(it, o) {
  const k = esc(it.key), open = !!o.open?.[it.key], span = SETROW_COLS + (o.section ? 1 : 0);
  const pills = (it.kind === "locked" ? "" : (it.stale ? ` ${statePill("stale", "warn")}` : "") + (it.who === "human" ? ` ${statePill("human")}` : ""));
  const name = shownFull(it.label);
  const label = `<button type="button" class="slab" data-so="${k}" aria-expanded="${open}" title="${k}">${esc(name)}</button>${pills}`;
  const desc = shownFull(it.description) || it.key;
  const lead = `<td>${rec2(label, name, esc(desc), shownFull(it.detail) || desc)}</td>`;
  const section = o.section ? `<td class="muted">${esc(shownFull(it.section) || "-")}</td>` : "";
  const value = it.kind === "locked" ? `<td class="muted">set by a PR, not here</td>` : (() => {
    const f = o.draft(it);
    // A draft off the value in force (typed, not yet Set, or refused) says what is in force under it.
    const held = f.value !== (it.value_text === "-" ? "" : it.value_text) ? `<div class="c1 muted">in force: ${esc(it.value_text)}</div>` : "";
    return `<td><div class="set-row">${setrowInput(it, f, k)}${setrowFor(f, k)}` +
      `<span><button type="button" class="btn sm" data-set="${k}"${setPend(it.key, "set")}>Set</button>${setrowEnd(it)}</span></div>${held}</td>`;
  })();
  const muted = (v) => `<td class="muted">${esc(v || "-")}</td>`;
  const row = `<tr class="setrow${it.level === "bad" ? " bad" : ""}" data-key="${k}">${lead}${section}${value}<td>${setrowSource(it)}</td>${muted(it.by)}${muted(it.since)}</tr>`;
  const detail = open ? `<tr class="wdet"><td colspan="${span}"><div class="sdet">${setrowDetail(it, o)}</div></td></tr>` : "";
  const msg = o.msg?.[it.key] ? `<tr class="wdet"><td colspan="${span}">${errPanel(o.msg[it.key], { id: `set-msg-${k}` })}</td></tr>` : "";
  return row + detail + msg;
}

// A fixed list of setting rows under its head, with no view to change: Flow's intake and dispatch keys, or Switches' machine mode and lease.
const setPanel = (head, rows) => tblPanel(head, rows, "setrows");
// A Flow panel's settings as one table of rows.
const setTable = (items, o) => setPanel(SETROW_HEAD, items.map((it) => setRow(it, o)));

// A row of a settings surface that is not a registry key: the same row class and key, its lead the
// name over a muted line when it has one (ui.md rule 9), then its cells, each html or { html, cls }.
function setRowOf(key, label, sub, cells, cls = "") {
  const lead = sub ? rec2(esc(label), label, esc(sub), sub) : `<div class="c1" title="${esc(label)}">${esc(label)}</div>`;
  const td = (c) => (typeof c === "string" ? `<td>${c}</td>` : `<td${c.cls ? ` class="${c.cls}"` : ""}>${c.html}</td>`);
  return `<tr class="setrow${cls ? ` ${cls}` : ""}" data-key="${esc(key)}"><td>${lead}</td>${cells.map(td).join("")}</tr>`;
}

// The controls that post on their own click or pick. In `c`: a(v), the control's data attributes for
// the value it posts (none for a pick, whose value is its own); pend(v), its pendingAttrs.
// A two-state switch: one button whose label is the state in force, marked off its default `on`; a click posts the other.
function setToggle(v, [on, off], c, name) {
  const to = v === on ? off : on;
  return `<button class="btn sm" ${c.a(to)} title="${esc(name)} ${esc(v)}: click for ${esc(to)}"${c.pend()}>${v === on ? esc(v) : `<span class="warn">${esc(v)}</span>`}</button>`;
}
// A pick of three or more as a segmented group: the state in force pressed, and marked when it is not `def` (null: never).
function setSeg(v, words, c, label, def = words[0], cls = "seg") {
  const b = words.map((w) => `<button${w === v ? ' class="on"' : ""} ${c.a(w)} aria-pressed="${w === v}"${c.pend(w)}>` +
    (w === v && def != null && w !== def ? `<span class="warn">${esc(w)}</span>` : esc(w)) + `</button>`).join("");
  return `<div class="${cls}" role="group" aria-label="${esc(label)}">${b}</div>`;
}
// A pick as a select of [value, label] options, `v` selected; a change posts it.
const setPick = (v, opts, c) => `<select ${c.a()}${c.pend()}>${opts.map(([w, l]) => `<option value="${esc(w)}"${String(v) === w ? " selected" : ""}>${esc(l)}</option>`).join("")}</select>`;

// A project's switch on Flow's intake and dispatch tables: keyed by the project and field, its
// controls lock on the project (settings.js projPend), and settings.js's settingsProjectSet posts it.
function setProj(r, field) {
  const key = `${r.profile}/${r.name}`;
  return { a: (v) => `data-pp="${esc(key)}" data-pf="${field}"${v == null ? "" : ` data-pv="${esc(v)}"`}`, pend: (v) => projPend(key, field, v) };
}
// A project's row: its name over its profile, then the cells.
const setProjRow = (r, cells) => setRowOf(`p:${r.profile}/${r.name}`, r.name, r.profile, cells);
