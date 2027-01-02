// Unit tests for the Infra tab (.local/src/agent-web/static/infra.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. Red now, Red fixes and health are Alerts'
// (alerts.test.mjs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

// A display::Shown as the page sends it.
const sh = (text) => ({ role: "note", text });

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const doc = { getElementById: () => el(), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el() };
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  // Infra's show reads /api/pipelines too (ci.js), whose table the page draws: an empty one.
  fetch: async (url) => ({ ok: true, status: 200, headers: { get: () => "application/json" },
    json: async () => (url.startsWith("/api/pipelines") ? { red: 0, page: [{ id: "pipelines", parts: [{ kind: "table", pre: "l", id: "pip", cols: [], rows: [], view: { q: "", state: "", total: 0, shown: 0, states: [], columns: [], facets: [] } }] }] } : {}) }),
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "select.js", "infra.js", "jobs.js", "ci.js", "page.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const ist = run("ist");

// One shared-table read (hub_core::table Summary) and its rows, as a described table's view.
const col = (key) => ({ key, sort: "", next_sort: key, next_dir: "desc" });
const tbl = (rows, keys) => ({ table: { q: "", state: "", sort: "", dir: "", total: rows.length, shown: rows.length, states: [{ name: "all", n: rows.length }], columns: keys.map(col), facets: [] }, rows });
// Local Unity's count (hub_core::jobs::unity_failed_line) as /api/infra sends it under ci.local.
const LOCAL_OK = { says: { role: "note", text: "Local Unity: 0 failed in 24h" }, n: 0, level: "ok", href: "#infra/jobs?q=source%3Aunity%20result%3Afail" };
// A table of the page hub_core::infra::page describes, as /api/infra sends it under page: its head,
// its view (the shared table's summary), its columns and its rows of cells.
const pcol = (key, name = key, num = false) => ({ key, name, num, cap: 0, drop: 0 });
const ptable = (pre, name, cols, rows, o = {}) => ({
  kind: "table", pre, id: `infra-${pre}`, hint: "search", head: { name: sh(name), count: String(rows.length), tone: "plain" },
  view: tbl(rows, cols.map((c) => c.key)).table, cols, rows, empty: sh(`No ${name.toLowerCase()} reports.`), ...o,
});
// The Waiting table (hub_core::infra::page queued_table): a waiting job's cells, red when stuck, its
// can-run-on words as hub-core words them.
const QCOLS = [pcol("job"), pcol("pool"), pcol("ref"), pcol("n", "n", true), pcol("wait", "wait", true), pcol("needs"), { ...pcol("can", "can run on"), flex: 14 }, pcol("starts")];
const qrow = (q) => {
  const tone = q.stuck ? "bad" : "plain";
  const can = q.can.length ? q.can.map((f) => `${f.host} (${f.state})`).join(", ") : q.needs.length ? (q.hosted ? "GitHub" : "nobody") : "-";
  return { cells: [{ v: q.job, tone }, { v: q.pool }, { v: q.ref || "" }, { v: String(q.n) }, { v: String(q.wait) }, { v: q.needs.join(", ") }, { v: can, tone }, { v: "-" }] };
};
// Its head's count: workflows, then the jobs in them (hub_core::infra::page waiting_count).
const qcount = (queue) => {
  const jobs = queue.reduce((a, q) => a + q.n, 0), s = (n, w) => `${n} ${w}${n === 1 ? "" : "s"}`;
  return queue.length ? `${s(queue.length, "workflow")}, ${s(jobs, "job")}` : "0";
};
const waitingPart = (queue) => ptable("w", "Waiting for a runner", QCOLS, queue.map(qrow), { empty: sh("Nothing waiting."), head: { name: sh("Waiting for a runner"), count: qcount(queue), tone: "plain" } });
const line = (...runs) => ({ kind: "line", runs });
// A machine page's Running list (hub_core's columns): the runners' columns but its host.
const RUN_KEYS = ["slot", "state", "pool", "ran", "usual", "job", "ref"];
// A figure tile as hub_core::view::Tile::figure serializes it: a tone only when judged.
const fig = (label, value, tone, sub, href) => ({ label: sh(label), value: sh(value), hue: "c-other", ...(tone ? { tone } : {}), sub: sub ? [{ text: sh(sub), tone: "dim" }] : [], ...(href ? { href } : {}) });
// Local Unity (hub_core::infra::page `local`): one tile, the count's CountLine::tile, a dash when
// the ledger was not read.
const LOCAL_HREF = "#infra/jobs?q=source%3Aunity%20result%3Afail";
const localPart = (l) => ({ id: "local", parts: [{ kind: "tiles", tiles: [l ? fig("Local Unity", String(l.n), l.n ? "bad" : "ok", "failed in 24h", l.href) : { ...fig("Local Unity", "-", "warn", "", LOCAL_HREF), sub: [{ text: sh("not read"), tone: "warn" }] }] }] });
// The CI runners section (hub_core::infra::page ci.rs): its head, the failed-24h tile, a red line
// per job nobody can take, and the runners table in the `e` fold under their count, a late run marked.
const RCOLS = ["host", "slot", "state", "pool", "ran", "usual", "job", "ref"].map((k) => pcol(k, k, k === "ran" || k === "usual"));
const rrow = (r) => ({ cells: [{ v: r.host, href: `#infra/machines/${r.host}` }, { v: r.slot }, { v: r.state }, { v: r.pool, tone: "dim" }, { v: r.late ? "1h56m!" : "1m", tone: r.late ? "warn" : "plain" }, { v: "10m", tone: "dim" }, { v: r.job }, { v: `${r.repo}#${r.pr}`, tone: "dim" }] });
const ciSection = (c) => ({
  id: "ci", head: { name: sh("CI runners"), tone: c.red.length ? "bad" : c.failed ? "warn" : "plain", says: sh(`${c.busy} running, ${c.queued} queued`) },
  parts: [
    ...(c.failed ? [{ kind: "tiles", tiles: [fig("failed 24h", String(c.failed), "warn", "", "#infra/runs?bs=red")] }] : []),
    ...c.red.map((r) => line({ text: r, tone: "bad" })),
    c.rows.length
      ? { kind: "fold", fold: { key: "ci-pods", hotkey: "e" }, name: sh(`${c.rows.length} jobs running, one per pod`), parts: [ptable("r", "Runners", RCOLS, c.rows.map(rrow), { hint: "search, or host:razer-laptop pool:unity" })] }
      : line({ text: sh("No runner is running a job."), tone: "dim" }),
  ],
});
// The Infra page's sections: the Machines tab's tiles and machines table, the job kinds, and the
// Runners tab's CI runners and waiting table.
const pageOf = (tiles = [], machines = [], pools = [], c = { rows: [], queue: [], red: [] }) => [
  { id: "machines", parts: [{ kind: "tiles", tiles }, ptable("m", "Machines", [pcol("machine"), pcol("state")], machines)] },
  { id: "pools", parts: [ptable("p", "Job kinds", [pcol("pool", "kind"), pcol("waiting", "waiting", true)], pools)] },
  ciSection(c),
  { id: "waiting", parts: [waitingPart(c.queue)] },
  localPart(c.local),
];
const pageFor = (c) => pageOf([], [], [], c);
// Runners' three sections as drawInfra stacks them.
const section = (c) => {
  ist.data = { ok: true, page: pageFor(c) };
  run("viewTables(ist.data.page).forEach((x) => infraPageTable(x))");
  return run(`viewPage("infra", ist.data.page.filter((s) => ["ci", "waiting", "local"].includes(s.id)), ist.open) + doneTodayFold(${JSON.stringify({ day: { read: false }, ...c })})`);
};

