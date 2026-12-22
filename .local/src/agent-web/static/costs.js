"use strict";
// The Costs tab: what the fleet spent, cut nine ways, with fleet-bench's evaluation on the model
// and harness cuts. /api/costs is hub_core::costs::board, the view the hub TUI draws; this file
// draws its answer and turns a click into the view keys (by, w, q, sort, dir, Spend's day and sid,
// and each section table's own, COST_TABLES) in the URL, so
// `#costs?by=model&w=7d&q=harness:codex` is a link to that view. Trends are Grafana's. Above the
// tiles: the whole fleet's 24h cost, who pays (Burn, one row per source claude-acct reads), who
// spends (Consumers, one row per runner or gateway key with a priority), where the tokens go and
// what Langfuse sees; the Budget inner tab is what we pay in cash this month.

const COSTS_HEAD = pageHead("", "Costs");
// open: the folded sections' state; tokWin: the tokens section's window.
const cost = tblTab({
  tab: "costs", id: "costs", api: "/api/costs", hint: "search, or harness:codex -model:opus project:dotfiles",
  state: { open: {}, tokWin: "week" }, open: () => cost.open,
  // The view keys past the table's: the cut, the window, the picked day and session, and each
  // section table's own (COST_TABLES).
  params: (p) => {
    const v = new URLSearchParams(st.views.costs || "");
    for (const k of ["by", "w", "day", "sid", "g", "gv"]) if (v.get(k)) p.set(k, v.get(k));
    for (const pre of Object.keys(COST_TABLES)) for (const [k, x] of tblParams(st.views.costs, pre)) p.set(k, x);
  },
  head: (t) => costsHead(t.data), lead: () => innerStrip("costs") + COSTS_HEAD,
  // The table (its bar and rows) belongs to the Spend inner tab, with the switches above it.
  wrap: (html) => innerWrap("costs", "table", html),
  body: (t) => costsBody(t.data), tail: (t) => costsTail(t.data),
  // A poll repaints the whole tab, unless a section table's search or dropdown is in use: then only
  // that table's rows repaint around it.
  draw: (html) => {
    if (Object.values(COST_TABLES).some((t) => t.repaint())) return;
    paint($("costs"), html, cost.open);
  },
});

// The section tables of the one Costs read: each keeps its own view keys under its prefix (dq, cs,
// ssort...; agent-web costs.rs names them all), and its bar and rows are drawn by its section.
const costTable = (pre, id, table, body) => tblTab({
  tab: "costs", id, el: "costs", pre, refresh: () => cost.refresh(), render: () => cost.render(),
  table: () => cost.data && table(cost.data), body: () => body(cost.data),
});
const COST_TABLES = {
  d: costTable("d", "costs-day", (d) => d.day?.table, (d) => dayRows(d.day)),
  c: costTable("c", "costs-cons", (d) => d.consumers?.table, (d) => consumerRows(d.consumers)),
  s: costTable("s", "costs-sec", (d) => d.sections?.table, (d) => sectionRows(d.sections)),
  u: costTable("u", "costs-cpu", (d) => d.cpu?.table, (d) => cpuRows(d.cpu)),
  b: costTable("b", "costs-bill", (d) => d.budget?.table, (d) => billRows(d.budget)),
  gr: costTable("gr", "costs-grp", (d) => d.day?.group_table, (d) => groupRows(d.day)),
  h: costTable("h", "costs-per", (d) => d.history?.table, (d) => periodRows(d.history)),
  a: costTable("a", "costs-burn", (d) => d.burn?.table, (d) => burnRows(d.burn)),
  t: costTable("t", "costs-tok", (d) => d.tokens?.[cost.tokWin]?.table, (d) => tokRows(d.tokens[cost.tokWin])),
  l: costTable("l", "costs-slow", (d) => d.tokens?.langfuse?.table, (d) => slowRows(d.tokens)),
};
// The keys of the columns `labels` draws, in the order tblHead draws them.
const shownKeys = (t, labels) => tblCols(t, labels).map((c) => c.key);

// Every source is a file written nightly or per call; only the token snapshots and the chain record
// (Burn's drip) push (onEvent), so
// the open tab re-reads on the Infra cadence; the server folds reads inside two minutes into one.
const COSTS_REFRESH_MS = INFRA_REFRESH_MS;

// A column key as its header, the TUI's words (coststab.rs `header`); [text, class].
const COST_COLS = {
  session: ["session"], tool: ["tool"], skill: ["skill"], kind: ["kind"], work: ["work"], project: ["project"], harness: ["harness"],
  model: ["model"], runner: ["runner"], sessions: ["sess", "n"], calls: ["calls", "n"], tokens: ["tokens", "n"],
  cost: ["cost", "n"], share: ["share of table", "n"], landed: ["landed", "n"], redo: ["redo", "n"], reverts: ["rev", "n"],
  per_pr: ["$/PR", "n"], src: ["src"],
};


// One cell, as the TUI prints it (coststab.rs `show`).
function costCell(r, key, d) {
  const num = COST_COLS[key][1] === "n";
  const v = r[key];
  let html;
  if (d.unpriced && (key === "cost" || key === "share")) html = "-";
  else if (key === "cost" || key === "per_pr") html = usd(v);
  else if (key === "tokens") html = kfmt(v == null ? null : Math.round(v));
  else if (key === "share") html = pct(v);
  else if (key === "landed") html = v == null ? "-" : v.toFixed(2);
  else if (key === "session") html = v ? `<span title="${esc(shownFull(r.title) || v)}">${esc(v.slice(0, 8))}</span>` : "-";
  else html = v == null || v === "" ? "-" : esc(String(v));
  const warn = key === "src" && v === "mixed" ? " warn" : "";
  return `<td class="${num ? "n" : ""}${warn}">${html}</td>`;
}

function costsBody(d) {
  const t = d.table, rows = d.rows || [];
  if (!rows.length) return `<div class="panel">${t.total ? "Nothing matches the query." : "Nothing spent in this window."}</div>`;
  // The table sends every Line column in one order; each cut draws its own (model before harness).
  const head = { ...t, columns: d.columns.map((k) => t.columns.find((c) => c.key === k)).filter(Boolean) };
  return tblPanel(tblHead(head, Object.fromEntries(d.columns.map((k) => [k, COST_COLS[k]]))),
    rows.map((r) => `<tr>${d.columns.map((k) => costCell(r, k, d)).join("")}</tr>`));
}

