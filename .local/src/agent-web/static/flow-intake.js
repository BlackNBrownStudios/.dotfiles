"use strict";
// The intake link's panel on Flow (`#flow/gates`, queue.js draws it under the rail when intake is
// picked): every gate on new agent rows and what went through them. First the last hours of the
// intake record (/api/log/intake/hours, hub_core::intake_trace::hours): per hour what came in, what
// the gate admitted and turned away, and what was started and finished. Then the daily cap and the
// admission window (the registry rows of /api/settings, edited as on Settings), and each board's
// intake and inbox switch. Today's cap counts are the intake link's own lines above (flow.rs
// `cap_lines`). The fleet-wide switch is the intake hold, the panel's own Hold button above.
// The writes are settings.js's (`settingsSend`, `settingsProjectSet`, ...); its render repaints this
// panel while Flow shows. Both reads happen only while the panel is picked (dashboards rule 10).

// An event that moves a line waits until the record goes quiet, then the hours are read once.
const INTAKE_EVENT_IDLE_MS = 5000;
const fin = { hours: null, err: null, timer: null };

// The hour's start as the browser's clock reads it (a zone off by half an hour shows :30).
const intakeHourOf = (at) => { const d = new Date(at * 1000); return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`; };

// Newest hour first; the head row sums the hours shown.
function intakeHours() {
  if (!fin.hours) return readPanel(fin.err, "Reading the intake record...");
  const cols = ["came_in", "admitted", "refused", "started", "done"];
  const sum = Object.fromEntries(cols.map((c) => [c, fin.hours.hours.reduce((n, h) => n + h[c], 0)]));
  const cell = (h, c) => `<td class="n${c === "refused" && h[c] ? " warn" : h[c] ? "" : " muted"}">${h[c]}</td>`;
  const rows = fin.hours.hours.map((h) => `<tr><td class="n">${intakeHourOf(h.at)}</td>${cols.map((c) => cell(h, c)).join("")}</tr>`).join("");
  const n = fin.hours.hours.length;
  return stalePanel(fin.err) + secHead("", `Last ${n} hours`, `${sum.came_in} in, ${sum.done} done`, sum.refused ? "warn" : "", "h3") +
    tblPanel(`<tr><th data-role="lead">hour</th><th title="new lines: captured in the outbox or filed as a row">came in</th>` +
    `<th title="new agent rows the gate let onto a board">admitted</th><th title="turned away by a board's daily cap or its pause">refused</th>` +
    `<th title="dispatch started a session on it">started</th><th title="its row done or its PR merged">done</th></tr>`, rows, "", {
      lead: errPanels(fin.hours.errors),
      tail: `<div class="muted fold">Each line counts once per column, in the hour it first did that. Every line: <a href="${hrefTo("section", "log/intake")}">Log, Intake</a>.</div>`,
    });
}

// The boards' table: its view keys carry this prefix (gbq, gbs, ...) in the URL and in /api/settings
// (settings.rs INTAKE_PRE). settings.js's read draws it; this keeps its view and its repaint.
const GATES_PRE = "gb";
const GATES_COLS = { project: ["project", "n"], intake: ["intake", "", true], inbox: ["inbox", "", true] };
const gatesT = tblTab({
  tab: "flow", id: "flow-gb", el: "flow", pre: GATES_PRE, hint: "search, or intake:paused", refresh: () => settingsRefresh(),
  table: () => sset.data?.projects.intake?.table, open: () => sset.open, wrap: (h) => `<div data-tbl="${GATES_PRE}">${h}</div>`,
  body: () => gatesBody(sset.data.projects.intake), render: () => settingsRender(),
});

// Each board's own intake and inbox switch: paused takes no new agent row, only your own words;
// inbox off leaves its inbox lines waiting for inbox-triage.
function gatesBody(t) {
  if (!t.rows.length) return tblEmpty(t.table, "No board is set up.", "panel muted");
  const rows = t.rows.map((r) => `<tr><td class="n">${esc(`${r.profile}/${r.name}`)}</td>` +
    settingsToggle(r, "intake", ["open", "paused"]) + settingsToggle(r, "inbox", ["on", "off"]) + "</tr>");
  return tblPanel(tblHead(t.table, GATES_COLS), rows);
}

function intakeProjects(d) {
  const g = d.projects;
  if (g.error) return errPanel(g.error, { card: true });
  return errPanel(sset.msg["p:intake"], { id: "set-msg-intake-projects" }) + gatesT.html() +
    `<div class="muted fold">Intake and inbox are tags on the project's page (<code>#intake/paused</code>, <code>#inbox/off</code>); <code>notes projects --switches</code> lists them; the intake link's lines above count today's rows (<code>notes ingest cap</code>).</div>`;
}

// The cap and window rows, then the boards.
function intakeGates(d) {
  const items = d.groups.filter((g) => g.inner === "intake").flatMap((g) => g.items);
  const caps = items.map((i) => settingsItem(i, "")).join("");
  return secHead("", "Gates", d.projects.error ? null : `${d.projects.intake.table.total} boards`, "", "h3") +
    `<div class="panel">${caps}</div>` + intakeProjects(d);
}

function intakeInner() {
  const gates = !sset.data ? readPanel(sset.err, "Reading the settings...")
    : stalePanel(sset.err) + (sset.data.error ? errPanel(sset.data.error, { card: true }) : intakeGates(sset.data));
  return intakeHours() + gates;
}

// settings.js's render calls this while Flow shows: the panel repaints in place.
// The field in use keeps focus through the repaint, as on Settings.
function intakePaint() {
  const el = $("q-gates");
  if (!el || gatesT.repaint()) return;
  const f = settingsFocus();
  paint(el, intakeInner(), sset.open);
  if (f) el.querySelector(f[0])?.focus();
}

const intakeHoursRead = coalesce(async () => {
  try { fin.hours = await api("/api/log/intake/hours"); fin.err = null; } catch (e) { fin.err = e.message; }
  intakePaint();
});

// queue.js calls these: html under the rail, show when intake is picked (both reads now), onEvent on
// the kinds that move a line or a setting.
const INTAKE = {
  html: () => `<div id="q-gates">${intakeInner()}</div>`,
  show() {
    settingsOnFlow();
    settingsRefresh();
    intakeHoursRead();
  },
  onEvent(ev) {
    if (ev.kind === "settings" || ev.kind === "resync") settingsRefresh();
    if (ev.kind !== "outbox" && ev.kind !== "resync") return;
    // A panel left meanwhile reads nothing.
    clearTimeout(fin.timer);
    fin.timer = setTimeout(() => { if (qIntakeShown()) intakeHoursRead(); }, INTAKE_EVENT_IDLE_MS);
  },
};
