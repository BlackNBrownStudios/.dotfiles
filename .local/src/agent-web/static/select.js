"use strict";
// Row selection on the shared table (docs/dashboards.md rule 7). Every table whose summary carries
// `picks` (hub_core::table::picks: each row's stable key and its figures) gets a box on each row,
// one in the head for the page, and under the table a bar that says how many rows are selected and
// what their figures add up to. A tab adds what can be done with them as tblTab's `pick`:
//   scope()     which list this is, when one table shows several (Board's project and version)
//   rows()      the page's rows as the tab's actions need them, in the summary's order; a ticked one
//               is kept exactly as it was when ticked
//   off(row)    why this row cannot be ticked, or ""
//   keep(row)   whether a ticked row still stands after a read; pickPrune drops the rest (needs scope)
//   lock        the pending id (ui.js pendingAttrs) whose writes hold the boxes and the bar
//   ask         the action bar (actbar.js) an act asks on: its question is drawn in this bar
//   changed()   what is ticked changed, so a question asked over it no longer holds
//   acts(set)   the bar's buttons: { id, label, off, run }, `id` the control's pending id
// What is ticked lives here, by the table's place, so a sort, a filter, another page or a push
// keeps it; Clear, an action or a reload ends it.

const PICK_TABS = new Map(); // a tblTab body's id -> its `pick`, with the tab's `table()`
const PICKED = new Map(); // a table's place -> { sums, rows: Map(key -> { n, row }) }

// The selection of one table: `p` its picks as tblHead wrote them (null when it shows no rows),
// `spec` its tab's `pick`, `read` the tab's own rows by key (a read can land before its draw, so a
// drawn row is never looked up by its place), `set` what is ticked.
function pickView(bodyId, where, p) {
  const spec = PICK_TABS.get(bodyId) || {}, scope = spec.scope ? spec.scope() : where || bodyId;
  // A write's patch can take a row out before the next read: then no row can be named by its place.
  const rows = (p && spec.rows?.()) || [], keys = spec.table?.()?.picks?.rows || [];
  const read = new Map(rows.length === keys.length ? rows.map((row, i) => [keys[i].key, row]) : []);
  return { spec, p, read, scope, set: PICKED.get(scope) || { sums: [], rows: new Map() } };
}

const pickLocked = (v) => !!v.spec.lock && mutating(v.spec.lock);
function pickOff(v, i) {
  if (!v.spec.rows) return "";
  const row = v.read.get(v.p.rows[i][0]);
  return !row ? "This row is not in the newest read." : v.spec.off ? v.spec.off(row) : "";
}
const pickFigures = (p, i) => Object.fromEntries(p.sums.map(([key], at) => [key, p.rows[i][1]?.[at] ?? null]));

function pickTick(v, i, on) {
  const key = v.p?.rows[i]?.[0];
  if (key == null || pickLocked(v) || (on && pickOff(v, i))) return;
  v.spec.changed?.();
  if (!on) { v.set.rows.delete(key); return; }
  PICKED.set(v.scope, v.set);
  v.set.sums = v.p.sums;
  if (!v.set.rows.has(key)) v.set.rows.set(key, { n: pickFigures(v.p, i), row: { ...v.read.get(key) } });
}

// The rows a page's own box ticks: every one that can be.
const pickable = (v) => v.p.rows.map((_, i) => i).filter((i) => !pickOff(v, i));
function pickPage(v, on) { for (const i of pickable(v)) pickTick(v, i, on); }

// A ticked row on the page again: its figures are this read's, the row itself stays as ticked.
function pickFresh(v) {
  v.p.rows.forEach(([key], i) => { const had = v.set.rows.get(key); if (had) had.n = pickFigures(v.p, i); });
}

function pickPrune(bodyId) {
  const spec = PICK_TABS.get(bodyId), { set } = pickView(bodyId, "", null);
  for (const [key, { row }] of set.rows) if (!spec.keep(row)) { set.rows.delete(key); spec.changed?.(); }
  pickDraw();
}

