"use strict";
// The shared data table (docs/dashboards.md rule 7). The server applies hub_core::table and
// sends its summary beside the rows (`table`: the query, each state chip's count, each
// header's sort and the sort a click on it gives, each facet's values with their counts and
// the query a tick on each gives). This file only draws that and turns a click or a keystroke into the view keys
// the server reads; what a query means is decided in hub-core alone.

// The view keys, in the tab's URL query (`#infra?q=source:unity&s=failed&sort=started&dir=asc`)
// and in the API's, so a filtered view is a link. A tab's second table names its keys with a
// prefix (`pre`, Home's Needs you: nq, ns, nsort, ndir), the same in the URL and the API. `pg` is
// the page a paged table is on (hub_core::table::page), bare on page 1.
const TBL_KEYS = ["q", "s", "sort", "dir", "pg"];

// One table's view keys of a tab's URL query, as the API's query string.
function tblParams(query, pre = "") {
  const p = new URLSearchParams(query || ""), out = new URLSearchParams();
  for (const k of TBL_KEYS.map((k) => pre + k)) if (p.get(k)) out.set(k, p.get(k));
  return out;
}
// Every one of `pres`' view keys in `query`, for one read that serves several tables (a record
// page's lists, each under its own prefix).
const tblViews = (query, pres) => new URLSearchParams(pres.flatMap((pre) => [...tblParams(query, pre)])).toString();

// The URL query with the patch (tblPatch's plain keys) applied to one table's keys; a blank value
// drops its key, so the plain view is bare. Any change but a page pick opens page 1, whoever sets it.
function tblSet(query, patch, pre = "") {
  const p = new URLSearchParams(query || "");
  if (!("pg" in patch)) p.delete(pre + "pg");
  for (const [k, v] of Object.entries(patch)) { if (v) p.set(pre + k, v); else p.delete(pre + k); }
  return p.toString();
}

// Which of a tab's tables an event came from: the `data-tbl` (its key prefix) of the block
// holding its bar and rows, "" outside one, so one delegated listener sends each patch to its own view.
const tblOf = (e) => e.target?.closest?.("[data-tbl]")?.dataset.tbl || "";

// The headers are hidden on a phone, so this dropdown sorts there instead, in the filter sheet
// (app.css shows it only at phone width). Each option is `key|dir`, worded by the column's served label where it has one
// (Space's class slots); the sorted column also offers its opposite.
function tblSort(t) {
  if (!t.columns?.length) return "";
  const opt = (v, label, on) => `<option value="${esc(v)}"${on ? " selected" : ""}>${esc(label)}</option>`;
  const flip = (d) => (d === "asc" ? "desc" : "asc");
  const name = (c) => c.label || c.key;
  return `<select class="tsort" data-tsv title="sort">${opt("|", "default sort", !t.sort)}` + t.columns.map((c) =>
    opt(`${c.key}|${c.sort || c.next_dir}`, `sort: ${name(c)}`, !!c.sort) + (c.sort ? opt(`${c.key}|${flip(c.sort)}`, `sort: ${name(c)} reversed`, false) : "")).join("") + `</select>`;
}

// One facet's dropdown: a pill naming the column and what is ticked, opening a checklist of its
// values with their counts and shares (hub-core's `pct`). Each box's value is the whole query a tick gives (hub-core decides it:
// ticks on one column OR, columns AND), so a tick is a plain change on [data-tq]. data-fq is the
// view `q` the boxes were built on (tblMenuKeep). `cls` adds the pill's own class (tblFacets' thd).
function tblFacet(f, q, cls = "") {
  const on = f.on || [];
  const label = on.length ? `${f.key}: ${on[0]}${on.length > 1 ? ` +${on.length - 1}` : ""}` : f.key;
  const clear = on.length ? `<button type="button" class="tfclear" data-tqc="${esc(f.clear)}">clear ${esc(f.key)}</button>` : "";
  return fold(`tfacet${on.length ? " on" : ""}${cls ? " " + cls : ""}`, esc(label), `<div class="tfmenu">${clear}` +
    f.values.map((v) => `<label><input type="checkbox" data-tq data-fv="${esc(v.value)}" value="${esc(v.q)}"${v.on ? " checked" : ""}> <span>${esc(v.value)}</span> <span class="n">${v.n} (${v.pct}%)</span></label>`).join("") + `</div>`,
    { attrs: ` data-fkey="${esc(f.key)}" data-fq="${esc(q || "")}"`, sum: ` title="filter ${esc(f.key)}: tick one or more"` });
}

// The facets each table's header drew under its columns, keyed by the summary's facets array (a
// tab that redraws its header from a copy of the summary still shares that array). The bar draws
// every facet: on a desk only the rest show (a column the tab does not show, or every facet when no
// header was drawn, so a filter that empties the table can still be taken off), and the ones the
// header drew carry `thd`, shown only in the phone's filter sheet, where the header is hidden.
// A caller draws the body before the bar.
const tblDrawn = new WeakMap();
// Draw a table's body before its bar, forgetting what an earlier draw put in the header, so a body
// that now draws no header (no rows) leaves every facet to the bar.
const tblBodyFirst = (t, draw) => { if (t?.facets) tblDrawn.delete(t.facets); return draw(); };
// The same for a block a tab draws itself: its body, then the pager under it (tblTab draws its own).
const tblPaged = (t, draw) => tblBodyFirst(t, () => draw() + tblPager(t));
const tblFacets = (t) => { const d = tblDrawn.get(t.facets); return tblSort(t) + t.facets.map((f) => tblFacet(f, t.q, d?.has(f.key) ? "thd" : "")).join(""); };
// What the filter sheet's button says: how many filters are in force, each ticked facet value, a
// sort other than the default and a window other than the plain one (`days`, tblDays' input).
const tblApplied = (t, days) => (t.facets || []).reduce((n, f) => n + (f.on || []).length, 0) + (t.sort ? 1 : 0) + (days?.on ? 1 : 0);
const tblFilterBtn = (id, t, days) => {
  const n = tblApplied(t, days);
  return `<button type="button" class="btn tqfbtn${n ? " on" : ""}" data-dlgopen="${id}-sheet" aria-haspopup="dialog">Filters${n ? ` <span class="n">${n}</span>` : ""}</button>`;
};
// The state chips with their counts, the first the view the table opens on (hub-core
// `Row::in_default`), what each means on hover. A table whose states its own column already says
// (Home's kind, Sessions' bucket), or whose page already leads with its one tile row (Infra
// Machines), draws them as this one row (`chips` on tblTab and tblBar), as does the Sessions side
// list; any other draws them as tiles (tblTiles). A tap on the chip in force
// clears it back to the first, as a tile's does. `headed`: the section's heading already states the
// table's count (Home's Needs you, tblCount), so the first chip draws none, and no number shows twice.
const tblChips = (t, headed = false) => t.states.map((c, i) => {
  const on = i ? c.name === t.state : !t.state;
  const n = i || !headed ? ` <span class="n">${c.n}</span>` : "";
  return `<button class="${on ? "on" : ""}" data-ts="${i && !on ? esc(c.name) : ""}"${c.means ? ` title="${esc(shownFull(c.means))}"` : ""}>${esc(c.name)}${n}</button>`;
}).join("");
const tblChipRow = (t, headed = false) => (t.states.length > 1 ? `<div class="seg fseg kb-scroll">${tblChips(t, headed)}</div>` : "");

