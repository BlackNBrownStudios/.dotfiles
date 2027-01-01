"use strict";
// A page hub-core describes (hub_core::view): each section's head, lines, tiles, switches, tables
// and charts, drawn as the hub TUI's pagedraw.rs draws the same description. A word, a figure or
// a column is the description's; this file only draws it, so a tab built on it (costs.js, schedules.js) keeps
// its wiring and nothing else.

// A tone as its class; a hue as its colour.
const VIEW_TONE = { plain: "", dim: "muted", head: "", ok: "ok", warn: "warn", bad: "bad" };
const viewHue = (h) => `var(--${h || "c-other"})`;
const viewCls = (tone) => VIEW_TONE[tone || "plain"] || "";

// One run: its words in its tone, a link when it has an href (one off the site opens a tab).
function viewRun(r) {
  const cls = viewCls(r.tone), text = esc(shownFull(r.text));
  if (r.href) {
    const out = /^https?:/.test(r.href) ? ' target="_blank" rel="noopener"' : "";
    return `<a${cls ? ` class="${cls}"` : ""} href="${esc(r.href)}"${out}>${text}</a>`;
  }
  return cls ? `<span class="${cls}">${text}</span>` : text;
}
const viewRuns = (runs) => runs.map(viewRun).join(" ");

// A switch: one button per choice, each the view value it sets (data-vk, data-vv).
const viewSwitch = (s) => `<div class="seg fseg"><span class="muted">${esc(s.label)}</span>` + s.opts.map((o) =>
  `<button class="${o.on ? "on" : ""}" data-vk="${esc(s.key)}" data-vv="${esc(o.pick)}">${esc(shownFull(o.name))}</button>`).join("") + `</div>`;

// The tab's own controls by kind (hub_core::view::Ctl): a tab registers each one it wires
// (alerts.js), and a control no tab registered draws nothing. `cell` says it sits in a table cell.
const VIEW_CTL = {};
const viewCtl = (c, cell = false) => (Object.hasOwn(VIEW_CTL, c.ctl) ? VIEW_CTL[c.ctl](c, cell) : "");

// A dotted name (Playground.PlayTests.Suite.Case) has no space to wrap at, so one long name pushed
// the columns after it off a 1400px page: it may break after a dot inside it, never after a closing one.
const dotted = (s) => esc(s).replace(/\.(?=\S)/g, ".<wbr>");

// A pill's hue by its cell's tone: plain and dim are grey.
const PILL_LEVEL = { ok: "ok", warn: "warn", bad: "bad" };

// A cell: its value in its tone (a link when it has an href), a meter before it, its full words on
// hover when cut, then the runs and the control after it (before it when it leads, alone when
// sole). A column that wraps may break a dotted name after each dot.
function viewCell(c, col) {
  // A state word (hub_core::view::Col::pill) is ui.md rule 4's soft pill in its tone's hue.
  // A pill with an href opens its page (a Coverage cell, its department's tab).
  if (col.pill) {
    const p = c.v && c.v !== "-" ? statePill(c.v, PILL_LEVEL[c.tone] || "") : esc(c.v);
    return `<td>${c.href ? `<a class="tl" href="${esc(c.href)}">${p}</a>` : p}</td>`;
  }
  // A column that takes the room left (hub_core::view::Col::flex) wraps; the rest stay on one line.
  // A clamped one (Col::clamp) wraps to two lines and keeps the whole of it in the tip.
  const cls = [col.num ? "n" : "", col.flex || col.clamp ? "wrap" : "", viewCls(c.tone)].filter(Boolean).join(" ");
  const tip = c.tip ? ` title="${esc(shownFull(c.tip))}"` : "";
  const m = c.meter ? meter(c.meter.frac, c.meter.hue ? viewHue(c.meter.hue) : null, c.meter.mark ?? null) : "";
  const text = c.href ? viewRun({ text: { text: c.v }, href: c.href }) : col.flex ? dotted(c.v) : esc(c.v);
  // A clamped column (hub_core::view::Col::clamp) shows two lines, the whole on hover; a bare dash stays plain.
  const v = m ? `<span class="mp">${m}${c.v ? `<span>${text}</span>` : ""}</span>` : col.clamp && c.v && c.v !== "-" ? clamp2(text, c.v) : text;
  const more = c.more?.length ? ` ${viewRuns(c.more)}` : "";
  const ctl = c.ctl ? viewCtl(c.ctl, true) : "";
  // A sole control (a setting's editor) shows the value itself; a lead one goes before it.
  const body = c.ctl?.sole ? ctl : c.ctl?.lead ? `${ctl} ${v}${more}` : `${v}${more}${ctl}`;
  return `<td${cls ? ` class="${cls}"` : ""}${tip}>${body}</td>`;
}