test("the Runners inner tab lists no runs and no finished table: they are Runs and Pipelines (ci.js)", () => {
  Object.assign(ist, { open: {} });
  const h = section({ hosts: 0, slots: 0, busy: 0, queued: 0, oldest: 0, rows: [], queue: [], red: [], local: LOCAL_OK });
  assert.ok(!h.includes("Recent runs"), "the runs are ci.js's");
  assert.doesNotMatch(h, /Finished 24h|Failed, last 24h/, "the finished table is Pipelines', the failed list Runs' red chip");
  assert.doesNotMatch(h, /releases\/builds/, "no link to the retired Releases Builds section");
  assert.match(h, /<div id="sec-local"><div class="kb-tiles roomy"><a class="kb-tile" href="#infra\/jobs[^"]*" title="[^"]*" data-tone="ok"><span class="tl">Local Unity<\/span><span class="tv">0<\/span>/, "none failed: a green 0 tile");
});

test("Runners' head draws the served failed-24h tile as a link to Runs' red runs", () => {
  Object.assign(ist, { open: {} });
  const c = { hosts: 1, slots: 1, busy: 0, queued: 0, oldest: 0, rows: [], queue: [], red: [], local: LOCAL_OK };
  assert.match(section({ ...c, failed: 2 }), /<h2 class="sec warn" id="sec-ci">CI runners<\/h2><div class="cline[^"]*">[^<]*<\/div><div class="kb-tiles roomy"><a class="kb-tile" href="#infra\/runs\?bs=red" data-tone="warn"><span class="tl">failed 24h<\/span><span class="tv">2<\/span><\/a><\/div>/);
  assert.doesNotMatch(section(c), /failed 24h/, "no runs read: no tile");
  assert.match(section(c), /No runner is running a job\./);
});

test("Local Unity is hub_core's one tile linking to the Jobs view of its failures, and an unread ledger is a dash, never 0", () => {
  Object.assign(ist, { open: {} });
  const local = { says: { role: "note", text: "Local Unity: 3 failed in 24h" }, n: 3, level: "bad", href: LOCAL_HREF };
  const base = { hosts: 0, slots: 0, busy: 0, queued: 0, oldest: 0, rows: [], queue: [], red: [] };
  const h = section({ ...base, local });
  assert.match(h, /<div id="sec-local"><div class="kb-tiles roomy"><a class="kb-tile" href="#infra\/jobs\?q=source%3Aunity%20result%3Afail" title="[^"]*" data-tone="bad"><span class="tl">Local Unity<\/span><span class="tv">3<\/span>/);
  assert.match(h, /failed in 24h/);
  assert.doesNotMatch(h, /id="sec-local">Local Unity|<div class="cline"><a class="bad"/, "no hand-drawn head or count line beside the tile");
  assert.doesNotMatch(h, /feat\/yard|<td class="bad">failure/, "no table of failed gates here: the ledger's rows are Jobs'");
  const unread = section({ ...base, local: undefined });
  assert.match(unread, /data-tone="warn"><span class="tl">Local Unity<\/span><span class="tv">-<\/span>/);
  assert.doesNotMatch(unread, /0 failed/);
});

const slot = (o) => ({ host: "razer", slot: "1", state: "busy", pool: "unity", job: "PlayMode", repo: "unity", pr: "412", branch: "feat", ran: 7000, usual: 600, late: true, note: "", ...o });
const queued = (o) => ({ job: "HD tests", pool: "unity", repo: "unity", pr: "", branch: "main", n: 1, wait: 900, needs: ["unity-full", "hd-library"], can: [], missing: ["hd-library"], stuck: true, ...o });
const ci = { hosts: 2, slots: 3, busy: 1, queued: 1, oldest: 900, local: LOCAL_OK, rows: [slot({}), slot({ slot: "2", job: "Tests", late: false, ran: 60 }), slot({ host: "mini", late: false, ran: 30, usual: null })], queue: [queued({})], red: [sh("HD tests (unity) needs [unity-full, hd-library]: no online runner holds hd-library")], day: { runs: 12, pass: 0.75, failed_main: 1, failed_branch: 2, cancelled: 1, cancelled_share: 1 / 12, local: 4, local_pass: 0.5, read: true } };