// The table's overview: each state as a tile with its count, in its hue (hub-core's Chip.tone,
// rule 5) and with what it means on hover. A tap filters the table to it, a tap on the one in force
// clears it back to the first, the view the table opens on. That first one is a tile too, lit when
// no state is set, unless it is the plain `all`: a view that filters (Board's `mine`, the Queue's
// `active`) is never in force unseen. `extra` is a tab's own tiles after them. A table with no
// state but `all` and no extra draws none.
function tblTiles(t, extra = "") {
  const shown = t.states.filter((c, i) => i || c.name !== "all");
  const tiles = shown.map((c) => {
    const on = c === t.states[0] ? !t.state : c.name === t.state;
    const cls = `kb-tile${on ? " on" : ""}${c.n ? "" : " zero"}`;
    return `<button class="${cls}"${c.tone ? ` data-tone="${esc(c.tone)}"` : ""} data-ts="${on || c === t.states[0] ? "" : esc(c.name)}"${c.means ? ` title="${esc(shownFull(c.means))}"` : ""}><span class="tl">${esc(c.name)}</span><span class="tv">${c.n}</span></button>`;
  }).join("");
  return tiles || extra ? `<div class="kb-tiles stiles kb-scroll">${tiles}${extra}</div>` : "";
}

// A table with no row to show: `none` (text) when it holds none at all, else what filters it out,
// the chip and the search in force by name, with a button that clears both back to every row
// (the `all` chip where the table has one), so an empty view is never a dead end.
function tblEmpty(t, none, cls = "kb-card muted") {
  // `data-pnone` marks where the table was, so rows ticked before it emptied can be cleared (select.js).
  if (!t.total) return `<div class="${cls}" data-pnone>${esc(none)}</div>`;
  const chip = t.state || t.states?.[0]?.name || "", q = (t.q || "").trim();
  const all = t.states?.some((c) => c.name === "all") ? "all" : "";
  const what = `No row${chip ? ` on ${chip}` : ""}${q ? ` matches "${q}"` : ""}.`;
  // Show all only where it would show more: not on `all` with no search, nor back to the first chip.
  const more = q || (all ? chip !== "all" : !!t.state);
  // The button names where it goes: no `all` chip means back to the first chip, or only the search.
  const go = all ? "Show all" : t.state ? `Show ${t.states[0].name}` : "Clear search";
  return `<div class="${cls}" data-pnone>${esc(what)}${more ? ` <button type="button" class="btn sm" data-tall="${all}">${esc(go)}</button>` : ""}</div>`;
}

// The window buttons a table can carry beside its dropdowns: each writes one URL key (`key`), a blank
// value being the plain view, and `date` adds a day picker on the same key.
function tblDays({ key, on, windows, date }) {
  const b = windows.map(([v, l]) => `<button class="${on === v ? "on" : ""}" data-twin="${esc(key)}" data-tval="${esc(v)}">${esc(l)}</button>`).join("");
  const pick = date ? `<input type="date" class="tdate" data-twin="${esc(key)}" value="${/^\d{4}-\d{2}-\d{2}$/.test(on) ? esc(on) : ""}" title="one day">` : "";
  return `<span class="seg tdays">${b}${pick}</span>`;
}

// The table's head: its tiles (tblTiles), then one bar fused to the top of the table under it:
// the search box (its hover says the query syntax), then the sort, the facets and the window
// buttons (tblDays, from its input `days`) in `<id>-sheet`, a web-kit dialog. On a desk the sheet is
// never opened and app.css draws its contents in the bar; on a phone the bar is one line, the search
// and a Filters button (`<id>-fbtn`, tblFilterBtn) that opens the sheet as web-kit's bottom sheet
// (tblSheetKeep keeps it open across a redraw). `id` names the parts a repaint while the search box
// has focus replaces around it: `<id>-facets`, `<id>-fbtn` and `<id>-tiles`. `tiles` is a tab's own
// tiles after the states; `chips` draws the states as one chip row (tblChipRow) in place of tiles,
// "headed" when the heading states the count.
const TBL_SYNTAX = "key:value matches a column, a repeated key is any of them, -key:value excludes, a word searches the text";
const tblFilters = (t, days) => tblFacets(t) + (days ? tblDays(days) : "");
function tblBar(id, t, hint, tiles = "", days = null, chips = false) {
  const filters = tblFilters(t, days);
  const sheet = filters ? `<span class="tqfb" id="${id}-fbtn">${tblFilterBtn(id, t, days)}</span>` +
    kbUi.sheet(`${id}-sheet`, "Filters", `<span class="tqf" id="${id}-facets">${filters}</span>`, { cls: "tqsheet" }) : `<span class="tqf" id="${id}-facets"></span>`;
  return `<div id="${id}-tiles">${chips ? tblChipRow(t, chips === "headed") : tblTiles(t, tiles)}</div>` +
    `<div class="tqbar"><input id="${id}-q" data-tsearch placeholder="${esc(hint)}" value="${esc(t.q)}" title="${esc(TBL_SYNTAX)}">${sheet}</div>`;
}

