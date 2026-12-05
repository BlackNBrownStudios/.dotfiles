"use strict";
// The Overview tab (`kblab`): is everything OK? A strip to each site, then the agents' and ops'
// headline cards from /api/overview (hub_core::cards::overview), each section under a heading that
// opens its site. A card links to its tab (`#flow`, `#infra`); route() hands a tab another site owns
// to that site's host (app.js leaveFor), so a card opens its own subdomain. The vitals
// (/api/vitals, hub_core::vitals, fleet-bench's agent KPIs) are one line under the Agents heading.

// Prometheus is read on a minute's cache server-side, and the cards' reads are the ones Home keeps,
// so a faster poll would only repeat them.
const OVERVIEW_REFRESH_MS = 60e3;
// The sites the strip links to, in the sidebar's order (hub_core::layout::SITES after the Overview).
const OVERVIEW_SITES = [["work", "Work"], ["agents", "Agents"], ["ops", "Ops"]];
// open keeps the vitals fold as the reader left it across repaints (paint records data-k folds).
const ovst = { data: null, err: null, secs: null, secsErr: null, open: {} };

// Where a site opens: its host when there is a site list, else its first tab on this host.
function siteHref(site) {
  const to = SITE && SITE.origins && SITE.origins[site];
  if (to && to !== location.origin) return to + "/";
  return "#" + (TAB_NAMES.find((n) => TAB_SITE[n] === site) || HOME_TAB);
}
const siteHost = (site) => { const to = SITE && SITE.origins && SITE.origins[site]; return to ? to.replace(/^https?:\/\//, "") : ""; };

const refreshVitals = coalesce(async () => {
  try { ovst.data = await api("/api/vitals"); ovst.err = null; } catch (e) { ovst.err = e.message; }
  if (st.tab === "kblab") drawOverview();
});

// The last good sections stay up under a failed read, said above them.
const refreshSections = coalesce(async () => {
  try { ovst.secs = await api("/api/overview"); ovst.secsErr = null; } catch (e) { ovst.secsErr = e.message; }
  if (st.tab === "kblab") drawOverview();
});

// The vitals as one line: the tally (warn while any is off or unread), the Grafana trend, and the
// off rows folded under it, open until the reader folds them (dashboards rules 3 and 4). The trend
// link sits beside the fold, never in its summary, so following it does not toggle the fold.
function vitalsLine() {
  const d = ovst.data;
  if (!d) return ovst.err ? `<div class="cline warn" id="sec-vitals">vitals: ${esc(ovst.err)}</div>` : `<div class="cline muted" id="sec-vitals">vitals: reading...</div>`;
  const v = d.vitals;
  if (!v) return `<div class="cline warn" id="sec-vitals">vitals: Prometheus answered, but no vitals could be read from it.</div>`;
  const graph = d.grafana ? ` <a class="glink" href="${esc(d.grafana)}/d/kb-agents-overview" target="_blank" rel="noopener">graph</a>` : "";
  if (v.all_ok) return `<div class="cline" id="sec-vitals">vitals: ${esc(v.head)}${graph}</div>`;
  const rows = v.rows.map((r) => { const c = levelClass(r.tone);
    return `<div class="cline vital${c ? ` ${c}` : ""}"><b>${esc(r.question)}</b> ${esc(r.parts.join("; "))}</div>`; }).join("");
  const sum = `<span class="warn">vitals: ${esc(v.head)}</span>`;
  return fold("cfold", sum, rows, { k: "vitals", id: "sec-vitals", open: secOpen(ovst.open, "vitals") }) + (graph ? `<div class="cline">${graph}</div>` : "");
}

// A section: its heading opens its site, then its cards (red first, from the server). A card not
// read (no tone, or an error) marks its section amber, never as healthy as a green one.
function sectionHtml(s) {
  const bad = s.cards.some((c) => c.tone === "bad");
  const warn = s.cards.some((c) => c.tone === "warn" || !c.tone || c.error);
  const host = siteHost(s.site);
  const head = `<h2 class="sec${bad ? " bad" : warn ? " warn" : ""}" id="sec-${esc(s.site)}"><a href="${esc(siteHref(s.site))}">${esc(s.title)}</a>` +
    (host ? ` <span class="n">${esc(host)} -&gt;</span>` : "") + `</h2>`;
  const extra = s.site === "agents" ? vitalsLine() : "";
  const cards = s.cards.length ? `<div class="kgrid">${s.cards.map(cardHtml).join("")}</div>` : `<div class="empty">${esc(NO_DATA)}</div>`;
  return head + extra + cards;
}

function drawOverview() {
  const strip = `<div class="cline">${OVERVIEW_SITES.map(([id, t]) => `<a href="${esc(siteHref(id))}">${esc(t)} -&gt;</a>`).join(" &nbsp; ")}</div>`;
  const err = ovst.secsErr ? errPanel(ovst.secsErr + (ovst.secs ? ", showing the last read" : "")) : "";
  const body = ovst.secs ? ovst.secs.map(sectionHtml).join("") : ovst.secsErr ? "" : '<div class="empty">Reading...</div>';
  // With no Agents section to sit under (sections unread), the vitals still show, under the strip.
  const vitals = ovst.secs && ovst.secs.some((s) => s.site === "agents") ? "" : vitalsLine();
  const el = $("kblab");
  paint(el, strip + vitals + err + body, ovst.open);
  packCards(el);
}

const refreshAll = () => Promise.all([refreshVitals(), refreshSections()]);
const pollOverview = poll("kblab", refreshAll, OVERVIEW_REFRESH_MS);
TABS.kblab = {
  show() { drawOverview(); pollOverview(); },
  onEvent(ev) { if (ev.kind === "resync" && st.tab === "kblab") refreshAll(); },
};
