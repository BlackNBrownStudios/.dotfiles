"use strict";
// The Infra tab, as the hub's Infra tab, by inner tab: Machines (every machine, then the job
// kinds; one machine's page is `#infra/machines/<host>`), Runners
// (slots, waiting jobs, local Unity failures), Runs, Pipelines and Tests (ci.js), and Jobs (jobs.js); what is red and the health chips are on Alerts (alerts.js). /api/infra asks
// Prometheus the board's own queries; statuses are the cc:* rules, so nothing is judged here.

// Prometheus, files and journald push nothing to a browser, so the open tab re-reads its timed
// sources on the board's cadence (REFRESH_SECS=60): the rules evaluate every minute, and faster
// only redraws the same numbers. Runs, Pipelines and Tests are read again on a ledger event instead.
const INFRA_REFRESH_MS = 60e3;
const INFRA_TIMED = new Set(["/api/infra", "/api/infra/machine", "/api/infra/pool", "/api/jobs"]);
// Each fold's open state, which outlives the re-render on every refresh.
const ist = { data: null, err: null, open: {} };

// The URL's view keys of the tables under `pres`, as a query (blank with none).
const infraView = (pres) => new URLSearchParams(pres.flatMap((pre) => [...tblParams(st.views.infra, pre)])).toString();

// The tab's read, its tables' view keys riding along; a view change reads what it moved.
const infraPath = () => { const view = infraView([...Object.values(INFRA_TABLES), PROV_PRE]); return "/api/infra" + (view ? "?" + view : ""); };
const refreshInfra = () => TABS.infra.read();

// Status as the cc:* rules give it: 0 ok, 1 warn, 2 red, anything else no data (hub_core
// home::Level::of). The colour always comes with its word, hub_core's (TONE_WORD).
const STATUS = [["ok", "var(--b-done)"], ["warn", "var(--b-stalled)"], ["bad", "var(--b-needs)"]];
const statusOf = (v) => { const [tone, color] = STATUS[v] || ["neutral", "var(--c-other)"]; return [TONE_WORD[tone], color]; };

// cc: "cc:pool_busy" -> {unity: 4, ...} by the series' key label (pool, host, site, or
// domain/component), or the bare value with no label.
function ccIndex(series) {
  const by = {};
  for (const s of series || []) {
    const l = s.labels, key = l.domain && l.__name__ === "cc:domain_status" ? l.domain : l.pool || l.host || l.site || l.component && `${l.domain}/${l.component}`;
    (by[l.__name__] ||= {});
    if (key) by[l.__name__][key] = s.value; else by[l.__name__][""] = s.value;
  }
  return by;
}

const grafanaBase = () => (ist.data && ist.data.grafana) || "";
const gLink = (uid, text) => grafanaBase() ? `<a class="glink" href="${esc(grafanaBase())}/d/${uid}" target="_blank" rel="noopener">${esc(text)}</a>` : "";


// The head and the waiting line are hub_core::ci::Glance's (`head`, `pending_line`), served as words.
const pendingLine = (g) => (g && g.pending_line ? `<div class="cline warn">${esc(g.pending_line)}</div>` : "");

// The tiles are hub_core::infra::Infra::kpis: the value, the lines and the hue, judged once for the
// hub too. A tile's colour is its tone; a count with no verdict (SESSIONS) has none and is blue, and
// SPEND, a link to Costs, is fixed.
const KPI_TONE = { ok: "var(--b-done)", warn: "var(--b-stalled)", bad: "var(--b-needs)", neutral: "var(--c-other)" };
function kpis(list = []) {
  const tiles = list.map((k) => tile(esc(k.name), esc(k.value), k.tone ? KPI_TONE[k.tone] : "var(--b-working)", esc(k.sub), k.href));
  tiles.splice(Math.max(0, list.findIndex((k) => k.name === "SESSIONS")), 0, tile(TILE_WORD.spend, "on Costs", "var(--c2)", "the LAZER pool, Claude 24h and every cut", hrefTo("tab", "costs")));
  return `<div class="kb-tiles roomy">${tiles.join("")}</div>`;
}

// The Space section (hub_core::workload::Space): the cluster's head, then one row per machine that
// reports its cores, split by owner class (INFRA_T.space). The words, cells and amber marks are
// Rust's, so this only lays them out. `sp` is null before the first read, said as no data.
function spaceSection(sp) {
  if (!sp) return `${secHead("", "Space", NO_DATA, "", "h3")}<div class="empty">${NO_DATA}</div>`;
  const done = sp.done > 0 ? ` <span class="muted">done </span>${tblLink(sp.done_link, `24h ${sp.done}`)}` : "";
  // Other's share of the busy cores, amber at hub_core::workload::OTHER_HIGH (other_warn).
  const other = sp.other_line ? `, <span class="${sp.other_warn ? "warn" : "muted"}">${esc(sp.other_line)}</span>` : "";
  const line = (t) => (t ? `<div class="muted">${esc(t)}</div>` : "");
  return `${secHead("", "Space", infraN("space"), "", "h3")}<div class="muted">${esc(sp.head)}${other}${done}</div>` +
    INFRA_T.space.html() + line(sp.notes) + line(sp.no_split_note);
}

// The tab's tables, each with its view keys' prefix in the URL, written from agent-web infra.rs TABLES.
// The rows, their order, chips, facets and links are hub_core's (machines.rs, ci.rs), which the
// TUI draws too; this file only draws the cells.
const INFRA_TABLES = { space: "sp", machines: "m", pools: "p", runners: "r", queued: "w" };
// The Providers table's prefix (infra.rs PROVIDERS_PRE), and the lists of a machine's and a pool's
// page with theirs (infra.rs MACHINE_TABLES, POOL_TABLES), each beside the tab's in the one URL.
// All four are written from infra.rs by agent-web's assets.rs test (AGENT_WEB_REGEN=1).
const PROV_PRE = "v";
const MACHINE_TABLES = { devices: "hd", slots: "hs", running: "hr", pods: "hp", containers: "hc", processes: "hx", sessions: "ha", down: "hw", recent: "hj", alerts: "hl" };
const POOL_TABLES = { machines: "om", waiting: "ow" };

// One bar per core, in core order, from cc:host_core_busy_ratio; amber past 90% as the cpu meter.
function coreStrip(cores) {
  const busyColor = (v) => (v > 0.9 ? "var(--b-stalled)" : "var(--c1)");
  return `<span class="cores">${cores.map((v, i) => `<i title="cpu ${i}: ${pct(v)}"><b style="height:${(Math.max(0, Math.min(1, v || 0)) * 100).toFixed(0)}%;background:${busyColor(v)}"></b></i>`).join("")}</span>`;
}

