"use strict";
// The intake trace, under the gates and hours of Flow's intake panel (`#flow/intake`,
// flow-intake.js draws it, queue.js's flowQ reads it while the panel is picked): every line the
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