const VIEW_ROW = { total: "allrow", sel: "sel" };
// A row: its cells in the order its columns are drawn; a row a click acts on carries what it sets,
// a row that stands for a record its key (the tab's click acts on it), and a row that moves in the
// table's drag order the shared drag (table.js tblDrag).
function viewRow(r, cols, order) {
  const go = r.go ? ` data-vk="${esc(r.go.key)}" data-vv="${esc(r.go.pick)}" data-vhow="${r.go.how}"` : "";
  const key = r.key ? ` data-key="${esc(r.key)}"${r.drag ? tblDragRow(r.key) : ""}` : "";
  // A row a click acts on reads as one (app.css tr.click).
  const cls = [VIEW_ROW[r.kind], (r.go || r.key) && "click"].filter(Boolean).join(" ");
  const cells = order.map((i) => {
    let td = viewCell(r.cells[i], cols[i]);
    if (i === order[0] && (r.depth || r.opens != null)) {
      const mark = r.opens == null ? "" : `<span class="muted">${r.opens ? "-" : "+"}</span> `;
      td = td.replace(/^<td([^>]*)>/, `<td$1${r.depth ? ` style="padding-left:${r.depth * 1.5}em"` : ""}>${mark}`);
    }
    return td;
  }).join("");
  return `<tr${go}${cls ? ` class="${cls}"` : ""}${key}>${cells}</tr>`;
}

// A table's labels for tblHead. Its columns are drawn in the description's order (a cut puts its
// key column first), each one the view's summary carries.
const viewLabels = (t) => Object.fromEntries(t.cols.map((c) => [c.key, [c.name, c.num ? "n" : "", !!c.named]]));

// A table's rows under its head, or its empty words, then what it leaves out. `under(r, n)` is
// what the tab draws below a row across its n columns (an opened row's detail).
function viewRows(t, under = () => "") {
  const more = t.more ? `<div class="muted more">${esc(shownFull(t.more))}</div>` : "";
  if (!t.rows.length && t.empty) return t.view ? tblEmpty(t.view, shownFull(t.empty), "panel muted") : `<div class="panel muted">${esc(shownFull(t.empty))}</div>`;
  // No row and no words for none: its head says it all, as the terminal draws it (pagedraw empty).
  if (!t.rows.length) return "";
  const has = t.view ? new Map(t.view.columns.map((c) => [c.key, c])) : null;
  const order = t.cols.map((c, i) => (!has || has.has(c.key) ? i : -1)).filter((i) => i >= 0);
  const v = has ? { ...t.view, columns: order.map((i) => has.get(t.cols[i].key)) } : { columns: t.cols.map((c) => ({ ...c, role: c.role || (c.lead ? "lead" : "") })) };
  return tblPanel(tblHead(v, viewLabels(t), !has), t.rows.map((r) => viewRow(r, t.cols, order) + under(r, order.length)), "", { tail: more, id: has ? "" : t.id });
}

// A head's tone as secHead's level (warn and bad colour it), and its says line under it: body
// text under a hued head, a muted caption under any other. The head wears the tone, so every caller draws it with viewLevel.
const viewLevel = (h) => (h.tone === "warn" || h.tone === "bad" ? h.tone : null);
const viewSays = (h) => (h.says ? `<div class="cline${viewLevel(h) ? " cbody" : " muted"}">${esc(shownFull(h.says))}</div>` : "");

// The tblTab a tab made for one of its page's tables, by the table's id (infra.js): it draws the
// table's bar with its state chips, its legend and its repaint. A table with none is drawn here.
const VIEW_TABS = new Map();

