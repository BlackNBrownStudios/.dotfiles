"use strict";
// The dispatch link's panel on Flow (`#flow/controls`, queue.js draws it under the rail when
// dispatch is picked): what fleet-dispatch reads to pick and start a row. First the registry groups
// hub_core::settings_page::DISPATCH_GROUPS names (dispatch, class mix, row kinds), edited as on
// Settings, then each project's dispatch switch, share and focus, a setrow.js row each. The fleet-wide switch is the
// dispatch hold, the panel's own Hold button above; Reap and Restore are the link's actions there.
// Above them all, "Dispatch now" (/api/dispatch/now, hub_core::dispatch_now): the last pass, each
// limit it judged with the binding one marked, the queue's counts and the projects dispatch leaves
// waiting.
// The writes are settings.js's (`settingsSend`, `settingsProjectSet`, ...); its render repaints this
// panel while Flow shows. The read happens only while the panel is picked (dashboards rule 10).

// The projects' table (prefix CONTROLS_PRE, declared in settings.js beside the read that sends it).
// settings.js's read draws it; this keeps its view and its repaint.
const CONTROLS_COLS = { project: ["project", "n"], stage: ["stage", "muted"], dispatch: ["dispatch", "", true], share: ["share", "", true], focus: ["focus", "", true] };
const controlsT = tblTab({
  tab: "flow", id: "flow-dp", el: "flow", pre: CONTROLS_PRE, hint: "search, or dispatch:off", refresh: () => settingsRefresh(),
  table: () => sset.projects?.dispatch?.table, open: () => sset.open, wrap: (h) => `<div data-tbl="${CONTROLS_PRE}">${h}</div>`,
  body: () => controlsBody(sset.projects), render: () => settingsRender(),
});

// Each project's dispatch (off: dispatch starts none of its rows; core: only its core rows; backfill:
// only once no other board has a row that qualifies; the words come from the server), share (the most of the starts
// dispatch gives it) and focus (its release windows run as sprints until it ends). A share the pick
// does not list (set by hand, 33) stays shown as it is.
function controlsBody(g) {
  const t = g.dispatch;
  if (!t.rows.length) return tblEmpty(t.table, "No project is set up.", "panel muted");
  const rows = t.rows.map((r) => {
    const shares = r.share == null || SETTINGS_SHARES.some(([w]) => w === String(r.share)) ? SETTINGS_SHARES : [...SETTINGS_SHARES, [String(r.share), `${r.share}%`]];
    return setProjRow(r, [{ html: esc(r.stage || "-"), cls: "muted" }, setSeg(String(r.dispatch), g.dispatch_words || [], setProj(r, "dispatch"), "dispatch"),
      setPick(r.share == null ? "none" : r.share, shares, setProj(r, "share")), setPick(r.prio === "focus" ? "keep" : "normal", controlsFocus(r, g.focus_hours || []), setProj(r, "prio"))]);
  });
  return tblPanel(tblHead(t.table, CONTROLS_COLS), rows, "setrows");
}

// A project's focus: normal, or focus for a length; a pick posts the Projects tab's own route
// (/api/projects/prio), which `notes projects --prio` writes. A focus in force reads as its end.
function controlsFocus(r, hours) {
  const on = r.prio === "focus";
  return [["normal", "normal"], [on ? "keep" : "focus", on ? `focus until ${r.focus_until || "?"}` : "focus"], ...hours.map((h) => [`focus:${h}`, `focus ${h}h`])];
}

function dispatchProjects(g) {
  if (!g) return readPanel(sset.projectsErr, "Reading the projects...");
  if (g.error) return errPanel(errText(g.error), { card: true });
  return secHead("", "Projects", g.dispatch.table.total, "", "h3") + errPanel(sset.msg["p:"], { id: "set-msg-projects" }) + controlsT.html() +
    `<div class="muted fold">Each switch is a tag on the project's page (<code>#dispatch/off</code>, <code>#dispatch/core</code>, <code>#dispatch/backfill</code>, <code>#dispatch/share/N</code>, <code>#prio/focus</code>); <code>notes projects --switches</code> lists them. Focus posts the Projects tab's own route.</div>`;
}


// "Dispatch now": the picture of the last pass. Read only while this panel is picked (queue.js
// flowQ), at Flow's pace. A source that failed says so in its own line and leaves the rest.
const dnow = { data: null, err: null };
const DNOW_PATH = "/api/dispatch/now";
// An outcome's hue (dashboards rule 5): a held pass is amber, a failed one red, a quiet one grey.
const DNOW_TONE = { WORKED: "", NOOP: "muted", BLOCKED: "warn", FAILED: "bad", STALLED: "bad" };
const DNOW_WAITS = { off: "starts none of its rows", core: "starts only its core rows", backfill: "taken once no other board has a row" };

