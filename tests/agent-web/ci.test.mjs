// Unit tests for Infra's CI runs and Tests sections (.local/src/agent-web/static/ci.js), run by
// `node --test` from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm
// context, as the browser loads them; only the DOM is a stub. What a run row says is
// hub_core::builds and a suite hub_core::junit, tested in Rust; this checks that the page draws
// them and turns each click into the read or view it asks for.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : (() => el())),
  set: (t, k, v) => { t[k] = v; return true; },
});
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [], dataset: {} });
// Each section's element keeps its own listeners, as the page's #ci-runs, #ci-pipelines and #ci-tests do.
const boxOf = () => { const on = {}; return Object.assign(part(), { on, addEventListener: (ev, f) => { (on[ev] ||= []).push(f); } }); };
const runs = boxOf(), pipes_ = boxOf(), tests_ = boxOf();
const fire = (box, ev, e) => (box.on[ev] || []).forEach((f) => f(e));
const infraMain = boxOf();
const parts = { "ci-runs": runs, "ci-pipelines": pipes_, "ci-tests": tests_, "infra-main": infraMain, jobs: part() };
const doc = { body: el(), getElementById: (id) => (parts[id] ||= part()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, activeElement: null, hidden: false };
const asked = [];
let builds = {};
let tests = {};
let cases = {};
let detail = {};
let pipes = {};
let pdetail = {};
const loc = { pathname: "/", hash: "" };
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  // A search's pause (table.js TBL_SEARCH_MS) ends on the next microtask, so a test's settle covers it.
  setTimeout: (f) => { queueMicrotask(f); return 1; },
  clearTimeout() {},
  location: loc,
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url) => {
    asked.push(url);
    const text = url.startsWith("/api/builds/log") || url.startsWith("/api/builds/joblog");
    const json = url.startsWith("/api/tests/cases") ? cases : url.startsWith("/api/tests") ? tests : url.startsWith("/api/builds/detail") ? detail : url.startsWith("/api/builds") ? builds
      : url.startsWith("/api/pipelines/detail") ? pdetail : url.startsWith("/api/pipelines") ? pipes : {};
    return { ok: true, status: 200, headers: { get: () => (text ? "text/plain" : "application/json") }, json: async () => json, text: async () => (url.startsWith("/api/builds/joblog") ? "job 5 log: boom" : "FAIL: step 3 exited 1") };
  },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "log.js", "infra.js", "page.js", "actions.js", "jobs.js", "ci.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const settled = () => new Promise((r) => setImmediate(r));
const NOW = () => Math.round(Date.now() / 1e3);

const bcol = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
const red = {
  forge: "github.com", repo: "binks", id: 77, attempt: 2, workflow: "Tests", name: "Tests", title: { role: "title", text: "fix the gate" }, branch: "agent-3/gate", event: "pull_request", sha: "abc", status: "completed",
  conclusion: "failure", prs: [12], url: "https://github.com/o/binks/actions/runs/77", owner: "agent-3", state: "red", level: "bad", started: NOW() - 300, took: 125, release: null,
};
// A display::Shown as the page sends it.
const sh = (text) => ({ role: "note", text });
// hub_core::builds::page::cols, the Runs table's columns.
const BLD_KEYS = [["started", "started", 1], ["state", "state"], ["repo", "repo"], ["workflow", "workflow"], ["class", "class"], ["branch", "branch"], ["took", "took", 1], ["usual", "usual", 1], ["eta", "eta", 1], ["owner", "owner"], ["release", "release"], ["title", "change"]];
const bldCols = () => BLD_KEYS.map(([key, name, num]) => ({ key, name, ...(num ? { num: true } : {}), ...(key === "branch" ? { flex: 10 } : {}) }));
const pline = (text, tone) => ({ kind: "line", runs: [{ text: sh(text), tone }] });
// One run's row as hub_core::builds::page draws it: the key is the ledger's four-part identity.
let LINKS = false; // the cells hub_core links to the project and the run record
const bldRow = (r) => ({
  key: `${r.forge}|${r.repo}|${r.id}|${r.attempt}`,
  cells: [{ v: "12:00" }, { v: r.state, tone: { bad: "bad", warn: "warn" }[r.level] || "plain" }, { v: r.repo, ...(LINKS ? { href: `#projects/${r.repo}` } : {}) }, { v: r.name || r.workflow, ...(LINKS ? { href: `#infra/runs/${encodeURIComponent(r.repo)}%2F${r.id}` } : {}) }, { v: "unclassed", tone: "dim" }, { v: r.branch, tone: "dim" },
    { v: r.took ? "2m" : "-" }, { v: "-", tone: "dim" }, { v: "-" }, { v: r.owner || "-", tone: "dim" },
    r.release ? { v: r.release.tag, tone: "dim", href: r.release.href, tip: sh("this release as a pipeline") } : { v: "-", tone: "dim" },
    { v: r.title.text, tone: "dim", tip: sh(r.title.text) }],
});
// hub_core::builds::runs_page: one section holding the ledger's warnings, the class totals and the own table.
const runsPage = (d) => {
  const stale = NOW() - d.at > d.stale_after;
  const t = d.table;
  const parts = [];
  if (stale) parts.push(pline("ledger older than 30m", "warn"));
  if (d.class_totals?.length) {
    parts.push({ kind: "fold", fold: { key: "bld-classes" }, name: sh("Cost by class"), parts: [{ kind: "table", pre: "", id: "bld-classes-t", hint: "",
      cols: [{ key: "class", name: "class" }, { key: "day", name: "24h", num: true }, { key: "month", name: "30d", num: true }],
      rows: d.class_totals.map((c) => ({ cells: [{ v: c.class }, { v: c.day.says.text }, { v: c.month.says.text }] })) }] });
  }
  parts.push({ kind: "table", pre: "", id: "bld", hint: "search a run, or repo:binks state:red release:*", empty: sh(t.total ? "No run matches." : "No runs in the ledger."), cols: bldCols(), rows: d.rows.map(bldRow), view: t });
  return [{ id: "runs", head: { name: { role: "title", text: "Runs" }, count: t.shown === t.total ? String(t.total) : `${t.shown} of ${t.total}`, tone: stale ? "warn" : "plain", says: sh(`${t.total} runs in 30 days`) }, parts }];
};
const bdata = (o = {}) => {
  const d = {
    at: NOW() - 60, stale_after: 1800, rows: [red], errors: [],
    table: { q: "", state: "", sort: "", dir: "", total: 2, shown: 1, states: [{ name: "all", n: 2 }, { name: "red", n: 1 }], columns: BLD_KEYS.map(([k]) => k).map(bcol), facets: [] },
    ...o,
  };
  return { page: runsPage(d), ...d };
};
const prow = (o = {}) => ({
  state: "red", why: { role: "note", text: "the last 2 runs failed" }, forge: "github.com", repo: "o/play", project: "unity-core-playground", pipeline: { role: "title", text: "Tests (all)" }, file: ".github/workflows/test.yml",
  trigger: "night", nightly: "on", schedule: "nightly 02:00 on playground-night", next: NOW() + 3600, runner: "playground-night", last: NOW() - 7200, last_id: 41, last_result: "failure",
  pass: 60, runs: 5, usual: 1500, p90: 2400, running: 0, ...o,
});
const pdataRaw = (o = {}) => ({
  at: NOW() - 60, summary: { role: "sub", text: "2 pipelines in 1 repo: 1 red" }, red: 1, errors: [],
  rows: [prow(), prow({ state: "green", why: { role: "note", text: "passing" }, pipeline: { role: "title", text: "Lint" }, file: ".github/workflows/lint.yml", trigger: "push", nightly: "", schedule: "", next: null, last_result: "success", pass: 100, running: 1 })],
  table: { q: "", state: "", sort: "", dir: "", total: 2, shown: 2, states: [{ name: "all", n: 2 }, { name: "red", n: 1 }], facets: [],
    columns: ["state", "repo", "pipeline", "trigger", "nightly", "schedule", "next", "last", "pass", "runs", "usual", "p90"].map(bcol),
    links: [{ repo: "#projects/unity-core-playground", next: "#schedules/playground-night", last: "#infra/runs/o%2Fplay%2F41" }, { repo: "#projects/unity-core-playground" }] },
  ...o,
});
const pdata = (o = {}) => {
  const d = pdataRaw(o);
  const cols = ["state", "repo", "pipeline", "trigger", "nightly", "schedule", "next", "last", "pass", "runs", "usual", "p90"].map((key) => ({ key, name: key.toUpperCase(), ...(key === "pipeline" ? { flex: 10 } : {}) }));
  d.page = [{ id: "pipelines", parts: [{ kind: "table", id: "pip", pre: "l", hint: "search pipelines", head: { name: { text: "Pipelines" }, count: "2", tone: "bad" }, cols, view: d.table, rows: d.rows.map((r) => ({ key: `${r.repo}|${r.file}`, cells: [{ v: r.state, tone: "bad", tip: r.why }, { v: r.project, href: "#projects/unity-core-playground" }, { v: r.pipeline.text, tip: { text: r.file } }, ...Array.from({ length: 9 }, () => ({ v: "fixture" }))] })) }] }];
  return d;
};
pipes = pdata(); // every Infra show reads the pipelines too
// A table's read answered with d, as query.js hands it to the tab (the tab takes it from there).
const answered = (t, d) => run("querySet")(run(`${t}.path()`), d);
const showPipes = (d = pdata()) => { run("st.tab = 'infra'; st.arg = 'pipelines'"); Object.assign(run("pip"), { err: null, sel: null, detail: null }); answered("pip", d); run("pip.render()"); };
const prowEl = (key) => ({ dataset: { key }, closest: (sel) => (sel === "tr[data-key]" ? { dataset: { key } } : null) });
const showBuilds = (d = bdata()) => { run("st.tab = 'infra'; st.arg = 'runs'"); Object.assign(run("bld"), { err: null, sel: null, log: null, detail: null }); answered("bld", d); run("bld.render()"); };
// A click on the Runs row with this key (viewRow's data-key).
const brow = (key) => ({ dataset: { key }, closest: (sel) => (sel === "tr[data-key]" ? { dataset: { key } } : null) });
const BKEY = "github.com|binks|77|2";