// The columns `labels` draws, in the summary's order: the ones tblHead draws, so a row's cells
// follow them.
const tblCols = (t, labels) => t.columns.filter((c) => labels[c.key]);

// A table drawn inside its page's own render: the bar flush on its rows and its pager under them,
// in the block whose prefix `pre` routes its events.
const tblBlock = (pre, id, t, hint, rows) =>
  `<div data-tbl="${pre}">${tblBar(id, t, hint)}<div id="${id}-body" class="tbl-body">${tblPaged(t, rows)}</div></div>`;

// What selecting this page's rows needs (hub_core::table::picks), for select.js to read off the head:
// each figure the table draws as [column, label, unit], and each row as [key, its figures].
function tblPicks(t, labels) {
  const p = t.picks;
  if (!p?.rows?.length) return "";
  const sums = (p.sums || []).map((s, at) => ({ ...s, at })).filter((s) => labels[s.key]);
  const rows = p.rows.map((r) => (sums.length ? [r.key, sums.map((s) => r.n?.[s.at] ?? null)] : [r.key]));
  return ` data-picks="${esc(JSON.stringify({ sums: sums.map((s) => [s.key, labels[s.key][0], s.unit]), rows }))}"`;
}

// The header row. `labels` maps a column key to [text, class, named]; a column it leaves out is not
// drawn, and a named one is worded with its label on a phone row ("pass 84%"). A second table on a
// tab sorts apart from the first through its block's data-tbl (tblOf), not through these buttons.
// `fixed` is the head of a list that has no view to change (a project page's In flight): plain
// labels, no sort button and no filter row.
function tblHead(t, labels, fixed = false) {
  const cols = tblCols(t, labels), tr = `<tr${tblPicks(t, labels)}>`;
  const th = (c, extra, inner) => {
    const [label, cls, named] = labels[c.key];
    return `<th${cls ? ` class="${cls}"` : ""}${extra} data-role="${c.role || ""}" data-label="${esc(label)}"${named ? " data-named" : ""}>${inner(label)}</th>`;
  };
  if (fixed) return tr + cols.map((c) => th(c, "", esc)).join("") + "</tr>";
  const facet = new Map((t.facets || []).map((f) => [f.key, f]));
  const mine = cols.filter((c) => facet.has(c.key));
  if (t.facets) tblDrawn.set(t.facets, new Set(mine.map((c) => c.key)));
  // The filter row under the headers: a column with a facet carries its dropdown (fleet-platform's
  // filter row, multi-pick here). tblStamp skips it; a phone hides it, its facets being in the bar's sheet.
  const filters = mine.length ? `<tr class="tfilters" data-phone="filters">` +
    cols.map((c) => (facet.has(c.key) ? `<th>${tblFacet(facet.get(c.key), t.q)}</th>` : `<td></td>`)).join("") + "</tr>" : "";
  return tr + cols.map((c) => {
    const aria = c.sort ? ` aria-sort="${c.sort === "asc" ? "ascending" : "descending"}"` : "";
    const mark = c.sort ? (c.sort === "asc" ? " ^" : " v") : "";
    return th(c, aria, (label) => `<button class="thsort" data-tsort="${esc(c.next_sort)}" data-tdir="${c.next_dir}" title="sort by ${esc(label)}">${esc(label)}${mark}</button>`);
  }).join("") + "</tr>" + filters;
}

// One data table: the `table.tbl`, its header row (tblHead's, or a literal `<tr>` of `<th>`s for a
// list with no view to change; "" for a key/value table with no header) and its rows, one string or
// a list of row strings. `cls` adds the
// table's own class (`rrep`), `id` names it. A table outside a panel (in a fold, a cell, a
// card) is this alone; every data table a page draws comes from here or tblPanel, and
// tests/agent-web/table.test.mjs fails a hand-written `<table class="tbl"`.
function tblTable(head, rows, cls = "", id = "") {
  return `<table class="tbl${cls ? " " + cls : ""}"${id ? ` id="${esc(id)}"` : ""}>${head}${Array.isArray(rows) ? rows.join("") : rows}</table>`;
}

// The same table in the panel that scrolls a wide one sideways. `cls` adds the panel's own class
// (`sched`). In `o`: `lead` and `tail` are drawn inside the panel before and after the table (a
// window line, an error line, the rows a table leaves out), `data` writes the panel's data-*
// attributes (`{ tbl: "sp" }`), and `table` and `id` are tblTable's `cls` and `id`.
function tblPanel(head, rows, cls = "", o = {}) {
  const data = Object.entries(o.data || {}).map(([k, v]) => ` data-${k}="${esc(v)}"`).join("");
  return `<div class="panel kb-scroll${cls ? " " + cls : ""}"${data}>${o.lead || ""}${tblTable(head, rows, o.table, o.id)}${o.tail || ""}</div>`;
}

// One table's rows from its read `d` (rows and their summary), cells in the summary's column order.
// `labels` is a map, or a function giving one at draw time for a table whose headers come with the
// read (Space's classes); `attrs(r, i)` is what a row's <tr> carries past its tag (a row that opens
// something).
function tableRows(d, labelsOf, cells, empty, attrs = () => "") {
  const t = d.table, rows = d.rows;
  const labels = typeof labelsOf === "function" ? labelsOf() : labelsOf;
  if (!rows.length) return `<div class="panel">${tblEmpty(t, empty, "empty")}</div>`;
  const keys = t.columns.map((c) => c.key).filter((k) => labels[k] && cells[k]);
  return tblPanel(tblHead(t, labels), rows.map((r, i) =>
    `<tr${attrs(r, i)}>${keys.map((k) => cells[k](r, tblLinks(t, i))).join("")}</tr>`));
}