// The cells' hues are `m.level`, hub_core::machines::Machine::levels (the hub draws the same).
const GIB = 1024 ** 3;
// A reading as the slots table says it, as hub_core::machine_page::short does: 0, 2.8, 140.
const short = (v) => (v === 0 ? "0" : v < 100 ? cores1(v) : Math.round(v).toString());
// `39 of 64G`, or no data unless both are read.
const gbOf = (used, total) => (used == null || total == null ? NO_DATA : `${Math.round(used / GIB)} of ${Math.round(total / GIB)}G`);

function diskCell(m) {
  const free = m.disk;
  if (free == null) return `<td class="n${lvl(m.level.disk)}" title="no disk metrics for this name: nothing alerts on its disk">${NO_DATA}</td>`;
  return `<td class="n${lvl(m.level.disk)}" title="${esc(`${gbOf(m.disk_avail, m.disk_size)} free`)}">${pct(free)}</td>`;
}

// hub_core::jobpods::Booked: what the pods on a CI node request, its fuller share and `4.4/32 2.5G/92G`.
// hub_core::jobpods::cores: one place, halves up as Rust rounds them (toFixed rounds 0.15 down).
const cores1 = (c) => (Math.round(c * 10) / 10).toFixed(1);
const bookedShare = (b) => Math.max(b.cpu_alloc > 0 ? b.cpu / b.cpu_alloc : 0, b.mem_alloc > 0 ? b.mem / b.mem_alloc : 0);
// hub_core::machines::Machine::booked_cell, or - on no CI node.
// hub_core::jobpods::Booked::cell: `4.4/32 2.5G/92G` taken of its units, bare `1.7 1.2G` on a node with no allocatable read.
const bookedCell = (m) => {
  const b = m.booked;
  if (!b) return "-";
  if (!(b.cpu_alloc > 0)) return `${cores1(b.cpu)} ${bytes(b.mem)}`;
  return `${cores1(b.cpu)}/${Math.round(b.cpu_alloc)} ${bytes(b.mem)}/${bytes(b.mem_alloc)}`;
};
// The CI POOL block (hub_core::jobpods::Units): its head, a bar of the share taken beside its line,
// and the TAKEN BY table, every word and cell Rust's so the hub and the waybar hover print the same.
function poolSection(u) {
  if (!u) return "";
  // hub_core::jobpods::Units::share: the share of the pool taken, 0 with no total.
  const share = u.total > 0 ? u.taken / u.total : 0;
  // On a phone each kind leads, its units and share under it (the last two columns), pods and each on a tap.
  const role = (i) => (i === 0 ? ' data-role="lead"' : i >= u.columns.length - 2 ? ' data-role="glance" data-named' : "");
  const th = u.columns.map((c, i) => `<th${i ? ' class="n"' : ""}${role(i)} data-label="${esc(c)}">${esc(c)}</th>`).join("");
  const rows = u.rows.map((r) => `<tr>${r.map((x, i) => td(i ? "n" : "", esc(x))).join("")}</tr>`).join("");
  return `<div class="cline"><b>${esc(u.head)}</b></div><div class="cline">${meter(share, share >= 1 ? "var(--b-stalled)" : "var(--c1)")} ${esc(u.line)}</div>` +
    tblPanel(`<tr>${th}</tr>`, rows);
}
// hub_core::ci::Next::line: the oldest waiting job that fits the machine, its repo and how long it has waited.
const nextLine = (x) => `${x.job}${x.repo ? ` (${x.repo})` : ""} ${secs(x.wait)}`;
const ciRef = (x) => (x.pr ? `${x.repo}#${x.pr}` : x.branch || x.repo || "");
// A judged cell's class, hub_core's level word: bad and warn colour it, the rest do not.
const lvl = (l) => (l === "bad" || l === "warn" ? ` ${l}` : l === "neutral" ? " muted" : "");
const td = (cls, html) => `<td${cls ? ` class="${cls}"` : ""}>${html}</td>`;

// Each table's cells by column, in the order the summary's columns come (hub_core Row::COLUMNS);
// `l` is the row's links (tblLinks). A label's second field is its header's class.
// hub_core::host_now::HOT_C, kept equal by its test: a sensor this hot or hotter shows amber.
const HOT_C = 85;
// A bar and its percent on one line: the bar takes what the cell leaves, so the number never runs
// into the next column ("48%67C" when a 100%-wide meter pushed it out).
const barPct = (bar, v) => `<span class="mp">${bar}<span>${pct(v)}</span></span>`;
const MACH_COLS = { machine: ["machine"], state: ["state"], booked: ["booked", "n"], cpu: ["cpu now"], "6h": ["6h", "n"], load: ["load", "n"],
  mem: ["mem"], temp: ["temp", "n"], disk: ["disk free", "n"], running: ["running"], next: ["next"], up: ["up since", "n"] };
const MACH_CELLS = {
  machine: (m, l) => td("", tblLink(l.machine, m.host)),
  // hub_core::machines::Machine::rebooted: a CI machine's recent boot, amber beside its state.
  state: (m) => td(m.rebooted ? "warn" : m.state === "up" ? "" : m.state === NO_DATA ? "muted" : "warn",
    esc(m.rebooted ? `${m.state}, ${m.rebooted}` : m.state)),
  booked: (m) => `<td class="n${lvl(m.level.booked)}"${m.split.length ? ` title="${esc(m.split.join("\n"))}"` : ""}>${m.booked ? `${meter(bookedShare(m.booked), "var(--c1)")} ` : ""}${bookedCell(m)}${m.off ? ` +${m.off} off` : ""}</td>`,
  cpu: (m) => td("m", barPct(m.core_busy.length ? coreStrip(m.core_busy) : meter(m.cpu, m.level.cpu === "warn" ? "var(--b-stalled)" : "var(--c1)"), m.cpu)),
  "6h": (m) => td("n", pct(m.cpu6h)),
  load: (m) => td(`n${lvl(m.level.load)}`, m.load == null ? "-" : `${m.load.toFixed(1)}/${m.cores ?? "?"}`),
  mem: (m) => `<td class="m" title="${esc(`mem ${gbOf(m.mem_used, m.mem_total)}`)}">${barPct(meter(m.mem, m.level.mem === "warn" ? "var(--b-stalled)" : "var(--c3)"), m.mem)}</td>`,
  temp: (m) => td(`n${lvl(m.level.temp)}`, degC(m.temp)),
  disk: diskCell,
  running: (m) => td("wrap", esc(m.running.join(", ")) || "-"),
  next: (m) => td("wrap", m.next ? esc(nextLine(m.next)) : "-"),
  up: (m) => td("n muted", m.boot ? when(m.boot) : "-"),
};

