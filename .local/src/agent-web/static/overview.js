"use strict";
// The Overview tab (`kblab`): is everything OK? Work's, the agents' and ops'
// headline cards from /api/overview (hub_core::cards::overview), each section under a heading that
// opens its site. A card links to its tab (`#flow`, `#infra`); route() hands a tab another site owns
// to that site's host (app.js leaveFor), so a card opens its own subdomain. The vitals
// (/api/vitals, hub_core::vitals, fleet-bench's agent KPIs) head the Agents section, its off rows
// open. The agents and ops sites have no root tab: `#agents` and `#ops` open their section here.
// Last, the Directory (/api/directory, hub_core::sites::List::directory): every system the site
// list names as one shared table (table.js, the plain view keys), its section a facet, each name
// opening it in a new tab.

// Prometheus is read on a minute's cache server-side, and the cards' reads are the ones their tabs
// keep, so a faster re-read would only repeat them.
const OVERVIEW_REFRESH_MS = 60e3;
// open keeps the vitals fold as the reader left it across repaints (paint records data-k folds).
const ovst = { data: null, err: null, secs: null, secsErr: null, open: {} };

// Where a site opens: its host when there is a site list, else its first tab on this host.
function siteHref(site) {
  const to = SITE && SITE.origins && SITE.origins[site];
  if (to && to !== location.origin) return to + "/";
  return hrefTo("tab", TAB_NAMES.find((n) => TAB_SITE[n] === site) || HOME_TAB);
}
const siteHost = (site) => { const to = SITE && SITE.origins && SITE.origins[site]; return to ? to.replace(/^https?:\/\//, "") : ""; };

// What each read fills in ovst: its answer and its error. The last good answer stays up under a
// failed re-read, said above it. The Directory's read is its table's (dirT), under the URL's view.
const OVERVIEW_READS = { "/api/vitals": ["data", "err"], "/api/overview": ["secs", "secsErr"] };
function ovTake(p) {
  if (p.key === "/api/directory") { const want = dirT.path(); if (p.path === want || p.errPath === want) dirT.take(p); return; }
  const [k, ek] = OVERVIEW_READS[p.key] || [];
  if (!k) return;
  if (p.data !== undefined) ovst[k] = p.data;
  ovst[ek] = p.err;
}

const DIR_COLS = { system: ["system"], section: ["section"], host: ["host"] };

// The Directory's head: the systems counted, the read error over the last read, a line naming any
// host left out because its URL is not one to open, and one naming any site the list gives no host.
function dirHead() {
  const d = dirT.data;
  const err = dirT.err ? errPanel(dirT.err + (d ? ", showing the last read" : "")) : "";
  const left = d && d.skipped.length ? `<div class="cline warn">Left out, no URL to open: ${esc(d.skipped.map(shownFull).join(", "))}</div>` : "";
  const unlisted = d && d.unlisted.length ? `<div class="cline warn">No host in the site list, ${NOT_READ}: ${esc(d.unlisted.map(shownFull).join(", "))}</div>` : "";
  return secHead("directory", "Directory", d ? d.table.total : null, left || unlisted ? "warn" : "") + err + left + unlisted;
}

// The rows, or why there are none: a filter that empties the table says so with a way back.
function dirBody() {
  const d = dirT.data, t = d.table;
  if (!d.rows.length) return t.total ? tblEmpty(t, NO_DATA) : `<div class="empty">${esc(NO_DATA)}</div>`;
  return tblPanel(tblHead(t, DIR_COLS), d.rows.map((h, i) =>
    `<tr><td>${tblLink(tblLinks(t, i).system, shownFull(h.name))}</td><td class="muted">${esc(shownFull(h.section))}</td><td class="muted">${esc(h.host)}</td></tr>`));
}

// The Directory's view and its repaint around a search or a dropdown in use.
const dirT = tblTab({
  tab: "kblab", id: "dir", el: "kblab", api: "/api/directory",
  head: dirHead, body: dirBody, render: () => renderOverview(),
});

function directoryHtml() {
  const d = dirT.data;
  if (!d) return dirHead() + (dirT.err ? "" : '<div class="empty">Reading...</div>');
  const t = d.table;
  const body = tblBodyFirst(t, dirBody);
  return `<div data-tbl=""><div id="dir-head">${dirHead()}</div>${tblBar("dir", t, "search, or section:public")}<div id="dir-body" class="tbl-body">${body}</div></div>`;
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
  if (v.all_ok) return `<div class="cline" id="sec-vitals">vitals: ${esc(shownFull(v.head))}${graph}</div>`;
  const rows = v.rows.map((r) => { const c = levelClass(r.tone);
    return `<div class="cline vital${c ? ` ${c}` : ""}"><b>${esc(shownFull(r.question))}</b> ${esc(r.parts.map(shownFull).join("; "))}</div>`; }).join("");
  const sum = `<span class="warn">vitals: ${esc(shownFull(v.head))}</span>`;
  return fold("cfold", sum, rows, { k: "vitals", id: "sec-vitals", open: secOpen(ovst.open, "vitals") }) + (graph ? `<div class="cline">${graph}</div>` : "");
}

// The cards of one section, or why there are none.
const cardsOf = (s) => s.cards.length ? `<div class="kgrid">${s.cards.map(cardHtml).join("")}</div>` : `<div class="empty">${esc(NO_DATA)}</div>`;

// The tone a heading takes from its cards: red if any is, amber if any is not read (no tone, or an
// error), else none.
function worst(cs) {
  if (cs.some((c) => c.tone === "bad")) return "bad";
  return cs.some((c) => c.tone === "warn" || !c.tone || c.error) ? "warn" : null;
}

// A section: its heading opens its site, then its cards (red first, from the server). A card not
// read (no tone, or an error) marks its section amber, never as healthy as a green one.
function sectionHtml(s) {
  const host = siteHost(s.site);
  const head = `<a class="seclink" href="${esc(siteHref(s.site))}">` +
    secHead(s.site, s.title, host ? `${host} ->` : null, worst(s.cards)) + "</a>";
  return head + (s.site === "agents" ? vitalsLine() : "") + cardsOf(s);
}

function drawOverview() {
  const err = ovst.secsErr ? errPanel(ovst.secsErr + (ovst.secs ? ", showing the last read" : "")) : "";
  const body = ovst.secs ? ovst.secs.map(sectionHtml).join("") : ovst.secsErr ? "" : '<div class="empty">Reading...</div>';
  // With no Agents section to sit under (sections unread), the vitals still show, under the title.
  const vitals = ovst.secs && ovst.secs.some((s) => s.site === "agents") ? "" : vitalsLine();
  const el = $("kblab");
  paint(el, pageHead("", "Overview") + vitals + err + body + directoryHtml(), ovst.open);
}
// A search or dropdown in use in the Directory repaints only around it; else the page repaints.
const renderOverview = () => { if (!dirT.repaint()) drawOverview(); };

// The Overview reads the vitals, the sections and the Directory, all at once.
const ovQ = queryTab("kblab", {
  reads: () => ["/api/vitals", "/api/overview", dirT.path()],
  got: ovTake,
  draw: drawOverview,
  ms: OVERVIEW_REFRESH_MS,
});
TABS.kblab = { show: ovQ.show, onEvent: ovQ.onEvent };