// The window and cut switches: each a link, so a view is a URL.
function costsSwitch(name, all, on, key, label = (x) => x) {
  return `<div class="seg fseg"><span class="muted">${name}</span>` + all.map((x) =>
    `<button class="${x === on ? "on" : ""}" data-cv="${key}" data-cval="${esc(x)}">${esc(label(x))}</button>`).join("") + `</div>`;
}

// The Spend tile row on the shared tile(): the whole fleet's 24h (hub_core::fleet_cost, the TUI's
// `fleet_head`), then the 7d and 30d nightly days and direct Lazer use (the pool and its keys are
// Burn rows). A tile is its figure; a sub line is drawn only for a warning (stale, no nightly day,
// unpriced calls). What each window counts is reference text in the README, not a caption here.
function costsTiles(d) {
  return `<div class="kb-tiles roomy" id="sec-totals">` + fleetTile(d.fleet_cost || { why: { text: "nothing read" } }) + (d.totals || []).map((t) =>
    tile(`${TILE_WORD.spend} ${t.window}`, t.days ? usd(t.usd) : "-", t.window === d.window ? "var(--c1)" : "var(--c-other)",
      t.days ? "" : `<span class="warn">no nightly day in ${esc(t.window)}</span>`)).join("") +
    directTile(d.direct || {}) + `</div>`;
}

// Direct Lazer use with nothing read says so, so a missing figure never reads as $0.
function directTile(dr) {
  const sub = dr.unpriced ? `<span class="warn">+${dr.unpriced} unpriced</span>` : dr.note ? "" : NOT_READ;
  return tile(TILE_WORD.lazer_direct, usd(dr.usd), "var(--c3)", sub);
}

function fleetTile(f) {
  if (f.why) return tile(TILE_WORD.fleet_24h, "-", "var(--c2)", `<span class="warn">${esc(shownFull(f.why))}</span>`);
  return tile(TILE_WORD.fleet_24h, "about " + esc(shownFull(f.usd)), "var(--c2)", f.stale ? `<span class="warn">stale, as of ${when(f.as_of)}</span>` : "");
}

// The Budget inner tab (hub_core::budget, the TUI's coststab.rs `budget`): this month's cash, what
// needs a look and each group's (agents, CI, infra), the bills (group a column and a dropdown), then
// the split by project and lane. List price stays on Spend.
const BILL_COLS = {
  bill: ["bill"], group: ["group"], kind: ["kind"], cap: ["cap", "n"], spent: ["so far", "n", true], month: ["month est.", "n", true], note: ["note"],
};
function billRows(b) {
  const t = b.table;
  if (!b.rows.length) return tblEmpty(t, "no bill read", "panel muted");
  // A bill off ok (over, unread, unpriced) is amber on its name and its spend.
  const cell = (x, k) => {
    const w = x.status === "ok" ? "" : "warn";
    if (k === "bill") return `<td class="${w}">${esc(x.name)}</td>`;
    if (k === "spent") return `<td class="n ${w}">${esc(x.spent.text)}</td>`;
    if (k === "cap") return `<td class="n">${esc(x.cap.text)}</td>`;
    if (k === "month") return `<td class="n">${esc(x.month)}</td>`;
    if (k === "group") return `<td class="muted">${esc(x.group.text)}</td>`;
    if (k === "note") return `<td class="muted wrap">${esc(shownFull(x.note))}</td>`;
    return `<td class="muted">${esc(x[k])}</td>`;
  };
  const keys = shownKeys(t, BILL_COLS);
  return tblPanel(tblHead(t, BILL_COLS), b.rows.map((x) => `<tr>${keys.map((k) => cell(x, k)).join("")}</tr>`));
}

function budgetSection(d) {
  const b = d.budget || { why: "nothing read" };
  if (b.why) return secHead("budget", "Budget", null, "warn") + `<div class="panel"><span class="warn">${esc(errText(b.why))}</span></div>`;
  const stale = b.stale ? `<div class="cline warn">stale, as of ${when(b.as_of)}</div>` : "";
  const sum = `<div><b>So far</b> ${esc(b.spent.text)}, <b>by month end</b> ${esc(b.projected.text)}, <b>month</b> ${esc(b.month)}, <b>caps</b> ${esc(b.caps.text)}` +
    `${b.stale ? "" : `, <b>as of</b> ${when(b.as_of)}`}</div>`;
  const level = b.stale || b.needs.length || b.partial.length ? "warn" : null;
  const partial = b.partial.length ? `<div class="warn">partial, not counted: ${esc(b.partial.map(shownFull).join(", "))}</div>` : "";
  const needs = b.needs.length ? `<h3 class="warn">Needs a look ${b.needs.length}</h3>` + b.needs.map((n) => `<div class="warn">${esc(shownFull(n))}</div>`).join("") : "";
  const shares = (xs) => xs.map((x) => `${esc(x.name)} ${esc(x.usd.text)}`).join(", ");
  // Our cash in each group (agents, CI, infra), so far and by month end.
  const groups = `<div><b>By group</b> ${b.groups.map((g) => `${esc(g.name.text)} ${esc(g.spent.text)} so far, ${esc(g.month)} by month end`).join("; ")}</div>`;
  return secHead("budget", "Budget", null, level) + stale +
    `<div class="panel">${sum}${groups}${partial}${needs}</div>` +
    tblBlock("b", "costs-bill", b.table, "search, or group:ci kind:metered", () => billRows(b)) +
    `<div class="panel"><div><b>By project</b> ${shares(b.by_project)}</div><div><b>By lane</b> ${esc(b.by_lane.map(shownFull).join(", "))}</div><div class="muted">${esc(shownFull(b.foot))}</div></div>`;
}