// One row per job kind: its jobs running and waiting, and the machines that take it.
const POOL_COLS = { pool: ["kind"], running: ["running", "n"], waiting: ["waiting", "n"], oldest: ["oldest", "n"], done_1h: ["done 1h", "n"], done_5h: ["done 5h", "n"], done: ["done 24h", "n"], usual: ["usual", "n"], pass: ["pass", "n"], machines: ["machines"] };
const num = (v) => v ?? "-";
// hub_core::machines::Pool::machines_cell: each machine a link to its page, with its jobs of the kind running.
const poolSeats = (p) => p.machines.map((s) => tblLink(s.href, s.host) + ` ${s.running}`).join(", ") || "-";
const POOL_CELLS = {
  pool: (p, l) => td("", tblLink(l.pool, p.pool)),
  running: (p) => td("n", num(p.running)),
  waiting: (p) => td(`n${p.waiting ? " warn" : ""}`, num(p.waiting)),
  oldest: (p) => td("n", secs(p.oldest)),
  done_1h: (p) => td("n", num(p.done_1h)),
  done_5h: (p) => td("n", num(p.done_5h)),
  done: (p) => td("n", num(p.done)),
  usual: (p) => td("n muted", secs(p.usual)),
  pass: (p) => td(`n${lvl(p.pass_level)}`, pct(p.pass)),
  machines: (p) => td("wrap", poolSeats(p)),
};

// The CI slots, from hub_core::ci (the one join the TUI and fleet-bench share): each runner
// with a job and the job it runs and how long against its usual; a late job (past an hour or its
// usual p90) shows amber.
const SLOT_COLS = { host: ["host"], slot: ["slot"], state: ["state"], pool: ["pool"], ran: ["ran", "n"], usual: ["usual", "n"], job: ["job"], ref: ["ref"] };
const SLOT_CELLS = {
  host: (r, l) => td("", tblLink(l.host, r.host)),
  slot: (r) => td("", esc(r.slot)),
  state: (r) => td("", esc(r.state)),
  pool: (r, l) => td("muted", tblLink(l.pool, r.pool)),
  ran: (r) => td(`n${r.late ? " warn" : ""}`, secs(r.ran) + (r.late ? "!" : "")),
  usual: (r) => td("n muted", secs(r.usual)),
  job: (r) => td("wrap", esc(r.job || "-")),
  ref: (r) => td("muted", esc(ciRef(r))),
};

const QUEUED_COLS = { job: ["job"], pool: ["pool"], ref: ["ref"], n: ["n", "n"], wait: ["wait", "n"], needs: ["needs"], can: ["can run on"], starts: ["starts"] };
const QUEUED_CELLS = {
  job: (q) => td(q.stuck ? "bad" : "", esc(q.job || "-")),
  pool: (q, l) => td("muted", tblLink(l.pool, q.pool)),
  ref: (q) => td("muted", esc(ciRef(q))),
  n: (q) => td("n", q.n),
  wait: (q) => td("n", secs(q.wait)),
  needs: (q) => td("muted", esc(q.needs.join(", "))),
  can: (q) => td("wrap", q.can.length ? q.can.map((f) => `${esc(f.host)} <span class="muted">${esc(f.state)}</span>`).join(", ") : q.needs.length ? (q.hosted ? "GitHub" : "nobody") : "-"),
  // hub_core::ci::Queued::starts: now, in about its fitting slot's usual time left, or - (no usual).
  starts: (q) => td("muted", q.starts == null ? "-" : `${q.starts === 0 ? "now" : `in ${secs(q.starts)}`} ${esc(q.at)}`),
};

// One table's rows from its read `d` (rows and their summary), cells in the summary's column order.
// `labels` is a map, or a function giving one at draw time for a table whose headers come with the
// read (Space's classes).
function tableRows(d, labelsOf, cells, empty) {
  const t = d.table, rows = d.rows;
  const labels = typeof labelsOf === "function" ? labelsOf() : labelsOf;
  if (!rows.length) return `<div class="panel">${tblEmpty(t, empty, "empty")}</div>`;
  const keys = t.columns.map((c) => c.key).filter((k) => labels[k] && cells[k]);
  return tblPanel(tblHead(t, labels), rows.map((r, i) =>
    `<tr>${keys.map((k) => cells[k](r, tblLinks(t, i))).join("")}</tr>`));
}

// A table of the tab or of an open page: `read()` is its rows and summary, under the view keys
// `pre`, read again with `refresh`. `empty` is said when it has no row at all.
const infraTab = (pre, read, refresh, labels, cells, hint, empty) => tblTab({
  tab: "infra", id: "infra-" + pre, el: "infra-main", pre, hint, state: { id: "infra-" + pre },
  refresh, render: () => renderInfra(), table: () => read()?.table,
  wrap: (h) => `<div data-tbl="${pre}">${h}</div>`,
  body: () => tableRows(read(), labels, cells, empty),
});
const infraTable = (name, labels, cells, hint, empty) =>
  infraTab(INFRA_TABLES[name], () => ist.data?.tables?.[name], () => refreshInfra(), labels, cells, hint, empty);
// A table's head count: its rows, or "N of M" while the view hides some.
const infraN = (name) => { const t = ist.data?.tables?.[name]?.table; return t && tblCount(t); };
// The Space table's headers: hub_core::workload::Space::labels, a class's name over its slot (c1..c8)
// and none over a slot no class fills, so an empty slot is not drawn. A phone names the free and mem
// cells beside the machine ("free 3.2"), its runaway cell bare.
const SPACE_NAMED = new Set(["free", "mem"]);
const spaceCols = () => Object.fromEntries(Object.entries(ist.data?.space?.labels || {})
  .map(([k, label]) => [k, [label, k === "machine" || k === "runaway" ? "" : "n", SPACE_NAMED.has(k)]]));
