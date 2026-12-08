"use strict";
// The rail that heads the Flow tab: hub-core's `flow::Rail` (`line` in /api/flow), the six main
// states in flow order with the link (stage) that feeds each drawn before it. The picked entry's
// panel sits under the rail (`railPanel`, drawn by queue.js over the one table): the head's entry
// (`open`) starts picked; a click picks another, the same one again shuts it. A state is amber
// past its bound and red when nothing can leave it; a link is red when a hold stops it and amber
// when a gate paused it. A link's switch holds or releases its stage (`hold-set`,
// `hold-release`), asked first and undone from its toast; a running link's panel also offers a hold
// until released, for a stage the human closes until they say so (ar-7723). The hub draws the same
// builder (`flowline.rs`) and writes no hold.

// A step's view: the Flow tab's one table under its state's chip and filter (`only`: running's
// waiting part), or the tab it names on its chip. A tab can carry its section (`projects/all`), so
// it takes the nested slot, which keeps the slash.
function flowHref(to) {
  const q = [["s", to.state], ["only", to.only]].filter(([, v]) => v).map(([k, v]) => `${k}=${encodeURIComponent(v)}`).join("&");
  return hrefTo("section", to.section ? to.tab + "/" + to.section : to.tab) + (q ? "?" + q : "");
}

// A sub line under a state's count: `past bound, +752 in 24h`, `23 ready`, `7 waiting`. One with a
// place of its own (`to`: `7 waiting`, running's waiting part) links there from the state's panel,
// since the point is a button.
const railSub = (s) => `<span class="rsub${s.hot ? " hot" : ""}">${esc(s.text)}</span>`;

// A rail entry's tone: a stopped state or a held link is bad, a hot one or a link a gate paused
// amber. The rail draws it as its class, the picked panel's head as its level.
const railTone = (e) => (e.stopped || e.state === "held" ? "bad" : e.hot || e.state === "paused" ? "warn" : null);
const railCls = (e) => ({ bad: " stopped", warn: " hot" })[railTone(e)] || "";

// A state: its count and label, its sublines, then its strip (hub-core `strip`): 24h in and out,
// wait p50 and p90, work held, top reasons.
function railNode(n, open) {
  const cls = "rnode" + railCls(n) + (open ? " sel" : "");
  return `<button class="${cls}" data-rail="${esc(n.key)}" aria-pressed="${open}"><span class="rdot"></span>` +
    `<span class="rcount">${esc(n.count ?? "-")}</span><span class="rlabel">${esc(n.label)}</span>` +
    n.subs.map(railSub).join("") + (n.strip || []).map((t) => `<span class="rsub">${esc(t)}</span>`).join("") + `</button>`;
}

// A link's switch (hub-core `Toggle`): `on` (or `paused`, a gate's) holds it, `held` releases it,
// a session's claim is `held` with no button (its holder releases it), and unread holds draw only
// the state word.
function railSwitch(l) {
  const a = ` data-switch="${esc(l.key)}"${railPend(l.key)}`;
  if (l.switch === "hold") return `<button class="rsw"${a} aria-label="${esc(l.label)} is ${esc(l.state)}: hold it">${esc(l.state)}</button>`;
  if (l.switch === "release") return `<button class="rsw held"${a} aria-label="${esc(l.label)} is held: release it">held</button>`;
  if (l.switch === "locked") return `<span class="rsw held" title="its holder releases it">held</span>`;
  return l.state !== "on" ? `<span class="rsub">${esc(l.state)}</span>` : "";
}

// A link: its 24h moves and words, then its switch. The pick and the switch are two buttons, so
// the entry is a span that carries the key.
function railLink(l, open) {
  const cls = "rnode arrow" + railCls(l) + (open ? " sel" : "");
  return `<span class="${cls}" data-rail="${esc(l.key)}"><button class="rpick" aria-pressed="${open}"><span class="rdot"></span>` +
    `<span class="rcount">${esc(l.count ?? "-")}</span><span class="rlabel">${esc(l.label)}</span></button>${railSwitch(l)}</span>`;
}

// The switch's own hold, never the Settings Hold form's draft: a span from HOLD_HOURS
// (hub-core settings_live; agent-web assets.rs checks it) and a reason that says where it came from.
const RAIL_HOLD = { hours: 4, reason: "held from Flow" };
// The panel's other span: no end, so only a release ends it (hub-core `UNTIL_RELEASED`); the
// hold-age watch pages it after a week (agent-hold `HUMAN_RELEASED_AGE_DAYS`).
const RAIL_UNTIL = "released";
// The last write's refusal and the toast of the last one with its Undo. One rail write runs at a
// time: every switch is locked on `rail` while one is pending, and only the clicked one spins.
const rsw = { msg: "", toast: null };
const railPend = (key, what = "") => pendingAttrs(`rail:${key}${what}`, { lock: "rail" });
let railToastTimer = 0;
function railToast(t, paint) {
  clearTimeout(railToastTimer);
  rsw.toast = t;
  if (t) railToastTimer = setTimeout(() => { rsw.toast = null; paint(); }, TOAST_MS);
}