// The pager under a paged body (the summary's `pager`, hub_core::table::page): prev, the first,
// last and nearby pages, next, and which rows are on screen. Each button is a view patch {pg}
// (tblPatch); page 1 is the bare view. Nothing when every row came.
function tblPager(v) {
  const g = v?.pager;
  if (!g || g.pages < 2) return "";
  const btn = (n, label, on = false) => `<button type="button" class="btn sm${on ? " on" : ""}" data-tpg="${n > 1 ? n : ""}"${on ? ' aria-current="page"' : ""}${n < 1 || n > g.pages ? " disabled" : ""}>${label}</button>`;
  const near = [...new Set([1, g.page - 1, g.page, g.page + 1, g.pages])].filter((n) => n >= 1 && n <= g.pages).sort((a, b) => a - b);
  const nums = near.map((n, i) => (i && n - near[i - 1] > 1 ? `<span class="muted">...</span>` : "") + btn(n, String(n), n === g.page)).join("");
  const from = (g.page - 1) * g.per + 1, to = Math.min(g.page * g.per, v.shown);
  return `<nav class="tpager" aria-label="pages">${btn(g.page - 1, "prev")}${nums}${btn(g.page + 1, "next")}<span class="muted" aria-live="polite">rows ${from}-${to} of ${v.shown}</span></nav>`;
}

// The record each cell names (hub_core::links, `Row::link`): the summary sends `links`, one
// column -> href map per row it sent, in the same order, so the page builds no `#...` itself.
const tblLinks = (t, i) => t?.links?.[i] || {};
// A linked cell: an anchor to its page, a URL outside the hub in a new tab; no href, its text.
// `tl` styles it as its text until hover or focus (app.css).
const tblLink = (href, text, cls = "") => href ? `<a class="tl${cls ? " " + cls : ""}" href="${esc(href)}"${/^https?:/.test(href) ? ' target="_blank" rel="noopener"' : ""}>${esc(text)}</a>` : text ? (cls ? `<span class="${cls}">${esc(text)}</span>` : esc(text)) : "-";

// The pause in typing a search waits for before it reads: a UI debounce, not a poll.
const TBL_SEARCH_MS = 250;
// The view patch an event on the bar or a header asks for, or null when it is not one of theirs.
function tblPatch(e) {
  const t = e.target;
  if (!t || !t.dataset) return null;
  if (e.type === "input" && t.dataset.tsearch != null) return { q: t.value };
  if (e.type === "change" && t.dataset.tsv != null) {
    const [sort, dir] = t.value.split("|");
    return { sort, dir: dir === "asc" ? "asc" : "" };
  }
  if (e.type === "change" && t.dataset.tq != null) return { q: t.value };
  // `data-tclear` names a key the pick makes stale (Tests' run, once another repo is picked).
  if (e.type === "change" && t.dataset.twin != null) return { [t.dataset.twin]: t.value, ...(t.dataset.tclear ? { [t.dataset.tclear]: "" } : {}) };
  if (e.type !== "click" || !t.closest) return null;
  const clear = t.closest("[data-tqc]");
  if (clear) return { q: clear.dataset.tqc };
  const sort = t.closest("[data-tsort]");
  if (sort) return { sort: sort.dataset.tsort, dir: sort.dataset.tsort && sort.dataset.tdir === "asc" ? "asc" : "" };
  const all = t.closest("[data-tall]");
  if (all) return { s: all.dataset.tall, q: "" };
  const chip = t.closest("[data-ts]");
  if (chip) return { s: chip.dataset.ts };
  const pg = t.closest("[data-tpg]");
  if (pg) return pg.disabled ? null : { pg: pg.dataset.tpg };
  const win = t.closest("[data-tval]");
  if (win) return { [win.dataset.twin]: win.dataset.tval };
  return null;
}

// A native control whose pick is done: it lets go of focus so the redraw can replace it. A facet's
// checkbox is not one; its menu stays open for the next tick (tblMenuKeep).
const tblDropdown = (el) => el?.dataset?.tsv !== undefined || (el?.dataset?.twin !== undefined && el.dataset.tval === undefined);

// A tab of several tables re-read while the human uses one's search or dropdown: that one
// repaints around the control and every other redraws, so a search in one never leaves the others
// stale. False when none has focus, for the caller to draw the whole tab.
function tblAround(ts) {
  const busy = ts.find((t) => t.repaint());
  if (busy) for (const t of ts) if (t !== busy) t.redraw();
  return !!busy;
}