// A cell as hub_core::workload::HostSpace::cells says it, amber where its `hot` marks it. Other's
// hover names the classes folded into it past the column cap.
const spaceCell = (k) => (h) => {
  const tip = k === "other" ? ist.data?.space?.columns?.find((c) => c.key === "other")?.note : "";
  return `<td class="${k === "runaway" ? "" : "n"}${h.hot.includes(k) ? " warn" : ""}"${tip ? ` title="${esc(tip)}"` : ""}>${esc(h.cells[k] ?? "-")}</td>`;
};
const SPACE_CELLS = {
  // The machine, and under it its busiest named class (`top`): a phone's biggest class.
  machine: (h, l) => td("", rec2(tblLink(l.machine, h.host), h.host, esc(h.cells.top), h.cells.top)),
  ...Object.fromEntries(["cores", "free", "runaway", "c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "other", "mem", "disk"].map((k) => [k, spaceCell(k)])),
};
const INFRA_T = {
  space: infraTable("space", spaceCols, SPACE_CELLS, "search, or state:runaway", "No machine reports its cores."),
  machines: infraTable("machines", MACH_COLS, MACH_CELLS, "search, or -state:up", "No machine reports."),
  pools: infraTable("pools", POOL_COLS, POOL_CELLS, "search", "No job kind reports."),
  runners: infraTable("runners", SLOT_COLS, SLOT_CELLS, "search, or host:razer-laptop pool:unity", "No runner reports."),
  queued: infraTable("queued", QUEUED_COLS, QUEUED_CELLS, "search, or pool:unity can:razer-laptop", "Nothing waiting."),
};

// CI runs finished today: hub_core::ci::Day counts the passed, failed and cancelled runs since local
// midnight (skipped and neutral count in none), so the tiles only draw its fields.
function doneToday(ci) {
  const t = ci.day;
  if (!t.read) return `<div class="panel">No hourly data yet.</div>`;
  const tiles = `<div class="kb-tiles roomy">${
    tile(TILE_WORD.ci_runs, t.runs, "var(--c1)", `${pct(t.pass)} pass`)}${
    tile(TILE_WORD.failed_main, t.failed_main, t.failed_main ? "var(--b-needs)" : "var(--b-done)")}${
    tile(TILE_WORD.failed_branch, t.failed_branch, "var(--b-stalled)")}${
    tile(TILE_WORD.cancelled, t.cancelled, "var(--c-other)")}${
    tile(TILE_WORD.local_gates, t.local, "var(--c3)", `${pct(t.local_pass)} pass`, ci.local && ci.local.href)}</div>`;
  const note = `Tiles count from midnight; CI is read every 10 minutes. Runs per hour and the 24h status lanes are in Grafana ${gLink("kb-ci-runners", "CI / Runners")} ${gLink("kb-command-center", "Command Center")}.`;
  return `${tiles}<div class="muted fold">${note}</div>`;
}

// Runners: the slots of hub_core::ci, the jobs waiting for a runner with what each needs and the
// hosts that can take it, the local Unity gate failures, and the day's tiles. Each pool's queue and
// last day are the Pools table on Machines; the runs themselves (hub_core::builds) are Runs.
// The CI runs that went red in the last day (Counts::recent_red, the Runs read's), as a line that
// opens Runs on its red state; none until that read is in.
function failed24h() {
  const n = bld.data?.counts?.recent_red;
  return n ? `<div class="cline warn"><a href="${withQuery(hrefTo("section", "infra/runs"), "bs=red")}" title="the red runs, newest first">${n} failed in 24h</a></div>` : "";
}
function runnersSection(ci) {
  // The head the TUI and the waybar hover read too (hub_core::ci::Glance): each slot once.
  const g = ci.glance, head = g ? `<div class="cline">${esc(g.head)}</div>` : "";
  let html = secHead("ci", "Runners", infraN("runners"), ci.red.length ? "bad" : bld.data?.counts?.recent_red ? "warn" : "") + head + poolSection(g && g.units) + failed24h();
  // A waiting job no online runner can take: hub_core::ci words the line, once for both surfaces. It
  // is a live fault, a red row, never the look of a failed read.
  if (ci.red.length) html += `<div class="panel">${ci.red.map((r) => `<div class="pr"><span class="chip sm" style="--c:var(--b-needs)">${TONE_WORD.bad}</span><span class="pt">${esc(r)}</span></div>`).join("")}</div>`;
  return html + INFRA_T.runners.html();
}
// A queue row is a group of jobs (one workflow of a repo and kind, hub_core::ci::Queued), its `n` the
// jobs in it, so the head says both: "1 workflow, 7 jobs", the jobs only when no filter hides a group.
function waitingCount(t) {
  const rows = t?.rows || [], groups = t?.table ? tblCount(t.table) : rows.length;
  // The jobs are summed over the rows sent, so only a whole unpaged list says them.
  const jobs = rows.reduce((a, q) => a + (q.n || 0), 0), all = !t?.table || (t.table.shown === t.table.total && !t.table.pager);
  const g = `${groups} workflow${(t?.table ? t.table.total : rows.length) === 1 ? "" : "s"}`;
  return all && rows.length ? `${g}, ${jobs} job${jobs === 1 ? "" : "s"}` : g;
}
const waitingSection = () => secHead("waiting", "Waiting for a runner", waitingCount(ist.data?.tables?.queued), "", "h3") + INFRA_T.queued.html();
// Local Unity: the jobs ledger holds its failures, so the head is their count and, while any
// failed, hub_core's line links them on Jobs (`hub_core::jobs::UNITY_FAILED`); a ledger that could
// not be read says so, never 0.
function localSection(ci) {
  const l = ci.local;
  return secHead("local", "Local Unity", l && l.n, l && l.n ? "bad" : "", "h3") +
    (!l ? `<div class="cline warn">Local Unity: ${NOT_READ}</div>` : l.n ? countLine(l) : "") +
    fold("sec-d", secHead("", "CI runs finished today", null, "", "h3"), doneToday(ci), { k: "ci-more", open: secOpen(ist.open, "ci-more") });
}

// The page open in place of the tab's tables, `#infra/<word>/<name>` (hub_core::links PAGES, whose
// inner tab app.js ENTITY_PAGES mirrors), each read by hub_core for the hub's page too: its word,
// its read, its back button's words, and the body under the header every page shares. One state, one read and
// one header serve them all, so a third page is a row here.
const INFRA_PAGES = [
  // Its parts, the cores each pool uses there, what runs there and its buttons, its
  // last 7 days and downtime, the CI jobs that ran there and the alerts naming it.
  { word: "machines", api: (n) => "/api/infra/machine?host=" + encodeURIComponent(n), back: "All machines", body: machineBody, tables: MACHINE_TABLES },
  // Its parts, the machines running its jobs, the CI jobs waiting for it, and its running
  // and waiting over 7 days.
  { word: "pools", api: (n) => "/api/infra/pool?name=" + encodeURIComponent(n), back: "All pools", body: poolBody, tables: POOL_TABLES },
];
// The open page, by its hash (`machines/<host>`), and its last read.
const pgst = { page: "", data: null, err: null };
// The row and name of the page the hash opens, or null on the tab's tables.
const infraPage = () => {
  if (st.tab !== "infra") return null;
  const p = INFRA_PAGES.find((r) => st.page.startsWith(r.word + "/"));
  return p ? { p, name: st.page.slice(p.word.length + 1) } : null;
};
// The open page's read, its lists' view keys riding along, so the server sends each list under its
// own view; null on the tab's tables. A failed re-read keeps the last read up.
const pagePath = () => {
  const o = infraPage();
  if (!o) return null;
  const view = infraView(Object.values(o.p.tables));
  return o.p.api(o.name) + (view ? "&" + view : "");
};
// Its header, back button and read errors, then its row's body.
function infraPageHtml() {
  const o = infraPage();
  if (!o) return "";
  const back = `<a class="btn sm" href="${withQuery(hrefTo("section", "infra/" + ENTITY_PAGES.infra[o.p.word]), st.views.infra)}">${o.p.back}</a>`;
  const d = pgst.data;
  if (!d) return `<div class="bhead"><span>${esc(o.name)}</span>${back}</div>${readPanel(pgst.err, "Loading...")}`;
  let h = `<div class="bhead"><span>${esc(d.head)}</span>${back}</div>`;
  return h + stalePanel(pgst.err) + errPanels(d.errors) + o.p.body(d);
}
// Each pool one slot colour on the history chart, by name.
function poolColors(d) {
  const names = new Set();
  if (d.history) d.history.hours.forEach((x) => Object.keys(x.pools).forEach((p) => names.add(p)));
  return Object.fromEntries([...names].sort().map((p, i) => [p, SLOTS[i % SLOTS.length]]));
}

// The slots table (hub_core::machine_page::SlotUse): each fixed runner, the job pods by kind and
// state, then the rest of the machine by class (a row with no `now`). A fixed runner has no
// cores or memory of its own: those cells stay empty, as SlotUse::cores_text says them.
const SLOTUSE_COLS = { slot: ["slot"], now: ["now"], job: ["job"], cores: ["cores", "n"], mem: ["mem", "n"] };
const SLOTUSE_CELLS = {
  slot: (r) => td(r.now ? "" : "muted", esc(r.slot)),
  now: (r) => td(r.now === "off" ? "warn" : "", esc(r.now)),
  job: (r) => td("wrap", r.now ? esc(r.job || "-") : ""),
  cores: (r) => td("n", r.cores == null ? "" : short(r.cores)),
  mem: (r) => td("n", r.mem == null ? "" : `${short(r.mem / GIB)}G`),
};

// An hourly chart's column label: the weekday at midnight, else none.
const dayTick = (at) => { const d = new Date(at * 1e3); return d.getHours() === 0 ? d.toLocaleDateString([], { weekday: "short" }) : ""; };

// One column per hour: the cores each pool's job pods requested, as a share of the machine (no
// series gives a pod's real use, hc-1127), then the rest of its CPU.
function historyChart(h, cores, colors) {
  const pools = [...new Set(h.hours.flatMap((x) => Object.keys(x.pools)))].sort();
  const cols = h.hours.map((x) => {
    const segs = pools.map((p) => ({ v: cores ? (x.pools[p] || 0) / cores : 0, color: colors[p] }));
    const ci = segs.reduce((a, s) => a + s.v, 0);
    if (x.cpu != null) segs.push({ v: Math.max(0, x.cpu - ci), color: OTHER });
    const requested = pools.filter((p) => x.pools[p]).map((p) => `\n${p} ${x.pools[p].toFixed(1)} cores requested`).join("");
    const tip = x.cpu == null ? `${stamp(x.at)}: ${NO_DATA}` : `${stamp(x.at)}: cpu ${pct(x.cpu)}${requested}`;
    return { key: String(x.at), label: dayTick(x.at), tip, segs };
  });
  const key = [...pools.map((p) => [p, colors[p]]), ["other", OTHER]].map(([n, c]) => `<span class="chip sm" style="--c:${c}">${esc(n)}</span>`).join(" ");
  return `${columns(cols, { height: 120, yfmt: pct })}<div class="muted">${key} hourly means of ${h.step / 60}-minute samples</div>`;
}

const DOWN_COLS = { from: ["from"], to: ["to"], took: ["took", "n"], cause: ["cause"], why: ["why"] };
const DOWN_CELLS = {
  from: (r) => td("", stamp(r.from)),
  to: (r) => td("", stamp(r.to)),
  took: (r) => td("n", secs(r.to - r.from)),
  cause: (r) => td(r.cause === "unknown" ? "warn" : "", esc(r.cause)),
  why: (r) => td("muted", esc(r.why)),
};
const RECENT_COLS = { started: ["started"], repo: ["repo"], job: ["job"], runner: ["runner"], conclusion: ["conclusion"], took: ["took", "n"] };
const RECENT_CELLS = {
  started: (r, l) => td("", tblLink(l.started, r.started ? stamp(r.started) : "-")),
  repo: (r) => td("muted", esc(r.repo)),
  job: (r, l) => td("wrap", tblLink(l.job, r.job)),
  runner: (r) => td("muted", esc(r.runner)),
  conclusion: (r) => td(r.conclusion === "failure" ? "bad" : r.conclusion === "success" ? "" : "muted", esc(r.conclusion || "running")),
  took: (r) => td("n", secs(r.took)),
};
const PAGE_ALERT_COLS = { sev: ["sev"], what: ["what"], source: ["source"], since: ["since", "n"], state: ["state"] };
const PAGE_ALERT_CELLS = {
  sev: (a) => td("warn", esc(a.sev)),
  what: (a, l) => td("wrap", tblLink(l.what, shownFull(a.what))),
  source: (a) => td("muted", esc(a.source)),
  since: (a) => td("n", a.since ? stamp(a.since) : "-"),
  state: (a) => td("muted", esc(a.state)),
};
// The third-party services we depend on (hub_core::providers): the open incidents first, by
// hub-core's verdict, then every provider with its status page. An answer that was not read is a
// warn line, never an empty all-clear table (dashboards.md rule 6).
const PROV_COLS = { provider: ["provider"], state: ["state"], incident: ["incident"] };
const PROV_CELLS = {
  provider: (r, l) => td("", tblLink(l.provider, r.name)),
  state: (r) => td(lvl(r.level).trim(), esc(r.state)),
  incident: (r, l) => td(`wrap${lvl(r.level)}`, tblLink(l.incident, r.incidents.map((i) => `${i.name} (${i.impact})`).join("; "))),
};
const PROV_T = infraTab(PROV_PRE, () => ist.data?.providers, () => refreshInfra(), PROV_COLS, PROV_CELLS, "search, or state:incident", "");
function providersSection(p) {
  if (!p) return "";
  const says = (p.says || []).map((s) => `<div class="cline${lvl(p.level)}">${esc(s)}</div>`).join("");
  // No rows: its says line is the whole answer (hub_core Providers::says), never an empty table.
  return secHead("providers", "Providers", p.open || null, p.level) + says + (p.table?.total ? PROV_T.html() : "");
}

// Bytes as a reader says them, as hub_core::host_now::bytes does: 2.5G, 340M, 12K.
function bytes(b) {
  if (b == null) return "-";
  const u = ["B", "K", "M", "G", "T"];
  let v = Math.max(0, b), i = 0;
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
  return (v < 10 && i > 0 ? v.toFixed(1) : Math.round(v)) + u[i];
}
const cpuCores = (c) => (c == null ? "-" : c.toFixed(2));
const degC = (c) => (c == null ? "-" : Math.round(c) + "C");

const DEVICE_COLS = { device: ["device"], hottest: ["hottest", "n"], readings: ["readings"], chip: ["chip"] };
const DEVICE_CELLS = {
  device: (r) => td("", esc(r.device)),
  hottest: (r) => td(`n${r.hottest >= HOT_C ? " warn" : ""}`, degC(r.hottest)),
  readings: (r) => td("wrap", esc([...r.temps.map(([n, c]) => `${n} ${degC(c)}`), ...r.fans.map(([n, v]) => `${n} ${Math.round(v)}rpm`)].join("  ")) || "-"),
  chip: (r) => td("muted", esc(r.chip)),
};
const POD_COLS = { pod: ["pod"], namespace: ["namespace"], cpu: ["cpu cores", "n"], mem: ["mem", "n"] };
const POD_CELLS = {
  pod: (r) => td("wrap", esc(r.pod)),
  namespace: (r) => td("muted", esc(r.namespace)),
  cpu: (r) => td("n", cpuCores(r.cpu)),
  mem: (r) => td("n", bytes(r.mem)),
};
// A Docker container's row or a process name's (hub_core::host_now::Proc): the empty column hides.
const PROC_COLS = { name: ["name"], image: ["image"], cpu: ["cpu cores", "n"], mem: ["mem", "n"], count: ["count", "n"] };
const PROC_CELLS = {
  name: (r) => td("wrap", esc(r.name)),
  image: (r) => td("muted wrap", esc(r.image)),
  cpu: (r) => td("n", cpuCores(r.cpu)),
  mem: (r) => td("n", bytes(r.mem)),
  count: (r) => td("n", r.count == null ? "-" : String(r.count)),
};

// An agent session (hub_core::host_now::Session): its scope's project and item, then its test runs.
const SCOPE_COLS = { project: ["project"], item: ["item"], cpu: ["cpu cores", "n"], mem: ["mem", "n"], tests: ["tests"] };
const SCOPE_CELLS = {
  project: (r) => td("wrap", esc(r.project)),
  item: (r) => td("wrap", r.item ? esc(r.item) : "-"),
  cpu: (r) => td("n", cpuCores(r.cpu)),
  mem: (r) => td("n", bytes(r.mem)),
  tests: (r) => td("muted wrap", r.tests ? esc(r.tests) : "-"),
};

// The machine page's lists on the machine's Running panel: the runners' columns but its host.
const RUN_COLS = Object.fromEntries(Object.entries(SLOT_COLS).filter(([k]) => k !== "host"));
// Each page list on the shared table under its own view keys (MACHINE_TABLES, POOL_TABLES; infra.rs
// page_json and pool_json): its columns, cells, search hint and what it says with no row at all.
const PAGE_LISTS = {
  machines: {
    devices: [DEVICE_COLS, DEVICE_CELLS, "Its node exporter publishes no hwmon reading."],
    slots: [SLOTUSE_COLS, SLOTUSE_CELLS, "No runner and no core reading."],
    running: [RUN_COLS, SLOT_CELLS, "Nothing runs there now."],
    pods: [POD_COLS, POD_CELLS, "No Kubernetes pod runs here."],
    containers: [PROC_COLS, PROC_CELLS, "No Docker container runs here."],
    processes: [PROC_COLS, PROC_CELLS, "No process reading."],
    sessions: [SCOPE_COLS, SCOPE_CELLS, "No agent session runs in its own scope here."],
    down: [DOWN_COLS, DOWN_CELLS, "No downtime record in the window. One is written once a downtime ends."],
    recent: [RECENT_COLS, RECENT_CELLS, "No CI job in the archive ran there."],
    alerts: [PAGE_ALERT_COLS, PAGE_ALERT_CELLS, "Nothing firing names it."],
  },
  pools: {
    machines: [MACH_COLS, MACH_CELLS, "No machine runs its jobs now."],
    waiting: [QUEUED_COLS, QUEUED_CELLS, "Nothing waits for it."],
  },
};
const PAGE_T = Object.fromEntries(INFRA_PAGES.map(({ word, tables }) => [word, Object.fromEntries(
  Object.entries(PAGE_LISTS[word]).map(([name, [cols, cells, empty]]) => [name,
    infraTab(tables[name], () => pgst.data?.tables?.[name], () => refreshInfra(), cols, cells, "search", empty)]))]));
// A page list: its table, or only its empty text when it holds no row at all (no bar over nothing).
function pageList(d, word, name) {
  const v = d.tables[name];
  return v.table.total ? PAGE_T[word][name].html() : `<div class="empty">${esc(PAGE_LISTS[word][name][2])}</div>`;
}
// A page list's head count: its rows, or "N of M" while its view hides some.
const pageN = (d, name) => tblCount(d.tables[name].table);

// One column per hour: the CPU's hottest sensor, amber from HOT_C.
function tempChart(h) {
  if (!h.hours.some((x) => x.temp != null)) return "";
  const cols = h.hours.map((x) => ({ key: String(x.at), label: dayTick(x.at),
    tip: x.temp == null ? `${stamp(x.at)}: ${NO_DATA}` : `${stamp(x.at)}: hottest ${degC(x.temp)}`,
    segs: [{ v: x.temp || 0, color: x.temp >= HOT_C ? "var(--b-stalled)" : OTHER }] }));
  return `${columns(cols, { height: 80, yfmt: degC })}<div class="muted">the CPU's hottest sensor each hour, amber from ${HOT_C}C</div>`;
}

// A part of `live` whose query failed: unknown, so it says not read and why, never none.
const unread = (l, part) => (l.unread[part] == null ? "" : `<div class="empty">${NOT_READ}: ${esc(l.unread[part])}</div>`);

// What runs on it now (hub_core::host_now): pods, then what runs outside Kubernetes.
function liveBody(d) {
  const l = d.live;
  let h = secHead("", "Pods", pageN(d, "pods"), "", "h3") + (unread(l, "pods") || pageList(d, "machines", "pods"));
  const inv = unread(l, "inventory");
  if (inv) return h + secHead("", "Containers, processes, agent sessions, services", null, "", "h3") + inv;
  if (!l.inventory) return h + secHead("", "Containers, processes, agent sessions, services", null, "", "h3") + `<div class="empty">Not collected: no node_inventory.prom on it (home-config role node-inventory-metrics).</div>`;
  h += secHead("", "Containers", pageN(d, "containers"), "", "h3") + pageList(d, "machines", "containers");
  const of = l.processes_total == null ? "" : ` of ${l.processes_total}`;
  h += secHead("", "Processes", `busiest ${pageN(d, "processes")}${of}`, "", "h3") + pageList(d, "machines", "processes");
  h += secHead("", "Agent sessions", pageN(d, "sessions"), "", "h3") + pageList(d, "machines", "sessions");
  return h + secHead("", "Services", l.services.length, "", "h3") + `<div class="panel">${esc(l.services.join("   ")) || "none running"}</div>`;
}

function machineBody(d) {
  const colors = poolColors(d);
  let h = `<div class="panel">${d.parts.map(pagePart).join("")}${pageRow("Read", clock(d.at * 1e3))}</div>`;
  // Over every sensor, not the rows a search or a page leaves (infra.rs page_json).
  const hot = d.sensors_hot;
  h += secHead("", "Sensors", pageN(d, "devices"), hot ? "warn" : "", "h3") + (!d.live ? `<div class="empty">${NOT_READ}.</div>` : unread(d.live, "sensors") || pageList(d, "machines", "devices"));
  // The heading is hub-core's (MachinePage::slots_head): runners busy, then the pods placed.
  h += secHead("", "Slots", d.slots_head || null, "", "h3") + pageList(d, "machines", "slots");
  h += secHead("", "Running", pageN(d, "running"), "", "h3") + pageList(d, "machines", "running");
  if (d.live) h += liveBody(d);
  const hist = d.history;
  if (hist) {
    h += secHead("", "7 days", `${hist.readings} reading${hist.readings === 1 ? "" : "s"}`, "", "h3") + historyChart(hist, d.cores, colors) + tempChart(hist);
    // An unread list says not read and why, never the empty text; a record lands once its downtime ends.
    h += secHead("", "Downtime", hist.down_unread == null ? pageN(d, "down") : null, "", "h3") + (hist.down_unread != null ? `<div class="empty">${NOT_READ}: ${esc(hist.down_unread)}</div>` : pageList(d, "machines", "down"));
  }
  h += secHead("", "Recent CI jobs", pageN(d, "recent"), "", "h3") + pageList(d, "machines", "recent");
  h += secHead("", "Alerts", pageN(d, "alerts"), d.tables.alerts.table.total ? "warn" : "", "h3") + pageList(d, "machines", "alerts");
  return h;
}

// One column per hour: its own jobs running; the jobs waiting under it.
function poolChart(h) {
  const n = (v) => (v == null ? "?" : v.toFixed(1));
  const tip = (x) => (x.running == null ? `${stamp(x.at)}: ${NO_DATA}` : `${stamp(x.at)}: ${n(x.running)} running, ${x.waiting ?? "?"} waiting at most`);
  const slots = h.hours.map((x) => ({ key: String(x.at), label: dayTick(x.at), tip: tip(x),
    segs: [{ v: x.running || 0, color: SLOTS[0] }] }));
  const wait = h.hours.map((x) => ({ key: String(x.at), label: dayTick(x.at), tip: tip(x), segs: [{ v: x.waiting || 0, color: "var(--b-stalled)" }] }));
  const key = [["running", SLOTS[0]]].map(([k, c]) => `<span class="chip sm" style="--c:${c}">${k}</span>`).join(" ");
  return `${columns(slots, { height: 120 })}<div class="muted">${key} hourly means of ${h.step / 60}-minute samples</div>`
    + `${columns(wait, { height: 60 })}<div class="muted"><span class="chip sm" style="--c:var(--b-stalled)">waiting</span> the most jobs waiting in each hour</div>`;
}

function poolBody(d) {
  let h = `<div class="panel">${d.parts.map(pagePart).join("")}${pageRow("Read", clock(d.at * 1e3))}</div>`;
  h += secHead("", "Machines", pageN(d, "machines"), "", "h3") + pageList(d, "pools", "machines");
  h += secHead("", "Waiting", waitingCount(d.tables.waiting), "", "h3") + pageList(d, "pools", "waiting");
  const hist = d.history;
  if (hist) h += secHead("", "7 days", `${hist.readings} reading${hist.readings === 1 ? "" : "s"}`, "", "h3") + poolChart(hist);
  return h;
}

$("infra").addEventListener("click", (e) => {
  const go = e.target.closest("[data-go]");
  if (go) { e.preventDefault(); setTab(go.dataset.go); return; }
});

function drawInfra() {
  const el = $("infra-main");
  const d = ist.data;
  // The strip comes first on every path, then each section in its inner tab's group
  // (hub_core::layout, app.js INNER_TABS). Runs, Pipelines and Tests with its Quarantine (ci.js)
  // and Jobs (jobs.js) are elements of their own under main, each painted by its own read.
  innerHide("infra", "runs", $("ci-runs"));
  innerHide("infra", "pipelines", $("ci-pipelines"));
  innerHide("infra", "tests", $("ci-tests"));
  innerHide("infra", "quarantine", $("ci-tests"));
  innerHide("infra", "jobs", $("jobs"));
  const strip = innerStrip("infra", infraFlagged(d));
  if (infraPage()) { paint(el, strip + infraPageHtml()); return; }
  // A run's own page stands in for the Runs table, as a machine's does for Machines.
  if (ciRunId()) { $("ci-runs").hidden = true; paint(el, strip + runPage()); return; }
  const head = (action) => pageHead("", "Infra", null, action);
  if (!d) { paint(el, strip + head() + readPanel(ist.err, "Loading...")); return; }
  const links = `${gLink("kb-command-center", "Command Center")} ${gLink("kb-ci-runners", "CI / Runners")} ${gLink("kb-fleet", "Machines")} ${gLink("kb-agents-overview", "Agents")}`;
  // As the board blanks: a failed read never leaves the last (maybe green) numbers up.
  const grafana = pfold("infra-links", "Grafana", links);
  if (!d.ok) { paint(el, strip + head(grafana) + stalePanel(ist.err) + errPanel(d.error || "Prometheus did not answer", { card: true }) + innerWrap("infra", "providers", providersSection(d.providers))); seekSection(); return; }
  const cc = ccIndex(d.instant.cc), t1 = d.at * 1e3;
  // Home owns what waits on you; Infra shows its count (Home::waiting, the badge's number) as a link to it.
  const w = st.waiting;
  const badge = w === null ? ` <span class="chip sm" style="--c:var(--b-needs)" title="${NOT_READ}">waiting on you: ${NOT_READ}</span>`
    : w && w.count > 0 ? ` <a href="${esc(w.href)}" class="chip sm" style="--c:var(--b-needs)">${w.count} waiting on you, on Home</a>` : "";
  let html = strip + head(grafana) + stalePanel(ist.err) + `<div class="cline">${overallPill(cc)}${badge} <span class="muted">read ${clock(t1)}</span></div>`;
  html += innerWrap("infra", "machines", `${kpis(d.kpis)}${spaceSection(d.space)}${secHead("machines", "Machines", infraN("machines"))}${INFRA_T.machines.html()}${pendingLine(d.ci.glance)}`);
  html += innerWrap("infra", "pools", secHead("pools", "Job kinds", infraN("pools")) + INFRA_T.pools.html());
  html += innerWrap("infra", "ci", runnersSection(d.ci)) + innerWrap("infra", "waiting", waitingSection()) +
    innerWrap("infra", "local", localSection(d.ci)) + innerWrap("infra", "providers", providersSection(d.providers));
  paint(el, html, ist.open);
  seekSection();
}

// The OVERALL pill is cc:overall_status, the heart: RED when a domain is down, else OK, since a
// warn never colours it (home-config prometheus-rules-command-center.yaml, the human's
// 2026-11-12 call). Its warn domains (cc:domain_status 1, hub_core Infra::domains) follow as an
// amber count naming them in its hover, so an OK heart beside amber tiles says why (ar-5013). It
// is no link: a record link comes from hub_core::links (links.test.mjs), and none serves health.
function overallPill(cc) {
  const [word, color] = statusOf((cc["cc:overall_status"] || {})[""]);
  const warn = Object.entries(cc["cc:domain_status"] || {}).filter(([, v]) => v === 1).map(([d]) => d).sort();
  const why = "the health heart: red when a domain is down; a warn domain shows on its tile and Alerts' health chips";
  const warns = warn.length ? ` <span class="chip sm" style="--c:var(--b-stalled)" title="${esc(`at warn: ${warn.join(", ")}; Alerts' health chips say why`)}">${warn.length} warn</span>` : "";
  return `<span class="chip" style="--c:${color}" title="${why}">overall ${word}</span>${warns}`;
}

// A table's search or dropdown in use keeps focus: only that table's rows and chips repaint, and
// the others redraw around it (home.js renderHome).
// An open page's lists stand in for the tab's tables and Providers.
function infraTabs() {
  const o = infraPage();
  if (o) return pgst.data ? Object.values(PAGE_T[o.p.word]) : [];
  return ist.data ? [...Object.values(INFRA_T), PROV_T] : [];
}
function renderInfra() {
  const tabs = infraTabs(), busy = tabs.find((t) => t.repaint());
  if (busy) { for (const t of tabs) if (t !== busy && $(`${t.id}-body`)) t.redraw(); return; }
  drawInfra();
}

// The sections whose inner tab carries a count: Runners' lines hub_core::ci judged red (a queued
// job no online runner can take), runs that need a look (Builds::needs_look), a red pipeline
// (Pipelines::red), a failed suite in the Tests run on show (ci.js) and a provider that is not
// ok or not read (hub_core::providers); the hub's App::infra_flagged reads the same.
const infraFlagged = (d) => [d && d.ci && (d.ci.red || []).length && "ci", bld.data?.look && "runs", pip.data?.red > 0 && "pipelines",
  tst.data?.totals?.failed_suites > 0 && "tests", d?.providers?.level && d.providers.level !== "ok" && "providers"].filter(Boolean);

// What the open inner tab shows reads; the others draw what they last read (the strip's counts
// too) and read on their own show. A machine's or a pool's page reads only itself, a run's page its
// run (ci.js), and every inner tab the Infra read its header and strip come from.
const infraIn = () => innerOf("infra", st.arg)[0];
const INFRA_OWN = { runs: () => [bld], pipelines: () => [pip], tests: () => (cas.run ? [tst, cas] : [tst]), jobs: () => [jst] };
const infraOwn = () => (infraPage() || ciRunId() ? [] : (INFRA_OWN[infraIn()] || (() => []))());
// An answer is the one asked for when it was read at that path; its error, when it failed there.
const infraTake = (p, want, to) => { if (p.path === want && p.data !== undefined) to.data = p.data; to.err = p.errPath === want ? p.err : null; };
const infraQ = queryTab("infra", {
  reads: () => (infraPage() ? [pagePath()] : ciRunId() ? [runPath()] : [infraPath(), ...infraOwn().map((t) => t.path())]),
  keys: ["/api/infra", "/api/infra/machine", "/api/infra/pool", "/api/builds", "/api/pipelines", "/api/tests", "/api/tests/cases", "/api/jobs"],
  got(p) {
    if (p.key === "/api/infra") infraTake(p, infraPath(), ist);
    else if (p.key === "/api/infra/machine" || p.key === "/api/infra/pool") { const want = pagePath(); if (want && queryKey(want) === p.key) infraTake(p, want, pgst); }
    else if (p.key === "/api/builds" && ciRunId()) runGot(p).catch((e) => (globalThis.reportError || console.error)(e));
    else for (const t of [bld, pip, tst, cas, jst]) if (queryKey(t.api) === p.key && (p.path === t.path() || p.errPath === t.path())) t.take(p);
  },
  draw() { renderInfra(); for (const t of infraOwn()) if (t !== cas) t.render(); },
  kinds: { builds: ["/api/builds", "/api/pipelines", "/api/tests"], pipelines: ["/api/pipelines"] },
  ms: INFRA_REFRESH_MS,
  every: (k) => INFRA_TIMED.has(k),
});

TABS.infra = {
  ...infraQ,
  // Another page, run or job drops what was read for the last, then the show draws what is kept.
  show() {
    const page = infraPage() ? st.page : "";
    if (page !== pgst.page) Object.assign(pgst, { page, data: null, err: null });
    showRunPage();
    showJobs();
    return infraQ.show();
  },
  // A strip pick (app.js innerGo) shows that inner tab's own reads.
  inner: () => infraQ.show(),
};
