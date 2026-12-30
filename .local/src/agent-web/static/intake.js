"use strict";
// Flow's intake link: its panel under the rail (`#flow/gates`, queue.js draws it while the link is
// picked) and the trace under that panel (`#flow/intake`).
// The panel is described once (hub_core::flow::gates, drawn by hub-tui too): the last hours of the
// intake record (/api/log/intake/hours), then the gates on new agent rows, the registry rows of
// /api/settings (the Settings tab's own rows, edited as there, where the description's
// `settings-group` control stands) and each board's intake and inbox switch (/api/settings/projects,
// the `gate-intake` and `gate-inbox` controls). Its writes are settings.js's (`settingsSend`,
// `settingsProjectSet`); its render repaints this panel while Flow shows. Both reads happen only
// while the panel is picked (dashboards rule 10). Each board's own switch is the only intake switch;
// none is fleet-wide.
// The trace: every line the
// chain event log saw and each step it took, from the inbox through triage, the gate (admitted, or
// refused and why), its board row, dispatch, queue item, session and PR, the refused ones first
// (hub_core::intake_trace, served by /api/log/intake). It is read-only: the record is `notes
// ingest`'s; reviewing and applying triage's answers is the inbox panel (`#flow/inbox`, triage.js).
// Its view keys carry `it` (triage's table holds `i`), and `itdays` in Flow's URL is the window.

const INTAKE_WINDOWS = [["", "2d"], ["7", "7d"]];
const INTAKE_COLS = { when: ["when", "n"], state: ["state"], reached: ["reached"], project: ["project"], line: ["line"] };
const INTAKE_COLOR = { refused: "var(--b-needs)", left: "var(--b-stalled)", landed: "var(--b-done)", done: "var(--b-done)", dropped: "var(--b-parked)", filed: "var(--b-chat)" };
const INTAKE_STEP = { bad: "var(--b-needs)", warn: "var(--b-stalled)", ok: "var(--b-done)" };

const INTAKE_TRACE_PRE = "it";
const intakeDays = () => new URLSearchParams(st.views.flow || "").get(INTAKE_TRACE_PRE + "days") || "";

const intakeTab = tblTab({
  tab: "flow", id: "fit", el: "q-intake", on: "flow", pre: INTAKE_TRACE_PRE, api: INTAKE_TRACE_API, wait: "Loading.",
  shown: () => qIntakeShown() && !!$("q-intake"),
  hint: "search, or state:refused project:notes reached:gate",
  params: (p) => { if (intakeDays()) p.set(INTAKE_TRACE_PRE + "days", intakeDays()); },
  days: () => ({ key: "days", on: intakeDays(), windows: INTAKE_WINDOWS }),
  wrap: (h) => `<div data-tbl="${INTAKE_TRACE_PRE}">${h}</div>`,
  head: (t) => intakeHead(t), body: (t) => intakeBody(t.data),
});
// The trace as the panel draws it before its first read lands, or once a read failed with none kept.
const intakeTrace = () => (intakeTab.data?.table ? intakeTab.html() : intakeTab.err ? errPanel(intakeTab.err, { card: true }) : `<div class="empty">Reading the intake record...</div>`);

// One step as a chip: its phase, what happened, and (when the record says) why on hover. A step
// the record repeats shows its count, and a link goes to the record it names.
function intakeStep(s) {
  const word = `${s.phase}: ${shownFull(s.word)}${s.n > 1 ? ` x${s.n}` : ""}`;
  const why = [shownFull(s.why), s.by && `by ${s.by}`, s.n > 1 && `${stamp(s.at)} to ${stamp(s.last)}`].filter(Boolean).join(" - ");
  const chip = `<span class="chip sm" style="--c:${INTAKE_STEP[s.tone] || "var(--b-chat)"}" title="${esc(why)}">${esc(word)}</span>`;
  return s.link ? `<a href="${esc(s.link)}">${chip}</a>` : chip;
}

const intakeRow = (r) => `<tr><td class="n" title="${esc(new Date(r.when * 1e3).toISOString())}">${stamp(r.when)}</td>` +
  `<td><span class="chip sm" style="--c:${INTAKE_COLOR[r.state] || "var(--b-working)"}">${esc(r.state)}</span></td>` +
  `<td>${esc(r.reached)}</td><td>${esc(r.project)}</td>` +
  `<td class="wrap">${clamp2(esc(r.line.text), shownFull(r.line))}` +
  (shownFull(r.stopped) ? `<div class="muted">stopped: ${esc(shownFull(r.stopped))}</div>` : "") +
  `<div class="trail">${r.steps.map(intakeStep).join(" ")}</div></td></tr>`;

function intakeHead(t) {
  return secHead("intake", "Every line", tblCount(t.data.table), "", "h3") + errPanels(t.data.errors.map((e) => `unread: ${errText(e)}`));
}