// A table's view as its sort menu reads it (tblSort): only the columns it draws, each worded by
// its header, so the menu never offers a column no one can see or names one by its key.
function viewSummary(t) {
  if (!t.view) return t.view;
  const name = new Map(t.cols.map((c) => [c.key, c.name]));
  const columns = (t.view.columns || []).filter((c) => name.has(c.key)).map((c) => ({ ...c, label: name.get(c.key) }));
  return { ...t.view, columns };
}
// A table's own head and says line, or nothing; a tab that draws the table through its own tblTab
// draws this over it (fleet.js).
const viewTableHead = (t) => (t.head ? secHead("", shownFull(t.head.name), t.head.count, viewLevel(t.head), "h3") + viewSays(t.head) : "");
// A table under its own head when it has one: a tab's tblTab for it draws the rest; else, with a
// view and a search, its own bar and pager (its prefix routes their events); with a view and no
// search, a sortable head alone; with no view, a fixed list. The tab's own table (prefix "") is
// the tab's tblTab, drawn by viewPart's `own`.
function viewTable(t) {
  const head = viewTableHead(t);
  const own = VIEW_TABS.get(t.id);
  if (own) return head + own.html();
  if (!t.view) return head + viewRows(t);
  if (t.hint) return head + tblBlock(t.pre, t.id, viewSummary(t), t.hint, () => viewRows(t));
  return head + `<div data-tbl="${esc(t.pre)}"><div id="${esc(t.id)}-body">${tblBodyFirst(viewSummary(t), () => viewRows(t))}</div></div>`;
}

// A chart's axis figure by its unit (hub_core::view::Unit; absent is usd).
const VIEW_UNIT = { usd: (v) => usd(v), ms: (v) => `${Math.round(v)} ms`, count: String, hours: (v) => (v < 10 ? v.toFixed(1) : Math.round(v)) + " h", none: () => "" };
// A chart: a column per bar, labelled every `every`, the picked one marked; a click on a bar sets
// its key (data-vk on the chart).
function viewChart(c) {
  const bars = c.phone && isPhone() ? c.bars.slice(-c.phone) : c.bars;
  const cols = bars.map((b, i) => ({
    key: b.key, tip: shownFull(b.tip), label: i % c.every === c.every - 1 || i === bars.length - 1 ? b.bar_label : "",
    segs: b.none ? [] : b.segs.map((s) => ({ v: s.v, color: viewHue(s.hue) })),
  }));
  const key = c.legend.length ? " " + legend(c.legend.map((s) => [shownFull(s.name), viewHue(s.hue)])) : "";
  const go = c.go ? ` data-vchart="${esc(c.go)}"${c.seek ? ` data-vseek="${esc(c.seek)}"` : ""}` : "";
  return `<div class="panel"><h3>${esc(shownFull(c.name))}${key}</h3><div id="${esc(c.id)}"${go}>${columns(cols, { height: c.height, sel: c.sel, yfmt: VIEW_UNIT[c.unit || "usd"] })}</div></div>`;
}

// A form part (hub_core::view::Form): its dialog, mounted once and drawn from the description, its
// fields posting the action-table row it names, which says why one is wrong. What was typed is kept
// per form, so a close and reopen keeps it; the fields are drawn again when the description
// changes, never while the dialog is open. The tab puts the head's button (viewFormButton), calls
// viewFormSync on each read, and says where the answer goes (`o.invalidates`, `o.render`).
const VIEW_FORMS = new Map();
const viewFormOf = (id) => { if (!VIEW_FORMS.has(id)) VIEW_FORMS.set(id, { f: null, o: {}, vals: {}, done: "", key: null }); return VIEW_FORMS.get(id); };
const viewFormIn = (f, key) => f.rows.flat().find((i) => i.key === key);
const viewFormVal = (s, i) => s.vals[i.key] ?? (i.entry.kind === "pick" ? (i.entry.opts[0]?.value ?? "") : i.entry.kind === "checks" ? [] : "");
// Whether a field or note is drawn: it names no field, or the field it names holds its value.
const viewFormOn = (s, f, x) => { const k = x.shows && viewFormIn(f, x.shows.key); return !x.shows || (!!k && viewFormVal(s, k) === x.shows.is); };
const viewFormButton = (f) => dialogButton(f.id, f.name);
const viewFormDone = (f) => viewFormOf(f.id).done;

