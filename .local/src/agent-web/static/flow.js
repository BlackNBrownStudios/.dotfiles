"use strict";
// The rail that heads the Flow tab: hub-core's `flow::Rail` (`line` in /api/flow), the six main
// states in flow order with the link (stage) that feeds each drawn before it, then the picked
// entry's panel. The head's entry (`open`) starts open; a click picks another, the same one again
// shuts it. A state is amber past its bound and red when nothing can leave it; a link is red when
// a hold stops it and amber when a gate paused it. A link's switch holds or releases its stage
// (`hold-set`, `hold-release`), asked first and undone from its toast. The hub draws the same
// builder (`flowline.rs`) and writes no hold.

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

// A link's switch (hub-core `Toggle`): `on` holds it, `held` releases it, a session's claim is
// `held` with no button (its holder releases it), and a gate pause or unread holds draw only the
// state word, since a hold would change nothing there.
function railSwitch(l) {
  const busy = rsw.busy === l.key, a = ` data-switch="${esc(l.key)}"${busy ? " disabled" : ""}`;
  if (l.switch === "hold") return `<button class="rsw"${a} aria-label="${esc(l.label)} is on: hold it">${busy ? "..." : "on"}</button>`;
  if (l.switch === "release") return `<button class="rsw held"${a} aria-label="${esc(l.label)} is held: release it">${busy ? "..." : "held"}</button>`;
  if (l.switch === "locked") return `<span class="rsw held" title="its holder releases it">held</span>`;
  return l.state !== "on" ? `<span class="rsub">${esc(l.state)}</span>` : "";
}

// A link: its 24h moves and words, then its switch. The pick and the switch are two buttons, so
// the entry is a span that carries the key.
function railLink(l, open) {
  const cls = "rnode arrow" + (l.state === "held" ? " stopped" : l.state === "paused" || l.hot ? " hot" : "") + (open ? " sel" : "");
  return `<span class="${cls}" data-rail="${esc(l.key)}"><button class="rpick" aria-pressed="${open}"><span class="rdot"></span>` +
    `<span class="rcount">${esc(l.count ?? "-")}</span><span class="rlabel">${esc(l.label)}</span></button>${railSwitch(l)}</span>`;
}

// The switch's own hold, never the Settings Hold form's draft: a span from HOLD_HOURS
// (hub-core settings_live; agent-web assets.rs checks it) and a reason that says where it came from.
const RAIL_HOLD = { hours: 4, reason: "held from Flow" };
// The write in flight (a link key), its refusal, and the toast of the last one with its Undo.
const rsw = { busy: "", msg: "", toast: null };
let railToastTimer = 0;
function railToast(t, paint) {
  clearTimeout(railToastTimer);
  rsw.toast = t;
  if (t) railToastTimer = setTimeout(() => { rsw.toast = null; paint(); }, TOAST_MS);
}

// One hold write (the action table's `hold-set` or `hold-release`), asked first unless it is an
// Undo, then the rail read again.
async function railWrite(key, name, body, ask, toast, paint) {
  if (ask && !confirm(ask)) return;
  rsw.busy = key; rsw.msg = ""; railToast(null, paint);
  paint();
  try { await actRun(name, body, true); railToast(toast, paint); } catch (e) { rsw.msg = `${key}: ${e.message}`; }
  rsw.busy = "";
  paint();
  refreshFlow();
}

// A click on a switch, an Undo or a Dismiss under the rail; false for any other click.
function railClick(t, r, paint) {
  if (t.closest("[data-rail-undo]")) {
    const u = rsw.toast?.undo;
    railToast(null, paint);
    if (u) railWrite(u.key, u.name, u.body, null, null, paint); else paint();
    return true;
  }
  if (t.closest("[data-rail-x]")) { rsw.msg = ""; railToast(null, paint); paint(); return true; }
  const b = t.closest("[data-switch]");
  if (!b) return false;
  const l = r?.links.find((k) => k.key === b.dataset.switch);
  if (!l || rsw.busy) return true;
  const held = { target: l.hold, hours: String(RAIL_HOLD.hours), reason: RAIL_HOLD.reason }, free = { target: l.hold };
  if (l.switch === "hold") {
    railWrite(l.key, "hold-set", held, `Hold ${l.label} for ${RAIL_HOLD.hours} hours? Nothing moves ${l.path} until the hold ends or is released.`,
      { text: `${l.label} held for ${RAIL_HOLD.hours} hours (was on).`, undo: { key: l.key, name: "hold-release", body: free } }, paint);
  } else if (l.switch === "release") {
    railWrite(l.key, "hold-release", free, `Release ${l.label}? Work moves ${l.path} again.`,
      // Its Undo is a new hold of Flow's own span: the old hold's end and reason are gone with it.
      { text: `${l.label} released (was held by ${l.held?.by || "?"}).`, again: `Hold again for ${RAIL_HOLD.hours} hours`, undo: { key: l.key, name: "hold-set", body: held } }, paint);
  }
  return true;
}