test("CI runners: a job nobody can take is a red line naming the missing label, and the runners fold shut under their count", () => {
  Object.assign(ist, { open: {} });
  const h = section(ci);
  assert.match(h, /<h2 class="sec bad" id="sec-ci">CI runners<\/h2>/, "a job nobody can take hues the head red");
  assert.match(h, /HD tests \(unity\) needs \[unity-full, hd-library\]: no online runner holds hd-library/);
  assert.match(h, /3 jobs running, one per pod/);
  assert.doesNotMatch(h, /<details[^>]*data-k="ci-pods"[^>]*open/, "the runners start folded, as the TUI's e fold does");
  // Opened, the runners are the shared table under their own keys, a late run marked.
  Object.assign(ist, { open: { "ci-pods": true } });
  const o = section(ci);
  assert.match(o, /<div data-tbl="r">/);
  assert.match(o, /1h56m!/);
  assert.ok(!/<td class="(bad|muted)">(off|idle)<\/td>/.test(h), "a runner with no job has no row");
  assert.match(h, /<td class="bad">HD tests<\/td>/, "a stuck queued job is red");
  assert.match(h, /<td class="wrap bad">nobody<\/td>/);
});

test("CI runners: a GitHub-hosted job waits on GitHub, not on nobody", () => {
  Object.assign(ist, { open: {} });
  const job = { pool: "personal", hosted: true, needs: ["ubuntu-24.04"], missing: [], stuck: false };
  const h = section({ ...ci, red: [], queue: [queued(job)] });
  assert.ok(!h.includes(">RED<"), "no red row");
  assert.match(h, /<td class="wrap">GitHub<\/td>/);
  assert.ok(!h.includes(">nobody<"));
  // Negative control: the same kind and labels off GitHub's runners is nobody's.
  const own = section({ ...ci, red: [], queue: [queued({ ...job, hosted: false })] });
  assert.match(own, /<td class="wrap">nobody<\/td>/);
});

test("CI runners: a queued job some host can take names it, and is not red", () => {
  Object.assign(ist, { open: {} });
  const h = section({ ...ci, red: [], queue: [queued({ can: [{ host: "razer", state: "idle" }], missing: [], stuck: false })] });
  assert.ok(!h.includes(">RED<"), "no red row");
  assert.match(h, /razer \(idle\)/);
});

// The page's elements by id, kept, so a test can read back what renderInfra painted.
const els = {};
const page = (id) => (els[id] ||= Object.assign(el(), { id, dataset: {}, innerHTML: "" }));