function viewFormField(f, s, i) {
  const v = viewFormVal(s, i), e = i.entry, k = esc(i.key), label = esc(i.label);
  if (e.kind === "pick") return `<label>${label}<select data-bf="${k}">${e.opts.map((o) => `<option value="${esc(o.value)}"${o.value === v ? " selected" : ""}>${esc(o.name)}</option>`).join("")}</select></label>`;
  if (e.kind === "time") return `<label>${label}<input data-bf="${k}" type="time" value="${esc(v)}"></label>`;
  if (e.kind === "checks") return `<fieldset class="kb-dlg-checks"><legend>${label}</legend>${e.opts.map((o) => `<label><input type="checkbox" data-bf="${k}" value="${esc(o)}"${v.includes(o) ? " checked" : ""}> ${esc(o)}</label>`).join("")}</fieldset>`;
  const list = e.list.length ? ` list="${esc(f.id)}-${k}"` : "";
  return `<label>${label}<input data-bf="${k}" placeholder="${esc(e.ph)}" value="${esc(v)}" autocomplete="off"${list}${i.focus ? " autofocus" : ""}></label>` +
    (list ? `<datalist id="${esc(f.id)}-${k}">${e.list.map((t) => `<option value="${esc(t)}">`).join("")}</datalist>` : "");
}
// The fields of the rows that show, a row of more than one in a line, then the notes that show.
function viewFormBody(f, s) {
  const rows = f.rows.map((r) => r.filter((i) => viewFormOn(s, f, i))).filter((r) => r.length).map((r) => {
    const h = r.map((i) => viewFormField(f, s, i)).join("");
    return r.length > 1 ? `<div class="kb-dlg-row">${h}</div>` : h;
  });
  return rows.join("") + f.notes.filter((n) => viewFormOn(s, f, n)).map((n) => `<div class="muted">${esc(n.text)}</div>`).join("");
}
const viewFormDraw = (s) => { $(s.f.id + "-body").innerHTML = viewFormBody(s.f, s); };

function viewFormSync(f, o) {
  const s = viewFormOf(f.id);
  Object.assign(s, { f, o });
  const dlg = dialogMount(f.id, f.name, "", { submit: f.submit });
  if (!dlg.dataset.wired) {
    dlg.dataset.wired = "1";
    $(f.id + "-form").addEventListener("submit", (e) => { e.preventDefault(); viewFormQueue(s); });
    dlg.addEventListener("input", (e) => viewFormInput(s, e));
    dlg.addEventListener("change", (e) => viewFormChange(s, e));
    dlg.addEventListener("close", () => viewFormSync(s.f, s.o));
  }
  const key = JSON.stringify([f.rows, f.notes, f.name, f.submit]);
  if ((key === s.key && $(f.id + "-body").innerHTML) || dlg.open) return;
  s.key = key;
  viewFormDraw(s);
}
// A typed line is kept as typed; a select that changes which fields show draws them again in the
// open dialog, with focus back on it.
function viewFormInput(s, e) {
  const k = e.target.dataset?.bf;
  if (k && e.target.tagName === "INPUT" && e.target.type !== "checkbox") { s.vals[k] = e.target.value.trim(); s.done = ""; }
}
function viewFormChange(s, e) {
  const k = e.target.dataset?.bf;
  if (!k) return;
  if (e.target.type === "checkbox") {
    s.vals[k] = viewFormIn(s.f, k).entry.opts.filter((o) => document.querySelector(`#${s.f.id} [data-bf="${k}"][value="${o}"]`)?.checked);
  } else if (e.target.tagName === "SELECT") {
    s.vals[k] = e.target.value;
    dialogSay(s.f.id, "");
    viewFormDraw(s);
    document.querySelector(`#${s.f.id} [data-bf="${k}"]`)?.focus();
  }
}
// Post the fields that show and have a value: a refusal stays in the dialog in the row's words, a
// success closes it and says so under the head, and the typed lines start over so a reopen cannot
// queue the same thing twice.
async function viewFormQueue(s) {
  const f = s.f;
  if (mutating(f.id)) return;
  const params = {};
  for (const i of f.rows.flat()) {
    const v = viewFormVal(s, i), w = Array.isArray(v) ? v.join(" ") : v;
    if (viewFormOn(s, f, i) && w) params[i.key] = w;
  }
  s.done = ""; dialogSay(f.id, "");
  try {
    const out = await mutate({ action: f.action, pending: f.id, params, invalidates: s.o.invalidates, throws: true });
    const said = ((out && out.output) || "").split(" -> ")[0];
    s.done = said ? `${f.done}: ${said}` : f.done;
    for (const i of f.rows.flat()) if (i.entry.kind === "text" || i.entry.kind === "checks") delete s.vals[i.key];
    viewFormDraw(s);
    dialogClose(f.id);
  } catch (e) {
    dialogSay(f.id, e.message);
  }
  s.o.render?.();
}