// The Spend section (hub_core::spend_history, the TUI's coststab/blocks.rs `history`, coststab.rs `spend_chart` and
// `day_table`): the fleet's $/day over 30 calendar days (billed and estimated stacked, a day with
// no figure an empty column), its months, then the year/month/day rows (folded). The one spend
// table, above it, is the day the chart picks. Open unless the reader folds it.
const SESS_COLS = {
  session: ["session"], who: ["who"], project: ["project"], harness: ["harness"],
  cost: ["cost", "n"], share: ["of day", "n"], est: ["est.", "n"], days: ["days", "n"],
};
const spendBars = (bars, every) => bars.map((b, i) => ({
  key: b.key, tip: shownFull(b.tip), label: i % every === every - 1 || i === bars.length - 1 ? b.label : "",
  segs: [{ v: b.measured, color: "var(--c1)" }, { v: b.estimated, color: "var(--c-other)" }],
}));
const SPEND_KEY = legend([["billed", "var(--c1)"], ["estimated from tokens", "var(--c-other)"]]);

// A share that rounds to 0 but is not 0 reads "<1%", so a priced row never looks free.
const pctCell = (v) => `<td class="n">${v > 0 && v <= 0.5 ? "&lt;1" : Math.round(v)}%</td>`;

function sessCell(r, k) {
  if (k === "cost") return `<td class="n">${usd(r.cost)}</td>`;
  if (k === "share" || k === "est") return pctCell(r[k]);
  if (k === "days") return `<td class="n">${r.days}</td>`;
  if (k === "session") return `<td title="${esc(r.sid)}">${esc(r.session)}</td>`;
  return `<td>${r[k] == null ? "-" : esc(r[k])}</td>`;
}

// A row of the group table: the day's total, a group, or the opened group. `go` is the group a click
// opens ("" for the total, which closes the open one); a row that goes nowhere has none.
const GRP_COLS = {
  name: ["name"], sessions: ["sessions", "n"], cost: ["cost", "n", true], share: ["of day", "n", true], per_session: ["$/session", "n", true], est: ["est.", "n"],
};
function totRow(r, go, cls = "") {
  const attr = go == null ? "" : ` data-grp="${esc(go)}"`;
  const cell = { name: `<td>${esc(r.name)}</td>`, sessions: `<td class="n">${r.sessions}</td>`, cost: `<td class="n">${usd(r.cost)}</td>`,
    share: pctCell(r.share), per_session: `<td class="n">${usd(r.per_session)}</td>`, est: pctCell(r.est) };
  return `<tr${attr} class="${cls}">${Object.keys(GRP_COLS).map((k) => cell[k]).join("")}</tr>`;
}

// The picked day's sessions: the opened one's own days over them, a row per session.
function dayRows(dv) {
  const t = dv.table;
  const series = dv.series ? `<div class="panel"><h3>${esc(dv.series.session)} <span class="muted">${esc(dv.series.total)} in the chart's 30 days; its row again closes this</span></h3>` +
    `<div id="spend-series">${columns(spendBars(dv.series.bars, 7), { height: 80, sel: dv.day, yfmt: usd })}</div></div>` : "";
  const rows = dv.rows.map((r) => `<tr data-sid="${esc(r.sid)}" class="${dv.series && dv.series.sid === r.sid ? "sel" : ""}">` +
    Object.keys(SESS_COLS).map((k) => sessCell(r, k)).join("") + `</tr>`).join("");
  return series + tblPanel(tblHead(t, SESS_COLS), rows, "", { tail: dv.more ? `<div class="muted more">+${dv.more} more sessions</div>` : "" });
}

// The day's groups under their own view (gr): the total row on top, then the groups it keeps.
function groupRows(dv) {
  const t = dv.group_table, total = totRow(dv.total, null, "allrow");
  const none = dv.groups.length ? "" : tblEmpty(t, "no group", "muted");
  return tblPanel(tblHead(t, GRP_COLS), total + dv.groups.map((g) => totRow(g, g.name)).join(""), "", { id: "spend-groups", tail: none });
}

// The table under the switches: the groups (total row on top, a click opens one, their own search
// and sort under gr), or the sessions of the cut `sessions` or of an opened group, which keep the
// total row on top and the group's beside it. Its sessions have no search, chips or dropdowns; the
// block's data-tbl routes a header sort to its own keys (dsort, ddir).
function dayTable(dv) {
  if (dv.why) return `<div class="panel muted">${esc(shownFull(dv.why))}</div>`;
  if (!dv.group_table) return `<div class="panel muted">no session on this day</div>`;
  if (!dv.table) return tblBlock("gr", "costs-grp", dv.group_table, "search, or a name", () => groupRows(dv));
  const rows = totRow(dv.total, dv.in_group ? "" : null, "allrow") + (dv.in_group ? totRow(dv.open, null, "sel") : "");
  const head = tblPanel(tblHead(dv.group_table, GRP_COLS, true), rows, "", { id: "spend-groups" });
  return head + `<div data-tbl="d"><div id="costs-day-body">${tblBodyFirst(dv.table, () => dayRows(dv))}</div></div>`;
}

// The one spend table: the day picked on the chart (the live last 24h until one is), grouped by who,
// project, harness or account with a total row on top, or by session. A group row opens that
// group's sessions, the total row goes back, and a session row opens its own days. The day's fleet
// figure is the FLEET 24H tile's and the session sum the total row's; the line over the table is only
// what sets them apart (`outside`). The coverage words and the foot are the fleet figure's
// (hub_core::fleet_cost).
function spendTable(d) {
  const dv = d.day;
  if (!dv) return "";
  const f = d.fleet_cost && !d.fleet_cost.why ? d.fleet_cost : null;
  const days = dv.has_live ? costsSwitch("day", dv.live ? [""] : ["", dv.day], dv.live ? "" : dv.day, "day", (x) => x || "last 24h")
    : shownFull(dv.head) ? `<div class="seg fseg"><span class="muted">day</span> ${esc(shownFull(dv.head))}</div>` : "";
  const cuts = dv.cuts ? costsSwitch("group", dv.cuts, dv.group, "g") : "";
  const n = dv.table ? dv.table.total : dv.group_table ? tblCount(dv.group_table) : null;
  const live = f && dv.live ? `<div class="muted">${esc(shownFull(f.coverage))}</div>` + f.unpriced.map((u) => `<div class="warn">${esc(shownFull(u))}</div>`).join("") : "";
  const notes = f ? live + `<div class="muted">${esc(shownFull(f.foot))}</div>` : "";
  return fold("csec", secHead("", "Spend table", n),
    (shownFull(dv.outside) ? `<div class="muted">${esc(shownFull(dv.outside))}</div>` : "") +
    `<div>${days}${cuts}</div>` + dayTable(dv) + `<div class="panel">${notes}</div>`,
    { k: "spend-table", id: "sec-sessions", open: secOpen(cost.open, "spend-table") });
}