test("the CI runs section lists each run's state, owner, the release it ran on and the change it ran", () => {
  showBuilds(bdata({ rows: [red, { ...red, id: 78, release: { project: "binks", tag: "v1.2.0", href: "#releases/apps/binks%2Fv1.2.0" } }] }));
  const b = runs.innerHTML;
  assert.match(b, /<div data-tbl="b"><div id="bld-head"><h2 class="sec" id="sec-runs">Runs <span class="n">1 of 2<\/span><\/h2>/, "the head is its title and the view's count");
  assert.match(b, /placeholder="search a run, or repo:binks state:red release:\*"/, "the bar carries the description's hint");
  assert.doesNotMatch(b, /ledger older/, "a fresh ledger draws no warn line");
  assert.match(b, /<td class="bad">red<\/td><td>binks<\/td><td>Tests<\/td>/);
  assert.match(b, /<td class="muted">agent-3<\/td><td class="muted">-<\/td><td class="muted" title="fix the gate">/, "no release draws a dash");
  assert.match(b, /<td class="muted" title="this release as a pipeline"><a href="#releases\/apps\/binks%2Fv1.2.0">v1.2.0<\/a><\/td>/, "the release links its page");
  assert.match(b, /<td class="muted" title="fix the gate">fix the gate<\/td><\/tr>/, "the change it ran tells two runs of one workflow apart");
  assert.match(b, /<tr class="click" data-key="github.com\|binks\|77\|2">/, "a row carries its run's key");
});

test("WORKFLOW is the name a run pools under, and the run's own arguments stay on its record", async () => {
  const long = { ...red, workflow: "Tests (affected, only P.ShapeCityPlayTests P.HubPlayTests, all red)", name: "Tests (affected)" };
  showBuilds(bdata({ rows: [long] }));
  assert.match(runs.innerHTML, /<td>Tests \(affected\)<\/td>/);
  assert.doesNotMatch(runs.innerHTML, /ShapeCity/, "no argument list in the table");
  detail = rdetail();
  detail.page_view[0].parts.push(fld("Named", long.workflow));
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  await settled();
  assert.match(runs.innerHTML, /<b>Named<\/b> Tests \(affected, only P.ShapeCityPlayTests P.HubPlayTests, all red\)/);
  fire(runs, "click", { type: "click", target: brow(BKEY) });
});

test("a run with no owning session draws a dash, and an empty ledger says so", () => {
  showBuilds(bdata({ rows: [{ ...red, owner: "" }] }));
  assert.match(runs.innerHTML, /<td class="muted">-<\/td><td class="muted">-<\/td>/);
  showBuilds(bdata({ rows: [], table: { ...bdata().table, total: 0, shown: 0 } }));
  assert.match(runs.innerHTML, /No runs in the ledger\./);
});

test("a ledger that is not being refreshed is amber", () => {
  showBuilds(bdata({ at: NOW() - 7200 }));
  assert.match(runs.innerHTML, /<h2 class="sec warn" id="sec-runs">Runs <span class="n">1 of 2<\/span><\/h2><div class="cline warn">2 runs in 30 days<\/div><div class="cline cbody"><span class="warn">ledger older than 30m<\/span><\/div>/);
});

test("the runs draw the page they are sent with its pager, and one page draws none", () => {
  showBuilds(bdata({ table: { ...bdata().table, total: 250, shown: 250, pager: { page: 2, pages: 3, per: 100 } } }));
  const b = runs.innerHTML;
  assert.match(b, /<div id="bld-body" class="tbl-body">.*<td class="bad">red<\/td>.*<nav class="tpager".*rows 101-200 of 250<\/span><\/nav><\/div><\/div>/s);
  assert.doesNotMatch(b, /not shown/);
  showBuilds();
  assert.doesNotMatch(runs.innerHTML, /tpager/, "negative control: one page");
});

test("the runs draw only while Infra is the open tab", () => {
  runs.innerHTML = "";
  run("st.tab = 'releases'");
  Object.assign(run("bld"), { data: bdata() });
  run("bld.render()");
  assert.equal(runs.innerHTML, "");
});