// A part's drawer, by its kind. Keys are the TUI's alone; a control is the tab's (VIEW_CTL).
const VIEW_PART = {
  // A line of dim runs is a caption (one row at phone width); one that carries a plain figure
  // is body text and may wrap.
  line: (p) => `<div class="cline${p.runs.every((r) => r.tone === "dim") ? "" : " cbody"}">${viewRuns(p.runs)}</div>`,
  tiles: (p) => `<div class="kb-tiles roomy">` + p.tiles.map((t) =>
    tile(esc(shownFull(t.label)), esc(shownFull(t.value)), viewHue(t.hue), viewRuns(t.sub), t.href, PILL_LEVEL[t.tone])).join("") + `</div>`,
  switch: viewSwitch,
  table: viewTable,
  chart: viewChart,
  field: (p) => kvLine(esc(p.label), viewRuns(p.runs)),
  fold: (p, open) => cfold(p.fold.key, esc(shownFull(p.name)), viewParts(p.parts, open), open),
  ctl: (p) => viewCtl(p),
  // Text kept as its author wrote it (a runner's prompt files).
  pre: (p) => `<pre class="instr">${esc(p.text)}</pre>`,
  // The head's button and the dialog are the tab's (viewFormButton, viewFormSync).
  form: () => "",
  // What each mark's hue stands for, the key to a lanes part.
  legend: (p) => `<div class="cline">${legend(p.marks.map((m) => [m.name, viewHue(m.hue)]))}</div>`,
  // Runs over a window as swimlanes, each segment in its mark's hue and opening its link.
  lanes: (p) => {
    const hue = Object.fromEntries(p.marks.map((m) => [m.key, viewHue(m.hue)]));
    const lanes = p.lanes.map((l) => ({ ...l, label: shownFull(l.label), sub: shownFull(l.sub), segs: l.segs.map((s) => ({ ...s, title: shownFull(s.title), a: s.a * 1e3, b: s.b * 1e3 })) }));
    return secHead("", shownFull(p.name), lanes.length || null, "", "h3") + (lanes.length
      ? `<div class="panel">${swimlanes(lanes, p.t0 * 1e3, p.t1 * 1e3, (k) => hue[k] || viewHue())}</div>`
      : `<div class="panel muted">${esc(shownFull(p.empty))}</div>`);
  },
};
// `own` is drawn where the tab's own table sits (its tblTab's bar and rows).
const viewPart = (p, open, own = "") => (p.kind === "table" && !p.pre && p.hint ? own
  : Object.hasOwn(VIEW_PART, p.kind) ? VIEW_PART[p.kind](p, open) : "");
const viewParts = (parts, open, own = "") => parts.map((p) => viewPart(p, open, own)).join("");

// A section: its head (folded when it folds: open until the reader shuts it, a phone fold shut
// until tapped, under its own key so a desk's state never sticks there), its says line, its parts,
// `own` where the tab's own table sits.
function viewSection(s, open, own = "") {
  const h = s.head, parts = viewParts(s.parts, open, own);
  if (!h) return `<div id="sec-${esc(s.id)}">${parts}</div>`;
  const level = viewLevel(h), says = viewSays(h);
  if (!h.fold) return secHead(s.id, shownFull(h.name), h.count, level) + says + parts;
  const phone = h.fold.phone_shut && isPhone(), k = phone ? `${h.fold.key}-phone` : h.fold.key;
  return fold("csec", secHead("", shownFull(h.name), h.count, level), says + parts,
    { k, id: `sec-${s.id}`, open: phone ? !!(open && open[k]) : secOpen(open, k) });
}

// A page's leading section, its head the page's own (web-kit pageHead, ui.md rule 7).
function viewLead(s, open) {
  const h = s.head;
  return h ? pageHead(s.id, shownFull(h.name), h.count, "", viewLevel(h)) + viewSays(h) + viewParts(s.parts, open) : viewSection(s, open);
}