// The year, month and day rows under their own view (h): a year or month row is a total row.
const PERIOD_COLS = {
  period: ["period"], total: ["total", "n"], days: ["days", "n"], per_day: ["$/day", "n", true], per_session: ["$/session", "n", true], vs_prev: ["vs prev", "n", true], est: ["est.", "n"],
  landed: ["landed", "n", true], per_pr: ["$/PR", "n", true], fleet: ["fleet", "n", true],
};
function periodRows(h) {
  const t = h.table;
  if (!h.rows.length) return tblEmpty(t, "no period", "panel muted");
  const keys = shownKeys(t, PERIOD_COLS);
  const cell = (r, k) => (k === "period" ? `<td>${esc(r.period)}</td>` : `<td class="n">${k === "days" ? r.days : esc(k === "total" ? r.total : shownFull(r[k]))}</td>`);
  return tblPanel(tblHead(t, PERIOD_COLS), h.rows.map((r) => `<tr class="${r.kind === "day" ? "" : "allrow"}">${keys.map((k) => cell(r, k)).join("")}</tr>`));
}

function historySection(d) {
  const h = d.history;
  if (!h) return "";
  if (h.why) return `<div id="sec-spend">${secHead("", "Spend")}<div class="panel muted">${esc(shownFull(h.why))}</div></div>`;
  const stale = h.stale ? `<div class="cline warn">stale: no snapshot for yesterday</div>` : "";
  const pace = (h.month ? `<div><span class="muted">Month</span> ${esc(h.month)}</div>` : "") + (h.last_day ? `<div><span class="muted">Last day</span> ${esc(h.last_day)}</div>` : "");
  const dv = d.day || {};
  const charts = `<div class="spendcharts"><div class="panel"><h3>$/day, last 30 days, click a day for its table above ${SPEND_KEY}</h3>` +
    `<div id="spend-days">${columns(spendBars(h.chart, 7), { height: 160, sel: dv.day, yfmt: usd })}</div>${pace}</div>` +
    (h.months.length ? `<div class="panel"><h3>By month</h3>${columns(spendBars(h.months, 1), { height: 160, yfmt: usd })}</div>` : "") + `</div>`;
  const periods = fold("sec-d", "Year, month and day rows",
    tblBlock("h", "costs-per", h.table, "search, or a month: 2026-11", () => periodRows(h)) +
    (h.older ? older(h.older) : "") + (h.missing ? `<div class="warn">${h.missing} days in the range have no figure and are not counted</div>` : "") +
    `<div class="muted fold">${esc(shownFull(h.note))}; $/session: what one session cost on an average day</div>`,
    { k: "spend-periods", open: secOpen(cost.open, "spend-periods"), sum: ' class="muted fold"' });
  return fold("csec", secHead("", "Spend", null, h.stale ? "warn" : null), stale + charts + periods,
    { k: "spend", id: "sec-spend", open: secOpen(cost.open, "spend") });
}

// The Burn section (hub_core::burn, the hub's coststab/blocks.rs `burn`): the fleet's level on the head,
// then the headline in that colour, the drip, when the accounts are back on pace and one row per
// source. It starts open until the reader folds it (dashboards rule 4), except on a phone, where
// the head's colour is the verdict and the tables wait for a tap. A phone has its own fold key, because paint
// remembers every fold it saw and its closed one would stick.
function burnPace(b) {
  const p = b.pace;
  if (p.on_pace) return "every source is on pace";
  const burn = p.at_burn.length ? p.at_burn.map(([n, t]) => `${esc(n)} ${when(t)}`).join(", ") : "not before the reset";
  const idle = p.idle_all_by == null ? "" : `; if idle: all by ${when(p.idle_all_by)}${p.idle_rest_after_reset ? ", the rest after the reset" : ""}`;
  return `at this burn: ${burn}${idle}`;
}

// A back-on-pace cell: Account::back's word (`on pace`, `after reset`) or its time; nothing for a
// dollar budget, which has no pace line.
const burnCell = (b) => (b.word ? esc(shownFull(b.word)) : b.at == null ? "-" : when(b.at));

// The Burn table's columns (hub_core::burn's Row, the TUI's header).
const BURN_COLS = {
  source: ["source"], kind: ["kind"], live: ["live", "n"], bar: ["bar"], used: ["used", "n", true], gone: ["gone", "n", true], reserve: ["reserve", "n"], room: ["room"],
  burn: ["burn/h", "n"], keeps: ["keeps/h", "n"], at_burn: ["at burn"], if_idle: ["if idle"], runs_out: ["runs out"], resets: ["resets"],
  five_hour: ["5h", "n"], five_hour_resets: ["5h resets"], cost_24h: ["$24h", "n"],
};

function burnRow(a, cols) {
  // a row with no figures: its name, then its note across the rest
  const note = shownFull(a.note);
  if (note) return `<tr><td>${esc(a.name)}</td><td colspan="${cols.length - 1}" class="${levelClass(a.note_level)}">${esc(note)}</td></tr>`;
  const pc = (v) => (v == null ? "-" : Math.floor(v) + "%");
  const rate = (v) => (v == null || a.unpaced ? "-" : v.toFixed(2));
  const cells = {
    source: `<td>${esc(a.name)}</td>`, kind: `<td>${esc(a.kind)}</td>`, live: `<td class="n">${a.live}</td>`,
    // the fill is the share used, the tick the share of the week gone; a dollar budget has no week
    bar: `<td>${meter(a.used / 100, null, a.unpaced || a.gone == null ? null : a.gone / 100)}</td>`,
    used: `<td class="n">${esc(shownFull(a.used_text))}</td>`, gone: `<td class="n">${pc(a.gone)}</td>`, reserve: `<td class="n">${pc(a.reserve)}</td>`,
    room: `<td class="${a.room ? (a.room.ok ? "ok" : "bad") : "muted"}">${a.room ? esc(shownFull(a.room.text)) : "-"}</td>`,
    burn: `<td class="n${a.is_over ? " warn" : ""}">${rate(a.burn)}</td>`, keeps: `<td class="n">${rate(a.sustain)}</td>`,
    at_burn: `<td>${burnCell(a.burn_back)}</td>`, if_idle: `<td>${burnCell(a.idle_back)}</td>`, runs_out: `<td>${when(a.run_out)}</td>`, resets: `<td>${when(a.resets)}</td>`,
    five_hour: `<td class="n">${pc(a.five_hour)}</td>`, five_hour_resets: `<td>${when(a.five_hour_resets)}</td>`, cost_24h: `<td class="n">${usd(a.cost_24h)}</td>`,
  };
  return `<tr>${cols.map((k) => cells[k]).join("")}</tr>`;
}