test("Infra's strip leads the page with nothing pinned above it; each section joins its inner tab", () => {
  doc.getElementById = page;
  Object.assign(ist, { open: {} });
  const instant = { cc: [] };
  ist.data = { ok: true, at: Date.now() / 1e3, instant, kpis: [], down: [], ci: { ...ci }, page: pageFor(ci) };
  run(`st.tab = "infra"; st.arg = "machines"; renderInfra()`);
  const main = els["infra-main"].innerHTML;
  const at = (s) => main.indexOf(s);
  assert.ok(main.startsWith('<div class="seg fseg istrip kb-scroll" role="tablist">'), main);
  for (const gone of ['id="sec-red"', 'id="sec-fixes"', 'id="sec-health"', 'data-itab="reds"']) assert.equal(at(gone), -1, `${gone} moved to Alerts`);
  // The count: the red CI line on Runners; none on Machines or Jobs.
  assert.match(main, /data-itab="runners" [^>]*>CI runners <span class="pill warn">1<\/span>/);
  assert.match(main, /data-itab="runs" [^>]*>Runs<\/button><button [^>]*data-itab="pipelines" [^>]*>Pipelines<\/button><button [^>]*data-itab="tests" [^>]*>Tests<\/button><button [^>]*data-itab="jobs"/, "the strip's order");
  assert.match(main, /data-itab="machines" class="on" [^>]*>Machines<\/button>/);
  assert.match(main, /data-itab="jobs" [^>]*>Jobs<\/button>/);
  // The open inner tab shows; another one's sections are in the page, hidden.
  assert.match(main, /<div data-in="machines"><div id="sec-machines"><div class="kb-tiles roomy">[\s\S]*<h3 class="sec">Machines <span class="n">0<\/span><\/h3>/);
  assert.match(main, /<div data-in="runners" hidden><h2 class="sec bad" id="sec-ci">CI runners<\/h2>/);
  assert.match(main, /<div data-in="runners" hidden><div id="sec-waiting"><h3 class="sec">Waiting for a runner <span class="n">1 workflow, 1 job<\/span>/, "the head counts workflows and the jobs in them");
  assert.match(main, /<div data-in="runners" hidden><div id="sec-local"><div class="kb-tiles/);
  // The old Governor and Cloud sections are Machines now (layout::MOVED); Job kinds join Machines.
  for (const gone of ['id="sec-governor"', 'id="sec-cloud"']) assert.equal(at(gone), -1, `${gone} folded into Machines`);
  assert.match(main, /<div data-in="machines"><div id="sec-pools"><h3 class="sec">Job kinds <span class="n">0<\/span><\/h3>/);
  // Jobs is its own element (jobs.js paints it): it joins the Jobs group and hides here.
  assert.equal(els.jobs.dataset.in, "jobs");
  assert.equal(els.jobs.hidden, true);
  run(`st.arg = "jobs"; renderInfra()`);
  assert.equal(els.jobs.hidden, false);
  // "CI runs finished today" starts open like every section; a fold the reader closed stays closed.
  // Runs, Pipelines and Tests are ci.js's elements, each in its own group.
  for (const [id, inner] of [["ci-runs", "runs"], ["ci-pipelines", "pipelines"], ["ci-tests", "tests"]]) assert.equal(els[id].dataset.in, inner, id);
  run(`st.arg = "runners"; renderInfra()`);
  assert.match(els["infra-main"].innerHTML, /data-k="ci-more" open><summary><h3 class="sec">CI runs finished today<\/h3><\/summary>/, "the fold's summary is its head alone");
  assert.match(els["infra-main"].innerHTML, /75% pass, 8% cancelled/, "the pass rate leaves a cancel out, so the card shows the cancelled share beside it");
  ist.open["ci-more"] = false;
  run(`renderInfra()`);
  assert.match(els["infra-main"].innerHTML, /data-k="ci-more"><summary/);
  ist.open = {};
});

test("the strip leads Infra on the loading, failed-read and Prometheus-down paths too", () => {
  doc.getElementById = page;
  const lead = (st) => {
    Object.assign(ist, { open: {}, ...st });
    run(`st.tab = "infra"; st.arg = ""; renderInfra()`);
    return els["infra-main"].innerHTML;
  };
  for (const [name, state] of [["loading", { data: null, err: null }], ["read failed", { data: null, err: "fetch failed" }], ["prometheus down", { data: { ok: false, error: { role: "note", text: "no answer" } }, err: null }]]) {
    assert.ok(lead(state).startsWith('<div class="seg fseg istrip kb-scroll" role="tablist">'), name);
  }
  assert.match(lead({ data: null, err: "fetch failed" }), /role="tablist">[\s\S]*fetch failed/, "the error under the strip");
  ist.data = null; ist.err = null;
});

test("a failed Prometheus read still draws the strip, so Jobs stays reachable", () => {
  ist.data = { ok: false, error: { role: "note", text: "no answer" } };
  run(`st.arg = ""; renderInfra()`);
  const main = els["infra-main"].innerHTML;
  assert.match(main, /no answer/);
  assert.match(main, /role="tablist"/);
});

// hub_core::infra::page::providers_section via agent-web infra.rs providers_doc: problems first,
// each cell in its verdict's tone, a tile per provider not ok and one for the ok rest over the
// table; with no rows its says lines are the whole answer.
const pcell = (v, tone, href) => ({ v, tone, ...(href ? { href } : {}) });
const PROV_COLS = [pcol("provider"), pcol("state"), { ...pcol("incident"), flex: 12 }];
const PROV_ROWS = [
  { cells: [pcell("GitHub", "bad", "https://www.githubstatus.com"), pcell("incident", "bad"), pcell("Actions down (critical)", "bad", "https://stspg.io/x")] },
  { cells: [pcell("Claude", "plain", "https://status.claude.com"), pcell("ok", "plain"), pcell("-", "plain")] },
];
const PROV_TILES = [fig("GitHub", "incident", "bad", "Actions down (critical)", "https://stspg.io/x"), fig("ok", "1", "ok", "Claude")];
const providers = ({ level = "bad", count = "1", says = ["GitHub: Actions down (critical)"], rows = PROV_ROWS, tiles = PROV_TILES } = {}) => {
  const tone = { ok: "plain" }[level] || level;
  const table = ptable("v", "", PROV_COLS, rows, { head: undefined, hint: "search, or state:incident", empty: sh("No provider matches.") });
  const head = { name: { role: "title", text: "Providers" }, tone, ...(count ? { count } : {}) };
  return { level, page: [{ id: "providers", head, parts: rows.length ? [{ kind: "tiles", tiles }, table] : says.map((x) => ({ kind: "line", runs: [{ text: sh(x), tone }] })) }] };
};

test("Providers names the open incident in red, flags its inner tab, and draws on the Prometheus-down path too", () => {
  doc.getElementById = page;
  Object.assign(ist, { open: {} });
  ist.data = { ok: true, at: Date.now() / 1e3, instant: { cc: [] }, kpis: [], down: [], ci: { ...ci }, page: pageFor(ci), providers: providers() };
  run(`st.tab = "infra"; st.arg = "providers"; renderInfra()`);
  const main = els["infra-main"].innerHTML;
  assert.match(main, /data-itab="providers" class="on" [^>]*>Providers <span class="pill warn">1<\/span>/, "the flag on its inner tab");
  assert.match(main, /<div data-in="providers"><h2 class="sec bad" id="sec-providers">Providers <span class="n">1<\/span><\/h2><div class="kb-tiles roomy"><a class="kb-tile" href="https:\/\/stspg.io\/x" title="Actions down \(critical\)" data-tone="bad"><span class="tl">GitHub<\/span><span class="tv">incident<\/span><span class="ts1"><span class="muted">Actions down \(critical\)<\/span><\/span><\/a>/);
  assert.match(main, /<td class="bad"><a href="https:\/\/www.githubstatus.com"[^>]*>GitHub<\/a><\/td><td class="bad">incident<\/td><td class="wrap bad"><a href="https:\/\/stspg.io\/x"/);
  assert.match(main, /<td>ok<\/td><td class="wrap">-<\/td>/, "an ok provider is plain and a dash");
  ist.data = { ok: false, error: { role: "note", text: "no answer" }, providers: providers() };
  run(`renderInfra()`);
  assert.match(els["infra-main"].innerHTML, /no answer[\s\S]*id="sec-providers"/, "Providers does not read Prometheus");
  ist.data = null;
});

test("all clear is no flag and no line; an unread answer is amber and never all clear", () => {
  doc.getElementById = page;
  const clear = providers({ level: "ok", count: null, says: [], rows: [PROV_ROWS[1]], tiles: [PROV_TILES[1]] });
  ist.data = { ok: true, at: Date.now() / 1e3, instant: { cc: [] }, kpis: [], down: [], ci: { ...ci }, page: pageFor(ci), providers: clear };
  run(`st.tab = "infra"; st.arg = "providers"; renderInfra()`);
  let main = els["infra-main"].innerHTML;
  assert.match(main, /data-itab="providers" class="on" [^>]*>Providers<\/button>/);
  // The ok tile, then its table: a shared one, with its own bar under its v keys.
  assert.match(main, /<h2 class="sec" id="sec-providers">Providers<\/h2><div class="kb-tiles roomy"><div class="kb-tile" data-tone="ok"><span class="tl">ok<\/span><span class="tv">1<\/span>[\s\S]*?<div id="infra-v-stale"><\/div><div data-tbl="v">[\s\S]*?<input id="infra-v-q"/);
  ist.data.providers = providers({ level: "warn", count: null, says: ["provider-status not read: provider-status exited 127"], rows: [] });
  run(`renderInfra()`);
  main = els["infra-main"].innerHTML;
  assert.match(main, /Providers <span class="pill warn">1<\/span>/, "an unread answer flags the tab");
  assert.match(main, /<h2 class="sec warn" id="sec-providers">Providers<\/h2><div class="cline cbody"><span class="warn">provider-status not read: provider-status exited 127<\/span><\/div><\/div>/, "the line alone, no table");
  ist.data = null;
});

test("old Infra links open the inner tab holding their section", () => {
  const r = (h) => { const x = ctx.route(h); return [x.tab, x.arg, x.section]; };
  assert.deepEqual(r("#infra"), ["infra", "", undefined]);
  // The retired CI inner tab is Runners, at its head; Runs, Pipelines and Tests are inner tabs.
  assert.deepEqual(r("#infra/ci"), ["infra", "runners", "ci"]);
  assert.deepEqual(r("#infra/runners"), ["infra", "runners", undefined]);
  assert.deepEqual(r("#infra/pipelines"), ["infra", "pipelines", undefined]);
  assert.deepEqual(r("#infra/local"), ["infra", "runners", "local"]);
  // The old Governor section is plain Machines, the old Cloud one Machines under its chip (layout::MOVED).
  assert.deepEqual(r("#infra/governor"), ["infra", "machines", "machines"]);
  assert.ok(!ctx.route("#infra/governor").query, "no governed chip is left to open");
  assert.equal(ctx.route("#infra/cloud").query, "ms=cloud");
  assert.deepEqual(r("#infra/jobs"), ["infra", "jobs", undefined]);
  // Red now, Red fixes (and the Reds inner tab) and health moved to Alerts (layout::MOVED), each
  // on the Alerts inner tab holding it; health opens with Firing.
  assert.deepEqual(r("#infra/reds"), ["alerts", "fixes", "fixes"]);
  assert.deepEqual(r("#infra/fixes"), ["alerts", "fixes", "fixes"]);
  assert.deepEqual(r("#infra/red"), ["alerts", "firing", "firing"]);
  assert.deepEqual(r("#infra/health"), ["alerts", "firing", "health"]);
  // The retired #ci, #machines and #jobs tabs (layout::section) land on their inner tab too.
  assert.deepEqual(r("#ci"), ["infra", "runners", "ci"]);
  assert.deepEqual(r("#machines"), ["infra", "machines", "machines"]);
  assert.deepEqual(r("#jobs"), ["infra", "jobs", "jobs"]);
});

test("a record's page inside an inner tab keeps its id: the route opens the inner tab, the URL keeps the page", () => {
  const r = (h) => { const x = ctx.route(h); return [x.tab, x.arg, x.page]; };
  assert.deepEqual(r("#infra/machines/razer-laptop"), ["infra", "machines", "machines/razer-laptop"]);
  assert.deepEqual(r("#infra/pools/unity"), ["infra", "machines", "pools/unity"], "a pool's page is on Machines");
  assert.deepEqual(r("#infra/runs/4412"), ["infra", "runs", "runs/4412"]);
  assert.deepEqual(r("#infra/ci/4412"), ["infra", "runs", "ci/4412"], "the retired run URL still opens the run, on Runs");
  assert.deepEqual(r("#infra/jobs/agentctl-dream"), ["infra", "jobs", "jobs/agentctl-dream"]);
  assert.deepEqual(r("#infra/machines"), ["infra", "machines", undefined], "no id: the inner tab alone");
  assert.deepEqual(r("#infra/machines/a%2Fb"), ["infra", "machines", "machines/a/b"], "an id keeps its slash");
  assert.deepEqual(r("#infra/constructor/x"), ["infra", "", undefined], "an inherited name is not a page word: an unknown inner tab, as before");
  const urls = [];
  ctx.history = { replaceState: (_s, _t, u) => urls.push(u) };
  for (const h of ["#infra/machines/razer-laptop", "#infra/machines/a%2Fb"]) {
    const x = ctx.route(h);
    run(`st.tab = "infra"; st.views.infra = ""; st.arg = ${JSON.stringify(x.arg)}; st.page = ${JSON.stringify(x.page)}; showUrl()`);
    assert.equal(urls.at(-1), h, "the URL a page shows is the one that opened it");
  }
  run(`innerGo("infra", "runs")`);
  assert.equal(urls.at(-1), "#infra/runs", "another inner tab leaves the page");
  delete ctx.history;
});

// A machine page as GET /api/infra/machine sends it (hub_core::machine_page plus its `page`,
// machine_page_of): its lists as described tables under their h keys, the few fields each test reads.
const said = (id, name, says) => ({ id, parts: [{ kind: "table", pre: "", id: "", hint: "", head: { name: sh(name), tone: "warn", says: sh(says) }, cols: [], rows: [] }] });
const plist = (id, pre, name, cols, rows, empty, o = {}) => ({ id, parts: [ptable(pre, name, cols, rows, { empty: sh(empty), ...o })] });
const machineSections = (o = {}) => [
  o.devices || said("devices", "Sensors", "not read"),
  o.slots || plist("slots", "hs", "Slots", [pcol("slot"), { ...pcol("now"), pill: true }, pcol("job")], [], "No runner and no core reading."),
  o.running || plist("running", "hr", "Running", [pcol("job"), pcol("pool")], [], "No CI job runs here."),
  ...(o.live || []),
  plist("down", "hw", "Downtime", [pcol("from"), pcol("cause")], [], "No downtime record in the window. One is written once a downtime ends."),
  plist("recent", "hj", "Recent CI jobs", [pcol("job"), { ...pcol("conclusion"), pill: true }], [], "No CI job in the archive ran there."),
  o.alerts || plist("alerts", "hl", "Alerts", [{ ...pcol("sev"), pill: true }, pcol("what"), { ...pcol("state"), pill: true }], [], "Nothing firing names it."),
];
const machinePage = ({ lists = {}, ...o } = {}) => ({
  host: "aws-burst-1", at: 1700000000, head: { role: "sub", text: "aws-burst-1, cloud, no data" }, errors: [],
  parts: [{ label: "Now", text: sh("no reading: Prometheus has no node exporter series for it"), link: null, warn: true },
    { label: "Grafana", text: sh("its fleet board"), link: "https://g.example/d/kb-fleet?var-host=aws-burst-1", warn: false }],
  machine: {}, cores: null, history: null, ...o, page: machineSections(lists),
});
// The page `page` opens (INFRA_PAGES), drawn from the read `d` and the error `err`.
const drawPage = (page, d, err) => {
  run(`st.tab = "infra"; st.page = ${JSON.stringify(page)}`);
  Object.assign(run("pgst"), { page, data: d, err: err || null });
  return run("infraPageHtml()");
};

test("a machine page for a name no machine has says so, from the server's 404", () => {
  const h = drawPage("machines/nope", null, "Could not read infra (HTTP 404): no machine named nope. Retry, or check the agent-web log.");
  assert.match(h, /<div class="kb-card err">[^<]*no machine named nope/);
  assert.match(h, /href="#infra\/machines">All machines<\/a>/);
});

test("a state column is a pill in its cell's hue (rule 4); no word is an empty cell, a dash stays a dash", () => {
  const alerts = plist("alerts", "hl", "Alerts", [{ ...pcol("sev"), pill: true }, pcol("what"), { ...pcol("state"), pill: true }],
    [{ cells: [{ v: "critical", tone: "bad" }, { v: "disk full" }, { v: "firing", tone: "warn" }] }, { cells: [{ v: "-" }, { v: "x" }, { v: "" }] }], "Nothing firing names it.");
  const h = drawPage("machines/aws-burst-1", machinePage({ lists: { alerts } }));
  assert.match(h, /<td><span class="cchip state bad">Critical<\/span><\/td><td>disk full<\/td><td><span class="cchip state warn">Firing<\/span><\/td>/);
  assert.match(h, /<td>-<\/td><td>x<\/td><td><\/td>/);
});

test("a machine page with no reading says why, in amber", () => {
  const h = drawPage("machines/aws-burst-1", machinePage());
  assert.match(h, /<span class="pgv capwarn">no reading: Prometheus has no node exporter series for it<\/span>/);
  assert.match(h, /href="https:\/\/g\.example\/d\/kb-fleet\?var-host=aws-burst-1" target="_blank"/);
  assert.match(h, /<h3 class="sec warn">Sensors<\/h3><div class="cline cbody">not read<\/div>/, "a part not read is its head and why, never an empty list");
  assert.match(h, /No runner and no core reading\./);
  assert.match(h, /Nothing firing names it\./);
  assert.match(h, /<h3 class="sec warn">7 days<\/h3><div class="empty">not read\.<\/div>/);
});

test("each machine page list is hub_core's table under its own view keys, in its order, read with the page", async () => {
  const running = plist("running", "hr", "Running", [pcol("job"), pcol("pool")], [{ cells: [{ v: "Tests" }, { v: "unity", href: "#infra/pools/unity" }] }], "No CI job runs here.");
  const pods = plist("pods", "hp", "Pods", [pcol("pod")], [{ cells: [{ v: "p-1" }] }], "No Kubernetes pod runs here.", { head: { name: sh("Pods"), count: "1 of 3", tone: "plain" } });
  const services = { id: "inventory", parts: [{ kind: "table", pre: "", id: "", hint: "", head: { name: sh("Services"), count: "2", tone: "plain" }, cols: [], rows: [] },
    { kind: "field", label: "running", runs: [{ text: sh("nfs-server tailscaled") }] }] };
  const hours = [{ at: 1700000000, cpu: 0.5, pools: { unity: 6 }, seen: 1, temp: 97 }, { at: 1700003600, cpu: null, pools: {}, seen: 0, temp: null }];
  const d = machinePage({ host: "ws", cores: 24, history: { step: 120, readings: 1, hours, down: [] }, lists: { running, live: [pods, services] } });
  const h = drawPage("machines/ws", d);
  for (const [name, pre] of [["running", "hr"], ["pods", "hp"]]) {
    assert.equal(run(`MACHINE_TABLES.${name}`), pre);
    assert.match(h, new RegExp(`<div data-tbl="${pre}"><div id="infra-${pre}-tiles">[\\s\\S]*?<input id="infra-${pre}-q"`), `${name} has its own bar`);
  }
  assert.match(h, /<td><a href="#infra\/pools\/unity">unity<\/a><\/td>/, "a linked cell is its record's link");
  assert.match(h, /Pods <span class="n">1 of 3<\/span>/, "the count is hub-core's");
  assert.match(h, /Services <span class="n">2<\/span><\/h3>[\s\S]*?running[\s\S]*?nfs-server tailscaled/, "a head-only list draws its head and its field line");
  const at = (re) => h.search(re);
  assert.ok(at(/>Running </) < at(/>7 days </) && at(/>7 days </) < at(/>Downtime </) && at(/>Downtime </) < at(/>Recent CI jobs </), "the 7 days head the downtime under them, before the recent jobs");
  assert.match(h, /data-tip="[^"]*no data"/, "an hour with no sample says so");
  assert.match(h, /data-tip="[^"]*hottest 97C"/);
  assert.deepEqual(JSON.parse(JSON.stringify(run("infraTabs().map((t) => t.id)"))), ["infra-hs", "infra-hr", "infra-hp", "infra-hw", "infra-hj", "infra-hl"], "the tab's repaint reaches each list's own tblTab");
  const fetch0 = ctx.fetch, asked = [];
  try {
    run(`st.tab = "infra"; st.views.infra = "mq=up&hrq=pool%3Aunity&hppg=2&omq=x"; Object.assign(pgst, { page: "machines/ws", data: null, err: null }); st.page = "machines/ws"`);
    ctx.fetch = async (path) => { asked.push(path); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => machinePage() }; };
    await run("TABS.infra.read()");
    assert.deepEqual(asked, ["/api/infra/machine?host=ws&hrq=pool%3Aunity&hppg=2"], "the page's own list keys ride along, not the tab's or the pool page's");
  } finally {
    ctx.fetch = fetch0;
    run(`st.views.infra = ""; Object.assign(pgst, { page: "", data: null, err: null }); st.page = ""`);
  }
});

