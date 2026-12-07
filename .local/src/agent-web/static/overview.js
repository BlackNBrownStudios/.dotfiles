"use strict";
// The Overview tab (`kblab`): is everything OK? A strip to each site, then work's, the agents' and ops'
// headline cards from /api/overview (hub_core::cards::overview), each section under a heading that
// opens its site. A card links to its tab (`#flow`, `#infra`); route() hands a tab another site owns
// to that site's host (app.js leaveFor), so a card opens its own subdomain. The vitals
// (/api/vitals, hub_core::vitals, fleet-bench's agent KPIs) are the Agents root's; under the
// Agents heading here they are one line linking there.
// Last, the Directory (/api/directory, hub_core::sites::List::directory): every system the site
// list names, one shared table (table.js) with its section as a column and a facet, each name
// opening it in a new tab. Its view keys carry the prefix `d` (dq, ds, dsort, ddir, dpg).
// The Agents and Ops roots (tabs `agents` and `ops`, ids equal to their sites, hub_core::cards::site)
// draw their own section of the same read: its cards, red first, and on Agents the vitals.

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
  return hrefTo("tab", TAB_NAMES.find((n) => TAB_SITE[n] === site) || HOME_TAB);
}
const siteHost = (site) => { const to = SITE && SITE.origins && SITE.origins[site]; return to ? to.replace(/^https?:\/\//, "") : ""; };

// The site roots that draw a section of the Overview's read.
const SITE_ROOTS = ["agents", "ops"];
// Repaints whichever page of this file is open.
function drawOpen() {
  if (st.tab === "kblab") renderOverview();
  else if (SITE_ROOTS.includes(st.tab)) drawSite(st.tab);
}

const refreshVitals = coalesce(async () => {
  try { ovst.data = await api("/api/vitals"); ovst.err = null; } catch (e) { ovst.err = e.message; }
  drawOpen();
});

// The last good sections stay up under a failed read, said above them.
const refreshSections = coalesce(async () => {
  try { ovst.secs = await api("/api/overview"); ovst.secsErr = null; } catch (e) { ovst.secsErr = e.message; }
  drawOpen();
});

// The Directory reads itself with its view keys; drawOverview draws it. The last good read stays
// up under a failed one, said above it (tblTab's stale line).
const dirT = tblTab({
  tab: "kblab", id: "ov-dir", el: "kblab", pre: "d", api: "/api/directory", hint: "search, or section:Ops",
  open: () => ovst.open, body: (t) => directoryBody(t.data), wrap: (html) => `<div data-tbl="d">${html}</div>`, render: () => renderOverview(),
});

const DIR_COLS = { name: ["system"], section: ["section"], host: ["host"] };
function directoryBody(d) {
  const t = d.table, rows = d.rows || [];
  return rows.length ? tblPanel(tblHead(t, DIR_COLS), rows.map((h) => `<tr><td>${tblLink(h.url, h.name)}</td><td class="muted">${esc(shownFull(h.section))}</td><td class="muted">${esc(h.host)}</td></tr>`))
    : `<div class="empty">${t.total ? "No system matches." : esc(NO_DATA)}</div>`;
}

// The Directory: its heading counts the systems, then the table, a line naming any host left out
// because its URL is not one to open, and one naming any site the list gives no host.
function directoryHtml() {
  const d = dirT.data, v = d?.table;
  if (!v) return secHead("directory", "Directory", null, "") + (dirT.err ? errPanel(dirT.err) : '<div class="empty">Reading...</div>');
  let body = dirT.html();
  if (d.skipped.length) body += `<div class="cline warn">Left out, no URL to open: ${esc(d.skipped.join(", "))}</div>`;
  if (d.unlisted.length) body += `<div class="cline warn">No host in the site list, ${NOT_READ}: ${esc(d.unlisted.join(", "))}</div>`;
  return secHead("directory", "Directory", v.total, d.skipped.length || d.unlisted.length ? "warn" : "") + body;
}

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

// The vitals as one line linking to the Agents root, where they are drawn whole.
function vitalsLink() {
  const d = ovst.data, v = d && d.vitals;
  const said = !d ? (ovst.err ? esc(ovst.err) : "reading...") : v ? esc(v.head) : NOT_READ;
  const warn = !v || !v.all_ok;
  const to = SITE && SITE.origins && SITE.origins.agents;
  const href = (to && to !== location.origin ? to + "/" : "") + hrefTo("section", "agents/vitals");
  return `<div class="cline${warn ? " warn" : ""}"><a href="${esc(href)}">vitals: ${said} -&gt;</a></div>`;
}

// The cards of one section, or why there are none.
const cardsOf = (s) => s.cards.length ? `<div class="kgrid">${s.cards.map(cardHtml).join("")}</div>` : `<div class="empty">${esc(NO_DATA)}</div>`;

// A section: its heading opens its site, then its cards (red first, from the server). A card not
// read (no tone, or an error) marks its section amber, never as healthy as a green one.
function sectionHtml(s) {
  const bad = s.cards.some((c) => c.tone === "bad");
  const warn = s.cards.some((c) => c.tone === "warn" || !c.tone || c.error);
  const host = siteHost(s.site);
  const head = `<a class="seclink" href="${esc(siteHref(s.site))}">` +
    secHead(s.site, s.title, host ? `${host} ->` : null, bad ? "bad" : warn ? "warn" : null) + "</a>";
  const extra = s.site === "agents" ? vitalsLink() : "";
  return head + extra + cardsOf(s);
}

// A site root: its title, the vitals on Agents, then its section's cards, the last good read kept
// under a failed one.
function drawSite(id) {
  const el = $(id);
  if (!el) return;
  const s = ovst.secs && ovst.secs.find((x) => x.site === id);
  const err = ovst.secsErr ? errPanel(ovst.secsErr + (ovst.secs ? ", showing the last read" : "")) : "";
  const body = s ? cardsOf(s) : ovst.secsErr ? "" : '<div class="empty">Reading...</div>';
  const title = (s && s.title) || id;
  paint(el, pageHead("", title) + (id === "agents" ? vitalsLine() : "") + err + body, ovst.open);
  packCards(el);
}

function drawOverview() {
  const strip = `<div class="cline">${OVERVIEW_SITES.map(([id, t]) => `<a href="${esc(siteHref(id))}">${esc(t)} -&gt;</a>`).join(" &nbsp; ")}</div>`;
  const err = ovst.secsErr ? errPanel(ovst.secsErr + (ovst.secs ? ", showing the last read" : "")) : "";
  const body = ovst.secs ? ovst.secs.map(sectionHtml).join("") : ovst.secsErr ? "" : '<div class="empty">Reading...</div>';
  // With no Agents section to sit under (sections unread), the vitals link still shows, under the strip.
  const vitals = ovst.secs && ovst.secs.some((s) => s.site === "agents") ? "" : vitalsLink();
  const el = $("kblab");
  paint(el, pageHead("", "Overview") + strip + vitals + err + body + directoryHtml(), ovst.open);
  packCards(el);
}

// A search or dropdown in use in the Directory keeps its focus: only the table repaints around it
// (Home's renderHome); the next read after it lets go draws the rest.
function renderOverview() {
  if (st.tab !== "kblab" || dirT.repaint()) return;
  drawOverview();
}

const refreshAll = () => Promise.all([refreshVitals(), refreshSections(), dirT.refresh()]);
const pollOverview = poll("kblab", refreshAll, OVERVIEW_REFRESH_MS);
TABS.kblab = {
  show() { renderOverview(); pollOverview(); },
  onEvent(ev) { if (ev.kind === "resync" && st.tab === "kblab") refreshAll(); },
};
// A root reads only what it draws: the sections, and on Agents the vitals.
function siteTab(id) {
  const refresh = () => Promise.all([refreshSections(), id === "agents" ? refreshVitals() : null]);
  const pollRoot = poll(id, refresh, OVERVIEW_REFRESH_MS);
  return {
    show() { drawSite(id); pollRoot(); },
    onEvent(ev) { if (ev.kind === "resync" && st.tab === id) refresh(); },
  };
}
TABS.agents = siteTab("agents");
TABS.ops = siteTab("ops");