// hub-core's total row (burn::Total), the sum of every source, so only under the whole list; the
// columns it has no sum for print a dash.
function burnTotal(f, cols) {
  if (!f) return "";
  const cells = {
    source: `<td><b>total</b></td>`, live: `<td class="n">${f.live}</td>`,
    burn: `<td class="n${f.over ? " warn" : ""}">${f.burn.toFixed(2)}</td>`, keeps: `<td class="n">${f.sustain.toFixed(2)}</td>`,
    runs_out: `<td>${when(f.run_out)}</td>`, cost_24h: `<td class="n">${usd(f.cost_24h)}</td>`,
  };
  return `<tr class="tot">${cols.map((k) => cells[k] || `<td${BURN_COLS[k][1] === "n" ? ' class="n"' : ""}>-</td>`).join("")}</tr>`;
}

// The top-level sources under their own view (a): the pool's keys are Consumers rows.
function burnRows(b) {
  const t = b.table, cols = shownKeys(t, BURN_COLS);
  if (!b.accounts.length) return tblEmpty(t, shownFull(b.no_data), "panel muted");
  const whole = t.shown === t.total && !t.pager;
  return tblPanel(tblHead(t, BURN_COLS), b.accounts.map((a) => burnRow(a, cols)).join("") + (whole ? burnTotal(b.total, cols) : ""));
}

// The keys inside a pool are Consumers rows, so Burn only points there.
const burnKeys = (b) => (b.keys ? `<div class="panel"><span class="muted">Keys</span> <span class="${b.keys.level !== "ok" ? "warn" : "muted"}">${esc(shownFull(b.keys.head))}</span> <a href="${hrefTo("section", "costs/consumers")}">rows in Consumers</a></div>` : "");

// Every LLM consumer (hub_core::gateway, the TUI's coststab/blocks.rs `consumers`): a runner with a
// priority, or a gateway key no runner names, with what it runs on, its budget, spend and fallback.
// Open like every section (rule 4), its level on the head; a MISMATCH is its table's amber tile.
function consumerRows(c) {
  const labels = Object.fromEntries(c.columns.map((k, i) => [k, [c.headers[i].toLowerCase()]]));
  // budget, spent and fallback are display::Shown; the other cells are names and states.
  const cellText = (v) => (typeof v === "string" ? v : shownFull(v));
  const row = (r) => `<tr>${c.columns.map((k) => `<td${r.level === "bad" ? ' class="bad"' : ""}>${esc(cellText(r[k]))}</td>`).join("")}</tr>`;
  return c.rows.length ? tblPanel(tblHead(c.table, labels), c.rows.map(row))
    : `<div class="panel muted">${c.table.total ? "No consumer matches." : "No consumer configured."}</div>`;
}

function costsConsumers(d) {
  const c = d.consumers;
  if (!c || !c.table) return "";
  const open = secOpen(cost.open, "consumers");
  const notes = [c.stale, ...c.errors].map(errText).filter(Boolean).map((e) => `<div class="warn">${esc(e)}</div>`).join("");
  return fold("csec", secHead("", "Consumers", tblCount(c.table), c.level === "ok" ? null : c.level),
    (notes ? `<div class="panel">${notes}</div>` : "") +
    tblBlock("c", "costs-cons", c.table, "search, or priority:low -status:ok", () => consumerRows(c)) +
    `<div class="panel muted">${c.pools.map((l) => `<div>${esc(l)}</div>`).join("")}<div>${esc(shownFull(c.routes))}</div></div>` +
    `<div class="muted fold">${c.legend.map(([t, x]) => `${esc(t.toLowerCase())}: ${esc(x)}`).join("; ")}</div>`,
    { k: "consumers", id: "sec-consumers", open });
}

function costsBurn(d) {
  const b = d.burn;
  if (!b) return "";
  if (!b.table?.total) return secHead("burn", "Burn") + `<div class="panel muted">${esc(shownFull(b.no_data))}</div>`;
  const cls = b.level === "bad" ? "bad" : b.level === "warn" ? "warn" : "ok";
  const held = b.drip.held ? ` <a class="warn" href="${hrefTo("tab", "sessions")}" title="${esc(shownFull(b.drip.held))}">dispatch held -> Sessions</a>` : "";
  const key = isPhone() ? "burn-phone" : "burn", open = isPhone() ? !!cost.open[key] : secOpen(cost.open, key);
  return fold("csec", secHead("", "Burn", null, b.level),
    `<div class="panel"><div><span class="muted">Burn</span> <span class="burn ${cls}">${esc(shownFull(b.head))}</span></div><div><span class="muted">Drip</span> ${esc(shownFull(b.drip_line))}${held}</div>` +
    `<div><span class="muted">Back on pace</span> ${burnPace(b)}</div></div>` +
    tblBlock("a", "costs-burn", b.table, "search, or kind:claude", () => burnRows(b)) + burnKeys(b) +
    (b.legend?.length ? `<div class="muted fold">${b.legend.map(([t, d]) => `${esc(t.toLowerCase())}: ${esc(d)}`).join("; ")}</div>` : ""),
    { k: key, id: "sec-burn", open });
}