test("opening a run reads its log then, and only then; clicking again closes it", async () => {
  detail = rdetail();
  showBuilds(bdata({ rows: [{ ...red, release: { project: "binks", tag: "v1.2.0", href: "#releases/apps/binks%2Fv1.2.0" } }] }));
  asked.length = 0;
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  await settled();
  const q = "forge=github.com&repo=binks&run_id=77&attempt=2";
  assert.deepEqual(asked, [`/api/builds/detail?${q}`, `/api/builds/log?${q}`]);
  const b = runs.innerHTML;
  assert.match(b, /<pre class="joblog">FAIL: step 3 exited 1<\/pre>/);
  assert.match(b, /<b>Run<\/b> github.com binks #77 attempt 2/);
  assert.match(b, /<b>PRs<\/b> #12/);
  assert.match(b, /<b>Release<\/b> <a href="#releases\/apps\/binks%2Fv1.2.0">binks v1.2.0<\/a>/);
  assert.match(b, /<td colspan="12">/, "the detail spans every column, class, release and change included");
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  assert.doesNotMatch(runs.innerHTML, /joblog/);
});

const job = (i, o = {}) => ({
  name: `PlayMode ${i}`, class: "aws/on-demand", wait_text: sh("1m"), took_text: sh("32m45"), cost_text: sh("33m no rate"), runner: "aws-burst-1-pool-2",
  steps_text: sh("checkout 2s, PlayMode 32m40"), ...o,
});
// A served table summary of n rows over these columns, as hub_core::table::View::summary sends it.
const tsum = (cols, n, o = {}) => ({ q: "", state: "", sort: "", dir: "", total: n, shown: n, states: [{ name: "all", n }], facets: [], columns: cols.map(bcol), ...o });
const JOB_KEYS = ["job", "result", "class", "wait", "took", "cost", "runner"];
const JOB_COLS = [["job", "job"], ["result", "result"], ["class", "class"], ["wait", "wait", 1], ["took", "took", 1], ["cost", "cost", 1], ["runner", "runner"]];
const fld = (label, text) => ({ kind: "field", label, runs: [{ text: sh(text), tone: "plain" }] });
const hopRuns = (h) => [{ text: h.text, tone: "plain", ...(h.href ? { href: h.href } : {}) }];
const psec = (id, name, says, parts) => ({ id, head: { name: { role: "title", text: name }, tone: "plain", ...(says ? { says: sh(says) } : {}) }, parts });
// hub_core::builds::run_sections from the page fixture `p` and the jobs `d` carries: the sections
// /api/builds/detail sends as `page_view`, its Jobs table cut to the rows the read kept.
const runSecs = (d) => {
  const p = d.page, jt = d.jobs_table || tsum(JOB_KEYS, d.jobs.length);
  const sum = psec("summary", "Summary", "", [{ kind: "line", runs: [{ text: d.title, tone: "head" }] }, { kind: "line", runs: [{ text: d.header, tone: "dim" }] },
    fld("Run", `github.com binks #77 attempt 2`), fld("Event", "pull_request"), fld("PRs", "#12"), fld("Release", "binks v1.2.0")]);
  sum.parts[4] = fld("PRs", "#12");
  sum.parts[5] = { kind: "field", label: "Release", runs: [{ text: sh("binks v1.2.0"), tone: "plain", href: "#releases/apps/binks%2Fv1.2.0" }] };
  const jobsRows = d.jobs.map((j) => ({ cells: [{ v: j.name, tone: "plain" }, { v: j.conclusion || "running", tone: j.conclusion ? "plain" : "warn" }, { v: j.class, tone: "dim" }, { v: j.wait_text.text }, { v: j.took_text.text }, { v: j.cost_text.text }, { v: j.runner, tone: "dim" }] }));
  const jobsT = { kind: "table", pre: "j", id: "bldj", hint: "search a job or a step, or result:failure class:pool", empty: sh("No job matches."), view: jt, cols: JOB_COLS.map(([key, name, num]) => ({ key, name, ...(num ? { num: true } : {}) })), rows: jobsRows };
  const steps = d.jobs.filter((j) => j.steps_text.text).map((j) => ({ kind: "line", runs: [{ text: sh(j.name), tone: "plain" }, { text: j.steps_text, tone: "dim" }] }));
  const cover = [pline(d.coverage_text.text, d.coverage === "complete" ? "plain" : "warn")];
  if (d.attempts.length > 1) cover.push(fld("Attempts", d.attempts.join(", ")));
  const tail = [...(steps.length ? [{ kind: "fold", fold: { key: "bld-steps" }, name: sh("Steps"), parts: steps }] : []), { kind: "fold", fold: { key: "bld-cover" }, name: sh(`Coverage ${d.coverage}`), parts: cover }];
  if (!p) return [sum, psec("jobs", "Jobs", "", [jobsT, ...tail])];
  const note = (t, tone) => (t.text ? [pline(t.text, tone)] : []);
  const ch = p.changes;
  const changes = psec("changes", "Changes", ch.since ? `since ${ch.since}` : "", [...note(ch.note, "dim"),
    ...ch.commits.map((k) => ({ kind: "line", runs: [{ text: sh(k.sha), tone: "plain" }, ...(k.pr ? [{ text: sh(`#${k.pr}`), tone: "dim" }] : []), { text: k.subject, tone: "plain" }] })),
    ...(ch.more ? [pline(`and ${ch.more} more commits`, "dim")] : []),
    ...ch.prs.filter((x) => x.title.text).map((x) => ({ kind: "line", runs: [{ text: sh("PR"), tone: "dim" }, { text: sh(`#${x.number}`), tone: "dim", href: x.url }, { text: x.title, tone: "dim" }] }))]);
  const t = p.tests;
  const tests = psec("tests", "Tests", "", t.note.text ? note(t.note, "dim") : [...note(t.says, "plain"),
    ...t.failed.flatMap((f) => [{ kind: "line", runs: [{ text: sh(f.new ? "new" : "failed"), tone: "bad" }, { text: sh(`${f.tier} ${f.suite} ${f.name}`), tone: "bad" }] }, ...note(f.message, "dim")]), ...note(t.compared, "dim")]);
  const stageRows = p.stages.columns.flatMap((c) => c.jobs.map((j, i) => ({ key: String(j.id), cells: [{ v: i ? "" : c.label.text, tone: "dim" }, { v: j.name }, { v: j.state }, { v: j.took_text.text, tip: sh(j.log ? "open this job's log" : "not ended: click to re-read the jobs") }, { v: j.step ? `at ${j.step}` : "", tone: "bad" }] })));
  const stages = [...note(p.stages.note, "warn"), ...(stageRows.length ? [{ kind: "table", pre: "", id: "bld-stages", hint: "", cols: ["stage", "job", "state", "took", "failing step"].map((n) => ({ key: n.split(" ")[0], name: n })), rows: stageRows }] : [])];
  const jobs = psec("jobs", "Jobs", p.stages.source, [...stages, ...(d.jobs.length ? [jobsT] : [pline("No job of this run is recorded.", "dim")]), ...tail]);
  const a = p.artifacts;
  const arts = psec("artifacts", "Artifacts", a.says.text, [...note(a.note, "dim"), ...a.items.map((x) => ({ kind: "line", runs: [x.name, x.size_text.text, x.place, x.expired ? "expired" : `until ${x.expires.slice(0, 10)}`].map((v, i) => ({ text: sh(v), tone: i === 3 || x.expired ? "dim" : "plain" })) }))]);
  const c = p.chain;
  const chain = psec("chain", "Chain", "", [fld("Started by", c.trigger), ...(c.upstream ? [{ kind: "field", label: "After", runs: hopRuns(c.upstream) }] : []),
    ...(c.release ? [{ kind: "field", label: "Release", runs: hopRuns(c.release) }, ...(c.reached.length ? [fld("Reached", c.reached.map((x) => x.text).join(", "))] : [])] : []), ...c.notes.flatMap((n) => note(n, "dim")), { kind: "line", runs: hopRuns(c.flow) }]);
  return [sum, changes, tests, jobs, arts, chain];
};
const rdetail = (o = {}) => {
  const d = {
    key: { forge: "github.com", repo: "binks", id: 77, attempt: 2 }, title: { role: "title", text: "#77 Tests red 46m" },
    header: sh("end to end 46m | before first job 2m | runner time 1h42 | tested abc1234 | partial"), coverage: "partial",
    coverage_text: sh("partial: the archive holds 2 of the run's jobs so far"), attempts: [1, 2],
    jobs: [job(1), job(2, { class: "hosted", runner: "github-hosted", conclusion: "success" })], ...o,
  };
  return { ...d, page_view: runSecs(d) };
};

test("an opened run shows its header, every job, the steps and the coverage", async () => {
  detail = rdetail({ jobs: Array.from({ length: 130 }, (_, i) => job(i)) });
  showBuilds();
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  await settled();
  const b = runs.innerHTML;
  assert.match(b, /<div class="cline cbody">#77 Tests red 46m<\/div>/);
  assert.match(b, /end to end 46m \| before first job 2m/);
  assert.equal((b.match(/<tr><td>PlayMode \d+<\/td>/g) || []).length, 130, "every job the page was sent, none capped here");
  assert.match(b, /<tr><td>PlayMode 0<\/td><td class="warn">running<\/td>/, "a job with no conclusion yet is running");
  assert.match(b, /<td class="n">32m45<\/td><td class="n">33m no rate<\/td>/, "a job with minutes and no rate says its minutes, never $0");
  assert.match(b, /<summary>Steps<\/summary>/);
  assert.match(b, /<summary>Coverage partial<\/summary>/);
  assert.match(b, /<b>Attempts<\/b> 1, 2/);
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  detail = rdetail();
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  await settled();
  assert.match(runs.innerHTML, /<tr><td>PlayMode 2<\/td><td>success<\/td><td class="muted">hosted<\/td>/);
  fire(runs, "click", { type: "click", target: brow(BKEY) });
});

// The search box of a table's bar, typed into: tblOf finds its block by data-tbl.
const typed = (id, tbl, value) => ({ type: "input", target: { id, value, dataset: { tsearch: "" }, closest: (s) => (s === "[data-tbl]" ? { dataset: { tbl } } : null) } });

test("an opened run's Jobs are a table of their own under the j keys, which a search re-reads the run's detail with", async () => {
  detail = rdetail();
  showBuilds();
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  await settled();
  assert.match(runs.innerHTML, /<div data-tbl="j"><div id="bldj-tiles"><\/div><div class="tqbar"><input id="bldj-q" data-tsearch/, "the Jobs bar sits in its own j block");
  asked.length = 0;
  fire(runs, "input", typed("bldj-q", "j", "class:hosted"));
  await settled();
  assert.deepEqual(asked, ["/api/builds/detail?forge=github.com&repo=binks&run_id=77&attempt=2&jq=class%3Ahosted"], "the detail alone, not the log");
  assert.equal(run("st.views.infra"), "jq=class%3Ahosted");
  assert.equal(run("bld.q"), "", "the Runs table keeps the view it was read under: it did not re-read");
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  assert.equal(run("st.views.infra"), "", "closing the run drops its Jobs view");
  run("st.views.infra = 'jq=class%3Ahosted'");
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  await settled();
  assert.equal(run("st.views.infra"), "", "opening a run starts its Jobs on the plain view");
  fire(runs, "click", { type: "click", target: brow(BKEY) });
});

const sjob = (id, state, o = {}) => ({ id, name: `shard ${id}`, state, took_text: sh("1m"), failing: "", log: state === "green" || state === "red", ...o });
const rpage = (o = {}) => ({
  changes: { note: sh(""), since: "#76 (a1b2c3d, green)", more: 2, prs: [{ number: 12, title: sh("fix the gate"), url: "https://github.com/o/binks/pull/12" }],
    commits: [{ sha: "d4e5f6a", subject: sh("fix(gate): stop the retry"), pr: 12 }] },
  tests: { note: sh(""), says: sh("2915 tests in 98 suites: 1 failed"), folded: false, totals: null, compared: sh("against #70 on main (1 new)"), errors: [], more: 0,
    failed: [{ tier: "playmode", suite: "Suite", name: "Case", message: sh("Expected 1 but was 2"), new: true, quarantined: false }] },
  stages: { source: "live", note: sh(""), columns: [{ label: sh("Stage 1"), jobs: [sjob(5, "green")] }, { label: sh("Stage 2"), jobs: [sjob(6, "running"), sjob(7, "red", { failing: "PlayMode" })] }] },
  artifacts: { note: sh(""), says: sh("2 artifacts, 88M live"), errors: [], items: [
    { name: "release-binks-mac", size: 92274688, size_text: sh("88M"), expires: "2026-12-01T00:00:00Z", expired: false, place: "store" },
    { name: "release-binks-old", size: 10, size_text: sh("10B"), expires: "2020-01-01T00:00:00Z", expired: true, place: "github" }] },
  chain: { trigger: "pull_request", upstream: { text: sh("#70 Checks green"), href: "#infra/runs/binks%2F70" }, release: { text: sh("binks v1.2.0"), href: "#apps/binks" },
    reached: [sh("steam-beta 11-19 14:02")], notes: [], flow: { text: sh("Flow: binks"), href: "#releases/flow" } },
  ...o,
});
const openPage = async (page, d = {}) => {
  detail = rdetail({ page, ...d });
  showBuilds(bdata({ rows: [red] }));
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  await settled();
  return runs.innerHTML;
};
const jbox = (id) => ({ dataset: { key: String(id) }, closest: (sel) => (sel === ".sdet tr[data-key]" ? { dataset: { key: String(id) } } : null) });

test("an opened run draws Summary, Changes, Tests, Jobs, Artifacts and Chain in that order from the one detail read", async () => {
  const b = await openPage(rpage());
  const at = (s) => b.indexOf(s);
  const heads = ["summary", "changes", "tests", "jobs", "artifacts", "chain"];
  const order = heads.map((h) => at(`id="sec-${h}"`));
  assert.ok(order.every((n) => n >= 0) && order.every((n, i) => !i || order[i - 1] < n), `sections out of order: ${order}`);
  assert.match(b, /<div class="cline muted">since #76 \(a1b2c3d, green\)<\/div>/);
  assert.match(b, /d4e5f6a <span class="muted">#12<\/span> fix\(gate\): stop the retry/);
  assert.match(b, /and 2 more commits/);
  assert.match(b, /<span class="bad">new<\/span> <span class="bad">playmode Suite Case<\/span>/);
  assert.match(b, /<span class="muted">Expected 1 but was 2<\/span>/);
  assert.match(b, /against #70 on main \(1 new\)/);
  assert.match(b, /<div class="cline muted">2 artifacts, 88M live<\/div>/);
  assert.match(b, /<div class="cline cbody">release-binks-mac 88M store <span class="muted">until 2026-12-01<\/span><\/div>/);
  assert.match(b, /<span class="muted">release-binks-old<\/span> <span class="muted">10B<\/span> <span class="muted">github<\/span> <span class="muted">expired<\/span>/);
  assert.match(b, /<b>After<\/b> <a href="#infra\/runs\/binks%2F70">#70 Checks green<\/a>/);
  assert.match(b, /<b>Reached<\/b> steam-beta 11-19 14:02/);
  assert.match(b, /<a href="#releases\/flow">Flow: binks<\/a>/);
});

test("the Jobs section is a stage table whose finished jobs open a log and whose running job does not", async () => {
  const b = await openPage(rpage());
  assert.match(b, /<tr class="click" data-key="5"><td class="muted">Stage 1<\/td><td>shard 5<\/td><td>green<\/td><td title="open this job&#39;s log">1m<\/td>/);
  assert.match(b, /<tr class="click" data-key="6">.*<td title="not ended: click to re-read the jobs">/);
  asked.length = 0;
  fire(runs, "click", { type: "click", target: jbox(5) });
  await settled();
  assert.deepEqual(asked, ["/api/builds/joblog?forge=github.com&repo=binks&run=77&attempt=2&job=5"]);
  assert.match(runs.innerHTML, /<b>Log<\/b> shard 5<\/div><pre class="joblog">job 5 log: boom<\/pre>/);
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  assert.doesNotMatch(runs.innerHTML, /job 5 log/, "closing the row drops the job log");
});

test("a job still running re-reads the jobs when clicked and opens its log once it has ended", async () => {
  await openPage(rpage());
  detail = rdetail({ page: rpage({ stages: { source: "live", note: sh(""), columns: [{ label: sh("Stage 1"), jobs: [sjob(6, "green")] }] } }) });
  asked.length = 0;
  fire(runs, "click", { type: "click", target: jbox(6) });
  await settled();
  assert.match(asked[0], /^\/api\/builds\/detail\?/);
  assert.match(asked[1], /^\/api\/builds\/joblog\?.*job=6$/);
  assert.match(runs.innerHTML, /job 5 log: boom/);
  fire(runs, "click", { type: "click", target: brow(BKEY) });
  await openPage(rpage());
  asked.length = 0;
  fire(runs, "click", { type: "click", target: jbox(6) });
  await settled();
  assert.deepEqual(asked.map((u) => u.split("?")[0]), ["/api/builds/detail"], "still running: one re-read, no log asked for");
  fire(runs, "click", { type: "click", target: brow(BKEY) });
});

test("a green run folds Tests to one line and a repo with no declared tests says so; each section says why it is empty", async () => {
  let b = await openPage(rpage({ tests: { note: sh(""), says: sh("All green: 2915 tests in 98 suites"), folded: true, failed: [], more: 0, compared: sh(""), errors: [] } }));
  assert.match(b, /id="sec-tests">Tests<\/h2><div class="cline cbody">All green: 2915 tests in 98 suites<\/div>/);
  b = await openPage(rpage({
    tests: { note: sh("no declared tests: shell-tests is not in testWorkflows for dotfiles"), says: sh(""), failed: [], errors: [] },
    changes: { note: sh("no clone of o/binks on this machine"), since: "", commits: [], more: 0, prs: [] },
    stages: { source: "none", note: sh("jobs not read: gh failed"), columns: [] },
    artifacts: { note: sh("no declared builds: shell-tests is not in buildWorkflows for dotfiles"), says: sh(""), items: [], errors: [] },
  }));
  assert.match(b, /no declared builds: shell-tests is not in buildWorkflows for dotfiles/);
  assert.match(b, /no declared tests: shell-tests is not in testWorkflows for dotfiles/);
  assert.match(b, /no clone of o\/binks on this machine/);
  assert.match(b, /<div class="cline cbody"><span class="warn">jobs not read: gh failed<\/span><\/div>/);
  fire(runs, "click", { type: "click", target: brow(BKEY) });
});

test("a run's own page draws the same sections and its job boxes open a log", async () => {
  builds = bdata({ rows: [red] });
  detail = rdetail({ page: rpage() });
  asked.length = 0;
  run('st.tab = "infra"; st.arg = "runs"; st.page = "runs/binks/77"');
  await run("TABS.infra.show()");
  for (let i = 0; i < 4; i++) await settled();
  const h = run("runPage()");
  assert.ok(["summary", "changes", "tests", "jobs", "artifacts", "chain"].every((t) => h.includes(`id="sec-${t}"`)));
  asked.length = 0;
  fire(infraMain, "click", { type: "click", target: jbox(7) });
  await settled();
  assert.match(asked[0], /^\/api\/builds\/joblog\?.*job=7$/);
  assert.match(run("runPage()"), /<b>Log<\/b> shard 7<\/div><pre class="joblog">job 5 log: boom<\/pre>/);
  run('st.page = ""; showRunPage()');
  builds = {};
});

// The Run times fold went to Pipelines (usual, p90, pass); the runs are the table alone.
test("the runs carry no Run times fold, and their counts are Runners' failed 24h link to the red runs", () => {
  showBuilds(bdata({ counts: { total: 2, running: 0, queued: 0, red: 1, recent_red: 3 } }));
  assert.doesNotMatch(runs.innerHTML, /Run times/);
  assert.equal(run("failed24h()"), '<div class="cline warn"><a href="#infra/runs?bs=red" title="the red runs, newest first">3 failed in 24h</a></div>');
  Object.assign(run("bld").data, { counts: { total: 2, running: 0, queued: 0, red: 0, recent_red: 0 } });
  assert.equal(run("failed24h()"), "", "none failed draws nothing");
});

test("the runs total each class over 24 hours and the window, worded by the server", () => {
  const w = (says) => ({ runs: 2, says: sh(says) });
  showBuilds(bdata({ class_totals: [
    { class: "gate", day: w("1 run, 0.5h, $0.24"), month: w("2 runs, 2.0h, $0.96") },
    { class: "release", day: w("0 runs, 0.0h, -"), month: w("2 runs, 2.0h, 45m no rate (1 not fetched)") },
  ] }));
  const h = runs.innerHTML;
  assert.match(h, /<summary>Cost by class<\/summary>/);
  assert.match(h, /<td>gate<\/td><td class="n">1 run, 0.5h, \$0.24<\/td><td class="n">2 runs, 2.0h, \$0.96<\/td>/);
  assert.match(h, /<td>release<\/td><td class="n">0 runs, 0.0h, -<\/td><td class="n">2 runs, 2.0h, 45m no rate \(1 not fetched\)<\/td>/);
  showBuilds();
  assert.doesNotMatch(runs.innerHTML, /Cost by class/, "no totals, no fold");
});

test("the runs carry no Quarantine fold: the quarantine is Tests' table", () => {
  showBuilds(bdata({ quarantine: [{ repo: "o/play", level: "bad", says: "play: 5 quarantined", rows: [] }] }));
  assert.doesNotMatch(runs.innerHTML, /bld-quar|Quarantine/);
});

test("the runs table sorts and filters under its own view keys", () => {
  showBuilds();
  const patch = run("tblPatch")({ type: "input", target: { dataset: { tsearch: "" }, value: "repo:binks" } });
  assert.deepEqual({ ...patch }, { q: "repo:binks" });
  run("st.views.infra = 'bq=repo%3Abinks&bsort=took'");
  assert.equal(run("tblParams(st.views.infra, RUNS_PRE).toString()"), "bq=repo%3Abinks&bsort=took");
  run("st.views.infra = ''");
});

test("a builds event re-reads what the open inner tab shows, the rest on their own show, and nothing while Infra is shut", async () => {
  builds = bdata();
  const show = async (arg) => { run(`st.tab = 'infra'; st.page = ''; st.arg = '${arg}'`); await run("TABS.infra.show()"); };
  for (const arg of ["tests", "pipelines", "runs"]) await show(arg);
  asked.length = 0;
  run("TABS.infra").onEvent({ kind: "builds" });
  await settled();
  assert.deepEqual(asked, ["/api/builds"], "Runs is open: its runs alone, never the slow Tests read behind another inner tab");
  asked.length = 0;
  await show("tests");
  assert.deepEqual(asked, ["/api/tests"], "Tests reads what the event made stale when it shows");
  // A state.json write re-reads the pipelines alone: a night's schedule changed, no run did.
  await show("pipelines");
  asked.length = 0;
  run("TABS.infra").onEvent({ kind: "pipelines" });
  await settled();
  assert.deepEqual(asked, ["/api/pipelines"]);
  run("st.tab = 'home'");
  asked.length = 0;
  run("TABS.infra").onEvent({ kind: "builds" });
  await settled();
  assert.equal(asked.length, 0);
});

test("Infra shown before its reads answer says reading in Runs, Pipelines and Tests, never a blank tab", async () => {
  // Nothing read yet in this page: no answer in memory either.
  run("QUERY.clear(); bld.data = null; bld.err = null; pip.data = null; pip.err = null; tst.data = null; tst.err = null; st.tab = 'infra'");
  for (const b of [runs, pipes_, tests_]) b.innerHTML = "";
  try {
    // Before any read settles: each section already holds its heading and the word.
    for (const [name, b] of [["Runs", runs], ["Pipelines", pipes_], ["Tests", tests_]]) {
      run(`st.arg = '${name.toLowerCase()}'; TABS.infra.show()`);
      assert.match(b.innerHTML, new RegExp(`${name}</h2><div class="empty">Reading\\.\\.\\.`), name);
    }
  } finally {
    await settled();
    run("st.tab = 'home'");
  }
});

const tcol = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
const suite = (o) => ({ tier: "unit", suite: "a.bats", tests: 4, passed: 2, failed: 1, quarantined: 0, skipped: 1, time: 1.25, state: "failed", level: "bad", ...o });
const pickRun = (id, o = {}) => ({ repo: "o/binks", id, attempt: 1, branch: "main", sha: "abc1234", title: { role: "title", text: "t" }, state: "red", level: "bad", started: NOW() - 600, prs: [], url: `https://github.com/o/binks/actions/runs/${id}`, ...o });
const TCOLS = ["state", "tier", "suite", "tests", "failed", "quarantined", "skipped", "time"];
const ttable = (o = {}) => ({ q: "", state: "", sort: "", dir: "", total: 2, shown: 2, states: [{ name: "all", n: 2 }, { name: "failed", n: 1 }, { name: "quarantined", n: 0 }, { name: "skipped", n: 0 }, { name: "passed", n: 1 }], columns: TCOLS.map(tcol), facets: [], ...o });
const SAYS = "5 tests in 2 suites: 1 failed, 1 skipped, 3 passed";
const TOTALS = { suites: 2, tests: 5, passed: 3, failed: 1, skipped: 1, failed_suites: 1, time: 2 };
// A suite as hub-core's lane table describes it (infra::page::suites): keyed by run, tier and file.
const SCOLS = [{ key: "suite", name: "suite", flex: 16 }, { key: "state", name: "state", pill: true }, { key: "tier", name: "tier" },
  ...["tests", "failed", "quarantined", "skipped", "time"].map((key) => ({ key, name: key, num: true, ...(key === "failed" ? { named: true } : {}) }))];
const tone = (v, t) => (t && t !== "plain" ? { v, tone: t } : { v });
const srowOf = (o = {}, time = "1.25s", run = 9) => {
  const s = suite(o);
  return { key: `${run}|${s.tier}|${s.suite}`, opens: false, cells: [{ v: s.suite }, tone(s.state, s.level === "ok" ? "plain" : s.level), { v: s.tier }, { v: String(s.tests) },
    tone(String(s.failed), s.failed ? "bad" : "dim"), tone(String(s.quarantined), s.quarantined ? "warn" : "dim"), tone(String(s.skipped), "dim"), { v: time }] };
};
const TROWS = [srowOf(), srowOf({ tier: "ui", suite: "c.bats", tests: 1, passed: 1, failed: 0, skipped: 0, state: "passed", level: "ok" }, "1m")];
// One lane of /api/tests: a declared workflow, the run shown of it, and its table as hub-core
// describes it (`rows`, `view`, `head` and `empty` go into it).
const lane = ({ rows = TROWS, view = ttable(), head = {}, empty = "No suites in this run.", ...o } = {}) => {
  const l = { workflow: ".github/workflows/test.yml", run: pickRun(9), pinned: false, runs: [pickRun(9), pickRun(8, { state: "green", branch: "feat/x" })], totals: TOTALS, fold: null, note: null, errors: [], ...o };
  const name = l.workflow.replace(/^.*\//, "").replace(/\.ya?ml$/, "");
  return { ...l, table: { pre: "t", id: "tst", head: { name: { role: "title", text: name }, count: String(view.total), tone: "bad", ...head }, cols: SCOLS, rows, empty: { role: "note", text: empty }, view } };
};
const tdata = (o = {}) => ({ at: NOW() - 60, stale_after: 1800, totals: TOTALS, lanes: [lane()], errors: [], table: ttable(), ...o });
// The Quarantine section as hub-core describes it (infra::page::quarantine): each repo's line, then
// the table of held tests, an error line first when the file did not parse.
const QSAYS = "unity-core-playground: 2 quarantined over 2 owner rows, 1 ended; nightly 11-12: 8 known red, 1 now pass";
const QLINE = { kind: "line", runs: [{ text: { role: "note", text: QSAYS }, tone: "bad" }, { text: { role: "note", text: "nightly" }, tone: "plain", href: "https://github.com/o/play/actions/runs/43215863750" }] };
const QCOLS = [{ key: "test", name: "test", flex: 16 }, { key: "repo", name: "repo" }, { key: "row", name: "row" }, { key: "ends", name: "ends" }, { key: "left", name: "left", num: true }, { key: "nightly", name: "nightly" }];
const qview = (o = {}) => ({ q: "", state: "", sort: "", dir: "", total: 2, shown: 2, states: [{ name: "all", n: 2 }, { name: "ended", n: 1 }, { name: "ending", n: 0 }, { name: "held", n: 1 }], columns: QCOLS.map((c) => tcol(c.key)), facets: [], ...o });
const qrow = (test, row, ends, left, lt, nightly) => ({ cells: [{ v: test }, { v: "unity-core-playground", href: "#projects?q=unity-core-playground" }, { v: row, href: `#tasks?q=id:=${row}` }, { v: ends }, tone(left, lt), tone(nightly, nightly === "now passing" ? "ok" : "dim")] });
const QROWS = [qrow("P.Gone", "ucp-1", "2026-11-10", "ended", "bad", "failing"), qrow("P.Yard.Each(\"a\")", "db-265", "2026-11-20", "8d", "plain", "now passing")];
const qdata = ({ lines = [QLINE], rows = QROWS, view = qview(), error = null } = {}) => ({
  id: "quarantine", head: { name: { role: "title", text: "Quarantine" }, count: String(view.total), tone: "plain" },
  parts: [...(error ? [{ kind: "line", runs: [{ text: { role: "note", text: error }, tone: "bad" }] }] : []), ...lines,
    { kind: "table", pre: "q", id: "qtn", hint: "search, or repo:unity-core-playground row:ucp-1450 nightly:failing", cols: QCOLS, rows,
      empty: { role: "note", text: view.total ? "No quarantined test matches." : "No quarantine lists its tests yet." }, view }],
});
const showTests = (d = tdata()) => { run("st.tab = 'infra'; st.arg = 'tests'; st.views.infra = ''"); Object.assign(run("cas"), { run: null, tier: "", suite: "", key: null, data: null, err: null }); Object.assign(run("tst"), { err: null, sel: null }); answered("tst", d); run("tst.render()"); };
// An opened suite's tests as /api/tests/cases sends them: the summary counts every test of the
// suite (`n`, result -> count), the rows only the page it sent, placed by `pager` when it pages.
const cdata = (rows, n, pager) => {
  const states = ["failed", "quarantined", "skipped", "passed"].map((name) => ({ name, n: n[name] || 0, tone: name === "failed" && n.failed ? "bad" : null }));
  const total = states.reduce((a, c) => a + c.n, 0);
  return { cases: rows, table: { q: "", state: "", sort: "", dir: "desc", total, shown: total, states: [{ name: "all", n: total }, ...states], columns: ["result", "name", "time"].map(tcol), facets: [], ...(pager ? { pager } : {}) } };
};
// A click on a tile of the opened suite's tests.
const caseTile = (ts) => ({ dataset: {}, closest: (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "c" } } : sel === "[data-ts]" ? { dataset: { ts } } : null) });
const srow = (key) => ({ dataset: {}, closest: (sel) => (sel === '[data-tbl="t"] tr[data-key]' ? { dataset: { key } } : null) });

test("the Tests section draws the run's totals, its picker and each suite", () => {
  showTests();
  const b = tests_.innerHTML;
  assert.match(b, /<div data-tbl="t"><div id="tst-head"><h2 class="sec bad" id="sec-tests">Tests <span class="n">2<\/span><\/h2>/, "a failed suite hues the head");
  // The run's totals are a tile after the suites' state tiles (the Tests tblTab's tiles).
  assert.match(run("testsTiles")(tdata()), /<span class="tl">tests<\/span><span class="tv">5<\/span><span class="ts1">1 failed, 1 skipped<\/span>/);
  assert.equal(run("testsTiles")(tdata({ lanes: [] })), "", "no lane, no tile");
  assert.match(b, /<select data-twin="run" aria-label="CI run of test"><option value="" selected>default \(latest nightly\)<\/option><option value="9">main abc1234 red, [^<]* ago<\/option><option value="8">feat\/x abc1234 green/);
  assert.match(b, /<tr class="click" data-key="9\|unit\|a\.bats"><td class="wrap"><span class="muted">\+<\/span> a\.<wbr>bats<\/td><td><span class="cchip state bad">Failed<\/span><\/td><td>unit<\/td><td class="n">4<\/td><td class="n bad">1<\/td><td class="n muted">0<\/td><td class="n muted">1<\/td><td class="n">1.25s<\/td><\/tr>/);
  assert.match(b, /<td class="n muted">0<\/td><td class="n">1m<\/td>/);
  assert.doesNotMatch(b, /5 tests in 2 suites/, "a lone lane's counts are the TESTS tile's, never a second line");
});

test("two lanes draw two headed blocks, each with its own run line, counts and suites", () => {
  const second = lane({ workflow: "playmode.yml", run: pickRun(5, { state: "green", event: "schedule" }), runs: [pickRun(5, { state: "green", event: "schedule" })], head: { tone: "plain", says: { role: "note", text: "34 tests in 1 suite: 0 failed, 1 skipped, 33 passed" } },
    totals: { ...TOTALS, failed: 0, failed_suites: 0 }, rows: [srowOf({ suite: "p.Play", state: "passed", level: "ok", failed: 0 }, "1.25s", 5)], view: ttable({ total: 1, shown: 1 }) });
  showTests(tdata({ lanes: [lane({ head: { says: { role: "note", text: SAYS } } }), second], totals: { ...TOTALS, suites: 3 } }));
  const b = tests_.innerHTML;
  const heads = [...b.matchAll(/<h3 class="sec[^"]*" id="sec-tests-(\d)">([^<]*)/g)].map((m) => [m[1], m[2]]);
  assert.deepEqual(heads, [["0", "test "], ["1", "playmode "]], "a lane is named by its workflow file, no path or extension");
  assert.match(b, /<div class="cline bad">5 tests in 2 suites: 1 failed, 1 skipped, 3 passed<\/div>/, "a lane among several says its own counts, the server's words");
  assert.match(b, /<h3 class="sec bad" id="sec-tests-0">/, "a lane with a failed suite is red");
  assert.match(b, /<h3 class="sec" id="sec-tests-1">/, "a green lane is not");
  assert.equal((b.match(/<select data-twin="run"/g) || []).length, 2, "a run picker for each lane");
  assert.match(b, /<option value="5">main abc1234 nightly green/, "the nightly is named");
  assert.match(b, /34 tests in 1 suite: 0 failed, 1 skipped, 33 passed/);
  assert.equal((b.match(/<table class="tbl">/g) || []).length, 2, "a table for each lane");
  assert.ok(b.indexOf("sec-tests-0") < b.indexOf(" a.<wbr>bats<") && b.indexOf(" a.<wbr>bats<") < b.indexOf("sec-tests-1") && b.indexOf("sec-tests-1") < b.indexOf(" p.<wbr>Play<"));
});

test("a pick in one lane keeps the runs another lane was pinned to, and a lane left alone follows its default", () => {
  const a = lane({ pinned: true, run: pickRun(8, { state: "green", branch: "feat/x" }) });
  const second = lane({ workflow: "playmode.yml", run: pickRun(5), runs: [pickRun(5), pickRun(4)] });
  showTests(tdata({ lanes: [a, second] }));
  const b = tests_.innerHTML;
  assert.match(b, /aria-label="CI run of playmode"><option value="8" selected>default \(latest nightly\)<\/option><option value="8,5">/, "the pinned lane's run rides along");
  assert.match(b, /<option value="8,4">/);
  assert.match(b, /aria-label="CI run of test"><option value="">default[^<]*<\/option><option value="9">[^<]*<\/option><option value="8" selected>/, "no other lane is pinned, so nothing rides along");
  const pick = run("tblPatch")({ type: "change", target: { dataset: { twin: "run" }, value: "8,4" } });
  assert.equal(run(`tblSet('', { run: '${pick.run}' }, 't')`), "trun=8%2C4");
});

test("a lane with no finished run keeps its name and says why, with no picker and no table", () => {
  showTests(tdata({ lanes: [lane(), lane({ workflow: "soak.yml", run: null, runs: [], rows: [], totals: { ...TOTALS, suites: 0, tests: 0, failed: 0, failed_suites: 0 }, head: { count: null, tone: "plain" }, empty: "soak.yml: no finished run in the ledger", view: ttable({ total: 0, shown: 0 }) })] }));
  const b = tests_.innerHTML;
  assert.match(b, /<h3 class="sec" id="sec-tests-1">soak<\/h3><div class="panel muted">soak.yml: no finished run in the ledger/);
  assert.equal((b.match(/<select data-twin="run"/g) || []).length, 1, "only the lane with a run has a picker");
  assert.doesNotMatch(b, /down/, "a missing run is a note, not an error");
});

test("a lane lists its suites in the order the server sends, the failed first", () => {
  showTests(tdata({ lanes: [lane({ rows: [srowOf({ suite: "bad.bats" }), srowOf({ suite: "ok.bats", failed: 0, state: "passed", level: "ok" })] })] }));
  const b = tests_.innerHTML;
  assert.ok(b.indexOf(" bad.<wbr>bats<") < b.indexOf(" ok.<wbr>bats<"));
});

test("the counts of every lane add up in the tests tile and match the lanes' own", () => {
  const d = tdata({ lanes: [lane(), lane({ workflow: "b.yml", totals: { ...TOTALS, tests: 7 } })], totals: { ...TOTALS, tests: 12, suites: 4 } });
  assert.match(run("testsTiles")(d), /<span class="tv">12<\/span>/);
  assert.equal(d.lanes[0].totals.tests + d.lanes[1].totals.tests, 12, "fixture: the lanes sum to the header");
});

test("a suite whose failures are all quarantined is amber, and its tests say quarantined", async () => {
  showTests(tdata({ lanes: [lane({ rows: [srowOf({ failed: 0, quarantined: 1, state: "quarantined", level: "warn" })] })] }));
  assert.match(tests_.innerHTML, /<td class="wrap"><span class="muted">\+<\/span> a\.<wbr>bats<\/td><td><span class="cchip state warn">Quarantined<\/span><\/td><td>unit<\/td><td class="n">4<\/td><td class="n muted">0<\/td><td class="n warn">1<\/td>/);
  cases = cdata([{ name: "held one", fullname: "A.held", result: "quarantined", time: 0.2, message: "Expected 1" }], { quarantined: 1 });
  fire(tests_, "click", { type: "click", target: srow("9|unit|a.bats") });
  await settled();
  assert.match(tests_.innerHTML, /<span class="cchip state warn">Quarantined<\/span> held one/);
  assert.match(tests_.innerHTML, /<div data-tbl="c"><div id="cas-tiles"><div class="kb-tiles stiles kb-scroll">.*<button class="kb-tile" data-ts="quarantined"><span class="tl">quarantined<\/span><span class="tv">1<\/span><\/button>/);
  assert.match(tests_.innerHTML, /<tr class="sel click" data-key="9\|unit\|a\.bats"><td class="wrap"><span class="muted">-<\/span> a\.<wbr>bats<\/td><td><span class="cchip state warn">/, "the opened suite is marked");
  assert.match(tests_.innerHTML, /<td colspan="8">/, "the detail spans every column");
});

test("the Quarantine table lists each held test under each lane's line with its nightly link", () => {
  showTests(tdata({ quarantine: qdata() }));
  const b = tests_.innerHTML;
  assert.ok(b.indexOf('data-tbl="t"') < b.indexOf('id="sec-quarantine"'), "below the suites");
  assert.match(b, /<h2 class="sec" id="sec-quarantine">Quarantine <span class="n">2<\/span><\/h2>/);
  assert.match(b, /<div class="cline cbody"><span class="bad">unity-core-playground: 2 quarantined[^<]*<\/span> <a href="https:\/\/github.com\/o\/play\/actions\/runs\/43215863750"[^>]*>nightly<\/a>/);
  assert.match(b, /<div data-tbl="q">.*id="qtn-q"/s);
  assert.match(b, /<td class="wrap">P\.<wbr>Gone<\/td><td><a [^>]*href="#projects\?q=unity-core-playground"[^>]*>unity-core-playground<\/a><\/td><td><a [^>]*href="#tasks\?q=id:=ucp-1"[^>]*>ucp-1<\/a><\/td><td>2026-11-10<\/td><td class="n bad">ended<\/td><td class="muted">failing<\/td>/);
  assert.match(b, /<td class="n">8d<\/td><td class="ok">now passing<\/td>/);
  assert.match(b, /data-ts="ended"/);
  // no run picked still lists the quarantine
  showTests(tdata({ lanes: [], quarantine: qdata() }));
  assert.match(tests_.innerHTML, /id="sec-quarantine"/);
  // a bad file is the section's red line; no repo with a quarantine is no section
  showTests(tdata({ quarantine: qdata({ lines: [], rows: [], error: "quarantine.json: EOF", view: qview({ total: 0, shown: 0 }) }) }));
  assert.match(tests_.innerHTML, /<div class="cline cbody"><span class="bad">quarantine.json: EOF<\/span><\/div>/);
  assert.match(tests_.innerHTML, /No quarantine lists its tests yet\./);
  showTests(tdata({ quarantine: null }));
  assert.doesNotMatch(tests_.innerHTML, /sec-quarantine/);
});

test("the suites and the Quarantine each draw the page they are sent under their own pager", () => {
  const pager = { page: 1, pages: 2, per: 100 };
  showTests(tdata({ lanes: [lane({ view: ttable({ total: 150, shown: 150, pager }) })], quarantine: qdata({ view: qview({ total: 120, shown: 120, pager }) }) }));
  const b = tests_.innerHTML, q = b.indexOf('id="sec-quarantine"');
  assert.match(b.slice(0, q), /<div id="tst-body" class="tbl-body">.*<nav class="tpager".*rows 1-100 of 150<\/span><\/nav><\/div><\/div>/s, "the suites' pager inside their data-tbl");
  assert.match(b.slice(q), /<nav class="tpager".*rows 1-100 of 120<\/span><\/nav>/s);
  assert.doesNotMatch(b, /not shown/);
  showTests(tdata({ quarantine: qdata() }));
  assert.doesNotMatch(tests_.innerHTML, /tpager/, "negative control: one page each");
});

test("a Quarantine chip re-reads the tests under the q keys, and the suites' keys ride along", async () => {
  showTests(tdata({ quarantine: qdata() }));
  run("st.views.infra = 'tq=tier%3Aui&trun=8'");
  tests = tdata({ quarantine: qdata() });
  asked.length = 0;
  const chip = { dataset: {}, closest: (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "q" } } : sel === "[data-ts]" ? { dataset: { ts: "ended" } } : null) };
  fire(tests_, "click", { type: "click", target: chip });
  await settled();
  assert.deepEqual(asked, ["/api/tests?tq=tier%3Aui&trun=8&qs=ended"]);
  assert.equal(run("tblParams(st.views.infra, QTN_PRE).toString()"), "qs=ended");
  run("st.views.infra = ''");
  tests = {};
});

const FCOLS = ["case", "verdict", "fails", "bound", "flips", "cause", "patterns"];
const fchip = (text) => ({ role: "chip", text });
const fcase = (o) => ({ case: "P.Gate.Opens", class: "P.Gate", verdict: "flaky", level: "warn", f: 9, n: 400, fails: fchip("9/400"), upper: 0.041, bound: fchip("4.1%"), flip_count: 3, flips: fchip("3o"), cause: "clock", patterns: ["wait", "clock"], ...o });
const FSAYS = "gate false-red, 7 days: 22 of 1,015 (2.2%)  budget 0.5%";
const fdata = (o = {}) => ({
  repo: "O/yard", scored: NOW() - 120, cases: 4, gate: { says: FSAYS, level: "bad" }, stale: null, error: null,
  rows: [
    fcase({ case: "P.Gate.Locks", verdict: "broken", level: "bad", f: 50, n: 50, fails: fchip("50/50"), upper: 1, bound: fchip("100.0%"), flip_count: 0, flips: fchip("0"), cause: "", patterns: [] }),
    fcase(),
    fcase({ case: "P.Fence.Shuts", fails: fchip("4/200"), bound: fchip("8.0%"), flip_count: 2, flips: fchip("2"), cause: "order", patterns: ["static"] }),
  ],
  table: { q: "", state: "", sort: "", dir: "", total: 3, shown: 3, states: [{ name: "flagged", n: 3 }, { name: "flaky", n: 2 }, { name: "broken", n: 1 }, { name: "thin", n: 0 }, { name: "stable", n: 1 }, { name: "all", n: 4 }], columns: FCOLS.map(tcol),
    facets: [{ key: "verdict", on: [], clear: "", values: [{ value: "flaky", n: 2, pct: 67, on: false, q: "verdict:flaky" }, { value: "broken", n: 1, pct: 33, on: false, q: "verdict:broken" }] }] },
  ...o,
});

test("the Flake table lists each case with its verdict, fails/runs, bound, flips, cause and patterns, and the gate footer", () => {
  showTests(tdata({ quarantine: qdata(), flake: fdata() }));
  const b = tests_.innerHTML;
  assert.ok(b.indexOf('id="sec-quarantine"') < b.indexOf('id="sec-tests-flake"'), "below the quarantine");
  assert.match(b, /<div data-tbl="f">.*id="flk-q"/s, "its own search box under the f keys");
  for (const h of ["case", "verdict", "fails/runs", "bound95", "flips", "cause", "patterns"]) assert.match(b.slice(b.indexOf('data-tbl="f"')), new RegExp(`data-label="${h.replace("/", "\\/")}"`), `${h} header`);
  assert.match(b, /data-ts="flaky"/, "the verdict chip");
  assert.match(b, /data-ts="broken"/);
  assert.match(b, /class="tfilters"/, "the facet row");
  assert.match(b, /<td class="wrap">P\.<wbr>Gate\.<wbr>Locks<\/td><td><span class="cchip state bad">Broken<\/span><\/td><td class="n">50\/50<\/td><td class="n">100\.0%<\/td><td class="n">0<\/td><td class="muted">-<\/td><td class="wrap muted">-<\/td>/);
  assert.match(b, /<td class="wrap">P\.<wbr>Gate\.<wbr>Opens<\/td><td><span class="cchip state warn">Flaky<\/span><\/td><td class="n">9\/400<\/td><td class="n">4\.1%<\/td><td class="n" title="[^"]*order flip[^"]*">3o<\/td><td class="">clock<\/td><td class="wrap muted">wait clock<\/td>/);
  assert.match(b, new RegExp(`<div class="cline bad">${FSAYS.replace(/[()%.]/g, "\\$&")}</div><div class="cline muted">scored 2m ago, 4 cases in O/yard</div>`));
  assert.doesNotMatch(b, /flake\.json is/);
});

test("a stale score shows the stale line and a malformed file the parse-error line; no file draws nothing", () => {
  const stale = "flake.json is 40 h old (over 36 h): the score runs after each schedules-sync, so it has stopped";
  showTests(tdata({ flake: fdata({ stale }) }));
  assert.match(tests_.innerHTML, new RegExp(`<div class="kb-card err">${stale.replace(/[()]/g, "\\$&")}</div>`));
  assert.match(tests_.innerHTML, /P\.<wbr>Gate\.<wbr>Opens/, "the rows still list");
  showTests(tdata({ flake: fdata({ repo: null, error: "flake.json: expected value at line 1 column 1", rows: [], cases: 0, gate: null, scored: null, table: { ...fdata().table, total: 0, shown: 0, facets: [] } }) }));
  assert.match(tests_.innerHTML, /<div class="kb-card err">flake\.json: expected value at line 1 column 1<\/div>/);
  assert.match(tests_.innerHTML, /No score to list\./);
  assert.doesNotMatch(tests_.innerHTML, /scored .* ago/);
  showTests(tdata({ flake: fdata({ repo: null, rows: [], cases: 0, gate: null, scored: null, table: { ...fdata().table, total: 0, shown: 0 } }) }));
  assert.doesNotMatch(tests_.innerHTML, /sec-tests-flake/, "negative control: no file, no block");
  // a file from before the window was scored has no gate line
  showTests(tdata({ flake: fdata({ gate: null }) }));
  assert.doesNotMatch(tests_.innerHTML, /gate false-red/);
});

test("a Flake chip re-reads the tests under the f keys, and the other tables' keys ride along", async () => {
  showTests(tdata({ quarantine: qdata(), flake: fdata() }));
  run("st.views.infra = 'tq=tier%3Aui&qs=ended'");
  tests = tdata({ quarantine: qdata(), flake: fdata() });
  asked.length = 0;
  const chip = { dataset: {}, closest: (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "f" } } : sel === "[data-ts]" ? { dataset: { ts: "broken" } } : null) };
  fire(tests_, "click", { type: "click", target: chip });
  await settled();
  assert.deepEqual(asked, ["/api/tests?tq=tier%3Aui&qs=ended&fs=broken"]);
  assert.equal(run("tblParams(st.views.infra, FLK_PRE).toString()"), "fs=broken");
  run("st.views.infra = ''");
  tests = {};
});

test("the repo picker sits above the lanes, and a new repo drops the picked runs", () => {
  showTests(tdata({ repos: ["o/play", "o/binks"], repo: "o/binks" }));
  assert.match(tests_.innerHTML, /<select data-twin="repo" data-tclear="run" aria-label="repo"><option value="o\/play">o\/play<\/option><option value="o\/binks" selected>o\/binks<\/option><\/select><\/div>/);
  assert.match(tests_.innerHTML, /<option value="9">main abc1234 red/, "a run is named by branch, commit and result, its repo is the picker's");
  const pick = run("tblPatch")({ type: "change", target: { dataset: { twin: "repo", tclear: "run" }, value: "o/play" } });
  assert.deepEqual({ ...pick }, { repo: "o/play", run: "" });
  assert.equal(run("tblSet('trun=8', { repo: 'o/play', run: '' }, 't')"), "trepo=o%2Fplay");
});

test("a green run is one line that lists its suites through the passed chip", () => {
  showTests(tdata({ lanes: [lane({ rows: [], fold: "All green: 5 tests in 2 suites: 0 failed, 1 skipped, 4 passed" })] }));
  assert.match(tests_.innerHTML, /<button class="btn sm" data-ts="passed"[^>]*>All green: 5 tests in 2 suites/);
  assert.doesNotMatch(tests_.innerHTML, /data-key="9\|/);
});

test("a run with no artifacts says why, and no lane at all names the declared workflows", () => {
  showTests(tdata({ lanes: [lane({ rows: [], note: "this run uploaded no junit-* artifact", view: ttable({ total: 0, shown: 0 }) })] }));
  assert.match(tests_.innerHTML, /<div class="panel muted">this run uploaded no junit-\* artifact/);
  showTests(tdata({ lanes: [] }));
  assert.match(tests_.innerHTML, /No repo has a finished run of a declared test workflow in the ledger \(testWorkflows in the project map\)\./);
  assert.doesNotMatch(tests_.innerHTML, /<select data-twin="run"/);
});

test("opening a suite reads its tests then, failed first with result tiles counted over every test, and again closes it", async () => {
  showTests();
  // 310 failed in all, page 1 of 4 sent: the tile says the server's count, not the rows'.
  cases = cdata([{ name: "fails here", result: "failed", time: 0.2, message: "line 2: [ 1 -gt 2 ] failed" }, { name: "skipped one", result: "skipped", time: 0, message: "not on CI" }, { name: "passes", result: "passed", time: 0.1, message: "" }], { failed: 310, skipped: 1, passed: 1 }, { page: 1, pages: 4, per: 100 });
  asked.length = 0;
  fire(tests_, "click", { type: "click", target: srow("9|unit|a.bats") });
  await settled();
  assert.deepEqual(asked, ["/api/tests/cases?run=9&tier=unit&suite=a.bats"]);
  let b = tests_.innerHTML;
  assert.match(b, /<span class="cchip state bad">Failed<\/span> fails here <span class="muted">0.20s<\/span><pre class="joblog">line 2: \[ 1 -gt 2 \] failed<\/pre>/);
  assert.match(b, /<button class="kb-tile" data-tone="bad" data-ts="failed"><span class="tl">failed<\/span><span class="tv">310<\/span><\/button>/);
  assert.match(b, /<input id="cas-q" data-tsearch/);
  assert.match(b, /<div data-tbl="c">.*<nav class="tpager".*rows 1-100 of 312<\/span><\/nav>/s, "the cases' own pager, under their block");
  assert.doesNotMatch(b, /not shown/);
  assert.doesNotMatch(b, /data-cres|class="seg fseg"/, "no result chips beside the tiles");
  // A page pick is the cases' `cpg`, read again for the same suite.
  const pg = { dataset: { tpg: "2" } };
  asked.length = 0;
  fire(tests_, "click", { type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-tbl]" ? { dataset: { tbl: "c" } } : sel === "[data-tpg]" ? pg : null) } });
  await settled();
  assert.deepEqual(asked, ["/api/tests/cases?cpg=2&run=9&tier=unit&suite=a.bats"]);
  // A tile is a view key the server applies (`cs`), read again for the same suite.
  cases = cdata([{ name: "skipped one", result: "skipped", time: 0, message: "not on CI" }], { failed: 310, skipped: 1, passed: 1 });
  cases.table.state = "skipped";
  asked.length = 0;
  fire(tests_, "click", { type: "click", target: caseTile("skipped") });
  await settled();
  assert.deepEqual(asked, ["/api/tests/cases?cs=skipped&run=9&tier=unit&suite=a.bats"]);
  assert.match(run("st.views.infra"), /cs=skipped/);
  b = tests_.innerHTML;
  assert.match(b, /skipped one/);
  assert.doesNotMatch(b, /fails here|passes/);
  // Opened again, a suite shows all its tests.
  fire(tests_, "click", { type: "click", target: srow("9|unit|a.bats") });
  assert.doesNotMatch(tests_.innerHTML, /skipped one/);
  asked.length = 0;
  fire(tests_, "click", { type: "click", target: srow("9|unit|a.bats") });
  await settled();
  assert.deepEqual(asked, ["/api/tests/cases?run=9&tier=unit&suite=a.bats"]);
});

test("an opened suite is let go when no lane shows its run any more", async () => {
  showTests();
  run("tst.sel = '9|unit|a.bats'; Object.assign(cas, { run: 9, tier: 'unit', suite: 'a.bats', key: '9|unit|a.bats', data: { cases: [] } })");
  tests = tdata({ lanes: [lane({ run: pickRun(8, { state: "green" }) })] });
  await run("tst.refresh()");
  assert.equal(run("tst.sel"), null);
  assert.equal(run("cas.data"), null);
  tests = {};
});

test("the Tests table sorts under its own keys and the run picker names the run in the URL", async () => {
  showTests();
  run("st.views.infra = 'bq=x&tq=tier%3Aui&tsort=time&trun=8'");
  assert.equal(run("tblParams(st.views.infra, TESTS_PRE).toString()"), "tq=tier%3Aui&tsort=time");
  const pick = run("tblPatch")({ type: "change", target: { dataset: { twin: "run" }, value: "8" } });
  assert.deepEqual({ ...pick }, { run: "8" });
  assert.equal(run("tblSet('q=1', { run: '8' }, 't')"), "q=1&trun=8");
  asked.length = 0;
  await run("tst.refresh()");
  assert.deepEqual(asked, ["/api/tests?tq=tier%3Aui&tsort=time&trun=8"]);
  run("st.views.infra = ''");
});

test("the Pipelines table draws the described cells and uses the l table controls", () => {
  showPipes();
  const b = pipes_.innerHTML;
  assert.match(b, /Pipelines <span class="n">2/);
  assert.match(b, /data-tbl="l"/);
  assert.match(b, /<button class="thsort" data-tsort="/);
  assert.match(b, /data-key="o\/play\|.github\/workflows\/test.yml"/);
  assert.match(b, /<td class="bad" title="the last 2 runs failed">red<\/td>/);
  assert.match(b, /href="#projects\/unity-core-playground"/);
  assert.match(b, /Tests \(all\)/);
  assert.match(b, /fixture/, "cells come from the description, not the raw pipeline");
});

test("a Pipelines read that failed says why, with no table to draw", () => {
  showPipes({ rows: [], errors: ["the runs ledger could not be read"] });
  assert.match(pipes_.innerHTML, /Pipelines/);
  assert.match(pipes_.innerHTML, /the runs ledger could not be read/);
  showPipes();
});

test("opening a pipeline reads its detail then, and only then, and shows why, purpose, crons, jobs and its last runs", async () => {
  showPipes();
  pdetail = { row: prow(), purpose: { role: "note", text: "Every test, nightly" }, crons: [{ role: "note", text: "0 2 * * *" }], jobs: { role: "note", text: "EditMode, PlayMode" },
    night_title: { role: "title", text: "Tests (all) night" },
    runs: [{ id: 41, attempt: 1, started: NOW() - 7200, branch: "main", event: "schedule", title: { role: "title", text: "nightly" }, state: "red", conclusion: "failure", took: 1500, link: "#infra/runs/o%2Fplay%2F41" }],
    runs_table: tsum(["started", "result", "branch", "event", "title", "took"], 1, { links: [{ started: "#infra/runs/o%2Fplay%2F41" }] }) };
  pdetail.page = [{ id: "pipeline-detail", parts: [
    ...[["Purpose", "Every test, nightly"], ["Cron", "0 2 * * *"], ["Jobs", "EditMode, PlayMode"], ["Night title", "Tests (all) night"]].map(([label, text]) => ({ kind: "field", label, runs: [{ text: { text }, tone: "plain" }] })),
    { kind: "table", id: "prun", pre: "lr", hint: "search runs", cols: [{ key: "started", name: "Started" }], view: pdetail.runs_table, rows: [{ cells: [{ v: "2h ago", href: "#infra/runs/o%2Fplay%2F41" }] }] },
  ] }];
  const KEY = "o/play|.github/workflows/test.yml";
  asked.length = 0;
  fire(pipes_, "click", { type: "click", target: prowEl(KEY) });
  assert.match(pipes_.innerHTML, /<tr class="wdet"><td colspan="12"><div class="sdet">.*Reading/s);
  await settled();
  assert.deepEqual(asked, ["/api/pipelines/detail?repo=o%2Fplay&file=.github%2Fworkflows%2Ftest.yml"]);
  const b = pipes_.innerHTML;
  assert.match(b, /<b>Purpose<\/b> Every test, nightly/);
  assert.match(b, /<b>Cron<\/b> 0 2 \* \* \*/);
  assert.match(b, /<b>Jobs<\/b> EditMode, PlayMode/);
  assert.match(b, /<b>Night title<\/b> Tests \(all\) night/);
  assert.match(b, /<div data-tbl="lr"><div id="prun-tiles"><\/div><div class="tqbar"><input id="prun-q" data-tsearch/, "the Last runs bar sits in its own lr block");
  assert.match(b, /href="#infra\/runs\/o%2Fplay%2F41">2h ago<\/a>/, "the described last run links its record");
  asked.length = 0;
  fire(pipes_, "input", typed("prun-q", "lr", "branch:main"));
  await settled();
  assert.deepEqual(asked, ["/api/pipelines/detail?repo=o%2Fplay&file=.github%2Fworkflows%2Ftest.yml&lrq=branch%3Amain"], "a search re-reads the detail with the lr keys");
  assert.match(pipes_.innerHTML, /<b>Purpose<\/b> Every test, nightly/, "and the detail stays drawn");
  // A click on the open row closes it and drops its Last runs view.
  fire(pipes_, "click", { type: "click", target: prowEl(KEY) });
  assert.doesNotMatch(pipes_.innerHTML, /wdet/);
  assert.equal(run("st.views.infra"), "", "closing the pipeline drops its lr keys");
  pdetail = {};
});

test("the Pipelines table filters under its own l keys, apart from the Pools table's p", () => {
  showPipes();
  run("st.views.infra = 'pq=pool&lq=repo%3Aplay&ls=red'");
  assert.equal(run("tblParams(st.views.infra, PIP_PRE).toString()"), "lq=repo%3Aplay&ls=red");
  const pre = [...Object.values(run("INFRA_TABLES")), ...Object.values(run("MACHINE_TABLES")), ...Object.values(run("POOL_TABLES")),
    run("RUNS_PRE"), run("RJOBS_PRE"), run("PIP_PRE"), run("PRUN_PRE"), run("TESTS_PRE"), run("QTN_PRE"), run("CASES_PRE"), run("FLK_PRE"), ""];
  assert.equal(new Set(pre).size, pre.length, `every Infra table has its own view-key prefix: ${pre}`);
  // Jobs keeps the plain keys (""), so no prefix's keys may be another's: "h" + "sq" would read "hs" + "q".
  const keys = pre.flatMap((p) => ["q", "s", "sort", "dir", "pg"].map((k) => p + k));
  assert.equal(new Set(keys).size, keys.length, `no two Infra tables share a view key: ${keys}`);
  run("st.views.infra = ''");
});

// Runs, Pipelines and Tests are inner tabs of their own; the old Releases URLs open them.
test("the old Releases Builds and Tests URLs open Infra's Runs and Tests", () => {
  for (const [hash, inner, section] of [["#releases/builds", "runs", "runs"], ["#releases/tests", "tests", "tests"], ["#infra/runs", "runs", undefined], ["#infra/tests", "tests", undefined], ["#infra/quarantine", "tests", "quarantine"]]) {
    const r = ctx.route(hash);
    assert.deepEqual([r.tab, r.arg, r.section], ["infra", inner, section], hash);
  }
  assert.equal(run("innerOf('infra', 'runs')")[0], "runs");
  assert.equal(run("innerOf('infra', 'pipelines')")[0], "pipelines");
  assert.equal(run("innerOf('infra', 'quarantine')")[0], "tests");
  assert.equal(run("innerOf('infra', 'ci')")[0], "runners", "the retired CI tab is Runners");
});

test("Infra's strip counts runs needing a look on Runs, a red pipeline on Pipelines and a failed suite on Tests", () => {
  showBuilds(bdata({ look: true }));
  showTests();
  Object.assign(run("pip"), { data: pdata(), err: null });
  run("ist.data = null; st.arg = 'machines'; renderInfra()");
  const strip = () => parts["infra-main"].innerHTML;
  assert.match(strip(), /data-itab="runs" [^>]*>Runs <span class="pill warn">1<\/span>/);
  assert.match(strip(), /data-itab="pipelines" [^>]*>Pipelines <span class="pill warn">1<\/span>/);
  assert.match(strip(), /data-itab="tests" [^>]*>Tests <span class="pill warn">1<\/span>/);
  // Each element joins its own inner tab, hidden on another.
  assert.equal(runs.dataset.in, "runs");
  assert.equal(pipes_.dataset.in, "pipelines");
  assert.equal(tests_.hidden, true);
  run("st.arg = 'runs'; renderInfra()");
  assert.equal(runs.hidden, false);
  assert.equal(tests_.hidden, true);
  Object.assign(run("bld").data, { look: false });
  Object.assign(run("tst").data.totals, { failed_suites: 0 });
  Object.assign(run("pip").data, { red: 0 });
  run("renderInfra()");
  assert.match(strip(), /data-itab="runs" [^>]*>Runs<\/button>/);
  assert.match(strip(), /data-itab="pipelines" [^>]*>Pipelines<\/button>/);
  assert.match(strip(), /data-itab="tests" [^>]*>Tests<\/button>/);
  run("st.arg = ''");
});

test("a run's workflow cell opens its record and its repo cell its project", () => {
  LINKS = true;
  showBuilds(bdata());
  LINKS = false;
  assert.match(runs.innerHTML, /<td><a href="#projects\/binks">binks<\/a><\/td><td><a href="#infra\/runs\/binks%2F77">Tests<\/a><\/td>/);
});

test("a run's page reads the run by its repo and id, shows its newest attempt with its jobs and log, and says so when the ledger has none", async () => {
  builds = bdata({ rows: [red, { ...red, attempt: 1, started: red.started - 600 }] }); // the ledger order: newest attempt first
  detail = rdetail();
  asked.length = 0;
  run('st.tab = "infra"; st.arg = "runs"; st.page = "runs/binks/77"');
  await run("TABS.infra.show()");
  for (let i = 0; i < 4; i++) await settled();
  assert.equal(asked[0], "/api/builds?bq=repo%3A%3Dbinks+id%3A%3D77", "a Forgejo run id is an index within its repo");
  assert.ok(asked.includes("/api/builds/log?forge=github.com&repo=binks&run_id=77&attempt=2"), "the newest attempt's log");
  let h = run("runPage()");
  assert.match(h, /<div class="bhead" id="sec-run"><span>CI runs \/ <b>binks\/77<\/b><\/span><a class="btn sm" href="#infra\/runs">All runs<\/a><\/div>/);
  assert.match(h, /<b>Run<\/b> github.com binks #77 attempt 2/);
  assert.match(h, /<pre class="joblog">FAIL: step 3 exited 1<\/pre>/);
  builds = bdata({ rows: [] });
  // The retired #infra/ci/<id> still opens the run.
  run('st.page = "ci/99"');
  await run("TABS.infra.show()");
  for (let i = 0; i < 4; i++) await settled();
  assert.equal(asked.at(-1), "/api/builds?bq=id%3A%3D99", "a bare id is that id in any repo");
  h = run("runPage()");
  assert.match(h, /No CI run 99 in the ledger's 30 days\./);
  run('st.page = ""; showRunPage()');
  builds = {};
});

test("a run's page keeps its own Jobs table under the j keys, which a search re-reads, and leaving the page drops", async () => {
  builds = bdata({ rows: [red] });
  detail = rdetail();
  run('st.tab = "infra"; st.page = "runs/binks/77"; st.views.infra = ""; TABS.infra.show()');
  for (let i = 0; i < 4; i++) await settled();
  assert.match(run("runPage()"), /<div data-tbl="j"><div id="runj-tiles"><\/div><div class="tqbar"><input id="runj-q" data-tsearch/);
  asked.length = 0;
  fire(infraMain, "input", typed("runj-q", "j", "result:success"));
  await settled();
  assert.deepEqual(asked, ["/api/builds/detail?forge=github.com&repo=binks&run_id=77&attempt=2&jq=result%3Asuccess"]);
  assert.equal(run("st.views.infra"), "jq=result%3Asuccess");
  run('st.page = ""; showRunPage()');
  assert.equal(run("st.views.infra"), "", "leaving the run's page drops its Jobs view");
  builds = {};
});

test("a run read still in flight when its page resets fills its own objects, not the reset ones", async () => {
  detail = rdetail();
  const o = { log: null, detail: null };
  const read = run("readRun")(o, red);
  Object.assign(o, { log: null, detail: null }); // runFresh on a page change
  await read;
  assert.deepEqual([o.log, o.detail], [null, null]);
});