// The lease holder's last pass (hub_core::pass_health), the same on every machine: a pass the unit
// stopped is amber, red when pass_health marks it red (the dispatch node's own judgment), and a
// stale stop (Pass::at, older than the pass cadence) stays amber.
function dnowPass(d) {
  if (d.pass_error) return errPanel(errText(d.pass_error), { card: true });
  const p = d.last_pass;
  if (!p) return `<div class="muted">No dispatch pass is recorded in the dispatch store.</div>`;
  const when = p.epoch ? `${clock(p.epoch * 1e3)}, ${ago(p.epoch)} ago` : "time unknown";
  const slow = p.slowest ? `slowest step ${shownFull(p.slowest.name)} ${durSecs(p.slowest.secs)}` : "";
  const [word, tone, verb, extra] = p.stopped
    ? ["stopped", p.red ? "bad" : "warn", "at", p.red ? `, ${p.stops_in_row} in a row` : p.stale ? ", none ended since" : ""]
    : [p.outcome || "no outcome", DNOW_TONE[p.outcome] ?? "", "ran", p.started ? `, started ${p.started}` : ""];
  const head = `<span class="${tone}">${esc(word)}</span> <span class="muted">${esc(p.host)}, ${esc(when)}, ${verb} ${durSecs(p.secs)}${extra}</span>`;
  const why = [shownFull(p.gate), slow].filter(Boolean).join("; ");
  return `<div>${head}</div>` + (why ? `<div class="wrap muted">${esc(why)}</div>` : "");
}

// Ready and held are the rail's own counts (hub_core::queue::Queued): `-` when agent-queue sent none.
const dnowCounts = (c) => {
  const n = (v) => (v == null ? "-" : v);
  return `${n(c.ready)} ready, ${n(c.held)} held by a gate, ${c.asks} waiting on an ask`;
};

function dnowLimits(d) {
  if (d.limits_error) return errPanel(errText(d.limits_error), { card: true });
  const head = `<tr><th data-role="lead">limit</th><th data-role="glance" data-named>now</th><th data-role="glance" data-named>cap</th><th title="what is left under the cap">room</th><th></th></tr>`;
  const rows = d.limits.map((l) => `<tr${l.binding ? ' class="warn"' : ""}><td class="n">${esc(shownFull(l.label))}</td><td class="n">${esc(shownFull(l.now))}</td><td class="n muted">${esc(shownFull(l.cap) || "-")}</td>` +
    `<td class="n muted">${esc(shownFull(l.room) || "-")}</td><td>${l.binding ? '<span class="warn" title="what held the last pass">binding</span>' : `<span class="muted">${esc(l.note.text)}</span>`}</td></tr>`);
  return tblPanel(head, rows);
}

function dnowWaiting(d) {
  if (d.waiting_error) return secHead("", "Not taken now", "", "", "h3") + errPanel(errText(d.waiting_error), { card: true });
  if (!d.waiting.length) return "";
  const rows = d.waiting.map((w) => `<div class="row"><span class="n">${esc(w.project)}</span> <span class="${w.dispatch === "off" ? "warn" : "muted"}" title="${esc(DNOW_WAITS[w.dispatch] || "")}">${esc(w.dispatch)}</span> ` +
    `<span class="muted">${w.open} open</span> <a href="${hrefTo("section", "flow/controls")}" data-dnow-pick="${esc(w.project)}">switch</a></div>`);
  return secHead("", "Not taken now", d.waiting.length, "", "h3") + `<div class="panel">${rows.join("")}</div>`;
}

function dispatchNow() {
  if (!dnow.data) return readPanel(dnow.err, "Reading the dispatch picture...");
  const d = dnow.data;
  return stalePanel(dnow.err) + secHead("", "Dispatch now", "", d.held ? "warn" : "", "h3") +
    `<div class="panel">${dnowPass(d)}${d.held ? `<div class="warn">Held: ${esc(shownFull(d.held))}</div>` : ""}` +
    (d.counts ? `<div>${esc(dnowCounts(d.counts))}</div>` : errPanel(errText(d.counts_error))) + `</div>` +
    secHead("", "Limits", d.limits.length, "", "h3") + dnowLimits(d) + dnowWaiting(d);
}

// A project's name in the block puts it in the switch table's search, so its own row is the one shown.
$("flow").addEventListener("click", (e) => {
  const a = e.target.closest?.("a[data-dnow-pick]");
  if (!a) return;
  e.preventDefault();
  controlsT.view({ q: a.dataset.dnowPick });
});

// The dispatch groups, then the projects.
function dispatchControls(d) {
  const groups = d.groups.filter((g) => g.inner === "dispatch").map((g) =>
    secHead("", g.title.text, g.items.length, "", "h3") + setTable(g.items, settingsRowOpts())).join("");
  return groups + dispatchProjects(sset.projects);
}

// The picture reads on its own source, so a settings read that failed leaves it drawn; its own box
// lets dispatchPaint repaint it alone.
function dispatchInner() {
  return `<div id="q-dnow">${dispatchNow()}</div>` + (!sset.data ? readPanel(sset.err, "Reading the settings...")
    : stalePanel(sset.err) + (sset.data.error ? errPanel(errText(sset.data.error), { card: true }) : dispatchControls(sset.data)));
}

// settings.js's render calls this while Flow shows: the panel repaints in place, and the field in
// use keeps focus through the repaint, as on Settings.
function dispatchPaint() {
  const el = $("q-controls");
  if (!el) return;
  // The picture reads on its own, so it repaints even while the switch table holds focus.
  const now = el.querySelector("#q-dnow");
  if (now) paint(now, dispatchNow());
  if (controlsT.repaint()) return;
  const f = settingsFocus();
  paint(el, dispatchInner(), sset.open);
  if (f) el.querySelector(f[0])?.focus();
}

// queue.js draws this under the rail; Flow's reads (queue.js flowQ) read the settings it shows.
const DISPATCH = {
  html: () => `<div id="q-controls">${dispatchInner()}</div>`,
};