function intakeBody(d) {
  return d.rows.length
    ? tblPanel(tblHead(d.table, INTAKE_COLS), d.rows.map(intakeRow))
    : `<div class="empty">${d.table.total ? "No line matches." : "No line came in during the window."}</div>`;
}

// ---- the panel above the trace ----

// An event that moves a line waits until the record goes quiet, then the hours are read once.
const INTAKE_EVENT_IDLE_MS = 5000;
const fin = { hours: null, err: null, timer: null };

const gatesSec = () => sset.projects?.intake?.page?.[0];
const gatesTable = () => gatesSec()?.parts.find((p) => p.kind === "table");

// The boards' table (prefix GATES_PRE, declared in settings.js beside the read that sends it).
// settings.js's read sends its view; the description holds its rows.
const gatesT = tblTab({
  tab: "flow", id: "flow-gb", el: "flow", pre: GATES_PRE, hint: "search, or intake:paused", refresh: () => settingsRefresh(),
  table: () => { const t = gatesTable(); return t && viewSummary(t); }, open: () => sset.open, wrap: (h) => `<div data-tbl="${GATES_PRE}">${h}</div>`,
  body: () => viewRows(gatesTable()), render: () => settingsRender(),
});
VIEW_TABS.set(gatesT.id, gatesT);

// A section under the rail: its head as a sub-head, then its parts.
const intakeSec = (s) => secHead("", shownFull(s.head.name), s.head.count, viewLevel(s.head), "h3") + viewParts(s.parts);

// The registry rows of the `inner` panel, as Settings draws them, each group's rows in one table.
const REGISTRY_CTL = "settings-group";
VIEW_CTL[REGISTRY_CTL] = (c) => {
  const d = sset.data;
  if (!d) return readPanel(sset.err, "Reading the settings...");
  if (d.error) return stalePanel(sset.err) + errPanel(errText(d.error), { card: true });
  const items = d.groups.filter((g) => g.inner === c.target).flatMap((g) => g.items);
  return stalePanel(sset.err) + setTable(items, settingsRowOpts());
};

// A board's switch: paused takes no new agent row, only your own words; inbox off leaves its inbox
// lines waiting for inbox-triage. The click commits `flip.to`, as settings.js's settingsProjectSet writes it.
const gateSwitch = (field, [on, off], [turnOn, turnOff]) => (c) => {
  const c2 = setProj({ profile: c.target.split("/")[0], name: c.target.split("/").slice(1).join("/") }, field);
  const to = c.flip.to ? on : off;
  return ` <button class="btn sm" ${c2.a(to)} title="${esc(field)}: click for ${esc(to)}"${c2.pend(to)}>${c.flip.to ? turnOn : turnOff}</button>`;
};
VIEW_CTL["gate-intake"] = gateSwitch("intake", ["open", "paused"], ["Open", "Pause"]);
VIEW_CTL["gate-inbox"] = gateSwitch("inbox", ["on", "off"], ["Turn on", "Turn off"]);

function intakeHours() {
  const s = fin.hours?.page?.[0];
  return s ? stalePanel(fin.err) + intakeSec(s) : readPanel(fin.err, "Reading the intake record...");
}

function intakeGates() {
  const s = gatesSec();
  // A refused switch click leaves its words here, as settingsProjectSet writes them.
  if (s) return errPanel(sset.msg["p:intake"], { id: "set-msg-intake-projects" }) + intakeSec(s);
  // The projects read failed or is not back: the registry rows come from /api/settings, so they stay.
  return secHead("", "Gates", null, "", "h3") + VIEW_CTL[REGISTRY_CTL]({ target: "intake" }) + readPanel(sset.projectsErr, "Reading the projects...");
}

const intakeInner = () => intakeHours() + intakeGates();

// settings.js's render calls this while Flow shows: the panel repaints in place.
// The field in use keeps focus through the repaint, as on Settings.
function intakePaint() {
  const el = $("q-gates");
  if (!el || gatesT.repaint()) return;
  const f = settingsFocus();
  paint(el, intakeInner(), sset.open);
  if (f) el.querySelector(f[0])?.focus();
}

// The hours and the trace read again; Flow's reads (queue.js flowQ) take the answers and paint them.
const intakeHoursRead = () => {
  queryStale(["/api/log/intake/hours", INTAKE_TRACE_API]);
  return flowQ.read();
};

// queue.js calls these: html under the rail (Flow's reads read the hours and the settings), onEvent
// on the kinds that move a line (a read once quiet).
const INTAKE = {
  html: () => `<div id="q-gates">${intakeInner()}</div><div id="q-intake">${intakeTrace()}</div>`,
  onEvent(ev) {
    if (ev.kind !== "outbox") return;
    // A panel left meanwhile reads nothing.
    clearTimeout(fin.timer);
    fin.timer = setTimeout(() => { if (qIntakeShown()) intakeHoursRead(); }, INTAKE_EVENT_IDLE_MS);
  },
};