// The sections of a page, each in its inner tab's group.
const viewPage = (tab, sections, open) => sections.map((s) => innerWrap(tab, s.id, viewSection(s, open))).join("");

// A one-section page split at its first table: the parts over it (its tiles, its lines) and the
// table, which a tab draws through its own tblTab (fleet.js Runners, ladder.js, departments.js).
function viewFirst(d) {
  const parts = d?.page?.[0]?.parts || [], i = parts.findIndex((p) => p.kind === "table");
  return i < 0 ? { lead: parts, table: null } : { lead: parts.slice(0, i), table: parts[i] };
}

// A tblTab's drawers for a page answer's first table: `head`, the parts over the table and its
// head, then its summary and rows (fleet.js Runners, ladder.js and departments.js).
const viewFirstTab = (head = "") => ({
  table: (t) => { const x = viewFirst(t.data).table; return x && viewSummary(x); },
  head: (t) => { const s = viewFirst(t.data); return head + viewParts(s.lead) + (s.table ? viewTableHead(s.table) : ""); },
  body: (t) => { const x = viewFirst(t.data).table; return x ? viewRows(x) : ""; },
});

// The page split around the tab's own table (prefix ""), in the section `id`: the sections before
// it, that section's parts over the bar (its switches), the table, the parts under its rows, and
// the rest. A tab draws the table through its tblTab and the rest through viewPage and viewParts.
function viewSplit(d, id = "table") {
  const page = d?.page || [], at = page.findIndex((s) => s.id === id);
  if (at < 0) return { before: page, lead: [], table: null, rest: [], after: [] };
  const parts = page[at].parts, i = parts.findIndex((p) => p.kind === "table" && !p.pre);
  if (i < 0) return { before: page.slice(0, at), lead: parts, table: null, rest: [], after: page.slice(at + 1) };
  return { before: page.slice(0, at), lead: parts.slice(0, i), table: parts[i], rest: parts.slice(i + 1), after: page.slice(at + 1) };
}

// A page's table `x` as its tab's tblTab, made the first time a read holds it: its bar with its
// state chips, its legend and its repaint; `find(id)` finds it in the newest read.
// `under(row, n)` draws a row of its own under a row (a refused action's words), as viewRows does.
// `on`: the element its events are heard on when `el` is redrawn whole (a tab rebuilt on return).
function pageTable(x, tab, el, find, refresh, render, under, on) {
  if (VIEW_TABS.has(x.id)) return;
  VIEW_TABS.set(x.id, tblTab({
    chips: true, tab, id: x.id, el, on, pre: x.pre, hint: x.hint, state: { id: x.id }, refresh, render,
    table: () => { const f = find(x.id); return f && viewSummary(f); },
    wrap: (h) => `<div data-tbl="${x.pre}">${h}</div>`,
    body: () => { const f = find(x.id); return f ? viewRows(f, under) : ""; },
  }));
}

// Every table of a page with its own bar (a prefix and a search), for the tab's tblTab wiring.
function viewTables(sections) {
  const out = [];
  const walk = (parts) => parts.forEach((p) => {
    if (p.kind === "table" && p.pre && p.view) out.push(p);
    if (p.kind === "fold") walk(p.parts);
  });
  sections.forEach((s) => walk(s.parts));
  return out;
}

// A click's view change from a page: a switch or a row sets its key, a row that flips clears it
// when it is already set, a row that joins adds or drops its path in the key's comma list, and a
// chart bar sets the chart's key. Null when the click was on none. `v` is the URL's view.
function viewClick(e, v) {
  const t = e.target;
  if (!t.closest || t.closest("a[href]")) return null;
  const bar = t.closest("[data-vchart] [data-key]");
  if (bar) {
    const c = bar.closest("[data-vchart]");
    return { patch: { [c.dataset.vchart]: bar.dataset.key }, seek: c.dataset.vseek || null };
  }
  const el = t.closest("[data-vk]");
  if (!el) return null;
  const k = el.dataset.vk, x = el.dataset.vv;
  if (el.dataset.vhow === "flip") return { patch: { [k]: v.get(k) === x ? "" : x } };
  if (el.dataset.vhow === "join") {
    const on = new Set((v.get(k) || "").split(",").filter(Boolean));
    if (!on.delete(x)) on.add(x);
    return { patch: { [k]: [...on].join(",") } };
  }
  return { patch: { [k]: x } };
}
