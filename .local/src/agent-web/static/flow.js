"use strict";
// The rail that heads the Flow tab: hub-core's `flow::Rail` (`line` in /api/flow), the six main
// states in flow order with the link (stage) that feeds each drawn before it, then the picked
// entry's panel. The head's entry (`open`) starts open; a click picks another, the same one again
// shuts it. A state is amber past its bound and red when nothing can leave it; a link is red when
// a hold stops it and amber when a gate paused it. The hub draws the same builder (`flowline.rs`).

// A step's view: the Queue's section for its state, or the tab it names on its chip. A tab can
// carry its section (`projects/all`), so it takes the nested slot, which keeps the slash.
function flowHref(to) {
  if (to.section) return hrefTo("section", to.tab + "/" + to.section);
  return hrefTo("section", to.tab) + (to.state ? "?s=" + encodeURIComponent(to.state) : "");
}

// A sub line under a state's count: `past bound, +752 in 24h`, `23 ready`, `7 waiting`. One that
// another page owns (`to`) links there from the state's panel, since the point is a button.
const railSub = (s) => `<span class="rsub${s.hot ? " hot" : ""}">${esc(s.text)}</span>`;

function railNode(n, open) {
  const cls = "rnode" + (n.stopped ? " stopped" : n.hot ? " hot" : "") + (open ? " sel" : "");
  return `<button class="${cls}" data-rail="${esc(n.key)}" aria-pressed="${open}"><span class="rdot"></span>` +
    `<span class="rcount">${esc(n.count ?? "-")}</span><span class="rlabel">${esc(n.label)}</span>` +
    n.subs.map(railSub).join("") + `</button>`;
}

// A link: its 24h moves and words, and its state when it does not run.
function railLink(l, open) {
  const cls = "rnode arrow" + (l.state === "held" ? " stopped" : l.state === "paused" || l.hot ? " hot" : "") + (open ? " sel" : "");
  return `<button class="${cls}" data-rail="${esc(l.key)}" aria-pressed="${open}"><span class="rdot"></span>` +
    `<span class="rcount">${esc(l.count ?? "-")}</span><span class="rlabel">${esc(l.label)}</span>` +
    (l.state !== "on" ? `<span class="rsub">${esc(l.state)}</span>` : "") + `</button>`;
}

function railProblem(t) {
  return t.item ? `<a class="rprob" href="${esc(hrefTo("queue", t.item))}">${esc(t.text)}</a>`
    : `<span class="rprob">${esc(t.text)}</span>`;
}

// An entry's problems are a count and one-line rows, the newest few; the hub TUI shows the same
// cut (`flowline.rs` SHOWN_PROBLEMS).
const RAIL_PROBLEMS = 5;
function railProblems(e, view) {
  const rows = e.problems.slice(0, RAIL_PROBLEMS), more = e.problems_n - rows.length;
  return e.problems_n ? `<div class="rphead">Problems, 24h: ${e.problems_n}${view}</div>${rows.map(railProblem).join("")}` +
    (more > 0 ? `<div class="muted">and ${more} more</div>` : "") : view && `<div>${view}</div>`;
}

// A loop or exit that leaves the state: its words, 24h count (`-` unread) and path.
const railMove = (m) => `<div>${esc(m.kind)} ${esc(m.label)} <b>${esc(m.count ?? "-")}</b>: ${esc(m.path)}</div>`;

function railDetail(e, isLink) {
  const view = e.table ? ` <a class="glink" href="${esc(flowHref(e.table))}">open</a>` : "";
  const stop = e.stop ? `<div class="rstop">${isLink ? esc(e.state === "held" ? "Held" : "Paused") : "Stopped"}: ${esc(e.stop)}</div>` : "";
  const where = isLink ? `<div class="muted">${esc(e.path)}${e.owner ? `, owner: ${esc(e.owner)}` : ""}</div>` : "";
  const subs = isLink ? "" : e.subs.filter((s) => s.to).map((s) => `<div><a class="glink" href="${esc(flowHref(s.to))}">${esc(s.text)}</a></div>`).join("");
  return `<div class="rdetail">${stop}${where}` + e.facts.map((f) => `<div>${esc(f)}</div>`).join("") + subs +
    (isLink ? "" : e.moves.map(railMove).join("")) + railProblems(e, view) + `</div>`;
}

// The rail in drawing order (hub-core `Rail::walk`): each state after the links that feed it,
// then any link whose state is not on the rail.
function railWalk(r) {
  const out = [];
  for (const n of r.nodes) {
    for (const l of r.links) if (l.to === n.key) out.push([l, true]);
    out.push([n, false]);
  }
  for (const l of r.links) if (!r.nodes.some((n) => n.key === l.to)) out.push([l, true]);
  return out;
}

// The flow verdict's lines (hub-core `queue_verdict`), each under the rail in its tone's hue and
// named by the entry it is about, with the page that shows its cause. A line whose Do is a runner's
// pass carries that runner (`run`): its Run now sits on the line. The ones that name no entry (the
// verdict could not be read) come first.
function railSaid(r) {
  const row = (who, l) => `<div class="cline qverdict ${toneClass(l.tone)}">${who ? `<b>${esc(who)}</b> ` : ""}${esc(l.line)}` +
    `${l.to ? ` <a class="glink" href="${esc(l.to)}">open</a>` : ""}` +
    `${l.run ? " " + actBar(`flow:${l.run}`, ["runner-run"], { target: l.run }, refreshQueue, { label: `Run ${l.run} now` }) : ""}</div>`;
  return (r.unplaced || []).map((l) => row("", l)).join("") +
    railWalk(r).flatMap(([e]) => (e.said || []).map((l) => row(e.label, l))).join("");
}

// `picked` is the entry the human opened, "" when they shut it, null to take the rail's `open`.
function railHtml(r, picked, grafana) {
  const key = picked ?? r.open;
  const pts = railWalk(r).map(([e, isLink]) => {
    const open = e.key === key;
    return (isLink ? railLink(e, open) : railNode(e, open)) + (open ? railDetail(e, isLink) : "");
  }).join("");
  const age = r.as_of ? `<span class="${r.stale ? "rstop" : ""}">as of ${esc(r.as_of)}${r.stale ? " (stale)" : ""}</span>`
    : r.stale ? `<span class="rstop">age unknown</span>` : r.reading ? "reading" : "";
  const trouble = [r.error ? `inbox: ${r.error}` : r.absent ? "inbox: no snapshot" : "",
    r.stages_error ? `stages: ${r.stages_error}` : ""].filter(Boolean);
  const graph = grafana ? ` <a class="glink" href="${esc(grafana)}/d/kb-agents-overview" target="_blank" rel="noopener">graph</a>` : "";
  return `<div class="flow"><div class="rail">${pts}</div>${railSaid(r)}` +
    (r.moves_note ? `<div class="muted fnote">${esc(r.moves_note)}</div>` : "") +
    trouble.map((t) => `<div class="rstop">${esc(t)}</div>`).join("") +
    (age || graph ? `<div class="muted fnote">${age}${graph}</div>` : "") + `</div>`;
}
