"use strict";
// The rail that heads the Flow tab: hub-core's `flow::Rail` (`line` in /api/flow), the six main
// states in flow order with the link (stage) that feeds each drawn before it, on both of Flow's
// inner tabs. On Work the picked entry's panel head sits under the rail (`railPanel`, drawn by
// queue.js over the one table); on Stats the head line, verdict lines (`railStats`) and the
// picked entry's figures (`railFigures`) do. The head's entry (`open`) starts picked; a click
// picks another, the same one again shuts it. A state is amber past its bound and red when nothing
// can leave it; a link is red when a hold stops it and amber when a gate paused it. A link's switch
// holds or releases its stage (`hold-set`, `hold-release`), asked first and undone from its toast;
// a running link's panel also offers a hold until released, for a stage the human closes until they
// say so (ar-7723). The hub draws the same builder (`flowline.rs`) and writes no hold.

// A step's view: the Flow tab's one table under its state's chip, or the tab it names on its chip. A tab can carry its section (`flow/inbox`), so
// it takes the nested slot, which keeps the slash.
function flowHref(to) {
  const q = to.state ? `?s=${encodeURIComponent(to.state)}` : "";
  return hrefTo("section", to.section ? to.tab + "/" + to.section : to.tab) + q;
}

// A state's sub line, drawn in its figures and never on the rail: `past bound, +752 in 24h`, `23 ready`.
// One with a place of its own (`to`: a chipless part's own table; `href`: on a PR's oldest PR) is a
// link in the panel's control row instead.
const railSub = (s) => `<span class="rsub${s.hot ? " hot" : ""}">${esc(shownFull(s.text))}</span>`;

// A rail entry's tone: a stopped state or a held link is bad, a hot one or a link a gate paused
// amber. The rail draws it as its class, the picked panel's head as its level.
const railTone = (e) => (e.stopped || e.state === "held" ? "bad" : e.hot || e.state === "paused" ? "warn" : null);
const railCls = (e) => ({ bad: " stopped", warn: " hot" })[railTone(e)] || "";

// A state on the rail: one number and one word, its tone the class. Its sublines and strip (hub-core
// `strip`: 24h in and out, wait p50 and p90, work held, top reasons) are its figures' (`railLines`).
function railNode(n, open) {
  const cls = "rnode" + railCls(n) + (open ? " sel" : "");
  return `<button class="${cls}" data-rail="${esc(n.key)}" aria-pressed="${open}"><span class="rdot"></span>` +
    `<span class="rcount">${esc(n.count ?? "-")}</span><span class="rlabel">${esc(shownFull(n.label))}</span></button>`;
}

// A picked state's sublines with no place of their own, then its strip, one line each.
function railLines(n) {
  const lines = [...n.subs.filter((s) => !(s.to || s.href)).map(railSub), ...(n.strip || []).map((t) => railSub({ text: t }))];
  return lines.length ? `<div class="rlines">${lines.join("")}</div>` : "";
}

// A link's switch (hub-core `Toggle`): `on` (or `paused`, a gate's) holds it, `held` releases it,
// a session's claim and `human.in_loop` are `held` with no button (its holder releases the claim, the
// human sets the setting off), and unread holds draw only
// the state word.
function railSwitch(l) {
  const a = ` data-switch="${esc(l.key)}"${railPend(l.key)}`;
  if (l.switch === "hold") return `<button class="rsw"${a} aria-label="${esc(shownFull(l.label))} is ${esc(l.state)}: hold it">${esc(l.state)}</button>`;
  if (l.switch === "release") return `<button class="rsw held"${a} aria-label="${esc(shownFull(l.label))} is held: release it">held</button>`;
  if (l.switch === "locked") return `<span class="rsw held" title="its holder releases it">held</span>`;
  if (l.switch === "human-in-loop") return `<span class="rsw held" title="human.in_loop is on: the human sets it off in Settings">held</span>`;
  return l.state !== "on" ? `<span class="rsub">${esc(l.state)}</span>` : "";
}

