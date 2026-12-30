"use strict";
// Flow's dispatch link: its panel under the rail (`#flow/controls`, queue.js draws it while the link
// is picked). The panel is described once (hub_core::flow::controls, drawn by hub-tui too): "Dispatch
// now" (/api/dispatch/now: the last pass, each limit it judged with the binding one marked, the
// queue's counts and the projects dispatch leaves waiting), then the controls dispatch reads: the
// registry rows of /api/settings where the description's `settings-group` control stands (intake.js
// draws it) and each project's dispatch switch and focus (/api/settings/projects, the
// `gate-dispatch` and `project-focus` controls). The fleet-wide switch is the dispatch hold, the
// panel's own Hold button above. Its writes are settings.js's (`settingsProjectSet`); its render
// repaints this panel while Flow shows. Both reads happen only while the panel is picked
// (dashboards rule 10).

// "Dispatch now", read only while this panel is picked (queue.js flowQ), at Flow's pace.
const dnow = { data: null, err: null };
const DNOW_PATH = "/api/dispatch/now";

const controlsSec = () => sset.projects?.dispatch?.page?.[0];
const controlsTable = () => controlsSec()?.parts.find((p) => p.kind === "table");

// The projects' table (prefix CONTROLS_PRE, declared in settings.js beside the read that sends it).
// settings.js's read sends its view; the description holds its rows.
const controlsT = tblTab({
  tab: "flow", id: "flow-dp", el: "flow", pre: CONTROLS_PRE, hint: "search, or dispatch:off", refresh: () => settingsRefresh(),
  table: () => { const t = controlsTable(); return t && viewSummary(t); }, open: () => sset.open, wrap: (h) => `<div data-tbl="${CONTROLS_PRE}">${h}</div>`,
  body: () => viewRows(controlsTable()), render: () => settingsRender(),
});
VIEW_TABS.set(controlsT.id, controlsT);

// A project's dispatch switch (off: dispatch starts none of its rows) and focus (its release
// windows run as sprints until it ends): the choices are the description's, the one in force `on`.
VIEW_CTL["gate-dispatch"] = gateSwitch("dispatch", ["on", "off"], ["Turn on", "Turn off"]);
VIEW_CTL["project-focus"] = (c) => {
  const [profile, ...name] = c.target.split("/");
  const on = c.opts.find((o) => o.on) || c.opts[0];
  return " " + setPick(on?.pick, c.opts.map((o) => [o.pick, shownFull(o.name)]), setProj({ profile, name: name.join("/") }, "prio"));
};
// A waiting project's name puts it in the switch table's search, so its own row is the one shown.
VIEW_CTL["dispatch-find"] = (c) => ` <a href="${hrefTo("section", "flow/controls")}" data-dnow-pick="${esc(c.target)}">switch</a>`;
$("flow").addEventListener("click", (e) => {
  const a = e.target.closest?.("a[data-dnow-pick]");
  if (!a) return;
  e.preventDefault();
  controlsT.view({ q: a.dataset.dnowPick });
});

function dispatchNow() {
  const s = dnow.data?.page?.[0];
  return s ? stalePanel(dnow.err) + intakeSec(s) : readPanel(dnow.err, "Reading the dispatch picture...");
}

// The registry rows of the `inner` panel, as Settings draws them, each group's rows in one table.
const REGISTRY_CTL = "settings-group";
VIEW_CTL[REGISTRY_CTL] = (c) => {
  const d = sset.data;
  if (!d) return readPanel(sset.err, "Reading the settings...");
  if (d.error) return stalePanel(sset.err) + errPanel(errText(d.error), { card: true });
  const items = d.groups.filter((g) => g.inner === c.target).flatMap((g) => g.items);
  return stalePanel(sset.err) + setTable(items, settingsRowOpts());
};

function dispatchControls() {
  const s = controlsSec();
  // A refused switch click leaves its words here, as settingsProjectSet writes them.
  if (s) return errPanel(sset.msg["p:"], { id: "set-msg-projects" }) + intakeSec(s);
  // The projects read failed or is not back: the registry rows come from /api/settings, so they stay.
  return secHead("", "Controls", null, "", "h3") + VIEW_CTL[REGISTRY_CTL]({ target: "dispatch" }) + readPanel(sset.projectsErr, "Reading the projects...");
}

// The picture reads on its own source, so its own box lets dispatchPaint repaint it alone.
const dispatchInner = () => `<div id="q-dnow">${dispatchNow()}</div>` + dispatchControls();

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
