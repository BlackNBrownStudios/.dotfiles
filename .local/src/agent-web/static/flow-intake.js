"use strict";
// The intake link's panel on Flow (`#flow/gates`, queue.js draws it under the rail when intake is
// picked): every gate on new agent rows and what went through them. First the last hours of the
// intake record (/api/log/intake/hours, hub_core::intake_trace::hours): per hour what came in, what
// the gate admitted and turned away, and what was started and finished. Then the daily cap and the
// admission window (the registry rows of /api/settings, edited as on Settings), with today's counts
// (`notes ingest cap`), and each board's intake and inbox switch beside the rows its cap admitted and
// refused today. The fleet-wide switch is the intake hold, the panel's own Hold button above.
// The writes are settings.js's (`settingsSend`, `settingsProjectSet`, ...); its render repaints this
// panel while Flow shows. Both reads happen only while the panel is picked (dashboards rule 10).

// An event that moves a line waits until the record goes quiet, then the hours are read once.
const INTAKE_EVENT_IDLE_MS = 5000;
const fin = { hours: null, err: null, built: false, timer: null };

const intakeCounts = (n) => `${n.admitted} admitted, ${n.refused} refused`;
// The hour's start as the browser's clock reads it (a zone off by half an hour shows :30).
const intakeHourOf = (at) => { const d = new Date(at * 1000); return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`; };

// Newest hour first; the head row sums the hours shown.
function intakeHours() {
  if (fin.err) return errPanel(fin.err, { card: true });
  if (!fin.hours) return readPanel(null, "Reading the intake record...");
  const cols = ["came_in", "admitted", "refused", "started", "done"];
  const sum = Object.fromEntries(cols.map((c) => [c, fin.hours.hours.reduce((n, h) => n + h[c], 0)]));
  const cell = (h, c) => `<td class="n${c === "refused" && h[c] ? " warn" : h[c] ? "" : " muted"}">${h[c]}</td>`;
  const rows = fin.hours.hours.map((h) => `<tr><td class="n">${intakeHourOf(h.at)}</td>${cols.map((c) => cell(h, c)).join("")}</tr>`).join("");
  const n = fin.hours.hours.length;
  return secHead("", `Last ${n} hours`, `${sum.came_in} in, ${sum.done} done`, sum.refused ? "warn" : "", "h3") +
    tblPanel(`<tr><th data-role="lead">hour</th><th title="new lines: captured in the outbox or filed as a row">came in</th>` +
    `<th title="new agent rows the gate let onto a board">admitted</th><th title="turned away by a board's daily cap or its pause">refused</th>` +
    `<th title="dispatch started a session on it">started</th><th title="its row done or its PR merged">done</th></tr>`, rows, "", {
      lead: (fin.hours.errors || []).map((e) => errPanel(e)).join(""),
      tail: `<div class="muted fold">Each line counts once per column, in the hour it first did that. Every line: <a href="${hrefTo("section", "log/intake")}">Log, Intake</a>.</div>`,
    });
}

// Each board's own intake and inbox switch beside the rows its cap admitted and refused today.
function intakeProjects(d, ik) {
  const g = d.projects;
  if (g.error) return errPanel(g.error, { card: true });
  const by = new Map((ik.rows || []).map((r) => [r.project, r]));
  const rows = g.rows.map((r) => {
    const n = by.get(r.name) || { admitted: 0, refused: 0 };
    return `<tr><td class="n">${esc(`${r.profile}/${r.name}`)}</td>` +
      settingsToggle(r, "intake", ["open", "paused"]) +
      settingsToggle(r, "inbox", ["on", "off"]) +
      `<td class="n">${n.admitted}</td><td class="n${n.refused ? " warn" : ""}">${n.refused}</td></tr>`;
  }).join("");
  return tblPanel(`<tr><th data-role="lead">project</th>` +
    `<th data-named title="paused: the board takes no new agent row, only your own words">intake</th>` +
    `<th data-named title="off: inbox-triage leaves its inbox lines waiting">inbox</th>` +
    `<th title="new agent rows its cap admitted today">admitted</th><th title="new agent rows its cap or its pause refused today">refused</th></tr>`, rows, "", {
    lead: errPanel(sset.msg["p:intake"], { id: "set-msg-intake-projects" }),
    tail: `<div class="muted fold">Intake and inbox are tags on the project's page (<code>#intake/paused</code>, <code>#inbox/off</code>); <code>notes projects --switches</code> lists them and <code>notes ingest cap</code> counts the rows.</div>`,
  });
}

// The cap and window rows, today's counts on the cap, then the boards.
function intakeGates(d) {
  const ik = d.intake || { error: null, rows: [], admitted: 0, refused: 0 };
  const items = d.groups.filter((g) => g.inner === "intake").flatMap((g) => g.items);
  const caps = items.map((i) => settingsItem(i, i.key === "intake.daily_cap" && !ik.error ? ` <span class="muted">today ${esc(intakeCounts(ik))}</span>` : "")).join("");
  const today = ik.error ? `<div class="set-row"><span class="bad">${NOT_READ}: today's counts: ${esc(ik.error)}</span></div>` : "";
  return secHead("", "Gates", d.projects.error ? null : `${d.projects.rows.length} boards`, "", "h3") +
    `<div class="panel">${today}${caps}</div>` + intakeProjects(d, ik);
}

function intakeInner() {
  const gates = !sset.data ? readPanel(sset.err, "Reading the settings...")
    : (sset.data.error ? errPanel(sset.data.error, { card: true }) : intakeGates(sset.data)) + (sset.err ? errPanel(sset.err, { card: true }) : "");
  return intakeHours() + gates;
}

// settings.js's render calls this while Flow shows: the panel repaints in place.
// The field in use keeps focus through the repaint, as on Settings.
function intakePaint() {
  const el = $("q-gates");
  if (!el) return;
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
    if (!fin.built) {
      fin.built = true;
      $("flow").addEventListener("input", settingsOnEdit);
      $("flow").addEventListener("change", settingsOnEdit);
      $("flow").addEventListener("click", settingsOnClick);
    }
    settingsRefresh();
    intakeHoursRead();
  },
  onEvent(ev) {
    if (ev.kind === "settings" || ev.kind === "resync") settingsRefresh();
    if (ev.kind !== "outbox" && ev.kind !== "resync") return;
    // Today's counts move with the hours, so both are read; a panel left meanwhile reads neither.
    clearTimeout(fin.timer);
    fin.timer = setTimeout(() => { if (qIntakeShown()) { settingsRefresh(); intakeHoursRead(); } }, INTAKE_EVENT_IDLE_MS);
  },
};