// One table of a tab on the shared table, the skeleton every such tab draws with. `o` names:
//   tab    the tab whose URL query (st.views[tab]) holds the view; it is drawn only while open
//   id     the parts' prefix: `<id>-head`, the bar's `<id>-q`, `-facets` and `-tiles`, `<id>-body`, `<id>-tail`
//   el     the id of the element it draws into (id), and `on` the one its listener sits on (el);
//          scroller: the scrolling parent whose scrollTop a whole draw keeps
//   pre    the view keys' prefix (tblParams), for a tab's second table; its block carries data-tbl
//   api    the path read through query.js with the view keys, plus what params(p, t) adds (a function
//          gives it at read time, and that table is not a key tblReads subscribes to); with no
//          api the tab reads itself and `refresh` is that read. tblReads makes its tab's reads
//   hint   the search box's placeholder; wait: what shows before the first read, under lead(), the
//          html that leads the tab on that path too (an inner strip); tiles(t): the tab's own
//          tiles after the state tiles; chips: the states as one chip row, not tiles (tblChipRow), "headed" when head() states the count;
//          days(t): what tblDays draws in the bar
//   (a paged summary draws tblPager under the body, and any view change but a page pick opens page 1)
//   head, body, tail (t)  the html above the bar, the rows and below them; wrap(html): around the bar and rows (Costs' inner tab); table(t): the summary
//          (data.table); shown(): whether it is on screen (the tab is open)
//   got(t) after a good read; after(t): after every read, once drawn; reset(t): on a view change
//   open() the fold map paint keeps (ui.js); draw(html): the whole paint, when it is more than paint(el, html);
//          render(): the tab's own, for a table drawn inside a tab that draws itself (Home);
//          tables(): the other tables drawn in this one's paint, which a read redraws around a busy one (tblAround)
//   pick   what can be done with its ticked rows together (select.js)
//   state  the tab's own fields, kept beside data, err and sel on the object this returns, which
//          also carries refresh(), render(), view(patch), top(), repaint(), redraw(), html() and moved().
function tblTab(o) {
  const t = Object.assign({ data: null, err: null, sel: null }, o.state), id = o.id, pre = o.pre || "", elId = o.el || id;
  const shown = o.shown || (() => st.tab === o.tab);
  const table = () => (o.table ? o.table(t) : t.data?.table);
  // The body is .tbl-body: on a desk its panel scrolls its rows under a pinned head (app.css).
  const part = (k, f) => (f ? `<div id="${id}-${k}"${k === "body" ? ' class="tbl-body"' : ""}>${f(t)}</div>` : "");
  const open = () => o.open && o.open();
  const days = () => (o.days ? o.days(t) : null);
  const extra = () => (o.tiles ? o.tiles(t) : "");
  const tiles = (v) => (o.chips ? tblChipRow(v, o.chips === "headed") : tblTiles(v, extra()));
  const facets = (v) => tblFilters(v, days());
  // The facets and the Filters button's count, wherever a repaint replaces one.
  const filters = (v) => {
    paint($(id + "-facets"), facets(v));
    if ($(id + "-fbtn")) paint($(id + "-fbtn"), tblFilterBtn(id, v, days()));
  };
  const body = o.body && (() => o.body(t) + tblPager(table()));
  // A re-read that failed over a table already drawn: the table stays, and this says so above it.
  const stale = () => `<div id="${id}-stale">${stalePanel(t.err)}</div>`;
  // A head or tail holding the focused control (another table's bar, drawn in this one's tail) is
  // left as it is, so a redraw never takes the control from under the human (tblAround).
  const held = (e) => e?.contains?.(document.activeElement) === true;
  const around = () => {
    if (o.head && !held($(id + "-head"))) paint($(id + "-head"), o.head(t), open());
    if ($(id + "-stale")) paint($(id + "-stale"), stalePanel(t.err));
    if (o.tail && !held($(id + "-tail"))) paint($(id + "-tail"), o.tail(t), open());
  };
  const qs = () => { const p = tblParams(st.views[o.tab], pre); if (o.params) o.params(p, t); return p.toString(); };
  // The path the URL's view reads (o.api), null with none, and an answer taken from query.js
  // (queryPeek's shape): a failed re-read keeps the last rows and says why above them. `q` is the
  // view the rows were read under.
  // `api` may be a function (a table whose path names what is open): it gives the path at read time,
  // and the table is no key tblReads subscribes to.
  const base = () => (typeof o.api === "function" ? o.api() : o.api);
  t.path = () => { const a = base(); if (!a) return null; const q = qs(); return a + (q ? "?" + q : ""); };
  t.take = (p) => {
    if (!p) return;
    // The view comes from the answer's own path: `base()` may name another page by now.
    if (p.data !== undefined) { t.data = p.data; t.from = p.path; t.q = p.path.slice(p.path.indexOf("?") + 1 || p.path.length); }
    t.err = p.err;
    if (p.data !== undefined && !p.err && o.got) o.got(t);
  };
  t.tab = o.tab;
  if (o.pick) PICK_TABS.set(id + "-body", { ...o.pick, table });
  t.api = typeof o.api === "function" ? null : o.api;
  t.shown = shown;
  t.after = () => { if (o.after) o.after(t); };
  // Read again whatever its age (a view change, a write), then draw what it holds when it was read
  // at this path. A read already out began before the mark, so it lands stale and is read once
  // more (the write's answer); once, so two readers of the key never loop.
  t.refresh = o.refresh || (async () => {
    const path = t.path();
    await queryFresh(path).catch(() => null);
    const p = queryPeek(path);
    if (p && (p.path === path || p.errPath === path)) t.take(p);
    t.render();
    t.after();
  });
  // Whether the URL's view is not the one last read: a link changed it while the table sat unread.
  t.moved = () => qs() !== t.q;
  // A refresh must not take the search box or an open dropdown from under the human: with focus
  // in the bar only what is around the control repaints. False when focus is elsewhere.
  t.repaint = () => {
    const v = table(), f = document.activeElement;
    if (!v || !$(id + "-body")) return false;
    if (f?.id !== id + "-q" && (!tblDropdown(f) || !f.closest?.(`#${id}-facets`))) return false;
    paint($(id + "-body"), tblBodyFirst(v, body));
    if (f.id === id + "-q") filters(v);
    if ($(id + "-tiles")) paint($(id + "-tiles"), tiles(v));
    around();
    return true;
  };
  // The same parts repainted with focus elsewhere: the dropdowns too, with their new counts.
  t.redraw = () => {
    const v = table();
    if (!v || !$(id + "-body")) return;
    paint($(id + "-body"), tblBodyFirst(v, body));
    if ($(id + "-facets")) filters(v);
    if ($(id + "-tiles")) paint($(id + "-tiles"), tiles(v));
    around();
  };
  const wrap = o.wrap || ((html) => html);
  // What the table's state words mean (the summary's `legend`, hub_core::vocab), folded shut under
  // it (rule 3): a phone has no hover for a tile's meaning.
  const legend = (v) => (v.legend ? cfold(id + "-legend", "Legend", `<div class="muted">${esc(shownFull(v.legend))}</div>`, open()) : "");
  t.html = () => { const v = table(), rows = tblBodyFirst(v, () => part("body", body)); return part("head", o.head) + stale() + wrap(tblBar(id, v, o.hint, extra(), days(), o.chips) + rows + legend(v)) + part("tail", o.tail); };
  t.render = o.render || (() => {
    const el = $(elId), m = open();
    if (!el || !shown()) return;
    // A fold just opened is in the page and not yet in the map the html is built from: record it first.
    if (m) el.querySelectorAll("details[data-k]").forEach((d) => { m[d.dataset.k] = d.open; });
    if (!table()) {
      const why = t.err || errText((t.data?.errors || [])[0]);
      // A failed read looks like one, never like an empty table.
      paint(el, (o.lead ? o.lead() : "") + (why ? errPanel(why, { card: true }) : `<div class="empty">${o.wait || "Loading..."}</div>`));
      return;
    }
    if (tblAround([t, ...(o.tables ? o.tables() : [])])) return;
    const box = o.scroller && $(o.scroller), y = box && box.scrollTop;
    if (o.draw) o.draw(t.html()); else paint(el, t.html(), open());
    if (box) box.scrollTop = y;
    seekSection();
  });
  // A view change (a page, a sort, a filter, another state) is a new list: its panel starts at the
  // first row. A whole draw keeps the old scroll (ui.js paint), so a caller that reads a new list
  // calls this once the read is drawn.
  t.top = () => { const p = $(id + "-body")?.firstElementChild; if (p?.classList?.contains("kb-scroll")) p.scrollTop = 0; };
  // The view changed: the URL follows it and the server applies it.
  // A page pick keeps the view and brings the table's top back on screen once the page is drawn.
  t.view = (patch) => {
    const paged = "pg" in patch;
    setQuery(tblSet(st.views[o.tab], patch, pre));
    if (o.reset) o.reset(t);
    const read = t.refresh();
    Promise.resolve(read).then(t.top);
    if (paged) Promise.resolve(read).then(() => { const b = $(id + "-body"); if (b && b.getBoundingClientRect().top < 0) b.scrollIntoView({ block: "start" }); $(elId)?.querySelector(`[data-tbl="${pre}"] .tpager [aria-current]`)?.focus({ preventScroll: true }); });
  };
  // The bar's, the headers' and the pager's events from this table's own block. A picked
  // sort or day dropdown lets go of focus, so the answer redraws it; a facet's menu is reopened.
  // A search reads once typing pauses (TBL_SEARCH_MS), so a keystroke never starts a read alone.
  // A pick made while a search waits takes the search with it.
  let typing = null, typed = null;
  for (const ev of ["input", "change", "click"]) $(o.on || elId).addEventListener(ev, (e) => {
    if (tblOf(e) !== pre || !shown()) return;
    let v = tblPatch(e);
    if (!v) return;
    if (e.type === "change" && tblDropdown(e.target)) e.target.blur?.();
    if (typing !== null) { clearTimeout(typing); typing = null; v = { ...typed, ...v }; }
    if (e.type === "input" && "q" in v) {
      typed = v;
      typing = setTimeout(() => { typing = null; if (shown()) t.view(typed); }, TBL_SEARCH_MS);
      return;
    }
    t.view(v);
  });
  return t;
}