// The Allowance section (hub_core::settings, the TUI's coststab.rs): the burn allowance in force and
// what it lets through. Reading only: the setting, its schedule and its history are Settings' Fleet
// tab (#settings), where a window is set or ended. claude-acct recomputes allowed and spare on its
// timer, so they lag a change (the as-of line).
const paceErr = (e) => errPanel(e, { card: true });
const paceRate = (n) => (n == null ? "-" : n.toFixed(2));
function costsAllowance(d) {
  const p = d.pace;
  if (!p) return "";
  const a = p.allowance;
  if (!a) return secHead("allowance", "Allowance") + paceErr(errText(p.error) || "no pace config");
  const lag = a.lagging ? `<span class="warn">claude-acct's figures are for the allowance before this one (wrote them ${when(a.as_of)}); they catch up on its next run</span>`
    : a.as_of ? esc(`claude-acct wrote the figures ${when(a.as_of)}; a change shows there on its next run`) : esc(shownFull(d.burn?.no_data));
  const over = a.level;
  const lines = `<div class="panel"><div><span class="muted">Allowance</span> ${esc(a.in_force.text)} (${esc(a.source)})${a.default ? `, default ${esc(a.default.text)}` : ""}</div>` +
    `<div><span class="muted">Lets through</span> <span class="burn ${over}">${paceRate(a.burn)}/h now</span> against ${paceRate(a.sustain)}/h sustainable and ${paceRate(a.allowed)}/h allowed` +
    `${a.spare != null ? `, ${a.spare} spare sessions` : ""}</div><div class="muted fold">${lag}. ${esc(shownFull(a.note))}</div>` +
    `<div class="muted fold">Change it, or end a window, in <a href="${hrefTo("tab", "settings")}">Settings</a>.</div></div>`;
  const key = isPhone() ? "allowance-phone" : "allowance", open = isPhone() ? !!cost.open[key] : secOpen(cost.open, key);
  return fold("csec", secHead("", "Allowance", null, over === "ok" ? null : over), (p.error ? paceErr(errText(p.error)) : "") + lines,
    { k: key, id: "sec-allowance", open });
}

// The tool table of a tokens window. A row with parts (Bash's commands, a tool's file types, the
// tools Other holds) opens to every one of them under it, indented, and its click again closes it;
// The open rows are the view key `tok`, their paths comma-joined ("Bash,Other,Other/Edit", an
// Other keyed "Other" whatever its count), so `#costs/tokens?tok=Bash` is a link to Bash's commands.
// In each list a named row takes its chart slot, the rest and Other the grey (rule 5). Time is wall
// time from the transcripts over the calls that carry it, and avg is per timed call.
const tokOpen = () => new Set((new URLSearchParams(st.views.costs || "").get("tok") || "").split(",").filter(Boolean));
const tokLink = (path) => { const v = new URLSearchParams(st.views.costs || ""); v.set("tok", path); return withQuery(hrefTo("section", "costs/tokens"), v); };
const tokTime = (r) => r.timed ? [r.ms < 1000 ? lfMs(r.ms) : secs(r.ms / 1e3), lfMs(Math.round(r.ms / r.timed))] : ["-", "-"];
const TOK_COLS = {
  tool: ["by tool"], calls: ["calls", "n", true], output: ["output", "n", true], share: ["% of output", "", true], carried: ["re-read", "n"], time: ["time", "n"], avg: ["avg", "n"],
};
// The window's tool rows under their own view (t): a top-level row keeps its colour by its slot
// (hub_core::tokens `Split::view`), so a sort or a search never recolours it; parts by their place.
function tokRows(w) {
  const t = w.table, out = [], open = tokOpen(), cols = shownKeys(t, TOK_COLS);
  if (!w.tools.length) return tblEmpty(t, "no tool output in the window", "panel muted");
  const walk = (rs, depth, pre) => rs.forEach((r, i) => {
    const path = pre + (r.other ? "Other" : r.name), kids = r.parts || [], on = kids.length > 0 && open.has(path);
    const mark = kids.length ? `<span class="muted">${on ? "-" : "+"}</span> ` : "";
    const slot = depth ? i : r.slot, [time, avg] = tokTime(r);
    const cells = {
      tool: `<td${depth ? ` style="padding-left:${depth * 1.5}em"` : ""}>${mark}${esc(r.name)}</td>`, calls: `<td class="n">${r.calls.toLocaleString()}</td>`,
      output: `<td class="n">${kfmt(r.chars)} ch</td>`, carried: `<td class="n">${kfmt(r.carried_tokens)}</td>`, time: `<td class="n">${time}</td>`, avg: `<td class="n">${avg}</td>`,
      share: `<td class="m"><span class="mp">${meter(r.share, SLOTS[slot] && !r.other ? SLOTS[slot] : OTHER)}<span>${(r.share * 100).toFixed(1)}%</span></span></td>`,
    };
    out.push(`<tr${kids.length ? ` data-tokpart="${esc(path)}" class="tokpart${on ? " sel" : ""}"` : ""}>${cols.map((k) => cells[k]).join("")}</tr>`);
    if (on) walk(kids, depth + 1, path + "/");
  });
  walk(w.tools, 0, "");
  return tblPanel(tblHead(t, TOK_COLS), out);
}

const TOK_WINDOWS = { day: "yesterday", week: "7d" };

// Where the tokens go: hub-core's `tokens` sums the snapshots; it starts open (rule 4), its head
// amber and a line under it once stale.
// The dollars per tool are the tool cut of the table below, so this links there.
function tokensSection(d) {
  const t = d.tokens;
  if (!t) return secHead("tokens", "Where the tokens go", null, "warn") + `<div class="cline warn">no snapshot in the token-usage store</div>`;
  const w = t[cost.tokWin], key = "tokens", open = secOpen(cost.open, key);
  const stale = t.stale ? `<div class="cline warn">stale: newest snapshot ${esc(t.date)}</div>` : "";
  const seg = `<div class="seg fseg"><span class="muted">window</span>` + Object.entries(TOK_WINDOWS).map(([k, l]) =>
    `<button class="${k === cost.tokWin ? "on" : ""}" data-tokwin="${k}">${l}</button>`).join("") + `</div>`;
  const partial = w.partial ? `<span class="warn">, ${w.partial} of ${w.days} partial</span>` : "";
  return fold("csec", secHead("", "Where the tokens go", null, t.stale ? "warn" : null),
    stale + `<div class="panel">${seg}<div class="muted">${cost.tokWin === "day" && t.stale ? esc(t.date) : TOK_WINDOWS[cost.tokWin]}: ${kfmt(w.context)} context, ${kfmt(w.per_response)}/response, tool output carried ${pct(w.carried_share)} ` +
    `(snapshot ${esc(t.date.slice(5))}, ${t.generated_at ? clock(t.generated_at * 1e3) : "-"}${partial})</div></div>` +
    tblBlock("t", "costs-tok", w.table, "search a tool or a command: sed", () => tokRows(w)) +
    `<div class="muted more">a + row opens: Bash by command, a tool by file type, Other to every tool; counted by claude-recall tool-output, nightly, its time the wall clock between call and result (a permission wait included); dollars per tool: <a href="${withQuery(hrefTo("cost_by", "tool"), "w=7d")}">the tool cut</a></div>`,
    { k: key, id: "sec-tokens", open });
}