// One hold write (the action table's `hold-set` or `hold-release`), asked first unless it is an
// Undo, then the rail read again.
async function railWrite(key, name, body, ask, toast, paint, pending = `rail:${key}`) {
  if (mutating("rail") || (ask && !confirm(ask))) return;
  rsw.msg = ""; railToast(null, paint);
  paint();
  try { await mutate({ action: name, params: body, ask: true, pending, throws: true }); railToast(toast, paint); } catch (e) { rsw.msg = `${key}: ${e.message}`; }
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
  if (!l || mutating("rail")) return true;
  const held = { target: l.hold, hours: String(RAIL_HOLD.hours), reason: RAIL_HOLD.reason }, free = { target: l.hold };
  if (l.switch === "hold" && b.dataset.until === RAIL_UNTIL) {
    railWrite(l.key, "hold-set", { ...held, hours: RAIL_UNTIL },
      `Hold ${l.label} until you release it? Nothing moves ${l.path} until you release it here or with agent-hold release ${l.hold} --by human; the hold-age watch reminds you after 7 days.`,
      { text: `${l.label} held until released (was ${l.state}).`, undo: { key: l.key, name: "hold-release", body: free } }, paint, `rail:${l.key}:until`);
  } else if (l.switch === "hold") {
    railWrite(l.key, "hold-set", held, `Hold ${l.label} for ${RAIL_HOLD.hours} hours? Nothing moves ${l.path} until the hold ends or is released.`,
      { text: `${l.label} held for ${RAIL_HOLD.hours} hours (was ${l.state}).`, undo: { key: l.key, name: "hold-release", body: free } }, paint);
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

// One problem as a row of the panel's Problems: its time, what happened and why, then what it
// was about, each one line (the whole sentence is the hover title). One with an item opens it.
function railProblem(t) {
  const cells = `<span class="rpt">${esc(t.time)}</span><span class="rpw"><b>${esc(t.kind)}${t.n > 1 ? ` ${t.n}x` : ""}</b> ${esc(t.why)}</span>` +
    `<span class="rps">${esc(t.subject)}</span>`;
  return t.item ? `<a class="rprob" href="${esc(hrefTo("queue", t.item))}" title="${esc(t.text)}">${cells}</a>`
    : `<div class="rprob" title="${esc(t.text)}">${cells}</div>`;
}

// An entry's problems are a count and one-line rows, the newest few, in a fold the reader may
// shut (dashboards rule 4); the hub TUI shows the same cut (`flowline.rs` SHOWN_PROBLEMS).
const RAIL_PROBLEMS = 5;
function railProblems(e, open) {
  if (!e.problems_n) return "";
  const rows = e.problems.slice(0, RAIL_PROBLEMS), more = e.problems_n - rows.length;
  const sum = `Problems, 24h <span class="n">${esc(e.problems_n)}</span>`;
  return cfold(`rprob:${e.key}`, sum, `<div class="rprobs">${rows.map(railProblem).join("")}</div>` +
    (more > 0 ? `<div class="muted fnote">and ${more} more</div>` : ""), open, true);
}

// The loops and exits that leave a state, one aligned row each: its words, 24h count (`-`
// unread), path, and the stage switch that governs it (flow.json `governed_by`).
function railMoves(moves) {
  if (!moves.length) return "";
  const row = (m) => `<span>${esc(m.kind)} ${esc(m.label)}</span><span class="rmn">${esc(m.count ?? "-")}</span>` +
    `<span class="muted">${esc(m.path)}</span><span class="muted">${m.switch ? esc(m.switch) + (m.held ? " (held)" : "") : ""}</span>`;
  return `<div class="kb-scroll"><div class="rmoves"><span class="rmh">Leaves by</span><span class="rmh rmn">24h</span>` +
    `<span class="rmh">Path</span><span class="rmh">Switch</span>${moves.map(row).join("")}</div></div>`;
}

// A held link's stop is hub-core's whole sentence (`held by human since ... until ...: why`).
const railCap = (s) => s.charAt(0).toUpperCase() + s.slice(1);
function railStop(e, isLink) {
  if (!e.stop) return "";
  const text = !isLink ? `Stopped: ${e.stop}` : e.state === "held" ? railCap(e.stop) : `Paused: ${e.stop}`;
  return `<div class="rstop">${esc(text)}</div>` + (isLink && e.switch === "locked" ? `<div class="muted">A session's claim: its holder releases it.</div>` : "");
}

// The picked entry's state as its head's pill: a link's own word (on, held, paused), a state's
// stopped or past bound, else ok; in the rail's tone.
function railPill(e, isLink) {
  const tone = railTone(e);
  const word = isLink ? (e.state === "on" && e.hot ? "past bound" : e.state) : e.stopped ? "stopped" : e.hot ? "past bound" : "ok";
  return statePill(word, tone || "ok");
}

// The picked entry's panel, a card: its head (title and count, state pill, the stage's question
// from flow.json, then one row of its controls: a link's Hold until released, the views its subs
// open, the page that lists it, and `acts`, the caller's own buttons), then why it stopped, its
// facts as a name/value grid (a link's path, owner and what passes while held first), its moves
// and its problems. A view on the Flow tab itself is the table under the panel, so only another
// page's gets an `open` link.
function railPanel(e, isLink, open, acts = "") {
  const off = e.table && !(e.table.tab === "flow" && e.table.section);
  const until = isLink && e.switch === "hold"
    ? `<button class="btn sm" data-switch="${esc(e.key)}" data-until="${RAIL_UNTIL}"${railPend(e.key, ":until")}>Hold until released</button>` : "";
  const subs = isLink ? [] : e.subs.filter((s) => s.to).map((s) => `<a class="glink" href="${esc(flowHref(s.to))}">${esc(s.text)}</a>`);
  const bar = [until, acts, ...subs, off ? `<a class="glink" href="${esc(flowHref(e.table))}">open</a>` : ""].filter(Boolean);
  const head = `<div class="fhead rhead"><div class="ftitle">${secHead("", e.label, e.count ?? "-", railTone(e), "h3")}${railPill(e, isLink)}</div>` +
    (e.question ? `<div class="muted fq">${esc(e.question)}</div>` : "") +
    (bar.length ? `<div class="ract">${bar.join("")}</div>` : "") + `</div>`;
  const where = isLink ? [["Path", e.path], ["Owner", e.owner], ["While held, gets through", e.passes]] : [];
  const grid = facts([...where, ...e.facts.map((f) => [f.label, f.value])]);
  return `<div id="sec-state" class="spanel kb-card">${head}${railStop(e, isLink)}` + (grid ? `<div class="rfacts">${grid}</div>` : "") +
    (isLink ? "" : railMoves(e.moves)) + railProblems(e, open) + `</div>`;
}

// The entry `key` names, with whether it is a link; null when the rail has none.
function railEntry(r, key) {
  return railWalk(r).find(([e]) => e.key === key) || null;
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
// verdict could not be read) come first. The line the rail's head already says (`Rail::head`
// built from it) is said once, as the head, with its links: `railHeadLine`.
const saidRow = (who, l, text) => `<div class="cline qverdict ${toneClass(l.tone)}">${who ? `<b>${esc(who)}</b> ` : ""}${esc(text ?? l.line)}` +
  `${l.to ? ` <a class="glink" href="${esc(l.to)}">open</a>` : ""}` +
  `${l.run ? " " + actBar(`flow:${l.run}`, ["runner-run"], { target: l.run }, refreshQueue, { label: `Run ${l.run} now` }) : ""}</div>`;
// The verdict line the head was built from (hub-core `said_ranks`: `Bottleneck: <label>, <line>`).
function railHeadSaid(r, walk) {
  const h = r?.head;
  if (h?.said == null) return null;
  const e = walk.map(([x]) => x).find((x) => x.key === h.key);
  return e?.said?.[h.said] || null;
}
// The rail's one worst thing, in its tone, with the links of the line it came from.
function railHeadLine(r) {
  const h = r?.head;
  if (!h) return "";
  const l = railHeadSaid(r, railWalk(r));
  return l ? saidRow("", { ...l, tone: h.tone }, h.text) : `<div class="cline ${toneClass(h.tone)}">${esc(h.text)}</div>`;
}
function railSaid(r, walk) {
  const dup = railHeadSaid(r, walk);
  return (r.unplaced || []).map((l) => saidRow("", l)).join("") +
    walk.flatMap(([e]) => (e.said || []).filter((l) => l !== dup).map((l) => saidRow(e.label, l))).join("");
}

// `picked` is the entry whose panel is open under the rail, "" for none.
function railHtml(r, picked) {
  const walk = railWalk(r);
  const pts = walk.map(([e, isLink]) => (isLink ? railLink : railNode)(e, e.key === picked)).join("");
  const trouble = [r.error ? `inbox: ${r.error}` : r.absent ? "inbox: no snapshot" : "",
    r.stages_error ? `stages: ${r.stages_error}` : ""].filter(Boolean);
  return `<div class="flow">${railNote()}<div class="rail">${pts}</div>${railSaid(r, walk)}` +
    (r.moves_note ? `<div class="muted fnote">${esc(r.moves_note)}</div>` : "") +
    trouble.map((t) => `<div class="rstop">${esc(t)}</div>`).join("") + `</div>`;
}

// The page head's right side: the snapshot's age (red when stale) and the graph of it.
function railAge(r, grafana) {
  const age = r?.as_of ? (r.stale ? `<span class="rstop">as of ${esc(r.as_of)} (stale)</span>` : `as of ${esc(r.as_of)}`)
    : r?.stale ? `<span class="rstop">age unknown</span>` : r?.reading ? "reading" : "";
  const graph = grafana ? ` <a class="glink" href="${esc(grafana)}/d/kb-agents-overview" target="_blank" rel="noopener">graph</a>` : "";
  return age || graph ? `<span class="muted fnote">${age}${graph}</span>` : "";
}

// The lanes table under the rail (/api/flow/lanes, hub-core flow/lanes.rs): each live item's time
// in each in-flight step over the last 24h, longest in its current step first, a row's title opening
// the item. The shared table under the `l` view keys, in a fold so the rail stays the page's first
// row; queue.js reads it with the rail and paints it in #flow-lanes.
const LANES_K = "lanes";
const LANES_API = "/api/flow/lanes";
// The stage columns' labels come with the read (`cols`, in IN_FLIGHT order).
const LANE_STEPS = ["queued", "running", "review", "waiting"];
const laneLabels = (d) => ({
  title: ["item"], project: ["project"], step: ["now"], here: ["here", "n"],
  ...Object.fromEntries(LANE_STEPS.map((k, i) => [k, [d?.cols?.[i] || k, "n"]])),
});
const laneCells = {
  title: (x) => `<td><a href="${esc(hrefTo("queue", x.slug))}">${esc(x.title || x.slug)}</a></td>`,
  project: (x) => `<td>${esc(x.project)}</td>`,
  step: (x) => `<td>${esc(x.label)}</td>`,
  here: (x) => `<td class="n">${esc(dur(x.here_min))}</td>`,
  ...Object.fromEntries(LANE_STEPS.map((k, i) => [k, (x) => `<td class="n">${x.min[i] ? esc(dur(x.min[i])) : ""}</td>`])),
};
const lnt = tblTab({
  tab: "flow", id: "flow-ln", el: "flow-lanes", on: "flow", pre: "l", api: LANES_API,
  hint: "search, or project:dotfiles step:running",
  head: (t) => lanesNote(t.data),
  body: (t) => tableRows(t.data, () => laneLabels(t.data), laneCells, "No live item in the record."),
  render: () => lanesPaint(),
});

// Over the bar: when the record was read (each row's step and minutes are as of then, `here` its
// whole stay so far, the stage columns the last 24h), then the live items it does not hold yet.
const plural = (n, w) => `${n} live item${n === 1 ? "" : "s"} ${w}`;
function lanesNote(d) {
  if (!d) return "";
  const at = d.as_of ? `As of ${clock(d.as_of * 1000)}: here is the whole stay, each stage the last 24h.` : "";
  const miss = [d.newer && plural(d.newer, "queued since then"), d.unrecorded && plural(d.unrecorded, "missing from the record")].filter(Boolean).join(", ");
  return at || miss ? `<div class="cline muted">${esc([at, miss && miss + "."].filter(Boolean).join(" "))}</div>` : "";
}

// The fold: its table once read, else why it was not (an unread record is never an empty table).
function lanesFold(open) {
  const d = lnt.data, why = lnt.err || d?.error;
  const body = why ? errPanel(`Lanes ${NOT_READ}: ${why}`) : d ? lnt.html() : `<div class="muted">reading</div>`;
  return cfold(LANES_K, `Items by time in stage${d?.table ? ", " + d.table.total : ""}`, body, open);
}

// A view change on the lanes repaints their fold alone, around a search in use.
function lanesPaint() {
  if (!$("flow-lanes")) return;
  if (!lnt.repaint()) paint($("flow-lanes"), lanesFold(qst.open), qst.open);
}
