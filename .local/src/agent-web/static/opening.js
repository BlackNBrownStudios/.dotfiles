"use strict";
// Every site opens on one page frame (openingHtml) over the cards' own figures. Overview, Agents and
// Ops read and draw here; Work's Home reads in home.js, which hands this frame its lead and tail.
const OPENING_REFRESH_MS = 60e3;
const OPENING_SITES = Object.keys(SITE_HOME).filter((site) => site !== "work");
const openingStates = Object.fromEntries(Object.keys(SITE_HOME).map((site) => [site, { data: null, err: null, page: null, pageErr: null, open: {} }]));

// Where a site opens: its host when there is a site list, else its first tab on this host.
function siteHref(site) {
  const to = SITE && SITE.origins && SITE.origins[site];
  if (to && to !== location.origin) return to + "/";
  return hrefTo("tab", SITE_HOME[site] || HOME_TAB);
}
const siteHost = (site) => { const to = SITE && SITE.origins && SITE.origins[site]; return to ? to.replace(/^https?:\/\//, "") : ""; };

function openingTake(site, p) {
  const state = openingStates[site];
  if (p.key === "/api/directory") { const want = dirT.path(); if (p.path === want || p.errPath === want) dirT.take(p); return; }
  const k = p.key === "/api/vitals" ? "data" : p.key === "/api/opening" && (p.path === openingPath(site) || p.errPath === openingPath(site)) ? "page" : null;
  if (!k) return;
  if (p.data !== undefined && (k !== "page" || p.path === openingPath(site))) state[k] = p.data;
  state[k === "data" ? "err" : "pageErr"] = p.err;
}

const DIR_COLS = { system: ["system"], section: ["section"], host: ["host"] };

// The Directory's head: the systems counted, the read error over the last read, a line naming any
// host left out because its URL is not one to open, and one naming any site the list gives no host.
function dirHead() {
  const d = dirT.data;
  const err = dirT.err ? errPanel(dirT.err + (d ? ", showing the last read" : "")) : "";
  const left = d && d.skipped.length ? errPanel(`Left out, no URL to open: ${d.skipped.map(shownFull).join(", ")}`, { cls: "warn" }) : "";
  const unlisted = d && d.unlisted.length ? errPanel(`No host in the site list, ${NOT_READ}: ${d.unlisted.map(shownFull).join(", ")}`, { cls: "warn" }) : "";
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
  head: dirHead, body: dirBody, render: () => renderOpening("kblab"),
});

function directoryHtml() {
  const d = dirT.data;
  if (!d) return dirHead() + (dirT.err ? "" : '<div class="empty">Reading...</div>');
  const t = d.table;
  const body = tblBodyFirst(t, dirBody);
  return `<div data-tbl=""><div id="dir-head">${dirHead()}</div>${tblBar("dir", t, "search, or section:public")}<div id="dir-body" class="tbl-body">${body}</div></div>`;
}

// A vital's state as its pill, by its tone: neutral is a row with no reading.
const vitalPill = (tone) => (tone === "neutral" ? statePill("no data") : statePill(tone === "ok" ? "on target" : "off target", tone));
// The vitals as one line: the tally (warn while any is off or unread), the Grafana trend, and the
// off rows folded under it, open until the reader folds them (dashboards rules 3 and 4). The trend
// link sits beside the fold, never in its summary, so following it does not toggle the fold.
function vitalsLine(state) {
  const d = state.data;
  if (!d) return state.err ? errPanel(`vitals: ${state.err}`, { id: "sec-vitals" }) : `<div class="cline muted" id="sec-vitals">vitals: reading...</div>`;
  const v = d.vitals;
  if (!v) return errPanel("vitals: Prometheus answered, but no vitals could be read from it.", { id: "sec-vitals" });
  const graph = d.grafana ? ` <a class="glink" href="${esc(d.grafana)}/d/kb-agents-overview" target="_blank" rel="noopener">graph</a>` : "";
  if (v.all_ok) return `<div class="cline" id="sec-vitals">vitals: ${esc(shownFull(v.head))}${graph}</div>`;
  const rows = v.rows.map((r) =>
    stateLine(vitalPill(r.tone), `<b>${esc(shownFull(r.question))}</b> ${esc(r.parts.map(shownFull).join("; "))}`)).join("");
  const sum = `<span class="warn">vitals: ${esc(shownFull(v.head))}</span>`;
  return fold("cfold", sum, rows, { k: "vitals", id: "sec-vitals", open: secOpen(state.open, "vitals") }) + (graph ? `<div class="cline">${graph}</div>` : "");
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
function sectionHtml(s, state, site) {
  const host = siteHost(s.site);
  const head = `<a class="seclink" href="${esc(siteHref(s.site))}">` +
    secHead(s.site, s.title, host ? `${host} ->` : null, worst(s.cards)) + "</a>";
  return head + (site === "kblab" && s.site === "agents" ? vitalsLine(state) : "") + cardsOf(s);
}

const openingPath = (site) => "/api/opening?site=" + encodeURIComponent(site);
const openingStrip = (tiles) => `<div class="kb-tiles kb-opening">${tiles.map((t) => tile(esc(shownFull(t.label)), esc(shownFull(t.value)), viewHue(t.hue), viewRuns(t.sub), t.href, PILL_LEVEL[t.tone])).join("")}</div>`;

// One site's opening page, in the order every site keeps: the head, the nine figures, the site's
// lead, its cards (red first, from the server), then what the site keeps under them.
function openingHtml(site, lead = "", tail = "") {
  const state = openingStates[site], d = state.page;
  const err = state.pageErr ? errPanel(state.pageErr + (d ? ", showing the last read" : "")) : "";
  const body = d ? d.sections.map((s) => sectionHtml(s, state, site)).join("") : state.pageErr ? "" : '<div class="empty">Reading...</div>';
  return pageHead("", "Home") + (d ? openingStrip(d.strip) : "") + lead + err + body + tail;
}

function drawOpening(site) {
  const state = openingStates[site], d = state.page;
  const vitals = site === "agents" || site === "kblab" && (!d || !d.sections.some((s) => s.site === "agents")) ? vitalsLine(state) : "";
  paint($(SITE_HOME[site]), openingHtml(site, vitals, site === "kblab" ? directoryHtml() : ""), state.open);
}
const renderOpening = (site) => { if (site !== "kblab" || !dirT.repaint()) drawOpening(site); };

for (const site of OPENING_SITES) {
  const q = queryTab(SITE_HOME[site], {
    reads: () => [openingPath(site), site !== "ops" && "/api/vitals", site === "kblab" && dirT.path()],
    got: (p) => openingTake(site, p),
    draw: () => drawOpening(site),
    ms: OPENING_REFRESH_MS,
  });
  TABS[SITE_HOME[site]] = { show: q.show, onEvent: q.onEvent };
}