// A duration in ms as the tool tables read it: 99ms, 17.5s.
const lfMs = (ms) => (ms >= 1000 ? `${(ms / 1000).toFixed(1)}s` : `${ms}ms`);

// What Langfuse sees: the figures only it has (tool latency, tool errors by class, gateway errors
// and cost), the newest snapshot's `.langfuse` through hub-core's `tokens`. It starts open (rule 4),
// its head amber and a line under it when the reader failed that night or the snapshot is stale. The
// gateway's dollars are the gateway's alone; session cost is Spend's FLEET 24H, so none is summed here.
// The slowest tools under their own view (l), slowest by total time first. A tool the tokens table
// opens links to its rows there, where each carries its own time.
const SLOW_COLS = { tool: ["slowest tools, by total time"], calls: ["calls", "n", true], p50: ["p50", "n"], p95: ["p95", "n", true], total: ["total", "n", true] };
function slowRows(t) {
  const f = t.langfuse.figures, v = t.langfuse.table, cols = shownKeys(v, SLOW_COLS);
  if (!f.tools.length) return tblEmpty(v, "no tool timed", "panel muted");
  const split = new Set(t[cost.tokWin].tools.filter((r) => !r.other && r.parts?.length).map((r) => r.name));
  const cell = (x, k) => ({
    tool: `<td>${split.has(x.tool) ? `<a href="${esc(tokLink(x.tool))}">${esc(x.tool)}</a>` : esc(x.tool)}</td>`, calls: `<td class="n">${x.calls.toLocaleString()}</td>`,
    p50: `<td class="n">${lfMs(x.p50_ms)}</td>`, p95: `<td class="n">${lfMs(x.p95_ms)}</td>`, total: `<td class="n">${secs(x.total_s)}</td>`,
  })[k];
  return tblPanel(tblHead(v, SLOW_COLS), f.tools.map((x) => `<tr>${cols.map((k) => cell(x, k)).join("")}</tr>`));
}

function langfuseSection(d) {
  const t = d.tokens, lf = t?.langfuse;
  if (!t) return "";
  const f = lf?.figures, key = "langfuse", open = secOpen(cost.open, key);
  const lfFold = (warn, inner) => fold("csec", secHead("", "What Langfuse sees", null, warn ? "warn" : null), inner, { k: key, id: "sec-langfuse", open });
  if (!f) {
    return lfFold(true, `<div class="cline warn">no figures in snapshot ${esc(t.date)}</div>` +
      `<div class="panel"><div class="warn">${esc(shownFull(lf?.why) || "the snapshot has no langfuse section: written before the reader, or the run stopped")}</div>` +
      `<div class="muted more">read nightly by agent-usage langfuse; the Sentinel watch gateway-errors trips after two nights</div></div>`);
  }
  const shares = `<div><b>tool errors</b> ${pct(f.tool_error_share)}, <b>gateway errors</b> ${pct(f.gateway_error_share)}, <b>gateway cost</b> ${usd(f.gateway_cost_usd)}</div>`;
  const models = f.gateway_models.map((m) => `${esc(m.model)} ${usd(m.cost_usd)}`).join(", ") + (f.gateway_other_models ? `, ${f.gateway_other_models} more` : "");
  const trunc = f.truncated ? `<span class="warn"> (classes partial: more errors than were paged)</span>` : "";
  return lfFold(t.stale, (t.stale ? `<div class="cline warn">stale: newest snapshot ${esc(t.date)}</div>` : "") +
    `<div class="panel">${shares}</div>` +
    tblBlock("l", "costs-slow", lf.table, "search a tool", () => slowRows(t)) +
    `<div class="panel"><div class="muted">tool errors: ${f.tool_errors.toLocaleString()} of ${f.tool_executions.toLocaleString()} executions (${esc(shownFull(f.tool_error_line))})${trunc}</div>` +
      `<div class="muted">gateway: ${f.gateway_calls.toLocaleString()} calls, ${f.gateway_errors.toLocaleString()} errors (${esc(shownFull(f.gateway_error_line))}), ${kfmt(f.gateway_tokens)} tokens; dearest: ${models || "none"}</div>` +
      `<div class="muted more">snapshot ${esc(t.date.slice(5))}, counted by agent-usage langfuse, nightly; the gateway is not Claude sessions, whose cost is <a href="${hrefTo("section", "costs/sessions")}">the spend table</a> on Spend</div></div>`);
}

// The Sections block (hub_core::sections, the TUI's coststab/blocks.rs `sections`): what each section of
// the repo costs to build, over the window its first line names. It starts open, All PRs stays on
// top of its rows, and the note says what the figures cannot.
function sectionRows(b) {
  const cells = (r, cls) => `<tr${cls}>` + r.map((c, i) => `<td class="${i ? "n" : ""}">${esc(c)}</td>`).join("") + `</tr>`;
  return tblPanel(tblHead(b.table, Object.fromEntries(b.columns.map((k, i) => [k, i ? [b.headers[i], "n"] : [b.headers[i]]]))),
    cells(b.all, ' class="allrow"') + b.rows.map((r) => cells(r, "")).join(""), "", { lead: `<div><b>window</b> last ${b.days}d</div>` });
}

function costsSections(d) {
  const b = d.sections;
  if (!b || !b.table) return "";
  return fold("csec", secHead("", "Sections", tblCount(b.table)),
    tblBlock("s", "costs-sec", b.table, "search, or section:agent-web", () => sectionRows(b)) +
    `<div class="muted fold">${b.notes.map((n) => esc(shownFull(n))).join(" ")}</div>`,
    { k: "sections", id: "sec-sections", open: secOpen(cost.open, "sections") });
}

