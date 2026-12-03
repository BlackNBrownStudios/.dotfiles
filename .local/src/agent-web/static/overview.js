"use strict";
// The Overview tab (`kblab`): is everything OK? It holds the vitals, the fleet's front page, from
// /api/vitals (hub_core::vitals), which Home drew until the sites split (Home asks "what needs me?").
// Money follows from /api/money (hub_core::cards::money_card), its own read so a slow store never holds
// the vitals; the other sites' headline cards come in later phases.

// Prometheus is read on a minute's cache server-side, so a faster poll would only repeat it.
const OVERVIEW_REFRESH_MS = 60e3;
const ovst = { data: null, err: null, money: null, moneyErr: null };

const refreshOverview = coalesce(async () => {
  try { ovst.data = await api("/api/vitals"); ovst.err = null; } catch (e) { ovst.err = e.message; }
  if (st.tab === "kblab") drawOverview();
});

// The last good card stays up under a failed read, said beside it.
const refreshMoney = coalesce(async () => {
  try { ovst.money = await api("/api/money"); ovst.moneyErr = null; } catch (e) { ovst.moneyErr = e.message; }
  if (st.tab === "kblab") drawOverview();
});

// Money: its card, or why there is none; never an empty section.
function moneyHtml() {
  const err = ovst.moneyErr ? `<div class="cline warn">${esc(ovst.moneyErr)}${ovst.money ? ", showing the last read" : ""}</div>` : "";
  const card = ovst.money ? `<div class="kgrid">${cardHtml(ovst.money)}</div>` : ovst.moneyErr ? "" : '<div class="empty">Reading...</div>';
  return secHead("money", "Money", null, ovst.moneyErr ? "warn" : "") + err + card;
}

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
  const vitals = d ? (ovst.err ? errPanel(ovst.err) : "") + vitalsHtml(d) : ovst.err ? errPanel(ovst.err) : '<div class="empty">Reading...</div>';
  const el = $("kblab");
  paint(el, vitals + moneyHtml());
  packCards(el);
}

const refreshAll = () => Promise.all([refreshOverview(), refreshMoney()]);
const pollOverview = poll("kblab", refreshAll, OVERVIEW_REFRESH_MS);
TABS.kblab = {
  show() { drawOverview(); pollOverview(); },
  onEvent(ev) { if (ev.kind === "resync" && st.tab === "kblab") refreshAll(); },
};