// A link: its 24h moves and words, then its switch. The pick and the switch are two buttons, so
// the entry is a span that carries the key.
function railLink(l, open) {
  const cls = "rnode arrow" + railCls(l) + (open ? " sel" : "");
  return `<span class="${cls}" data-rail="${esc(l.key)}"><button class="rpick" aria-pressed="${open}"><span class="rdot"></span>` +
    `<span class="rcount">${esc(l.count ?? "-")}</span><span class="rlabel">${esc(shownFull(l.label))}</span></button>${railSwitch(l)}</span>`;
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
  const name = shownFull(l.label);
  const held = { target: l.hold, hours: String(RAIL_HOLD.hours), reason: RAIL_HOLD.reason }, free = { target: l.hold };
  if (l.switch === "hold" && b.dataset.until === RAIL_UNTIL) {
    railWrite(l.key, "hold-set", { ...held, hours: RAIL_UNTIL },
      `Hold ${name} until you release it? Nothing moves ${l.path} until you release it here or with agent-hold release ${l.hold} --by human; the hold-age watch reminds you after 7 days.`,
      { text: `${name} held until released (was ${l.state}).`, undo: { key: l.key, name: "hold-release", body: free } }, paint, `rail:${l.key}:until`);
  } else if (l.switch === "hold") {
    railWrite(l.key, "hold-set", held, `Hold ${name} for ${RAIL_HOLD.hours} hours? Nothing moves ${l.path} until the hold ends or is released.`,
      { text: `${name} held for ${RAIL_HOLD.hours} hours (was ${l.state}).`, undo: { key: l.key, name: "hold-release", body: free } }, paint);
  } else if (l.switch === "release") {
    railWrite(l.key, "hold-release", free, `Release ${name}? Work moves ${l.path} again.`,
      // Its Undo is a new hold of Flow's own span: the old hold's end and reason are gone with it.
      { text: `${name} released (was held by ${l.held?.by || "?"}).`, again: `Hold again for ${RAIL_HOLD.hours} hours`, undo: { key: l.key, name: "hold-set", body: held } }, paint);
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
  const cells = `<span class="rpt">${esc(t.time)}</span><span class="rpw"><b>${esc(t.kind)}${t.n > 1 ? ` ${t.n}x` : ""}</b> ${esc(shownFull(t.why))}</span>` +
    `<span class="rps">${esc(shownFull(t.subject))}</span>`;
  const title = esc(shownFull(t.text));
  return t.item ? `<a class="rprob" href="${esc(hrefTo("queue", t.item))}" title="${title}">${cells}</a>`
    : `<div class="rprob" title="${title}">${cells}</div>`;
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
  const row = (m) => `<span>${esc(m.kind)} ${esc(shownFull(m.label))}</span><span class="rmn">${esc(m.count ?? "-")}</span>` +
    `<span class="muted">${esc(m.path)}</span><span class="muted">${m.switch ? esc(m.switch) + (m.held ? " (held)" : "") : ""}</span>`;
  return `<div class="kb-scroll"><div class="rmoves"><span class="rmh">Leaves by</span><span class="rmh rmn">24h</span>` +
    `<span class="rmh">Path</span><span class="rmh">Switch</span>${moves.map(row).join("")}</div></div>`;
}

// A held link's stop is hub-core's whole sentence (`held by human since ... until ...: why`).
const railCap = (s) => s.charAt(0).toUpperCase() + s.slice(1);
function railStop(e, isLink) {
  const stop = shownFull(e.stop);
  if (!stop) return "";
  const text = !isLink ? `Stopped: ${stop}` : e.state === "held" ? railCap(stop) : `Paused: ${stop}`;
  return `<div class="rstop">${esc(text)}</div>` + (isLink && e.switch === "locked" ? `<div class="muted">A session's claim: its holder releases it.</div>` : "") +
    (isLink && e.switch === "human-in-loop" ? `<div class="muted">The human sets human.in_loop off in Settings; no hold stands to release.</div>` : "");
}

// The picked entry's state as its head's pill: a link's own word (on, held, paused), a state's
// stopped or past bound, else ok; in the rail's tone.
function railPill(e, isLink) {
  const tone = railTone(e);
  const word = isLink ? (e.state === "on" && e.hot ? "past bound" : e.state) : e.stopped ? "stopped" : e.hot ? "past bound" : "ok";
  return statePill(word, tone || "ok");
}

// The picked entry's panel on Work, a card: its head (title and count, state pill, the stage's
// question from flow.json, then one row of its controls: a link's Hold until released, the views
// its subs open, the page that lists it, and `acts`, the caller's own buttons). Its figures are
// Stats' (`railFigures`). A view on the Flow tab itself is the table under the panel, so only
// another page's gets an `open` link.
function railPanel(e, isLink, acts = "") {
  const off = e.table && !(e.table.tab === "flow" && e.table.section);
  const until = isLink && e.switch === "hold"
    ? `<button class="btn sm" data-switch="${esc(e.key)}" data-until="${RAIL_UNTIL}"${railPend(e.key, ":until")}>Hold until released</button>` : "";
  const subs = isLink ? [] : e.subs.filter((s) => s.to || s.href).map((s) => `<a class="glink" href="${esc(s.href || flowHref(s.to))}">${esc(shownFull(s.text))}</a>`);
  const bar = [until, acts, ...subs, off ? `<a class="glink" href="${esc(flowHref(e.table))}">open</a>` : ""].filter(Boolean);
  return `<div id="sec-state" class="spanel kb-card"><div class="fhead rhead">${railTitle(e, railPill(e, isLink))}` +
    (e.question ? `<div class="muted fq">${esc(shownFull(e.question))}</div>` : "") +
    (bar.length ? `<div class="ract">${bar.join("")}</div>` : "") + `</div></div>`;
}

// The title row both cards open with: the entry's label and count in its tone, then `pill`.
const railTitle = (e, pill = "") => `<div class="ftitle">${secHead("", shownFull(e.label), e.count ?? "-", railTone(e), "h3")}${pill}</div>`;

// The picked entry's figures on Stats, a card under its title: the snapshot's age (`snap`), a
// state's other sublines and its strip (`railLines`), why it stopped, its facts as a name/value
// grid (a link's path, owner and what passes while held first), its moves and its problems.
function railFigures(e, isLink, open, snap) {
  const where = isLink ? [["Path", e.path], ["Owner", e.owner], ["While held, gets through", shownFull(e.passes)]] : [];
  const grid = facts([...where, ...e.facts.map((f) => [shownFull(f.label), shownFull(f.value)])]);
  return `<div class="spanel kb-card"><div class="fhead rhead">${railTitle(e)}</div>` +
    `${snap}${isLink ? "" : railLines(e)}${railStop(e, isLink)}` + (grid ? `<div class="rfacts">${grid}</div>` : "") +
    (isLink ? "" : railMoves(e.moves)) + railProblems(e, open) + `</div>`;
}

// The figures' note on the snapshot's age: its facts, moves, problems and a stop the snapshot called
// are read from fleet-bench's snapshot (red past `STALE_SECS`, or when it names no time). A link's
// path, owner and a live hold are current, so the note names the snapshot's figures, not every line.
// The page head says when the snapshot was written (`railAge`); this says how old that makes the
// figures under it.
function railSnap(r) {
  if (!r || r.reading || r.absent || r.error) return "";
  if (!r.age) return r.stale ? `<div class="rstop rsnap">Snapshot figures below are of unknown age</div>` : "";
  const at = r.as_of ? `, as of ${esc(r.as_of)}` : "";
  return r.stale ? `<div class="rstop rsnap">Snapshot figures below are ${esc(shownFull(r.age))} old (stale${at})</div>`
    : `<div class="muted fnote rsnap">Snapshot figures below are ${esc(shownFull(r.age))} old${at}</div>`;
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

// The flow verdict's lines (hub-core `queue_verdict`), each on Stats in its tone's hue and
// named by the entry it is about, with the page that shows its cause. A line whose Do is a runner's
// pass carries that runner (`run`): its Run now sits on the line. The ones that name no entry (the
// verdict could not be read) come first. A verdict line is never the head (hub-core `worst`).
const saidRow = (who, l) => `<div class="cline qverdict ${toneClass(l.tone)}">${who ? `<b>${esc(who)}</b> ` : ""}${esc(shownFull(l.line))}` +
  `${l.to ? ` <a class="glink" href="${esc(l.to)}">open</a>` : ""}` +
  `${l.run ? " " + actBar(`flow:${l.run}`, ["runner-run"], { target: l.run }, refreshQueue, { label: `Run ${l.run} now` }) : ""}</div>`;
// The rail's head (hub-core `worst`): where work stops or piles up, in its tone.
function railHeadLine(r) {
  const h = r?.head;
  return h ? `<div class="cline ${toneClass(h.tone)}">${esc(shownFull(h.text))}</div>` : "";
}
function railSaid(r, walk) {
  return (r.unplaced || []).map((l) => saidRow("", l)).join("") +
    walk.flatMap(([e]) => (e.said || []).map((l) => saidRow(shownFull(e.label), l))).join("");
}

// The rail alone, on both inner tabs (picking an entry is how either moves between stages); its
// head, verdict lines and figures are Stats' (`railStats`). `picked` is the entry whose panel is
// open under the rail, "" for none.
function railHtml(r, picked) {
  const pts = railWalk(r).map(([e, isLink]) => (isLink ? railLink : railNode)(e, e.key === picked)).join("");
  return `<div class="flow">${railNote()}<div class="rail">${pts}</div></div>`;
}

// What the rail could not read, each a red line on Stats.
const railTrouble = (r) => [r.error ? `inbox: ${shownFull(r.error)}` : r.absent ? "inbox: no snapshot" : "",
  r.stages_error ? `stages: ${shownFull(r.stages_error)}` : ""].filter(Boolean);

// Stats' lines over the picked entry's figures: the head, every verdict line, the moves note and
// what the rail could not read.
function railStats(r) {
  const said = railSaid(r, railWalk(r)), note = r.moves_note ? `<div class="muted fnote">${esc(shownFull(r.moves_note))}</div>` : "";
  const trouble = railTrouble(r).map((t) => `<div class="rstop">${esc(t)}</div>`).join("");
  return railHeadLine(r) + (said || note || trouble ? `<div class="flow">${said}${note}${trouble}</div>` : "");
}

// The count the Stats strip button carries, and its tone: each of Stats' lines in red or amber
// (the head, the verdict lines) and each read that failed, so a red line still shows on Work
// (dashboards rule 5). Red when any of them is.
function railFlagged(r) {
  if (!r) return { n: 0, tone: "" };
  const tones = [...railTrouble(r).map(() => "bad"), ...[r.head, ...(r.unplaced || []), ...railWalk(r).flatMap(([e]) => e.said || [])]
    .filter(Boolean).map((l) => toneClass(l.tone)).filter((t) => t === "bad" || t === "warn")];
  return { n: tones.length, tone: tones.includes("bad") ? "bad" : tones.length ? "warn" : "" };
}

// The page head's right side: the snapshot's age (red when stale) and the graph of it.
function railAge(r, grafana) {
  const loop = r?.human_in_loop ? `${statePill("human in loop: on", "warn")} ` : "";
  const age = r?.as_of ? (r.stale ? `<span class="rstop">as of ${esc(r.as_of)} (stale)</span>` : `as of ${esc(r.as_of)}`)
    : r?.stale ? `<span class="rstop">age unknown</span>` : r?.reading ? "reading" : "";
  const graph = grafana ? ` <a class="glink" href="${esc(grafana)}/d/kb-agents-overview" target="_blank" rel="noopener">graph</a>` : "";
  return loop || age || graph ? `<span class="muted fnote">${loop}${age}${graph}</span>` : "";
}