// A tab, or a part of one, whose reads include shared tables: queryTab (query.js) over them. Each
// table in `tables` takes its key's answer when it was read at the path the table asks for now
// (another view's, kept from an earlier search or read by another tab's table on the same key, is
// not its); o.got hears every other key. o is queryTab's: reads defaults to the tables' paths and
// draw to each table's render then its after; tab and shown are the first table's unless o names
// them. Returns queryTab's handle.
function tblReads(tables, o = {}) {
  const ts = [].concat(tables), first = ts[0];
  const own = ts.filter((t) => t.api), mine = (key) => own.find((t) => queryKey(t.api) === key);
  return queryTab(o.tab || first.tab, {
    ...o,
    shown: o.shown || first.shown,
    reads: o.reads || (() => own.map((t) => t.path())),
    keys: [...new Set([...own.map((t) => queryKey(t.api)), ...(o.keys || [])])],
    got(p, path) {
      const t = mine(p.key);
      if (!t) { if (o.got) o.got(p, path); return; }
      const want = t.path();
      if (p.path === want || p.errPath === want) t.take(p);
    },
    draw: o.draw || (() => { for (const t of ts) { t.render(); t.after(); } }),
  });
}

// A phone row card (web-kit .kb-rowcard): title, state, facts (a blank one left out), buttons, the rest on a tap. tblHead wrote each column's role on its header; each
// draw is plain innerHTML, so every table the page gains is stamped from its own headers. A row with
// another cell count (a detail, a colspan) is left as it is, and a table with no lead keeps its columns.
const TBL_OPENS = "tr.jr, tr.wr, tr.click, tr[data-open], tr[data-row], tr[data-ch]";
const tblExpanded = new Set();

function tblStamp(table) {
  const [head, ...rows] = table.rows, heads = [...(head?.cells || [])];
  if (!heads.some((h) => h.dataset.role === "lead")) return;
  table.classList.add("tphone");
  head.dataset.phone = "head";
  for (const tr of rows) {
    if (tr.cells.length !== heads.length || tr.dataset.phone === "filters") continue;
    tr.dataset.phone = "row";
    tr.classList.add("kb-rowcard");
    let facts = 0, last = null;
    [...tr.cells].forEach((td, i) => {
      // A control is never hidden: a row's detail need not repeat its buttons. It goes to the card's foot,
      // unless its column is the title or the state.
      const control = td.querySelector("button, select, input");
      const role = heads[i].dataset.role;
      td.dataset.role = role === "lead" || role === "status" ? role : control ? "act" : role || "rest";
      td.dataset.label = heads[i].dataset.label ?? heads[i].textContent.trim();
      if ("named" in heads[i].dataset) td.dataset.named = "";
      // A cell with nothing in it ("-") is not drawn: a row of "phase - PRs -" reads the same as every other.
      // A cell drawn as a picture (a dot, an icon) has no text and is not empty.
      if (role !== "lead" && !control && /^-?$/.test(td.textContent.trim()) && !td.querySelector("img, svg, textarea, :empty")) td.dataset.empty = "";
      else delete td.dataset.empty;
      delete td.dataset.last;
      if (td.dataset.role === "glance" && !("empty" in td.dataset)) { facts++; last = td; }
    });
    if (last) last.dataset.last = "";
    tr.style.setProperty("--facts", Math.max(facts, 1));
    // A card with its detail open under it is open too: the detail need not repeat the card's fields.
    if (tblExpanded.has(tr.textContent) || tr.nextElementSibling?.classList.contains("wdet")) tr.classList.add("tx");
  }
}