test("a failed refresh keeps the page on screen and says so", () => {
  const h = drawPage("machines/aws-burst-1", machinePage(), "Could not read infra (HTTP 502)");
  assert.match(h, /<div class="kb-card err">Last read kept, not read again: Could not read infra \(HTTP 502\)/);
  assert.match(h, /Sensors/, "the page is still drawn");
});

// A pool page as GET /api/infra/pool sends it (hub_core::pool_page plus its `page`, pool_page_of):
// its machines and waiting jobs as described tables under the o keys.
const poolSections = (machines = [], waiting = []) => [
  { id: "machines", parts: [ptable("om", "Machines", [pcol("machine"), pcol("state"), pcol("running")], machines, { empty: sh("No machine runs its jobs now.") })] },
  { id: "waiting", parts: [ptable("ow", "Waiting", QCOLS, waiting.map(qrow), { empty: sh("Nothing waits for it."), head: { name: sh("Waiting"), count: qcount(waiting), tone: "plain" } })] },
];
const poolPage = (o = {}) => ({
  pool: "unity", at: 1700000000, head: { role: "sub", text: "unity, 1 running, 2 waiting" }, errors: [],
  parts: [{ label: "Waiting", text: sh("2 jobs, the oldest 15m; 1 no online runner can take"), link: null, warn: true },
    { label: "Grafana", text: sh("the CI runners board"), link: "https://g.example/d/kb-ci-runners", warn: false }],
  history: null, page: poolSections(), ...o,
});
const drawPool = (name, d, err) => drawPage("pools/" + name, d, err);

