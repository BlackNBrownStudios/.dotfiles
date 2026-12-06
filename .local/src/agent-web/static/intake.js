"use strict";
// Log's Intake trace: every line the chain event log saw and each step it took, from the inbox
// through triage, the gate (admitted, or refused and why), its board row, dispatch, queue item,
// session and PR, the refused ones first (hub_core::intake_trace, served by /api/log/intake). It
// is read-only: the record is `notes ingest`'s; reviewing and applying triage's answers is the Intake
// panel under Daily's outbox (triage.js).
// `idays` in Log's URL is the window.

const INTAKE_WINDOWS = [["", "2d"], ["7", "7d"]];
const INTAKE_COLS = { when: ["when", "n"], state: ["state"], reached: ["reached"], project: ["project"], line: ["line"] };
const INTAKE_COLOR = { refused: "var(--b-needs)", left: "var(--b-stalled)", waiting: "var(--b-stalled)", landed: "var(--b-done)", done: "var(--b-done)", dropped: "var(--b-parked)", filed: "var(--b-chat)" };
const INTAKE_STEP = { bad: "var(--b-needs)", warn: "var(--b-stalled)", ok: "var(--b-done)" };

const intakeDays = () => new URLSearchParams(st.views.log || "").get("idays") || "";

const intakeTab = tblTab({
  tab: "log", id: "intake", el: "log-intake", pre: "i", api: "/api/log/intake", wait: "Loading.",
  shown: () => logShows("intake"),
  hint: "search, or state:refused project:notes reached:gate",
  params: (p) => { if (intakeDays()) p.set("idays", intakeDays()); },
  days: () => ({ key: "days", on: intakeDays(), windows: INTAKE_WINDOWS }),
  head: (t) => intakeHead(t), body: (t) => intakeBody(t.data),
});

// One step as a chip: its phase, what happened, and (when the record says) why on hover. A step
// the record repeats shows its count, and a link goes to the record it names.
function intakeStep(s) {
  const word = `${s.phase}: ${s.word}${s.n > 1 ? ` x${s.n}` : ""}`;
  const why = [s.why, s.by && `by ${s.by}`, s.n > 1 && `${stamp(s.at)} to ${stamp(s.last)}`].filter(Boolean).join(" - ");
  const chip = `<span class="chip sm" style="--c:${INTAKE_STEP[s.tone] || "var(--b-chat)"}" title="${esc(why)}">${esc(word)}</span>`;
  return s.link ? `<a href="${esc(s.link)}">${chip}</a>` : chip;
}

const intakeRow = (r) => `<tr><td class="n" title="${esc(new Date(r.when * 1e3).toISOString())}">${stamp(r.when)}</td>` +
  `<td><span class="chip sm" style="--c:${INTAKE_COLOR[r.state] || "var(--b-working)"}">${esc(r.state)}</span></td>` +
  `<td>${esc(r.reached)}</td><td>${esc(r.project)}</td>` +
  `<td class="wrap">${((w) => clamp2(esc(w), w))(r.line)}` +
  (r.stopped ? `<div class="muted">stopped: ${esc(r.stopped)}</div>` : "") +
  `<div class="trail">${r.steps.map(intakeStep).join(" ")}</div></td></tr>`;

function intakeHead(t) {
  return [t.err, ...t.data.errors.map((e) => `unread: ${e}`)].filter(Boolean).map((e) => errPanel(e, { card: true })).join("");
}

function intakeBody(d) {
  return d.rows.length
    ? `<div class="panel scroll"><table class="tbl">${tblHead(d.table, INTAKE_COLS)}${d.rows.map(intakeRow).join("")}</table></div>`
    : `<div class="empty">${d.table.total ? "No line matches." : "No line came in during the window."}</div>`;
}

// The chain event log is the watcher's `outbox` kind.
const intakeFeed = pushed("log", ["outbox"], intakeTab.refresh, () => logShows("intake"));
LOG_PARTS.push({
  sec: "intake",
  show() {
    // A link or Back changed the view since the last read: read it again.
    intakeTab.render();
    intakeFeed.show(!intakeTab.data || intakeTab.moved());
  },
  onEvent: intakeFeed.onEvent,
});
