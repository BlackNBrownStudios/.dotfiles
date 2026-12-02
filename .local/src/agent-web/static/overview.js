"use strict";
// The Overview tab (`kblab`): is everything OK? It holds the vitals, the fleet's front page, from
// /api/vitals (hub_core::vitals), which Home drew until the sites split (Home asks "what needs me?").
// The tab shows each site's headline cards in later phases; today it is the vitals alone.

// Prometheus is read on a minute's cache server-side, so a faster poll would only repeat it.
const OVERVIEW_REFRESH_MS = 60e3;
const ovst = { data: null, err: null };

const refreshOverview = coalesce(async () => {
  try { ovst.data = await api("/api/vitals"); ovst.err = null; } catch (e) { ovst.err = e.message; }
  if (st.tab === "kblab") drawOverview();
});

// Vitals: its tally (warn while any is off or unread) and the Grafana trend, then a row per
// question unless all are on target (dashboards rule 4).
function vitalsHtml(d) {
  const v = d.vitals;
  if (!v) return secHead("vitals", "Vitals", null, "warn") + `<div class="cline warn">Prometheus answered, but no vitals could be read from it.</div>`;
  const graph = d.grafana ? ` <a class="glink" href="${esc(d.grafana)}/d/kb-agents-overview" target="_blank" rel="noopener">graph</a>` : "";
  return secHead("vitals", "Vitals", null, v.all_ok ? null : "warn") +
    `<div class="cline${v.all_ok ? "" : " warn"}">${esc(v.head)}${graph}</div>` +
    (v.all_ok ? "" : v.rows.map((r) => { const c = levelClass(r.tone);
      return `<div class="cline vital${c ? ` ${c}` : ""}"><b>${esc(r.question)}</b> ${esc(r.parts.join("; "))}</div>`; }).join(""));
}

function drawOverview() {
  const d = ovst.data;
  paint($("kblab"), d ? (ovst.err ? errPanel(ovst.err) : "") + vitalsHtml(d) : ovst.err ? errPanel(ovst.err) : '<div class="empty">Reading...</div>');
}

const pollOverview = poll("kblab", refreshOverview, OVERVIEW_REFRESH_MS);
TABS.kblab = {
  show() { drawOverview(); pollOverview(); },
  onEvent(ev) { if (ev.kind === "resync" && st.tab === "kblab") refreshOverview(); },
};