test("a pool page for a name no pool has says so, from the server's 404", () => {
  const h = drawPool("nope", null, "Could not read infra (HTTP 404): no pool named nope. Retry, or check the agent-web log.");
  assert.match(h, /<div class="kb-card err">[^<]*no pool named nope/);
  assert.match(h, /href="#infra\/machines">All pools<\/a>/);
});

test("a pool page draws its parts, its machines and waiting jobs with their links, and its 7 days", () => {
  const machines = [{ cells: [{ v: "workstation", href: "#infra/machines/workstation" }, { v: "up" }, { v: "unity x4" }] }];
  const waiting = [{ job: "Tests", pool: "unity", n: 2, wait: 900, needs: ["unity"], can: [], stuck: true }];
  const hours = [{ at: 1700000000, running: 1, waiting: 2 }, { at: 1700003600, running: null, waiting: null }];
  const h = drawPool("unity", poolPage({ page: poolSections(machines, waiting), history: { step: 120, readings: 30, hours } }));
  assert.match(h, /<span class="pgv capwarn">2 jobs, the oldest 15m; 1 no online runner can take<\/span>/);
  assert.match(h, /href="https:\/\/g\.example\/d\/kb-ci-runners" target="_blank"/);
  assert.match(h, /<a href="#infra\/machines\/workstation">workstation<\/a>/);
  assert.match(h, /<td class="bad">Tests<\/td>/, "a job no runner can take is red");
  assert.match(h, />nobody</);
  assert.match(h, /data-tip="[^"]*1\.0 running, 2 waiting at most"/);
  assert.match(h, /data-tip="[^"]*: no data"/, "an hour with no sample says so");
  assert.match(h, /<h3 class="sec">7 days <span class="n">30 readings<\/span><\/h3>/);
  assert.match(h, /<h3 class="sec">Machines <span class="n">1<\/span><\/h3>/);
  assert.match(h, /<h3 class="sec">Waiting <span class="n">1 workflow, 2 jobs<\/span><\/h3>/);
  assert.match(h, /<div data-tbl="om">[\s\S]*<div data-tbl="ow">/, "its machines and waiting are shared tables under their own o keys");
  assert.match(h, /<div class="bhead"><span>unity, 1 running, 2 waiting<\/span><a class="btn sm"/);
  assert.equal(run("MACHINE_TABLES.devices"), "hd");
  assert.deepEqual(JSON.parse(JSON.stringify(run("POOL_TABLES"))), { machines: "om", waiting: "ow" });
});

