"use strict";
// The rail that heads the Flow tab: hub-core's `flow::Rail` (`line` in /api/flow), one point per
// state and arrow, then a Loops line and an Exits line (the registry's `flow.json`, counted over 24h),
// the picked entry's detail after it. A click picks an entry (the same one again shuts it); none is
// open at first. Amber is past its bound, red is nothing can leave, and a problem alone is
// neither. The hub draws the same builder (`flowline.rs`).

// A step's view: the Queue's section for its state, or the tab it names on its chip. A tab can
// carry its section (`projects/all`), so it takes the nested slot, which keeps the slash.
function flowHref(to) {
  if (to.section) return hrefTo("section", to.tab + "/" + to.section);
  return hrefTo("section", to.tab) + (to.state ? "?s=" + encodeURIComponent(to.state) : "");
}

function railNode(n, open) {
  const cls = "rnode" + (n.kind === "arrow" ? " arrow" : "") + (n.stopped ? " stopped" : n.hot ? " hot" : "") + (open ? " sel" : "");
  const mark = n.stopped || n.hot ? "!" : "";
  return `<button class="${cls}" data-rail="${esc(n.key)}" aria-pressed="${open}"><span class="rdot"></span>` +
    `<span class="rcount">${mark}${esc(n.count ?? "-")}</span><span class="rlabel">${esc(n.label)}</span>` +
    `<span class="rsub">${esc(n.sub)}</span></button>`;
}

function railProblem(t) {
  return t.item ? `<a class="rprob" href="${esc(hrefTo("queue", t.item))}">${esc(t.text)}</a>`
    : `<span class="rprob">${esc(t.text)}</span>`;
}

// A step's problems are a count and one-line rows behind its click, the newest few; what the
// step shows on the hub TUI is the same cut (`flowline.rs` SHOWN_PROBLEMS).
const RAIL_PROBLEMS = 5;
function railDetail(n) {
  const view = n.to ? ` <a class="glink" href="${esc(flowHref(n.to))}">open</a>` : "";
  const rows = n.problems.slice(0, RAIL_PROBLEMS), more = n.problems_n - rows.length;
  return `<div class="rdetail">` +
    (n.stop ? `<div class="rstop">Stopped: ${esc(n.stop)}</div>` : "") +
    n.facts.map((f) => `<div>${esc(f)}</div>`).join("") +
    (n.problems_n ? `<div class="rphead">Problems, 24h: ${n.problems_n}${view}</div>${rows.map(railProblem).join("")}` +
      (more > 0 ? `<div class="muted">and ${more} more</div>` : "") : view && `<div>${view}</div>`) +
    (n.elsewhere ? `<div class="muted">${esc(n.elsewhere)}</div>` : "") + `</div>`;
}

// A loop's or an exit's entry: its words and 24h count (`-` when the ledger was not read), a click
// opens its detail like a step's.
function railMove(n, open) {
  return `<button class="rmove${open ? " sel" : ""}" data-rail="${esc(n.key)}" aria-pressed="${open}">` +
    `${esc(n.label)} <b>${esc(n.count ?? "-")}</b></button>`;
}

// One line of the rail: its head, then an entry per registry loop or exit in the registry's order.
// A registry that lists none draws no line.
function railMoves(head, list, picked) {
  if (!list.length) return "";
  const at = list.findIndex((n) => n.key === picked);
  return `<div class="rmoves"><span class="rmhead">${esc(head)}</span>${list.map((n, i) => railMove(n, i === at)).join("")}</div>` +
    (at >= 0 ? railDetail(list[at]) : "");
}

// The flow verdict's lines (hub-core `queue_verdict`), each under the rail in its tone's hue and named
// by the node it is about, with the page that shows its cause. A line whose Do is a runner's pass
// carries that runner (`run`): its Run now sits on the line. The ones that name no node (the verdict
// could not be read) come first.
function railSaid(r) {
  const row = (who, l) => `<div class="cline qverdict ${toneClass(l.tone)}">${who ? `<b>${esc(who)}</b> ` : ""}${esc(l.line)}` +
    `${l.to ? ` <a class="glink" href="${esc(l.to)}">open</a>` : ""}` +
    `${l.run ? " " + actBar(`flow:${l.run}`, ["runner-run"], { target: l.run }, refreshQueue, { label: `Run ${l.run} now` }) : ""}</div>`;
  return (r.unplaced || []).map((l) => row("", l)).join("") + r.nodes.flatMap((n) => (n.said || []).map((l) => row(n.label, l))).join("");
}

function railHtml(r, picked, grafana) {
  // No entry opens until one is picked: the line is one row, and its detail is behind a click.
  const at = r.nodes.findIndex((n) => n.key === picked);
  const pts = r.nodes.map((n, i) => railNode(n, i === at) + (i === at ? railDetail(n) : "")).join("");
  const moves = railMoves("Loops, 24h", r.loops || [], picked) + railMoves("Exits, 24h", r.exits || [], picked) +
    (r.moves_note ? `<div class="muted fnote">${esc(r.moves_note)}</div>` : "");
  const age = r.as_of ? `<span class="${r.stale ? "rstop" : ""}">as of ${esc(r.as_of)}${r.stale ? " (stale)" : ""}</span>`
    : r.stale ? `<span class="rstop">age unknown</span>` : r.reading ? "reading" : "";
  const trouble = [r.error ? `inbox, agent backlog: ${r.error}` : r.absent ? "inbox, agent backlog: no snapshot" : "",
    r.stages_error ? `stages: ${r.stages_error}` : ""].filter(Boolean);
  const graph = grafana ? ` <a class="glink" href="${esc(grafana)}/d/kb-agents-overview" target="_blank" rel="noopener">graph</a>` : "";
  return `<div class="flow"><div class="rail">${pts}</div>${railSaid(r)}${moves}` +
    trouble.map((t) => `<div class="rstop">${esc(t)}</div>`).join("") +
    (age || graph ? `<div class="muted fnote">${age}${graph}</div>` : "") + `</div>`;
}