// The facet menu open, by its tab, table block (data-tbl), part and column, with the value last
// ticked, how far it is scrolled, and the query a tick or clear asked for (want): a tick or a push
// re-reads the table and the redraw replaces the menu, so each new draw opens it again where it was.
// One menu is open at a time.
let tblMenu = null;
const tblWhere = (d) => `${typeof st === "undefined" ? "" : st.tab}|${d.closest("[data-tbl]")?.dataset.tbl || ""}|${d.closest("[id]")?.id || ""}`;

// A menu sits in a scrolling panel, so it is fixed to the page by its pill rather than clipped:
// under it, or over it when the window has more room there, and never taller than that room.
const TBL_MENU_MAX = 360;
function tblPlace(d) {
  const m = d.querySelector(".tfmenu"), r = d.querySelector("summary")?.getBoundingClientRect?.();
  if (!m || !r) return;
  const below = innerHeight - r.bottom - 6, above = r.top - 6;
  const up = below < Math.min(m.scrollHeight, TBL_MENU_MAX) && above > below;
  m.style.maxHeight = `${Math.round(Math.max(80, Math.min(TBL_MENU_MAX, up ? above : below)))}px`;
  m.style.top = `${Math.round(Math.max(4, up ? r.top - 2 - m.offsetHeight : r.bottom + 2))}px`;
  m.style.left = `${Math.round(Math.max(4, Math.min(r.left, innerWidth - m.offsetWidth - 4)))}px`;
}

// Every box's query is built on the view its menu was drawn from, so until the answer to a tick is
// drawn a second tick would drop the first: a menu drawn from any other view (a redraw from the hash
// change, a poll or a push before the answer lands) waits, its boxes off and focus on its pill.
const tblSameQ = (a, b) => (a || "").trim().split(/\s+/).join(" ") === (b || "").trim().split(/\s+/).join(" ");
function tblBusy(d, busy) {
  d.classList[busy ? "add" : "remove"]("busy");
  d.querySelectorAll("input[data-fv], button[data-tqc]").forEach((i) => { i.disabled = busy; });
}

function tblMenuKeep(root) {
  if (!tblMenu || !root.querySelectorAll) return;
  const ds = [...(root.matches?.("details.tfacet") ? [root] : []), ...root.querySelectorAll("details.tfacet")];
  const d = ds.find((x) => x.dataset.fkey === tblMenu.key && tblWhere(x) === tblMenu.tbl);
  if (!d) return;
  d.open = true;
  tblPlace(d);
  const m = d.querySelector(".tfmenu");
  if (m && tblMenu.top) m.scrollTop = tblMenu.top;
  if (tblMenu.want != null && tblSameQ(d.dataset.fq, tblMenu.want)) tblMenu.want = null;
  if (tblMenu.want != null) tblBusy(d, true);
  const box = tblMenu.want == null && [...d.querySelectorAll("input[data-fv]")].find((i) => i.dataset.fv === tblMenu.fv);
  (box || d.querySelector("summary"))?.focus({ preventScroll: true });
}

// The filter sheet open (tblBar), by its tab and id: a tick or a pick in it re-reads the table, and a
// whole redraw replaces the sheet with the bar around it, so the new draw opens it again, as
// tblMenuKeep reopens a facet's menu, before that menu is placed (it needs the sheet laid out).
let tblSheet = null;
const tblSheetKey = (d) => `${typeof st === "undefined" ? "" : st.tab}|${d.id}`;
function tblSheetKeep(root) {
  if (!tblSheet || !root.querySelectorAll) return;
  const ds = [...(root.matches?.("dialog.tqsheet") ? [root] : []), ...root.querySelectorAll("dialog.tqsheet")];
  const d = ds.find((x) => tblSheetKey(x) === tblSheet);
  if (d && !d.open) d.showModal();
}

// A draw that left no open sheet under the key (a tab change took it, with no close event) ends it, so
// coming back to that tab does not open the sheet unasked.
function tblSheetLost() {
  if (tblSheet && ![...document.querySelectorAll("dialog.tqsheet[open]")].some((d) => tblSheetKey(d) === tblSheet)) tblSheet = null;
}

function tblMenuClose() { tblMenu = null; tblMenuShut(); }
function tblMenuShut(except) {
  document.querySelectorAll("details.tfacet[open]").forEach((d) => { if (d !== except) d.open = false; });
}