test("a failed pool refresh keeps the page on screen and says so", () => {
  const h = drawPool("unity", poolPage(), "Could not read infra (HTTP 502)");
  assert.match(h, /<div class="kb-card err">Last read kept, not read again: Could not read infra \(HTTP 502\)/);
  assert.match(h, /No machine runs its jobs now\./);
  assert.match(h, /Nothing waits for it\./);
});

test("each page reads its own API, a read that lands after another page opened is dropped, and a failed one keeps the last read", async () => {
  const fetch0 = ctx.fetch, asked = [];
  const answer = (body) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body });
  try {
    run(`st.tab = "infra"; st.views.infra = ""; st.page = "machines/a"; Object.assign(pgst, { page: "machines/a", data: null, err: null })`);
    // Machine a's answer comes back once pool b's page is open: pool b reads its own and shows it.
    ctx.fetch = async (path) => {
      asked.push(path);
      if (!path.startsWith("/api/infra/machine")) return answer(poolPage({ pool: "b" }));
      run(`st.page = "pools/b"; pgst.page = "pools/b"`);
      return answer(machinePage({ host: "a" }));
    };
    await run("TABS.infra.read()");
    // The read in flight is machine a's, which the open page no longer asks for: let it land.
    for (let i = 0; i < 4; i++) await new Promise((r) => setImmediate(r));
    await run("TABS.infra.settle()");
    assert.equal(run("pgst.data.pool"), "b", "machine a's read does not land on pool b's page");
    ctx.fetch = async () => ({ ok: false, status: 502, statusText: "Bad Gateway", text: async () => "" });
    await run("TABS.infra.refresh()");
    assert.equal(run("pgst.data.pool"), "b", "the last read stays up");
    assert.match(run("pgst.err"), /HTTP 502/);
    assert.deepEqual(asked, ["/api/infra/machine?host=a", "/api/infra/pool?name=b"]);
  } finally {
    ctx.fetch = fetch0;
    run(`Object.assign(pgst, { page: "", data: null, err: null }); st.page = ""`);
  }
});

