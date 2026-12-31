"use strict";
// Projects' Ladder inner tab (stages.md at a glance), over departments.js's Coverage: the Gate, Filer and Kinds lines, Projects by
// stage (/api/stages, each staged project against its target stage (next), failing first) and the
// Requirements of every stage (/api/stages/requirements, the doc's own table, read live). The rows
// and words are hub_core::stages', the ones the hub TUI draws. Each table keeps its own view keys
// (l and r prefixed) because the list keeps the plain ones. A project row opens its Stage page.

const L_COLS = { project: ["project"], type: ["type"], stage: ["stage"], next: ["next"], met: ["met", "n"], failing: ["failing", "n"], filed: ["filed", "n"] };
const R_COLS = { stage: ["stage"], applies: ["applies"], requirement: ["requirement"], check: ["check"], by: ["by"] };

const lShown = () => st.tab === "projects" && !pst.open && pTab() === "ladder";

// The gate, the filer and the kinds as state tiles under the head (ui.md rule 8): the state word
// in its level's hue, what it says under it, opening the page that explains it; no data is grey.
const lTile = (name, says, level, href) =>
  tile(name, esc(TONE_WORD[level] || NO_DATA), "var(--c-other)", esc(shownFull(says)), href, ["ok", "warn", "bad"].includes(level) ? level : "");

const ladst = tblTab({
  tab: "projects", id: "p-lad", el: "p-lstages", pre: "l", api: "/api/stages", hint: "search, or stage:dev type:game",
  shown: lShown, wait: "Reading the nightly stage pass...",
  got: (t) => pCountSet("ladder", t.data?.failing),
  head: (t) => pageHead("", "Ladder") + secHead("stages", "Projects by stage", tblCount(t.data.table), t.data.failing ? "bad" : null) +
    `<div class="kb-tiles roomy">${lTile(TILE_WORD.gate, t.data.gate_says, t.data.gate_level)}${lTile(TILE_WORD.filer, t.data.filer_says, t.data.filer_level, t.data.filer_href)}` +
    `${lTile(TILE_WORD.kinds, t.data.kinds_says, t.data.kinds_level)}</div><div class="cline">Read from <code>${esc(t.data.doc)}</code>.</div>`,
  body: (t) => lBody(t.data),
});

// A project: its check could not run (red, why on hover), or its target stage's counts. A not-yet row
// is a TODO, never a failure; a human row waits on a sign-off.
function lRow(r) {
  const next = shownFull(r.next);
  const why = r.error ? `<td class="n bad" title="${esc(shownFull(r.error))}">${NOT_READ}</td>` :
    `<td class="n${r.fail ? " bad" : ""}" title="${r.fail} failing, ${r.todo} not yet (TODO), ${r.human} human">${r.fail}${r.todo ? ` <span class="muted">${r.todo} todo</span>` : ""}</td>`;
  return `<tr class="jr" tabindex="0" data-open="${esc(r.profile + "/" + r.name)}" data-inner="stage">` +
    `<td>${rec2(esc(r.name), r.name, esc(r.profile), r.profile)}</td>` +
    `<td>${pDash(r.type)}</td><td>${pDash(r.stage)}</td><td>${pDash(next)}</td>` +
    `<td class="n" title="${r.met} of ${r.total} checked rows of ${esc(next)} pass">${pDash(shownFull(r.met_says))}</td>${why}` +
    `<td class="n" title="filed by the nightly pass: open/closed">${pDash(shownFull(r.filed_says))}</td></tr>`;
}

function lBody(d) {
  const t = d.table;
  if (d.rows.length) return tblPanel(tblHead(t, L_COLS), d.rows.map(lRow));
  return `<div class="kb-card muted">${esc(shownFull(d.says) || (t.total ? "No project matches." : "No project is at dev or later."))}</div>`;
}

const reqst = tblTab({
  tab: "projects", id: "p-req", el: "p-lreqs", pre: "r", api: "/api/stages/requirements", hint: "search, or stage:prod check:human applies:game",
  shown: lShown, wait: "Reading stages.md...",
  head: (t) => secHead("requirements", "Requirements", tblCount(t.data.table)),
  body: (t) => rBody(t.data),
});

// A requirement: its check kind as the doc's word, the check itself on hover; a predicate in code.
const R_KIND = { test: "", human: "warn", "not yet": "muted" };
const rLine = (r) =>
  `<tr><td>${esc(r.stage)}</td><td>${esc(r.applies.join(" "))}</td><td>${clamp2(esc(shownFull(r.requirement)), shownFull(r.requirement))}</td>` +
  `<td${R_KIND[r.check_kind] ? ` class="${R_KIND[r.check_kind]}"` : ""} title="${esc(shownFull(r.check))}">${esc(r.check_kind)}</td><td>${pDash(r.skills.join(" "))}</td></tr>`;

function rBody(d) {
  const t = d.table;
  if (d.rows.length) return tblPanel(tblHead(t, R_COLS), d.rows.map(rLine));
  return `<div class="kb-card muted">${esc(shownFull(d.says) || (t.total ? "No requirement matches." : "stages.md has no Requirements rows."))}</div>`;
}

// Both tables read while the tab shows (a show within the stale time draws what is held), and
// again on a new stages.json (the `stages` event).
const ladQ = tblReads([ladst, reqst], { tab: "projects-ladder", kinds: ["stages"] });
function lRead() {
  if (lShown()) ladQ.show();
}