// As hub_core::host_now::bytes writes a cell.
function pickBytes(n) {
  let at = 0;
  while (n >= 1024 && at < 4) { n /= 1024; at++; }
  return n.toFixed(at && n < 10 ? 1 : 0) + ["B", "K", "M", "G", "T"][at];
}

const PICK_UNITS = {
  usd,
  tokens: kfmt,
  count: (n) => String(Number(n.toFixed(2))),
  ms: (n) => (n < 1000 ? `${Math.round(n)}ms` : durSecs(n / 1000)),
  secs: durSecs,
  mins: dur,
  bytes: pickBytes,
};

// Each figure's subtotal over the ticked rows. One some of them have no reading for says how many
// it adds, so a part is never read as the whole; one none of them has is left out.
function pickSums(set) {
  return set.sums.flatMap(([key, label, unit]) => {
    const had = [...set.rows.values()].map((r) => r.n[key]).filter((n) => n != null);
    if (!had.length) return [];
    const sum = PICK_UNITS[unit](had.reduce((a, b) => a + b, 0));
    return [{ label, sum, of: had.length < set.rows.size ? ` (${had.length} of ${set.rows.size} rows)` : "" }];
  });
}

const pickActs = (v) => (v.spec.acts ? v.spec.acts(v.set.rows) : []);

// The bar's html, "" with nothing ticked.
function pickBar(v) {
  const n = v.set.rows.size, lock = v.spec.lock || "";
  if (!n) return "";
  const here = new Set((v.p?.rows || []).map(([key]) => key)), away = [...v.set.rows.keys()].filter((k) => !here.has(k)).length;
  const all = v.p && pickable(v).every((i) => v.set.rows.has(v.p.rows[i][0]));
  return `<span aria-live="polite"><b>${n} selected</b>${away ? ` <span class="muted">${away} not shown here</span>` : ""}</span>` +
    pickSums(v.set).map((s) => `<span><span class="muted">${esc(s.label)}</span> ${esc(s.sum)}<span class="muted">${s.of}</span></span>`).join("") +
    `<span class="pacts">${pickActs(v).map((a, i) => `<button type="button" class="btn" data-pact="${i}"${pendingAttrs(a.id, { lock, off: a.off })}>${esc(a.label)}</button>`).join("")}` +
    (v.p && !all ? `<button type="button" class="btn ppage" data-ppage${pendingAttrs("pick:page", { lock })}>Select page</button>` : "") +
    `<button type="button" class="btn" data-pclear${pendingAttrs("pick:clear", { lock })}>Clear</button></span>${v.spec.ask ? actSlot(v.spec.ask) : ""}`;
}

// Where a table or an emptied one (tblEmpty) sits: the page, its block, its body, and its place
// among the tables there, so two tables never share a selection.
const PICK_TABLES = "table.tbl, [data-pnone]";
function pickWhere(el) {
  const box = el.closest(".tbl-body") || el.parentElement.closest("[id]"), outer = el.parentElement.closest("table.tbl");
  let at = 0;
  // A table in an opened row is that row's.
  if (outer) {
    const p = pickRead(outer), i = p ? (pickRows(outer, p) || []).indexOf(el.closest("tr").previousElementSibling) : -1;
    at = i < 0 ? "in" : p.rows[i][0];
  } else if (box) at = [...box.querySelectorAll(PICK_TABLES)].filter((x) => !x.parentElement.closest("table.tbl")).indexOf(el);
  return [outer ? "" : box?.id || "", [location.hash.split("?")[0], el.closest("[data-tbl]")?.dataset.tbl || "", box?.id || "", at].join("|")];
}
const pickRead = (el) => (el.rows?.[0]?.dataset.picks ? JSON.parse(el.rows[0].dataset.picks) : null);
const pickOf = (el, p = pickRead(el)) => pickView(...pickWhere(el), p);

// The rows that stand for the summary's, in its order: not the filters, a total or an opened
// row's detail. Null when they are not one for one, where a box could name the wrong row.
function pickRows(table, p) {
  const [head, ...rest] = table.rows, n = head.cells.length;
  const rows = rest.filter((tr) => tr.closest("table") === table && tr.cells.length === n && tr.cells[0].colSpan === 1 && !tr.matches(".tfilters, .allrow, .wdet, .bopen"));
  return rows.length === p.rows.length ? rows : null;
}