test("a pool has one colour in the 7-day chart, set by its history", () => {
  const hours = [{ at: 1700000000, cpu: 0.9, pools: { alpha: 2, unity: 6 }, seen: 1 }];
  const d = machinePage({ cores: 24, machine: {},
    history: { step: 120, readings: 1, hours, down: [] } });
  const colors = run(`poolColors(${JSON.stringify(d)})`);
  assert.deepEqual(Object.keys(colors), ["alpha", "unity"]);
  assert.notEqual(colors.alpha, colors.unity);
  const h = drawPage("machines/workstation", d);
  assert.match(h, new RegExp(`<span class="chip sm" style="--c:${colors.unity.replace(/[()]/g, "\\$&")}">unity</span>`));
});

// tile() escapes the href it is given, as it is drawn into an attribute; a caller passes it raw.
test("a tile's href is escaped once, so a quote in it cannot open an attribute", () => {
  const h = run(`tile("L", "1", "var(--c1)", "", '#alerts" onmouseover="x')`);
  assert.doesNotMatch(h, /" onmouseover="/);
  assert.match(h, /href="#alerts&quot; onmouseover=&quot;x"/);
  const l = run(`tile("L", "1", "var(--c1)", "", "#a?x=1&y=2")`);
  assert.match(l, /href="#a\?x=1&amp;y=2"/, "escaped once, never twice");
});

// ar-5013: the pill is the heart's word and colour; warn domains, which never colour it, follow
// as a count naming them in its hover, so OK beside amber tiles says why.
test("the overall pill keeps the heart's verdict and counts the warn domains beside it", () => {
  const pill = (cc) => run(`overallPill(${JSON.stringify(cc)})`);
  const ok = pill({ "cc:overall_status": { "": 0 }, "cc:domain_status": { ci: 1, k3s: 1, prod: 0, platform: 0 } });
  assert.match(ok, /--c:var\(--b-done\)"[^>]*>overall ok<\/span>/, "a warn never colours the heart");
  assert.match(ok, /<span class="chip sm" style="--c:var\(--b-stalled\)" title="at warn: ci, k3s; Alerts&#39; health chips say why">2 warn<\/span>/);
  // negative control: no warn domain, no count; a red heart stays red with its warns beside it
  assert.doesNotMatch(pill({ "cc:overall_status": { "": 0 }, "cc:domain_status": { ci: 0 } }), /warn<\/span>/);
  const red = pill({ "cc:overall_status": { "": 2 }, "cc:domain_status": { platform: 2, ci: 1 } });
  assert.match(red, /--c:var\(--b-needs\)"[^>]*>overall red<\/span>.*title="at warn: ci;[^"]*">1 warn</);
  assert.match(pill({}), />overall no data</);
});

// ar-11132: three mechanisms each drew a tile row here (the kpis, Space's head, a table's states).
// The words, figures, hues and links are hub_core::infra::page's (tested there); page.js draws them.
test("Machines draws hub_core's page: one tile row, each table under its head, its states as chips", () => {
  const tile = (label, value, hue) => ({ label: sh(label), value: sh(value), hue, sub: [] });
  const host = { cells: [{ v: "razer", href: "#infra/machines/razer" }, { v: "up", tone: "plain" }] };
  const kind = { cells: [{ v: "unity", href: "#infra/pools/unity" }, { v: "3", tone: "warn" }] };
  const page = pageOf([tile("NODES", "13/14", "b-done"), tile("CORES", "54 of 236", "b-working")], [host], [kind]);
  page[0].parts[1].view.states = [{ name: "all", n: 1 }, { name: "no data", n: 0 }];
  ist.data = { ok: true, page };
  run(`viewTables(ist.data.page).forEach(infraPageTable)`);
  // The Machines inner tab's sections: CI runners' are their own tests'.
  const h = run(`viewPage("infra", ist.data.page.filter((s) => s.id === "machines" || s.id === "pools"), {})`);
  assert.equal(h.match(/kb-tiles/g).length, 1, "one tile row");
  assert.match(h, /--c:var\(--b-done\)"><span class="tl">NODES<\/span><span class="tv">13\/14</);
  assert.match(h, /--c:var\(--b-working\)"><span class="tl">CORES</, "a count with no verdict is blue");
  assert.match(h, /<div data-in="machines"[^>]*><div id="sec-machines">/);
  assert.match(h, /<h3 class="sec">Machines <span class="n">1<\/span><\/h3>/);
  assert.match(h, /<div data-in="machines"[^>]*><div id="sec-pools"><h3 class="sec">Job kinds <span class="n">1<\/span><\/h3>/);
  assert.match(h, /<div class="seg fseg kb-scroll">.*no data <span class="n">0<\/span>/, "the states are a chip row");
  assert.equal(h.match(/class="kb-tile"/g).length, 2, "the headline's two are the only tiles: no table's states draw as tiles");
  assert.match(h, /<a href="#infra\/machines\/razer">razer<\/a>/, "a linked cell is its record's link");
  assert.match(h, /<td class="n warn">3<\/td>/, "a cell's tone is its class");
  // The tab's repaint and bar events reach each page table's own tblTab.
  assert.equal(run("infraPageTabs(ist.data.page).map((t) => t.id).join()"), "infra-m,infra-p,infra-w");
});

test("a page table's sort menu offers only the columns it draws, each by its header", () => {
  const t = ptable("sp", "Space", [pcol("machine"), pcol("c2", "ci", true)], []);
  t.view.columns = ["machine", "c1", "c2"].map(col);
  const v = run(`viewSummary(${JSON.stringify(t)})`);
  assert.equal(JSON.stringify(v.columns.map((c) => [c.key, c.label])), JSON.stringify([["machine", "machine"], ["c2", "ci"]]));
  assert.match(run(`tblSort(${JSON.stringify(v)})`), /<option value="c2\|desc">sort: ci/);
});