// The CPU block (hub_core::service_cpu, the TUI's coststab/blocks.rs `cpu`): each recorded
// queue-baseline run, cores per service against the oldest run (the P2 baseline). Cells come printed.
function cpuRows(b) {
  const cells = (r) => `<tr>` + r.map((c, i) => `<td class="${i > 2 ? "n" : ""}">${esc(c)}</td>`).join("") + `</tr>`;
  return tblPanel(tblHead(b.table, Object.fromEntries(b.columns.map((k, i) => [k, i > 2 ? [b.headers[i], "n"] : [b.headers[i]]]))),
    b.rows.map(cells).join(""));
}

function costsCpu(d) {
  const b = d.cpu;
  if (!b || !b.table) return "";
  return fold("csec", secHead("", "Service CPU", tblCount(b.table)),
    `<div class="panel">${esc(shownFull(b.head))}</div>` +
    tblBlock("u", "costs-cpu", b.table, "search, or unit:agent-web", () => cpuRows(b)) +
    `<div class="muted fold">${b.notes.map((n) => esc(shownFull(n))).join(" ")}</div>`,
    { k: "cpu", id: "sec-cpu", open: secOpen(cost.open, "cpu") });
}

// The page is the layout's inner tabs (hub_core::layout, app.js INNER_TABS): the strip first, then
// each section inside its inner tab's group in the layout's order (Spend: the tile row, the spend table,
// the history chart and period rows, the outcomes table, the sections table; Limits: burn, allowance,
// consumers, cpu; Tokens: tokens, langfuse; Budget).
function costsHead(d) {
  const asOf = (d.sources || []).map((s) => `<span class="${s.stale ? "warn" : "muted"}">${esc(s.name)} ${s.as_of ? when(s.as_of) : NO_DATA}</span>`).join(" &middot; ");
  const g = d.grafana ? ` <a class="glink" href="${esc(d.grafana)}" target="_blank" rel="noopener">trends in Grafana</a>` : "";
  const totals = costsTiles(d) + `<div class="muted fold">as of: ${asOf}${g}</div>`;
  const switches = `<div id="sec-table">${costsSwitch("window", d.windows, d.window, "w")}${costsSwitch("by", d.cuts, d.by, "by")}</div>`;
  let html = innerStrip("costs", d.amber) + COSTS_HEAD + innerWrap("costs", "totals", totals) + innerWrap("costs", "sessions", spendTable(d)) + innerWrap("costs", "spend", historySection(d)) + innerWrap("costs", "table", switches);
  html += errPanels(d.errors);
  return html;
}

// The note under the table, the TUI's lines (coststab.rs `lines`).
function costsTail(d) {
  const ev = d.by === "model" || d.by === "harness"
    ? ` Landed, redo, rev and $/PR are fleet-bench models${d.eval_days ? ` over ${d.eval_days}d` : ""}, per family (opus), queue items only.` : "";
  const note = `<div class="muted fold">${d.unpriced ? `<span class="warn">${esc(d.unpriced)}.</span> ` : ""}Rows: ${esc(d.source)}.${ev} ` +
    `${d.table.shown} of ${d.table.total} rows, ${d.unpriced ? "-" : usd(d.shown_usd)}.</div>`;
  // Sections sits under the table on Spend, then the Limits and Tokens sections, as the layout lists them.
  return innerWrap("costs", "table", note) + innerWrap("costs", "sections", costsSections(d)) + innerWrap("costs", "burn", costsBurn(d)) + innerWrap("costs", "allowance", costsAllowance(d)) + innerWrap("costs", "consumers", costsConsumers(d)) + innerWrap("costs", "cpu", costsCpu(d)) +
    innerWrap("costs", "tokens", tokensSection(d)) +
    innerWrap("costs", "langfuse", langfuseSection(d)) +
    innerWrap("costs", "budget", budgetSection(d));
}

// A new cut has other columns, so its sort goes back to the cut's own.
function costsView(patch) {
  if ("by" in patch) Object.assign(patch, { sort: "", dir: "" });
  // A new cut has other groups: the opened one and session are the old cut's.
  if ("g" in patch) Object.assign(patch, { gv: "", sid: "" });
  cost.view(patch);
}

$("costs").addEventListener("click", (e) => {
  const t = e.target;
  if (t.closest && t.closest("a[target]")) return;
  const win = t.closest && t.closest("[data-tokwin]");
  if (win) { cost.tokWin = win.dataset.tokwin; cost.render(); return; }
  const part = t.closest && t.closest("tr[data-tokpart]");
  if (part) {
    const o = tokOpen(), p = part.dataset.tokpart, v = new URLSearchParams(st.views.costs || "");
    if (!o.delete(p)) o.add(p);
    if (o.size) v.set("tok", [...o].join(",")); else v.delete("tok");
    setQuery(v.toString());
    cost.render();
    return;
  }
  const sw = t.closest && t.closest("[data-cv]");
  if (sw) { costsView({ [sw.dataset.cv]: sw.dataset.cval }); return; }
  // Spend: a day column picks the day, a group row opens its sessions, the total row goes back, and
  // a session row opens (or closes) its own days.
  const day = t.closest && t.closest("#spend-days [data-key], #spend-series [data-key]");
  // The spend table sits above the chart, so the paint scrolls up to it (seekSection).
  if (day) { if (day.closest("#spend-days")) st.section = "sessions"; costsView({ day: day.dataset.key }); return; }
  const grp = t.closest && t.closest("tr[data-grp]");
  if (grp) { costsView({ gv: grp.dataset.grp, sid: "" }); return; }
  const sess = t.closest && t.closest("tr[data-sid]");
  if (sess) { const v = new URLSearchParams(st.views.costs || ""); costsView({ sid: v.get("sid") === sess.dataset.sid ? "" : sess.dataset.sid }); }
});

// A new token snapshot (watcher.rs `COSTS_EVENT`), or a changed override (`SETTINGS_EVENT`: the
// allowance line), each sent once the server's kept read is dropped, reads it again.
TABS.costs = tblReads(cost, { ms: COSTS_REFRESH_MS, kinds: ["costs", "settings"] });