const pickLead = (head) => Math.max(0, [...head.cells].findIndex((th) => th.dataset.role === "lead"));
function pickBox(td, says) {
  const had = td.querySelector(":scope > .tpick > input");
  if (had) return had;
  const label = document.createElement("label"), box = document.createElement("input");
  label.className = "tpick";
  box.type = "checkbox";
  box.setAttribute("aria-label", says);
  label.append(box);
  td.prepend(label);
  return box;
}

// Draws one table's boxes and bar from what is ticked. Drawing it again changes nothing, so the
// stamp's own additions, which the observer also sees, end there.
function pickStamp(el) {
  const p = el.isConnected ? pickRead(el) : null;
  if (!p && !(el.isConnected && "pnone" in el.dataset)) return;
  const v = pickOf(el, p), rows = v.p && pickRows(el, v.p);
  if (v.p && !rows) return;
  const shut = pickLocked(v);
  const mark = (box, off) => {
    box.dataset.pending = "pick:row";
    if (v.spec.lock) box.dataset.lock = v.spec.lock;
    if (off) box.dataset.off = ""; else delete box.dataset.off;
    box.disabled = !!off || shut;
  };
  if (rows) {
    pickFresh(v);
    const at = pickLead(el.rows[0]);
    let can = 0, on = 0;
    rows.forEach((tr, i) => {
      const td = tr.cells[at], off = pickOff(v, i), box = pickBox(td, `Select ${td.textContent.trim().slice(0, 80) || "this row"}`);
      box.checked = v.set.rows.has(v.p.rows[i][0]);
      box.parentElement.title = off;
      mark(box, off);
      tr.classList.toggle("picked", box.checked);
      if (!off) { can++; if (box.checked) on++; }
    });
    const all = pickBox(el.rows[0].cells[at], "Select every row on this page");
    all.checked = can > 0 && on === can;
    all.indeterminate = on > 0 && on < can;
    mark(all, !can);
  }
  const under = el.parentElement.matches(".panel") ? el.parentElement : el, html = pickBar(v);
  let bar = [...under.parentElement.children].find((x) => x.pickOf === el);
  if (!html) { bar?.remove(); return; }
  if (!bar) {
    bar = document.createElement("div");
    bar.className = "tpickbar";
    bar.pickOf = el;
    bar.setAttribute("role", "region");
    bar.setAttribute("aria-label", "Selected rows");
    under.after(bar);
  }
  if (bar.drawn !== html) { bar.innerHTML = html; bar.drawn = html; }
}

// Every table on the page again, after a change no redraw of it follows.
function pickDraw() {
  if (document.querySelectorAll) document.querySelectorAll(PICK_TABLES).forEach(pickStamp);
}

// A box or a bar button. Taken on the way down (capture), so a tick never opens its row and a tab's
// own click handler never sees it.
function pickEvent(e) {
  const bar = e.target.closest?.(".tpickbar"), pick = e.target.closest?.(".tpick");
  // A question in the bar is the action bar's, whose own listener answers it.
  if ((!bar && !pick) || e.target.closest("[data-abar]")) return;
  e.stopPropagation();
  tblMenuClose();
  const el = pick ? pick.closest("table") : bar.pickOf, v = pickOf(el);
  if (pick) {
    if (e.type !== "change") return;
    const tr = pick.closest("tr");
    if (tr === el.rows[0]) pickPage(v, e.target.checked); else pickTick(v, pickRows(el, v.p).indexOf(tr), e.target.checked);
  } else {
    const b = e.type === "click" && e.target.closest("button");
    if (!b || b.disabled) return;
    if (b.dataset.pact != null) { pickActs(v)[b.dataset.pact].run(); return; }
    if (pickLocked(v)) return;
    if ("ppage" in b.dataset) pickPage(v, true); else { v.set.rows.clear(); v.spec.changed?.(); }
  }
  pickStamp(el);
}

if (typeof MutationObserver !== "undefined") for (const ev of ["click", "change"]) $("main").addEventListener(ev, pickEvent, true);