// The last switch's refusal until dismissed, or its toast with an Undo that posts the opposite.
const railNote = () => (rsw.msg ? errPanel(rsw.msg) + `<button class="btn sm" data-rail-x>Dismiss</button>` : "") + (rsw.toast
  ? `<div class="toast" role="status"><span>${esc(rsw.toast.text)}</span> <button class="btn sm primary" data-rail-undo>${esc(rsw.toast.again || "Undo")}</button> <button class="btn sm" data-rail-x>Dismiss</button></div>`
  : "");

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

// A held link's stop is hub-core's whole sentence (`held by human since ... until ...: why`).
const railCap = (s) => s.charAt(0).toUpperCase() + s.slice(1);
function railStop(e, isLink) {
  if (!e.stop) return "";
  const text = !isLink ? `Stopped: ${e.stop}` : e.state === "held" ? railCap(e.stop) : `Paused: ${e.stop}`;
  return `<div class="rstop">${esc(text)}</div>` + (isLink && e.switch === "locked" ? `<div class="muted">A session's claim: its holder releases it.</div>` : "");
}

function railDetail(e, isLink) {
  const view = e.table ? ` <a class="glink" href="${esc(flowHref(e.table))}">open</a>` : "";
  const stop = railStop(e, isLink);
  const where = isLink ? `<div class="muted">${esc(e.path)}${e.owner ? `, owner: ${esc(e.owner)}` : ""}</div>` : "";
  const subs = isLink ? "" : e.subs.filter((s) => s.to).map((s) => `<div><a class="glink" href="${esc(flowHref(s.to))}">${esc(s.text)}</a></div>`).join("");
  return `<div class="rdetail">${stop}${where}` + e.facts.map((f) => `<div>${esc(f)}</div>`).join("") + subs +
    (isLink ? "" : e.moves.map(railMove).join("")) + railProblems(e, view) + `</div>`;
}

// The rail in drawing order, which hub-core sends as `order` (`Rail::walk`): each entry with
// whether it is a link.
function railWalk(r) {
  const at = new Map([...r.nodes.map((n) => [n.key, [n, false]]), ...r.links.map((l) => [l.key, [l, true]])]);
  return r.order.map((k) => at.get(k)).filter(Boolean);
}

// The flow verdict's lines (hub-core `queue_verdict`), each under the rail in its tone's hue and
// named by the entry it is about, with the page that shows its cause. A line whose Do is a runner's
// pass carries that runner (`run`): its Run now sits on the line. The ones that name no entry (the
// verdict could not be read) come first.
function railSaid(r, walk) {
  const row = (who, l) => `<div class="cline qverdict ${toneClass(l.tone)}">${who ? `<b>${esc(who)}</b> ` : ""}${esc(l.line)}` +
    `${l.to ? ` <a class="glink" href="${esc(l.to)}">open</a>` : ""}` +
    `${l.run ? " " + actBar(`flow:${l.run}`, ["runner-run"], { target: l.run }, refreshQueue, { label: `Run ${l.run} now` }) : ""}</div>`;
  return (r.unplaced || []).map((l) => row("", l)).join("") +
    walk.flatMap(([e]) => (e.said || []).map((l) => row(e.label, l))).join("");
}

// `picked` is the entry the human opened, "" when they shut it, null to take the rail's `open`.
function railHtml(r, picked, grafana) {
  const key = picked ?? r.open, walk = railWalk(r);
  const pts = walk.map(([e, isLink]) => {
    const open = e.key === key;
    return (isLink ? railLink(e, open) : railNode(e, open)) + (open ? railDetail(e, isLink) : "");
  }).join("");
  const age = r.as_of ? `<span class="${r.stale ? "rstop" : ""}">as of ${esc(r.as_of)}${r.stale ? " (stale)" : ""}</span>`
    : r.stale ? `<span class="rstop">age unknown</span>` : r.reading ? "reading" : "";
  const trouble = [r.error ? `inbox: ${r.error}` : r.absent ? "inbox: no snapshot" : "",
    r.stages_error ? `stages: ${r.stages_error}` : ""].filter(Boolean);
  const graph = grafana ? ` <a class="glink" href="${esc(grafana)}/d/kb-agents-overview" target="_blank" rel="noopener">graph</a>` : "";
  return `<div class="flow">${railNote()}<div class="rail">${pts}</div>${railSaid(r, walk)}` +
    (r.moves_note ? `<div class="muted fnote">${esc(r.moves_note)}</div>` : "") +
    trouble.map((t) => `<div class="rstop">${esc(t)}</div>`).join("") +
    (age || graph ? `<div class="muted fnote">${age}${graph}</div>` : "") + `</div>`;
}