if (typeof document !== "undefined" && document.addEventListener) {
  // toggle does not bubble; a capture listener sees every menu open and close.
  document.addEventListener("toggle", (e) => {
    const d = e.target;
    if (!d.matches?.("details.tfacet")) return;
    if (d.open) {
      tblMenuShut(d);
      if (tblMenu?.key !== d.dataset.fkey || tblMenu?.tbl !== tblWhere(d)) { tblMenu = { tbl: tblWhere(d), key: d.dataset.fkey, fv: null }; tblBusy(d, false); }
      tblPlace(d);
    } else if (d.isConnected && tblMenu?.key === d.dataset.fkey && tblMenu?.tbl === tblWhere(d)) tblMenu = null;
  }, true);
  document.addEventListener("change", (e) => {
    const d = e.target.closest?.("details.tfacet");
    if (!d || e.target.dataset.fv == null) return;
    tblMenu = { ...tblMenu, tbl: tblWhere(d), key: d.dataset.fkey, fv: e.target.dataset.fv, want: e.target.value };
    tblBusy(d, true);
    d.querySelector("summary")?.focus({ preventScroll: true });
  }, true);
  // web-kit opens the sheet (data-dlgopen); a close while it is in the page is the human's.
  document.addEventListener("close", (e) => {
    if (e.target.matches?.("dialog.tqsheet") && e.target.isConnected && tblSheet === tblSheetKey(e.target)) tblSheet = null;
  }, true);
  document.addEventListener("click", (e) => {
    const sheet = e.target.closest?.("[data-dlgopen]") && document.getElementById(e.target.closest("[data-dlgopen]").dataset.dlgopen);
    if (sheet?.matches?.("dialog.tqsheet")) tblSheet = tblSheetKey(sheet);
    const d = e.target.closest?.("details.tfacet"), clear = d && e.target.closest("[data-tqc]");
    if (!d) tblMenuClose(); else if (clear) { tblMenu = { ...tblMenu, tbl: tblWhere(d), key: d.dataset.fkey, want: clear.dataset.tqc }; tblBusy(d, true); }
  });
  document.addEventListener("keydown", (e) => {
    const d = e.key === "Escape" && e.target.closest?.("details.tfacet[open]");
    if (!d) return;
    // Escape shuts the menu, not the filter sheet it may sit in.
    e.preventDefault();
    tblMenu = null;
    d.open = false;
    d.querySelector("summary")?.focus();
  });
  // Only while a menu is open: the menu's own scroll is remembered, any other moves it with its pill.
  const follow = () => { if (tblMenu) document.querySelectorAll("details.tfacet[open]").forEach(tblPlace); };
  document.addEventListener("scroll", (e) => {
    if (tblMenu && e.target.classList?.contains("tfmenu")) tblMenu.top = e.target.scrollTop; else follow();
  }, true);
  if (typeof window !== "undefined" && window.addEventListener) window.addEventListener("resize", follow);
}

function tblStampAdded(records) {
  const tables = new Set(), picks = new Set();
  for (const r of records) for (const n of r.addedNodes) {
    if (n.nodeType !== 1) continue;
    tblSheetKeep(n);
    tblMenuKeep(n);
    const own = n.closest("table.tbl");
    if (own) tables.add(own);
    n.querySelectorAll("table.tbl").forEach((t) => tables.add(t));
    if (n.matches(PICK_TABLES)) picks.add(n);
    n.querySelectorAll(PICK_TABLES).forEach((t) => picks.add(t));
  }
  tblSheetLost();
  tables.forEach(tblStamp);
  picks.forEach(pickStamp);
}

// A row with nothing to open shows its hidden cells in place, and stays open across a redraw.
function tblTap(e) {
  const tr = e.target.closest?.("tr[data-phone=row]");
  if (!tr || tr.matches(TBL_OPENS) || e.target.closest("a, button, select, input, summary")) return;
  if (tr.classList.toggle("tx")) tblExpanded.add(tr.textContent); else tblExpanded.delete(tr.textContent);
}

if (typeof MutationObserver !== "undefined") {
  const main = $("main");
  new MutationObserver(tblStampAdded).observe(main, { childList: true, subtree: true });
  main.addEventListener("click", tblTap);
}

// A table's count for its section head: the total, or "shown of total" while a query narrows it.
const tblCount = (t) => (t.shown === t.total ? t.total : `${t.shown} of ${t.total}`);

// Row drag (ar-8246): a row drawn with tblDragRow(id) can be dragged between the other rows of its
// table. tblDrag(root, onDrop) calls onDrop(id, at) for a drop, `at` being { after: <id of the row
// it now sits under> } or { first: true } when it went to the top; a drop that leaves the row
// where it is calls nothing. What the drop writes is the tab's, never this file's.
const tblDragRow = (id) => ` draggable="true" data-drag="${esc(id)}"`;

// Where a row dropped on `over`, above it when `before`, goes among `ids` (the table's row ids in
// order): the row it follows, or first; null when that is the place it already has.
function tblDropAt(ids, drag, over, before) {
  if (drag === over || !ids.includes(drag) || !ids.includes(over)) return null;
  const rest = ids.filter((x) => x !== drag), at = rest.indexOf(over) + (before ? 0 : 1);
  if (at === ids.indexOf(drag)) return null;
  return at === 0 ? { first: true } : { after: rest[at - 1] };
}

function tblDrag(root, onDrop) {
  let drag = "";
  const rowOf = (e) => e.target.closest?.("tr[data-drag]");
  const above = (e, tr) => { const r = tr.getBoundingClientRect(); return e.clientY < r.top + r.height / 2; };
  const clear = () => root.querySelectorAll("tr.drop-above, tr.drop-below").forEach((r) => r.classList.remove("drop-above", "drop-below"));
  root.addEventListener("dragstart", (e) => {
    const tr = rowOf(e);
    if (!tr || e.target !== tr) return; // a link or a selection dragged inside the row is not the row
    drag = tr.dataset.drag;
    e.dataTransfer.effectAllowed = "move";
    e.dataTransfer.setData("text/plain", drag);
  });
  root.addEventListener("dragover", (e) => {
    const tr = rowOf(e);
    if (!drag || !tr) return;
    e.preventDefault();
    clear();
    if (tr.dataset.drag !== drag) tr.classList.add(above(e, tr) ? "drop-above" : "drop-below");
  });
  root.addEventListener("drop", (e) => {
    const tr = rowOf(e);
    if (!drag || !tr) return;
    e.preventDefault();
    const id = drag, ids = [...tr.closest("table").querySelectorAll("tr[data-drag]")].map((r) => r.dataset.drag);
    const at = tblDropAt(ids, id, tr.dataset.drag, above(e, tr));
    clear();
    drag = "";
    if (at) onDrop(id, at);
  });
  root.addEventListener("dragend", () => { clear(); drag = ""; });
}
