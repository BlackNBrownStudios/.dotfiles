"use strict";
// The dispatch link's panel on Flow (`#flow/controls`, queue.js draws it under the rail when
// dispatch is picked): what fleet-dispatch reads to pick and start a row. First the registry groups
// hub_core::settings_page::DISPATCH_GROUPS names (dispatch, class mix, row kinds), edited as on
// Settings, then each project's dispatch switch, share and focus. The fleet-wide switch is the
// dispatch hold, the panel's own Hold button above; Reap and Restore are the link's actions there.
// The writes are settings.js's (`settingsSend`, `settingsProjectSet`, ...); its render repaints this
// panel while Flow shows. The read happens only while the panel is picked (dashboards rule 10).

// The projects' table: its view keys carry this prefix (dpq, dps, ...) in the URL and in
// /api/settings (settings.rs DISPATCH_PRE). settings.js's read draws it; this keeps its view and its repaint.
const CONTROLS_PRE = "dp";
const CONTROLS_COLS = { project: ["project", "n"], stage: ["stage", "muted"], dispatch: ["dispatch", "", true], share: ["share", "", true], focus: ["focus", "", true] };
const controlsT = tblTab({
  tab: "flow", id: "flow-dp", el: "flow", pre: CONTROLS_PRE, hint: "search, or dispatch:off", refresh: () => settingsRefresh(),
  table: () => sset.data?.projects.dispatch?.table, open: () => sset.open, wrap: (h) => `<div data-tbl="${CONTROLS_PRE}">${h}</div>`,
  body: () => controlsBody(sset.data.projects), render: () => settingsRender(),
});

// Each project's dispatch (off: dispatch starts none of its rows), share (the most of the starts
// dispatch gives it) and focus (its release windows run as sprints until it ends). A share the pick
// does not list (set by hand, 33) stays shown as it is.
function controlsBody(g) {
  const t = g.dispatch;
  if (!t.rows.length) return tblEmpty(t.table, "No project is set up.", "panel muted");
  const rows = t.rows.map((r) => {
    const shares = r.share == null || SETTINGS_SHARES.some(([w]) => w === String(r.share)) ? SETTINGS_SHARES : [...SETTINGS_SHARES, [String(r.share), `${r.share}%`]];
    const share = { ...r, share: r.share == null ? "none" : r.share };
    return `<tr><td class="n">${esc(`${r.profile}/${r.name}`)}</td><td class="muted">${esc(r.stage || "-")}</td>` +
      settingsToggle(r, "dispatch", ["on", "off"]) +
      settingsSwitch(share, "share", shares) + settingsPrio(r, g.focus_hours || []) + `</tr>`;
  });
  return tblPanel(tblHead(t.table, CONTROLS_COLS), rows);
}

function dispatchProjects(g) {
  if (g.error) return errPanel(g.error, { card: true });
  return secHead("", "Projects", g.dispatch.table.total, "", "h3") + errPanel(sset.msg["p:"], { id: "set-msg-projects" }) + controlsT.html() +
    `<div class="muted fold">Each switch is a tag on the project's page (<code>#dispatch/off</code>, <code>#dispatch/share/N</code>, <code>#prio/focus</code>); <code>notes projects --switches</code> lists them. Focus posts the Projects tab's own route.</div>`;
}

// The dispatch groups, then the projects.
function dispatchControls(d) {
  const groups = d.groups.filter((g) => g.inner === "dispatch").map((g) =>
    secHead("", g.title.text, g.items.length, "", "h3") + `<div class="panel">${g.items.map((i) => settingsItem(i)).join("")}</div>`).join("");
  return groups + dispatchProjects(d.projects);
}

function dispatchInner() {
  return !sset.data ? readPanel(sset.err, "Reading the settings...")
    : stalePanel(sset.err) + (sset.data.error ? errPanel(sset.data.error, { card: true }) : dispatchControls(sset.data));
}

// settings.js's render calls this while Flow shows: the panel repaints in place, and the field in
// use keeps focus through the repaint, as on Settings.
function dispatchPaint() {
  const el = $("q-controls");
  if (!el || controlsT.repaint()) return;
  const f = settingsFocus();
  paint(el, dispatchInner(), sset.open);
  if (f) el.querySelector(f[0])?.focus();
}

// queue.js calls these: html under the rail, show when dispatch is picked, onEvent on the kinds
// that move a setting.
const DISPATCH = {
  html: () => `<div id="q-controls">${dispatchInner()}</div>`,
  show() {
    settingsOnFlow();
    settingsRefresh();
  },
  onEvent(ev) {
    if (ev.kind === "settings" || ev.kind === "resync") settingsRefresh();
  },
};
