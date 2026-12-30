// Unit tests for the Releases tab (.local/src/agent-web/static/releases.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context, as the
// browser loads them; only the DOM is a stub. What an app row says is hub_core::releases,
// tested in Rust; this checks that the page draws them and turns each click into the view it asks for.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : (() => el())),
  set: (t, k, v) => { t[k] = v; return true; },
});
const on = {};
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const box = Object.assign(part(), { addEventListener: (ev, f) => { (on[ev] ||= []).push(f); } });
const fire = (ev, e) => (on[ev] || []).forEach((f) => f(e));
const parts = { "rel-head": part(), "rel-facets": part(), "rel-tiles": part(), "rel-body": part(), "rel-tail": part() };
const doc = { body: el(), getElementById: (id) => (id === "releases" ? box : parts[id] || el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, activeElement: null, hidden: false };
const asked = [];
const posted = [];
let body = {};
let cl = {};
let builds = {};
let detail = {};
// What /api/releases/app answers for the app's page (hub_core::releases::status): all well.
const STATUS = { level: "ok", banner: { role: "note", text: "Operational" }, newest: null, monitor: "", context: [], at: 0, errors: [], checks: [], unchecked: [], groups: ["binks"], incidents: [] };
let status = STATUS;
let lanes = {};
let relpage = {};
let verpage = {};
let appsNow = null;
// What /api/settings/apps?app= answers: one app's flags (hub_core::app_flags::of_app).
const noFlags = { error: null, repo: "o/home-config", git_ref: "master", apps: [], links: [] };
let appFlagsNow = noFlags;
let refuseSet = "";
let yes = true;
const prompts = [];
const loc = { pathname: "/", hash: "" };
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  confirm: (m) => { prompts.push(m); return yes; },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: loc,
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url, o) => {
    asked.push(url);
    if (o?.method === "POST") posted.push({ url, body: JSON.parse(o.body) });
    if (url === "/api/action/flag-set" && refuseSet) return { ok: false, status: 400, headers: { get: () => "text/plain" }, text: async () => refuseSet };
    const text = url.startsWith("/api/builds/log");
    const json = url.startsWith("/api/builds/detail") ? detail : url.startsWith("/api/builds") ? builds : url.startsWith("/api/releases/changelog") ? cl : url.startsWith("/api/releases/app") ? status : url.startsWith("/api/releases/lanes") ? lanes : url.startsWith("/api/releases/release") ? relpage : url.startsWith("/api/releases/version") ? verpage : url === "/api/settings/apps" ? appsNow : url.startsWith("/api/settings/apps?app=") ? appFlagsNow : body;
    return { ok: true, status: 200, headers: { get: () => (text ? "text/plain" : "application/json") }, json: async () => json, text: async () => "FAIL: step 3 exited 1" };
  },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "changelog.js", "charts.js", "app.js", "table.js", "log.js", "infra.js", "actions.js", "jobs.js", "ci.js", "page.js", "schedules.js", "releases.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx);
const run = (src) => vm.runInContext(src, ctx);
const relst = run("relst");
// A read lands over a few ticks (fetch, json, the query cache's tell): let them all run.
const settled = async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r)); };
// Each test reads afresh: what an earlier one read is dropped. Not QUERY.clear(): a new entry's rev
// starts at 0 again, and the tab, which took the old entry at the same rev, would skip its answer.
const forget = () => run("for (const e of QUERY.values()) Object.assign(e, { data: undefined, err: null, errPath: null, path: null, at: 0, stale: true })");

const col = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
const table = {
  q: "", state: "", sort: "", dir: "", total: 2, shown: 2,
  states: [{ name: "all", n: 2 }, { name: "attention", n: 1 }, { name: "ok", n: 1 }],
  columns: ["project", "stage", "live", "status", "checks", "channels", "released", "last_deploy"].map(col),
  facets: [],
};
const NOW = () => Math.round(Date.now() / 1e3);
const drift = {
  project: "binks", channel: "prod", id: "binks-prod", label: "prod binks-prod", where: "home-k3s", tag: "v2", status: "drift", status_text: { role: "chip", text: "drift" }, status_level: "bad", watch_level: "bad", level: "bad",
  pinned: { value: "v2", source: "manifest" }, live: { value: "v1", source: "k8s", image: "reg/binks:v1", error: null },
  pinned_text: { role: "sub", text: "v2" }, live_text: { role: "sub", text: "v1" }, telemetry_text: { role: "note", text: "0/1" }, deps_text: { role: "note", text: "unity-core v0.5.0" }, deps: ["unity-core"],
  telemetry: [{ watch: "binks-probe", state: "TRIP", level: "bad", since: 1793942659 }], drift_since: 1793942659, probed_at: 1793942700,
  prev_text: { role: "sub", text: "v0" }, last_deploy_text: { role: "note", text: "11-06 15:00 fail" }, deploy_level: "warn",
  deploys: { source: "o/r", error: null, prev: "v0", last: { version: "v2", state: "fail", at: 1793942659 }, history: [
    { version: "v2", state: "fail", at: 1793942659, url: "https://github.test/run/9" },
    { version: "v1", state: "ok", at: 1793942000, url: "javascript:alert(1)" },
  ] },
};
const unread = {
  ...drift, channel: "beta", id: "binks-steam-beta", label: "beta binks-steam-beta", where: "steam", status: "unknown", status_text: { role: "chip", text: "not read" }, status_level: "warn", level: "warn",
  pinned: { value: null, source: "tag" }, live: { value: null, source: "steam", image: null, error: { role: "note", text: "steam GetAppBetas failed" } },
  pinned_text: { role: "sub", text: "-" }, live_text: { role: "sub", text: "?" }, telemetry: [], drift_since: null, deploys: { source: "o/r", error: null, prev: null, last: null, history: [] },
};
const binks = {
  project: "binks", live_text: { role: "sub", text: "v1 prod" }, status: "drift", status_text: { role: "chip", text: "drift" }, level: "bad", checks: { says: { role: "note", text: "Partial outage: chat" }, level: "bad" }, channels_text: { role: "note", text: "1 drift, 1 not read" }, unread: 1,
  last_deploy_text: { role: "note", text: "11-06 15:00 fail" }, deploy_level: "warn", channels: [drift, unread], lead: 1, others_text: { role: "note", text: "beta 1 not read" },
  stage: "alpha", stage_text: { role: "note", text: "alpha: no alpha target deployed" }, stage_level: "warn", coverage_text: { role: "note", text: "prev 1/1, deployed 1/2 (1 none declared)" },
  builds: [
    { tag: "binks-v3", workflow: "Release builds", state_text: { role: "note", text: "in progress 12m" }, level: "ok", live: true, started_text: { role: "note", text: "11-11 16:20" }, ended_text: { role: "note", text: "-" }, url: "https://github.com/o/binks/actions/runs/30" },
    { tag: "binks-v2", workflow: "Steam (binks)", state_text: { role: "note", text: "cancelled" }, level: "ok", live: false, started_text: { role: "note", text: "11-05 10:00" }, ended_text: { role: "note", text: "11-05 10:01" }, url: "javascript:alert(1)" },
  ],
  line: "release", released_text: { role: "note", text: "v2 11-05" }, history: [
    { tag: "binks-v2", href: "#releases/apps/binks%2Fbinks-v2", version: "2", at: 1793900000, at_text: { role: "note", text: "11-05" }, prev: "binks-v1", prev_text: { role: "sub", text: "binks-v1" }, reached: [{ id: "binks-prod", channel: "prod", at: 1793942000, how: "deploy" }], reached_text: { role: "note", text: "binks-prod 11-06" }, prs: [12, 14], prs_text: { role: "note", text: "#12, #14" }, rows: ["agent-runtime:ar-7"], rows_text: { role: "note", text: "ar-7" } },
    { tag: "binks-v1", href: "#releases/apps/binks%2Fbinks-v1", version: "1", at: 1793000000, at_text: { role: "note", text: "10-26" }, prev: null, prev_text: { role: "sub", text: "first tag" }, reached: [], reached_text: { role: "note", text: "not recorded" }, prs: [], prs_text: { role: "note", text: "none merged" }, rows: [], rows_text: { role: "note", text: "none merged" } },
  ],
};
// A list as the server serves it (hub_core::table::Summary over one Row): every row on one page,
// each column with the role its Row gives it.
const served = (rows, keys, lead, glance = []) => ({ rows, table: {
  q: "", state: "", sort: "", dir: "", total: rows.length, shown: rows.length, states: [{ name: "all", n: rows.length }],
  columns: keys.map((k) => ({ ...col(k), role: k === lead ? "lead" : glance.includes(k) ? "glance" : "" })), facets: [],
} });
// An app's three lists, as /api/releases?app= serves them (agent-web releases::TABLES).
const tablesOf = (a) => ({
  channels: served(a.channels, ["channel", "id", "live", "pinned", "status", "where"], "channel", ["live", "status", "where"]),
  history: served(a.history, ["tag", "at", "prev", "reached", "prs", "rows"], "tag", ["at", "reached"]),
  builds: served(a.builds, ["tag", "workflow", "state", "started", "ended"], "tag", ["state", "started"]),
});
const appData = (a) => data({ app: a, tables: tablesOf(a) });
// The Apps page as hub_core::releases::page describes it (hub_core::view), tested in Rust for what
// each line and cell says; these tests pin how releases.js wires it around the shared table.
const note = (text) => ({ role: "note", text });
const vrun = (text, tone = "plain", href) => ({ text: note(text), tone, ...(href ? { href } : {}) });
const vline = (...runs) => ({ kind: "line", runs });
const VCOLS = [["project", "app"], ["stage", "stage"], ["live", "deployed"], ["status", "status"], ["checks", "checks"], ["channels", "channels"], ["released", "released"], ["last_deploy", "last deploy"]].map(([key, name]) => ({ key, name }));
const binksRow = { go: { key: "app", pick: "binks", how: "set" }, cells: [
  { v: "binks", href: "#projects/binks" }, { v: "alpha", tone: "warn", tip: note("alpha: no alpha target deployed") }, { v: "v1 prod" }, { v: "drift", tone: "bad" },
  { v: "Partial outage: chat", tone: "bad" }, { v: "1 drift, 1 not read", tone: "warn" }, { v: "v2 11-05" }, { v: "11-06 15:00 fail", tone: "warn" },
] };
const LEAD = [vline(vrun("2 apps: 1 drift, 1 ok", "head"), vrun("refreshed 10:58 (2m ago)", "dim")), vline(vrun("1 channel not read: steam GetAppBetas failed (1)", "warn"))];
const RUNS_READING = vline(vrun("Release runs: reading...", "dim"));
const appsPage = ({ tone = "warn", count = "1", lead = LEAD, rows = [binksRow], empty = "No app matches.", view = table, coverage = "prev 2/2, deployed 1/2", runs = RUNS_READING } = {}) => [{
  id: "table", head: { name: { role: "title", text: "Apps" }, count, tone, says: note("What is deployed where, and which builds made it?") },
  parts: [...lead, { kind: "table", pre: "", id: "rel", hint: "search, or stage:alpha channel:prod status:drift", view, cols: VCOLS, rows, empty: note(empty) },
    ...(coverage ? [{ kind: "fold", fold: { key: "rel-coverage" }, name: { role: "title", text: "Coverage" }, parts: [vline(vrun(coverage))] }] : []), runs],
}];
const data = (o = {}) => ({ errors: [], page: appsPage(o.apps), tags: ["binks-v2", "binks-v1"], ...o });

const target = (attrs, tr = null, ch = null) => ({
  dataset: attrs,
  closest: (sel) => (sel === 'tr[data-vk="app"]' ? tr : sel === "tr.rc" ? ch : sel === "[data-ts]" && "ts" in attrs ? { dataset: attrs } : null),
});
const show = (d = data()) => {
  run("st.tab = 'releases'; st.page = ''; relCh = null");
  Object.assign(relst, { data: d, err: null, sel: null });
  Object.assign(run("relcl"), { project: null, tag: "", data: null, err: null });
  run("relst.render()");
};
const APP = { dataset: { vk: "app", vv: "binks" } };
const clickApp = () => fire("click", { type: "click", target: target({}, APP) });
// The app's page as the router opens it (`#releases/apps/<name>`): the read asks for the app,
// whose changelog is read once it lands.
const PAGE = { app: binks, tables: tablesOf(binks), app_links: { project: "#projects/binks" } };
const page = async (d = data(PAGE), name = "binks", log = changelog()) => {
  forget();
  run(`st.tab = 'releases'; st.arg = 'apps'; st.page = 'apps/${name}'; relCh = null; relOpened = null`);
  Object.assign(run("relcl"), { project: null, tag: "", data: null, err: null });
  Object.assign(relst, { data: null, err: null });
  // The server echoes the app it was asked for (releases::Shown::asked).
  [body, cl] = [{ asked: name, ...d }, log];
  asked.length = 0;
  await run("TABS.releases.show()");
  await settled();
};
const clickChannel = (id) => fire("click", { type: "click", target: target({}, null, { dataset: { ch: `binks|${id}` } }) });

test("the head is the page's with the Queue build action, then its question and the lines over the apps; Coverage and the runs count under them", () => {
  show();
  const h = box.innerHTML;
  assert.match(h, /<div class="kb-phead"><h2 class="sec warn" id="sec-releases">Apps <span class="n">1<\/span><\/h2><div class="kb-pact"><button type="button" class="btn primary" data-dlgopen="rel-new">Queue build<\/button><\/div><\/div><div class="cline"><span class="muted">What is deployed where, and which builds made it\?<\/span><\/div><div class="cline cbody">2 apps: 1 drift, 1 ok <span class="muted">refreshed 10:58 \(2m ago\)<\/span><\/div><div class="cline cbody"><span class="warn">1 channel not read: steam GetAppBetas failed \(1\)<\/span><\/div>/);
  assert.match(h, /<details class="cfold" data-k="rel-coverage"><summary>Coverage<\/summary><div class="cline cbody">prev 2\/2, deployed 1\/2<\/div><\/details>/);
  const app = h.indexOf('data-vv="binks"');
  assert.ok(app > 0 && h.indexOf("rel-coverage") > app, "Coverage after the apps");
  assert.ok(h.indexOf("Release runs: reading...") > h.indexOf("rel-coverage"), "the runs count last");
  assert.doesNotMatch(h, /REFRESHED/, "a time is not a count");
  show(data({ apps: { tone: "plain" } }));
  assert.match(box.innerHTML, /<h2 class="sec" id="sec-releases">Apps /, "a plain head");
});

test("no snapshot draws the page's unread line and its empty words, never a stale table", () => {
  const lead = [vline(vrun("not read", "head")), vline(vrun("unread: release-state show: no snapshot yet", "warn"))];
  show(data({ apps: { lead, rows: [], empty: "No apps.", count: "0", view: { ...table, total: 0, shown: 0 } } }));
  assert.match(box.innerHTML, /<span class="warn">unread: release-state show: no snapshot yet<\/span>/);
  assert.match(box.innerHTML, /No apps\./);
  assert.doesNotMatch(box.innerHTML, /data-vv=/);
});

test("a failed read looks like one", () => {
  show({ page: [], errors: ["release-state: boom"] });
  assert.match(box.innerHTML, /release-state: boom/);
  assert.doesNotMatch(box.innerHTML, /Loading/);
});

test("an app is one row of the served cells: its name links to its Projects card, the row opens its page", () => {
  show();
  const b = box.innerHTML;
  assert.match(b, /<tr data-vk="app" data-vv="binks" data-vhow="set" class="click"><td><a href="#projects\/binks">binks<\/a><\/td><td class="warn" title="alpha: no alpha target deployed">alpha<\/td><td>v1 prod<\/td><td class="bad">drift<\/td>/);
  assert.match(b, /data-label="checks"><button class="thsort" data-tsort="checks"/, "the app's Gatus banner is a column of its own");
  assert.match(b, /data-label="deployed"><button class="thsort" data-tsort="live"/, "a deploy is not the app being live");
  assert.match(b, /placeholder="search, or stage:alpha channel:prod status:drift"/);
  assert.equal(b.match(/data-vk="app"/g).length, 1, "one row per app, not one per channel");
});

test("a click on an app goes to its page, keeping the view for the way back; its name goes to its Projects card", () => {
  show();
  run("st.views.releases = 's=attention'");
  loc.hash = "";
  clickApp();
  assert.equal(loc.hash, "#releases/apps/binks?s=attention");
  assert.doesNotMatch(box.innerHTML, /binks-prod/, "nothing opens inline");
  loc.hash = "";
  fire("click", { type: "click", target: { dataset: {}, closest: (sel) => (sel === "a" ? {} : sel === 'tr[data-vk="app"]' ? APP : null) } });
  assert.equal(loc.hash, "", "the name's link is the browser's");
  run("st.views.releases = ''");
});

test("the router opens an app's page on the Apps inner tab", () => {
  const r = run("route('#releases/apps/binks?s=ok')");
  assert.deepEqual([r.tab, r.arg, r.page, r.query], ["releases", "apps", "apps/binks", "s=ok"]);
});

test("an app's page reads its app, heads it with the way back and its Projects card, and replaces the table", async () => {
  run("st.views.releases = 's=attention'");
  await page();
  // One show reads each of the page's paths once: the table, its status, its flags and, once the app lands, its changelog.
  assert.deepEqual([...asked].sort(), ["/api/releases/app?app=binks", "/api/releases/changelog?project=binks", "/api/releases?s=attention&app=binks", "/api/settings/apps?app=binks"].sort());
  const b = box.innerHTML;
  assert.match(b, /^<div class="seg fseg istrip kb-scroll" role="tablist">/, "the strip stays on top");
  assert.match(b, /<div class="bhead"><span>Releases \/ <b>binks<\/b> <span class="cchip state bad">Drift<\/span><\/span><span><a class="btn sm" href="#releases\/apps\?s=attention">All apps<\/a> <a class="btn sm" href="#projects\/binks">Project page<\/a><\/span><\/div>/);
  assert.doesNotMatch(b, /rel-q|data-vk="app"|Release runs:/, "no search bar, list or Release runs line under a page");
  assert.match(b, /<div class="cline"><b>Stage<\/b> <span class="cchip state warn">Alpha<\/span> <span class="muted">alpha: no alpha target deployed<\/span><\/div>/);
  assert.match(b, /<b>Coverage<\/b> <span class="muted">prev 1\/1, deployed 1\/2 \(1 none declared\)<\/span>/);
  run("st.views.releases = ''");
});

test("an app the snapshot does not have says so, with its read errors, not a blank page", async () => {
  await page(data({ errors: ["release-state show: no snapshot yet"] }), "nope");
  const b = box.innerHTML;
  assert.match(b, /<div class="bhead"><span>Releases \/ nope<\/span><a class="btn sm" href="#releases\/apps">All apps<\/a><\/div>/);
  assert.match(b, /release-state show: no snapshot yet/);
  assert.match(b, /No such app: nope\./);
  assert.ok(!asked.some((u) => u.includes("changelog")), "no changelog read for an app that is not there");
});

test("a page whose read is still on its way says reading, never another app's page or no such app", async () => {
  await page();
  run("st.page = 'apps/other'; relst.render()");
  const b = box.innerHTML;
  assert.match(b, /Releases \/ other<\/span>.*reading\.\.\./s);
  assert.doesNotMatch(b, /No such app|binks-prod/, "neither a false 'no such app' nor binks' body under other's URL");
  run("st.page = 'apps/binks'; relst.render()");
});

test("an app page whose first read failed says why, never that it shows the last read of another app", async () => {
  await page();
  run("st.page = 'apps/other'; relst.err = 'Could not read releases (HTTP 502): gone'; relst.render()");
  const b = box.innerHTML;
  assert.match(b, /Releases \/ other<\/span>.*<div class="kb-card err">Could not read releases \(HTTP 502\): gone<\/div>/s);
  assert.doesNotMatch(b, /Last read kept|reading\.\.\./, "nothing of this app was ever read, and the read is not on its way");
  // NEGATIVE CONTROL: the same failure over this app's own read keeps it and says so above it.
  run("st.page = 'apps/binks'; relst.render()");
  assert.match(box.innerHTML, /<div class="kb-card err">Last read kept, not read again: Could not read releases \(HTTP 502\): gone<\/div>[\s\S]*binks-prod/);
  run("relst.err = null; relst.render()");
});

test("reopening an app's page reads its changelog again once it is older than the stale time, so a tag that landed meanwhile shows", async () => {
  await page();
  const reopen = async () => {
    run("st.page = ''");
    [body] = [data()];
    await run("TABS.releases.show()");
    await settled();
    run("st.page = 'apps/binks'");
    [body] = [{ asked: "binks", ...data(PAGE) }];
    asked.length = 0;
    await run("TABS.releases.show()");
    await settled();
  };
  await reopen();
  assert.ok(!asked.some((u) => u.includes("changelog")), `within the stale time the kept changelog draws: ${asked.join(" ")}`);
  assert.match(box.innerHTML, /<b>Changelog<\/b> <select class="rel-tag"/);
  run("for (const e of QUERY.values()) e.at -= 60e3");
  await reopen();
  assert.ok(asked.includes("/api/releases/changelog?project=binks"), asked.join(" "));
});

test("an app's page lists its channels in one table, the headline env's first", async () => {
  await page();
  const b = box.innerHTML;
  assert.match(b, /<th data-role="glance" data-label="deployed" data-named><button class="thsort" data-tsort="live" data-tdir="desc" title="sort by deployed">deployed<\/button><\/th>/);
  assert.match(b, /<div data-tbl="rc">/, "the channels are a table with their own view keys");
  assert.match(b, /<tr class="rc" data-ch="binks\|binks-prod"><td>prod<\/td><td class="wrap">binks-prod<\/td><td class="bad">v1<\/td><td>v2<\/td><td><span class="cchip state bad">Drift<\/span><\/td><td class="wrap muted">home-k3s<\/td><\/tr>/);
  assert.match(b, /<td><span class="cchip state warn">Not read<\/span><\/td><td class="wrap muted"><span class="warn">steam GetAppBetas failed<\/span>/);
  assert.ok(b.indexOf("binks-prod") < b.indexOf("binks-steam-beta"), "the headline env's channel leads");
  assert.match(b, /<h2 class="sec">Channels <span class="n">2<\/span><\/h2>/);
});

test("a view change on an app's channels reads them again with its own keys, the other lists' left alone", async () => {
  await page();
  run("st.views.releases = ''");
  asked.length = 0;
  run("REL_T.channels").view({ s: "drift" });
  await settled();
  assert.ok(asked.includes("/api/releases?app=binks&rcs=drift"), asked.join(" "));
  run("st.views.releases = ''");
});
test("the strip is the first element of the page, before the first read and after it", () => {
  Object.assign(relst, { data: null, err: null, sel: null });
  run("st.tab = 'releases'; st.arg = ''; relst.render()");
  assert.match(box.innerHTML, /^<div class="seg fseg istrip kb-scroll" role="tablist">.*Loading/, "loading");
  Object.assign(relst, { err: "fetch failed" });
  run("relst.render()");
  assert.match(box.innerHTML, /^<div class="seg fseg istrip kb-scroll" role="tablist">.*fetch failed/, "a failed read");
  relst.err = null;
  show();
  assert.match(box.innerHTML, /^<div id="rel-head"><div class="seg fseg istrip kb-scroll" role="tablist">/, "read");
});


test("clicking a channel opens its versions, every watch and its deps, and clicking again closes it", async () => {
  await page();
  clickChannel("binks-prod");
  const b = box.innerHTML;
  assert.match(b, /<b>Pinned<\/b> v2 <span class="muted">from manifest/);
  assert.match(b, /image reg\/binks:v1/);
  assert.match(b, /binks-probe <span class="cchip state bad">TRIP/);
  assert.match(b, /<b>Deps<\/b> unity-core v0.5.0/);
  assert.match(b, /<a href="https:\/\/github\.test\/run\/9"[^>]*>run<\/a>/);
  assert.doesNotMatch(b, /javascript:/, "only an https run is a link");
  assert.match(b, /<tr class="rcd"><td colspan="6">/);
  clickChannel("binks-prod");
  assert.doesNotMatch(box.innerHTML, /<b>Pinned/);
  assert.match(box.innerHTML, /binks-prod/, "the page stays open");
});

const changelog = (o = {}) => ({
  project: "binks", tag: "binks-v2", prev: "binks-v1", source: "merged PRs", range: "binks-v1..binks-v2",
  text: "- fix the **probe** (#7)", tags: ["binks-v3", "binks-v2", "binks-v1"], ...o,
});

test("an app's page reads its newest changelog and draws it under a tag picker", async () => {
  await page();
  const b = box.innerHTML;
  assert.match(b, /<b>Changelog<\/b> <select class="rel-tag"[^>]*data-project="binks">/);
  assert.match(b, /<option>binks-v3<\/option><option selected>binks-v2<\/option><option>binks-v1<\/option>/);
  assert.match(b, /binks-v1\.\.binks-v2, from merged PRs/);
  assert.match(b, /fix the <strong>probe<\/strong> \(#7\)/);
  asked.length = 0;
  await relst.refresh();
  await settled();
  assert.deepEqual(asked, ["/api/releases?app=binks"], "a re-read keeps the changelog picked");
});

test("an app's page lists its releases newest first with when, the one before and where each reached", async () => {
  await page();
  const b = box.innerHTML;
  assert.match(b, /<details class="cfold" data-k="rel-hist:binks" open><summary><b>Releases<\/b> <span class="muted">2 release tags<\/span><\/summary>/);
  assert.match(b, /<th class="n" data-role="glance" data-label="released" data-named><button class="thsort" data-tsort="at" data-tdir="desc" title="sort by released">released<\/button><\/th>/, "a date header aligns with its cells");
  assert.match(b, /<tr class="rh sel" data-project="binks" data-tag="binks-v2"><td><a href="#releases\/apps\/binks%2Fbinks-v2" title="this release as a pipeline">binks-v2<\/a><\/td><td class="n">11-05<\/td><td class="muted">binks-v1<\/td><td class="wrap">binks-prod 11-06<\/td><td class="wrap">#12, #14<\/td><td class="wrap">ar-7<\/td><\/tr>/, "a release lists its PRs and their board rows");
  assert.match(b, /<tr class="rh" data-project="binks" data-tag="binks-v1"><td><a href="#releases\/apps\/binks%2Fbinks-v1" title="this release as a pipeline">binks-v1<\/a><\/td><td class="n">10-26<\/td><td class="muted">first tag<\/td><td class="wrap muted">not recorded<\/td><td class="wrap muted">none merged<\/td><td class="wrap muted">none merged<\/td><\/tr>/);
  assert.ok(b.indexOf("rel-hist:binks") < b.indexOf("<b>Changelog</b>"), "the history sits above the changelog");
  asked.length = 0;
  const rh = { dataset: { project: "binks", tag: "binks-v1" } };
  fire("click", { type: "click", target: { dataset: {}, closest: (sel) => (sel === "tr.rh" ? rh : null) } });
  await settled();
  assert.deepEqual(asked, ["/api/releases/changelog?project=binks&tag=binks-v1"]);
  assert.match(box.innerHTML, /Releases \/ <b>binks<\/b>/, "the page stays open");
});

test("an app's page lists its build runs newest first, below its releases, and counts the one in progress", async () => {
  await page();
  const b = box.innerHTML;
  assert.match(b, /<details class="cfold" data-k="rel-builds:binks" open><summary><b>Builds<\/b> <span class="muted">2 runs, 1 in progress<\/span><\/summary>/);
  assert.match(b, /<th class="n" data-role="glance" data-label="started"><button[^>]*>started<\/button><\/th><th class="n" data-role="" data-label="finished"><button[^>]*>finished<\/button><\/th>/, "date headers align with their cells");
  assert.match(b, /<tr><td>binks-v3 <a href="https:\/\/github.com\/o\/binks\/actions\/runs\/30" target="_blank" rel="noopener">run<\/a><\/td><td>Release builds<\/td><td><span class="cchip state ok">In progress 12m<\/span><\/td><td class="n">11-11 16:20<\/td><td class="n muted">-<\/td><\/tr>/, "the run link sits by its tag");
  assert.match(b, /<tr><td>binks-v2<\/td><td>Steam \(binks\)<\/td><td><span class="cchip state ok">Cancelled<\/span><\/td><td class="n">11-05 10:00<\/td><td class="n">11-05 10:01<\/td><\/tr>/, "a link that is not https is dropped");
  assert.ok(b.indexOf("rel-hist:binks") < b.indexOf("rel-builds:binks") && b.indexOf("rel-builds:binks") < b.indexOf("<b>Changelog</b>"));
});

test("an app no build run joined says so where its builds would be", async () => {
  await page(appData({ ...binks, builds: [] }));
  assert.match(box.innerHTML, /<b>Builds<\/b> <span class="muted">no build run joined to a tag in the last 30 days<\/span>/);
});

test("an app with no tags read says so where its history would be", async () => {
  await page(appData({ ...binks, history: [], line: "none" }));
  assert.match(box.innerHTML, /<b>Releases<\/b> <span class="muted">no tags read<\/span>/);
});

test("opening a channel inside the page does not read the changelog again", async () => {
  await page();
  asked.length = 0;
  clickChannel("binks-prod");
  await settled();
  assert.equal(asked.length, 0);
});

test("picking another tag reads that tag, and a tag with nothing in it says so", async () => {
  await page();
  asked.length = 0;
  cl = changelog({ tag: "binks-v1", prev: null, range: "binks-v1", text: "" });
  const select = { dataset: { project: "binks" }, value: "binks-v1" };
  fire("change", { type: "change", target: { closest: (sel) => (sel === "select.rel-tag" ? select : null) } });
  await settled();
  assert.deepEqual(asked, ["/api/releases/changelog?project=binks&tag=binks-v1"]);
  assert.match(box.innerHTML, /No merged PRs in binks-v1\./);
  asked.length = 0;
  fire("change", { type: "change", target: { closest: () => null } });
  await settled();
  assert.equal(asked.length, 0);
});

test("a changelog the collector refused is said on the page, not left reading", async () => {
  run("st.tab = 'releases'; st.arg = 'apps'; st.page = 'apps/binks'; relCh = null");
  Object.assign(run("relcl"), { project: null, data: null, err: null });
  Object.assign(relst, { data: { asked: "binks", ...data(PAGE) }, err: null });
  const real = ctx.fetch;
  ctx.fetch = async () => ({ ok: false, status: 400, statusText: "Bad Request", text: async () => "release-state: binks has no release tags", headers: { get: () => "text/plain" } });
  run("loadChangelog('binks')");
  await settled();
  ctx.fetch = real;
  assert.match(box.innerHTML, /class="warn">Could not read releases \(HTTP 400\): release-state: binks has no release tags/);
});

test("a pick the collector refuses keeps the tag picker, so another tag can be tried", async () => {
  await page();
  const real = ctx.fetch;
  ctx.fetch = async () => ({ ok: false, status: 502, statusText: "Bad Gateway", text: async () => "release-state: gone", headers: { get: () => "text/plain" } });
  const select = { dataset: { project: "binks" }, value: "binks-v1" };
  fire("change", { type: "change", target: { closest: (sel) => (sel === "select.rel-tag" ? select : null) } });
  await settled();
  ctx.fetch = real;
  assert.match(box.innerHTML, /class="warn">Could not read releases \(HTTP 502\): release-state: gone/);
  assert.match(box.innerHTML, /<select class="rel-tag"[^>]*>.*<option>binks-v1<\/option>/);
  assert.doesNotMatch(box.innerHTML, /fix the/);
});

test("leaving the page for the table draws the list again", async () => {
  await page();
  run("st.page = ''; relst.render()");
  assert.match(box.innerHTML, /<tr data-vk="app" data-vv="binks"/);
  assert.doesNotMatch(box.innerHTML, /All apps/);
});

const bcol = (key) => ({ key, sort: null, next_sort: key, next_dir: "desc" });
// The Apps page's last line: the Release runs count (hub_core::builds::release_line) as a link.
const showApps = (d = data({ apps: { runs: vline(vrun("Release runs: 3 in 30d, 1 failed", "bad", "#infra/runs?bq=release:*")) } })) => { show(d); };

test("the Apps table ends in the served Release runs count, linking to Infra's Runs with the release facet", () => {
  showApps();
  const b = box.innerHTML;
  assert.match(b, /<div class="cline cbody"><a class="bad" href="#infra\/runs\?bq=release:\*">Release runs: 3 in 30d, 1 failed<\/a><\/div>/);
  assert.ok(b.indexOf("Release runs:") > b.indexOf('data-vv="binks"'), "after the apps");
  assert.doesNotMatch(b, /relrun|sec-runs|<tr class="br/, "no run table here: Infra's Runs is its one home");
});

test("a failed builds read shows the count line as not read, never a zero", () => {
  const NOT_READ = run("NOT_READ");
  showApps(data({ apps: { runs: vline(vrun(`Release runs: ${NOT_READ}`, "warn", "#infra/runs?bq=release:*")) } }));
  assert.match(box.innerHTML, new RegExp(`>Release runs: ${NOT_READ}<`));
  assert.doesNotMatch(box.innerHTML, /Release runs: 0/);
});

test("a builds event re-reads the apps, whose count and build runs it changes, only while the tab is open", async () => {
  body = data();
  run("st.tab = 'releases'; st.views.releases = 'q=project%3Abinks'");
  asked.length = 0;
  run("TABS.releases").onEvent({ kind: "builds" });
  await settled();
  assert.deepEqual(asked, ["/api/releases?q=project%3Abinks"], "one read: the count rides the apps read, Release runs has no read of its own");
  run("st.tab = 'home'; st.views.releases = ''");
  asked.length = 0;
  run("TABS.releases").onEvent({ kind: "builds" });
  await settled();
  assert.equal(asked.length, 0);
});

test("a new snapshot re-reads only while the tab is open", async () => {
  body = data();
  run("st.tab = 'releases'");
  asked.length = 0;
  run("TABS.releases").onEvent({ kind: "releases" });
  await settled();
  assert.equal(asked.filter((u) => u.startsWith("/api/releases")).length, 1);
  run("st.tab = 'home'");
  asked.length = 0;
  run("TABS.releases").onEvent({ kind: "releases" });
  await settled();
  assert.equal(asked.length, 0);
  run("TABS.releases").onEvent({ kind: "costs" });
  await settled();
  assert.equal(asked.length, 0);
});

test("showing the tab reads the view in the URL, which a Projects badge links to", async () => {
  body = data();
  run("st.tab = 'releases'; st.views.releases = 'q=project%3Abinks'");
  asked.length = 0;
  run("TABS.releases").show();
  await settled();
  assert.equal(asked[0], "/api/releases?q=project%3Abinks");
  run("st.views.releases = ''");
});


// Inner tabs: Apps (the table and an opened app) and Timeline (id flow), over hub_core::layout's groups.
const shownIn = (h, id) => !new RegExp(`data-in="${id}" hidden`).test(h) && new RegExp(`data-in="${id}"`).test(h);
const relOn = (arg) => { run(`st.arg = ${JSON.stringify(arg)}; st.section = null`); show(); return box.innerHTML; };

test("Releases opens on Apps, and the old Release runs address is Infra's Runs under the release facet", () => {
  // An empty arg is the first inner tab (Apps); a section id is the inner tab holding it.
  for (const [hash, arg] of [["#releases", ""], ["#releases/detail", "apps"], ["#releases/table", "apps"], ["#releases?q=project:binks", ""]]) {
    assert.equal(ctx.route(hash).arg, arg, hash);
  }
  // Builds and Tests moved to Infra's CI, Release runs to Infra's Runs filtered to release (layout::ALIASES).
  for (const hash of ["#releases/builds", "#releases/tests", "#releases/runs"]) assert.equal(ctx.route(hash).tab, "infra", hash);
  const r = ctx.route("#releases/runs");
  assert.deepEqual([r.section, r.query], ["runs", "bq=release:*"]);
  assert.equal(ctx.route("#releases/builds").query, "", "the other moved runs address carries no search");
  const apps = relOn("");
  assert.ok(shownIn(apps, "apps") && !shownIn(apps, "flow"));
  assert.match(apps, /data-itab="apps" class="on" aria-selected="true"/);
  assert.doesNotMatch(apps, /data-itab="builds"|data-itab="tests"|data-itab="runs"|>Release runs</);
  run("st.arg = ''");
});

test("a count shows beside an inner tab needing a look: a bad app", () => {
  const h = relOn("");
  assert.doesNotMatch(h, />Apps <span class="pill/);
  Object.assign(relst.data, { look: true });
  run("relst.render()");
  assert.match(box.innerHTML, />Apps <span class="pill warn">1<\/span>/);
  run("st.arg = ''");
});

test("an app's page leads with its status from /api/releases/app: banner, watches, checks, day bars, incidents, then its channels", async () => {
  const at = NOW();
  const day = (i, ok, fail, text) => ({ at: at - (89 - i) * 86400, ok, fail, text: { role: "chip", text } });
  const days = Array.from({ length: 90 }, (_, i) => (i < 80 ? day(i, 0, 0, "No data") : i === 85 ? day(i, 287, 1, "99.65%") : day(i, 288, 0, "100%")));
  status = {
    app: "binks", groups: ["binks", "binks-chat", "binks-beta"], unchecked: ["binks", "binks-beta"], banner: { role: "note", text: "Partial outage: chat" }, level: "bad", newest: at - 60,
    context: [{ label: "Firing", text: { role: "note", text: "binks-chat-spend" }, link: "#alerts/binks-chat-spend", warn: true }],
    checks: [{ name: "chat", group: "binks-chat", state: "Down", level: "bad", uptime: [["24h", "50%"], ["7d", "99.9%"]], days, latency: [[at - 7200, 120.5], [at - 3600, 80]], latency_text: { role: "note", text: "p50 80ms, p95 120ms" } }],
    monitor: "https://status.example", errors: [], at,
    tables: { incidents: served([{ check: "chat", from: at - 600, to: null, fails: 3, text: { role: "note", text: "3 failed" } }], ["check", "from", "to", "fails"], "check", ["from", "to"]) },
  };
  run("st.views.releases = ''");
  await page();
  run("TABS.releases").show();
  for (let i = 0; i < 4; i++) await settled();
  assert.ok(asked.includes("/api/releases/app?app=binks"), asked.join(" "));
  const h = box.innerHTML;
  assert.match(h, /Partial outage: chat/);
  assert.match(h, /<a href="#alerts\/binks-chat-spend">binks-chat-spend<\/a>/, "a firing watch links to Alerts");
  assert.match(h, /<h2 class="sec">Checks <span class="n">\d+<\/span><\/h2>/, "the head is its title and count; the groups with no check are the line under it");
  assert.match(h, /No Gatus check yet: binks, binks-beta/);
  assert.equal(h.match(/class="cc"/g).length, 90 + 24, "90 day bars and 24 hourly latency columns");
  assert.equal(h.match(/background:var\(--c-other\)/g).length, 80, "a day with no results is grey, never green");
  assert.match(h, /data-tip="[^"]*: 99\.65%, 1 failed of 288"/);
  assert.match(h, /<td class="bad">ongoing<\/td>/);
  assert.ok(h.indexOf("Partial outage") < h.indexOf('data-label="deployed"'), "the status leads, the channels follow");
  Object.assign(run("apst"), { page: "apps/other", data: null, err: null });
  run("relst.render()");
  assert.match(box.innerHTML, /<h2 class="sec">Status<\/h2><div class="empty">reading\.\.\.<\/div>/, "no status read yet says reading, never Operational");
  Object.assign(run("st"), { page: "", arg: "" });
  status = STATUS;
  run("TABS.releases").show();
  await settled();
});

// hub_core::lanes::Flow as served: its words are Shown (lane label a name, sub a sub, the rest notes).
test("Flow reads /api/releases/lanes only while it shows, draws CI and Release lanes whose segments open their records, and a pick re-reads", async () => {
  const T = 1_800_000_000;
  const seg = (a, key, link) => ({ a, b: a + 120, key, title: { role: "note", text: `${key} run` }, link, n: 1 });
  lanes = {
    project: "unity-core-playground", window: "7d", clipped: note(""), keep_days: 30, t0: T - 604800, t1: T, projects: ["trader", "unity-core-playground"], windows: ["24h", "7d", "30d"],
    keys: [["red", "failed"], ["green", "passed"], ["tag", "tagged"], ["reached", "reached the channel"]],
    ci: [{ label: { role: "name", text: "Checks" }, sub: { role: "sub", text: "2 runs, 1 red" }, segs: [seg(T - 3600, "green", "#infra/runs/unity-core-playground%2F1"), seg(T - 1800, "red", "#infra/runs/unity-core-playground%2F2")] }],
    release: [{ label: { role: "name", text: "dodginballs-steam-development" }, sub: { role: "sub", text: "alpha" }, segs: [{ a: T - 600, b: T - 600, key: "reached", title: { role: "note", text: "v0.5.0-dodginballs7 reached" }, link: "#releases/apps/dodginballs", n: 1 }] }],
    ci_empty: note(""), release_empty: note(""), errors: [],
  };
  body = data();
  run("st.tab = 'releases'; st.arg = ''; st.page = ''");
  asked.length = 0;
  run("TABS.releases").onEvent({ kind: "builds" });
  await settled();
  assert.ok(!asked.some((u) => u.startsWith("/api/releases/lanes")), "with Apps open Flow reads nothing");
  run("innerGo('releases', 'flow')");
  await settled();
  assert.ok(asked.includes("/api/releases/lanes?project=&window="), asked.join(" "));
  let h = box.innerHTML;
  assert.ok(shownIn(h, "flow") && !shownIn(h, "apps"));
  assert.match(h, /<div class="kb-phead"><h2 class="sec">Timeline<\/h2><\/div><div class="cline"><select class="rel-flow"/, "Timeline's page head, then its pickers (ui.md rule 7)");
  assert.match(h, /<option selected>unity-core-playground<\/option>/);
  assert.match(h, /<button class="on" data-flow-win="7d">7d<\/button>/);
  assert.match(h, /<input type="date" class="tdate" data-flow-from value="" min="\d{4}-\d\d-\d\d" max=/, "no day pair is picked on a named window");
  assert.match(h, /<h2 class="sec">CI <span class="n">1<\/span><\/h2>/);
  assert.match(h, /<a href="#infra\/runs\/unity-core-playground%2F2"><rect [^>]*fill="var\(--wait\)">/, "a red run opens its record");
  assert.match(h, /<a href="#releases\/apps\/dodginballs"><rect [^>]*fill="var\(--c6\)">/, "a reach opens the app");
  assert.match(h, /<span style="left:[\d.]+%">\d\d-\d\d<\/span>/, "a week's axis is days");
  lanes = { ...lanes, window: "24h" };
  asked.length = 0;
  fire("click", { type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-flow-win]" ? { dataset: { flowWin: "24h" } } : null) } });
  await settled();
  assert.deepEqual(asked, ["/api/releases/lanes?project=unity-core-playground&window=24h"]);
  // A day pair picked reads that pair; the answer says what it clipped, and fills the pickers.
  lanes = { ...lanes, window: "2026-10-01..2026-11-10", clipped: note("the ledger keeps 30 days, drawn from 2026-10-22") };
  asked.length = 0;
  const day = (attr, value) => ({ target: { value, closest: (sel) => (sel === `[data-flow-${attr}]` ? { value } : null) } });
  fire("change", day("from", "2026-10-01"));
  fire("change", day("to", "2026-11-10"));
  await settled();
  assert.equal(asked.at(-1), "/api/releases/lanes?project=unity-core-playground&window=2026-10-01..2026-11-10", asked.join(" "));
  h = box.innerHTML;
  assert.match(h, /the ledger keeps 30 days, drawn from 2026-10-22/);
  assert.match(h, /data-flow-from value="2026-10-01"/);
  assert.match(h, /data-flow-to value="2026-11-10"/);
  assert.ok(!/class="on" data-flow-win/.test(h), "no named window is on for a pair");
  // Back to a named window: the pickers empty.
  lanes = { ...lanes, window: "24h", clipped: note("") };
  fire("click", { type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-flow-win]" ? { dataset: { flowWin: "24h" } } : null) } });
  await settled();
  assert.match(box.innerHTML, /data-flow-from value="" min=/);
  lanes = { ...lanes, project: "trader", ci: [], release: [], ci_empty: note("no CI runs in 24h"), release_empty: note("no release joins") };
  asked.length = 0;
  fire("change", { target: { closest: (sel) => (sel === "select.rel-flow" ? { value: "trader" } : null) } });
  await settled();
  assert.deepEqual(asked, ["/api/releases/lanes?project=trader&window=24h"]);
  h = box.innerHTML;
  assert.match(h, /<div class="panel muted">no CI runs in 24h<\/div>/);
  assert.match(h, /<div class="panel muted">no release joins<\/div>/);
  asked.length = 0;
  run("TABS.releases").onEvent({ kind: "releases" });
  await settled();
  assert.ok(asked.includes("/api/releases/lanes?project=trader&window=24h"), "a new snapshot re-reads the open Flow");
  run("innerGo('releases', 'apps')");
  asked.length = 0;
  run("TABS.releases").onEvent({ kind: "builds" });
  await settled();
  assert.ok(!asked.some((u) => u.startsWith("/api/releases/lanes")), "nor once Flow is left");
  lanes = {};
  run("st.arg = ''");
});

test("a release's page draws its cut as a pipeline, then every cut with each workflow's result", async () => {
  const job = (name, state, failing = "") => ({ id: 1, name, state, took_text: "1m", failing, log: "" });
  const act = (workflow, state, jobs, href, wait_text = "") => ({ workflow, state, level: state === "red" ? "bad" : "ok", started_text: { role: "note", text: "11-05 10:00" }, took_text: { role: "note", text: "4m" }, href, url: "https://github.com/o/binks/actions/runs/9", jobs, wait_text: { role: "note", text: wait_text }, jobs_note: { role: "note", text: "" } });
  relpage = { asked: "2", errors: [], page: {
    project: "binks", version: "2", tag: "binks-v2", sha: "abcdef0123456", at_text: { role: "note", text: "11-05" }, app_href: "#releases/apps/binks", version_href: "#releases/versions/binks%2F2",
    cut: { label: { role: "sub", text: "The cut" }, actions: [act("Cut", "green", [], "#infra/runs/binks%2F8")] },
    stages: [
      { label: { role: "sub", text: "Started by the tag" }, actions: [act("Release builds", "red", [job("Steam / Upload", "red", "Upload"), job("Build", "green")], "#infra/runs/binks%2F9", "jobs queued 2h06: Pool <linux> 2h04, Build 2m")] },
      { label: { role: "sub", text: "Started by a run" }, actions: [act("iOS release", "green", [job("Ship", "green")], "#infra/runs/binks%2F10")] },
    ],
    channels: [{ id: "binks-prod", channel: "prod", reached: false, text: { role: "note", text: "not reached, live binks-v1" } }], channels_note: { role: "note", text: "" },
    workflows: ["Release builds", "iOS release"],
    before_version: "1",
    cuts: [
      { tag: "binks-v2", at_text: { role: "note", text: "11-05" }, state: "red", level: "bad", results: ["red", "green"], wall_text: { role: "note", text: "14m" }, wall_vs_text: { role: "note", text: "+2m" }, wait_text: { role: "note", text: "40s" }, times: [{ took_text: { role: "note", text: "12m" }, wait_text: { role: "note", text: "10s" }, attempts: 2, vs_text: { role: "note", text: "+2m" } }, { took_text: { role: "note", text: "3m" }, wait_text: { role: "note", text: "10s" }, attempts: 1, vs_text: { role: "note", text: "-" } }], reached_text: { role: "note", text: "not recorded" }, prs_text: { role: "note", text: "#12" }, href: "#releases/apps/binks%2Fbinks-v2" },
      { tag: "binks-v2b", at_text: { role: "note", text: "11-04" }, state: "green", level: "ok", results: ["green", "-"], wall_text: { role: "note", text: "12m" }, wall_vs_text: { role: "note", text: "-" }, wait_text: { role: "note", text: "10s" }, times: [{ took_text: { role: "note", text: "10m" }, wait_text: { role: "note", text: "10s" }, attempts: 1, vs_text: { role: "note", text: "-" } }, { took_text: { role: "note", text: "-" }, wait_text: { role: "note", text: "10s" }, attempts: 0, vs_text: { role: "note", text: "-" } }], reached_text: { role: "note", text: "binks-prod 11-04" }, prs_text: { role: "note", text: "none merged" }, href: "#releases/apps/binks%2Fbinks-v2b" },
    ],
    prs_text: { role: "note", text: "#12" }, rows_text: { role: "note", text: "ar-7" }, note: { role: "note", text: "" },
  } };
  relpage.tables = { cuts: served(relpage.page.cuts.map((c) => ({ app: "binks", ...c })), ["app", "tag", "at", "state", "runs", "wall", "wait", "reached", "prs"], "tag", ["at", "state", "wall"]) };
  await page(data(PAGE), "binks/2");
  assert.deepEqual(asked.filter((u) => u.startsWith("/api/releases/")), ["/api/releases/release?app=binks&version=2"], "the show reads the release, never the app's status");
  const b = box.innerHTML;
  assert.match(b, /Releases \/ binks \/ <b>2<\/b> <span class="cchip state bad">Red<\/span><\/span><a class="btn sm" href="#releases\/apps\/binks">binks<\/a>/);
  assert.match(b, /<div class="rgraph"><div class="rcol"><div class="muted">The cut<\/div><div class="rjob green"><a href="#infra\/runs\/binks%2F8"><b>Cut<\/b>.*?<\/div><\/div><\/div><div class="rcol"><div class="muted">Tag<\/div>/, "the cut run is drawn before the tag it made");
  assert.match(b, /<div class="rcol"><div class="muted">Tag<\/div><div class="rjob"><b>binks-v2<\/b><div class="muted">tagged 11-05<\/div><div class="muted">abcdef012<\/div>/);
  assert.match(b, /<div class="rjob red"><a href="#infra\/runs\/binks%2F9"><b>Release builds<\/b><\/a>/, "a stage box opens its run's page");
  assert.match(b, /<div>Steam \/ Upload <span class="cchip state bad">Red<\/span> at Upload<\/div><div class="muted">1 job green<\/div>/, "the failing step shows, green jobs fold into a count");
  assert.match(b, /forge<\/a><\/div><div class="muted">jobs queued 2h06: Pool &lt;linux&gt; 2h04, Build 2m<\/div><div>Steam/, "a run box names its jobs' runner waits, escaped, above its failing jobs");
  assert.equal((b.match(/jobs queued/g) || []).length, 1, "a run with no wait line draws none");
  assert.match(b, /<div class="muted">Started by a run<\/div><div class="rjob green">/);
  assert.match(b, /<div class="rjob"><b>binks-prod<\/b><div class="muted">not reached, live binks-v1<\/div>/, "an unreached channel says what is live");
  assert.match(b, /<div data-tbl="rk">/, "the cuts are a table with their own view keys");
  assert.doesNotMatch(b, /data-label="app"/, "a release page is one app's, so its cuts name none");
  assert.match(b, /<tr class="sel"><td><a href="#releases\/apps\/binks%2Fbinks-v2">binks-v2<\/a><\/td>/, "the cut on show is picked in the cuts table");
  assert.match(b, /<td class="wrap"><div>Release builds <span class="cchip state bad">Red<\/span> <span class="n">12m<\/span> <span class="muted">try 2<\/span> <span class="bad">\+2m<\/span><\/div><div>iOS release <span class="cchip state ok">Green<\/span> <span class="n">3m<\/span><\/div><\/td>/, "each workflow's result and time against the older cut; a re-run says so");
  assert.match(b, /<td class="n">14m <span class="bad">\+2m<\/span><\/td><td class="n">40s<\/td>/, "a slower cut shows its change in red");
  assert.match(b, /<a href="#releases\/versions\/binks%2F2">every app's cut of 2, and its rows<\/a>/, "a release page links up to its version page");
  assert.match(b, /Cuts, the first timed against 1 <span class="n">/, "the heading names the version the first cut is timed against");
  relpage = {};
});

test("a release page whose first read failed says why, never that it shows the last read of another release", async () => {
  relpage = { asked: "2", errors: [], page: { project: "binks", version: "2", tag: "binks-v2", sha: "", at_text: { role: "note", text: "11-05" }, app_href: "#releases/apps/binks", stages: [], channels: [], channels_note: { role: "note", text: "" }, workflows: [], cuts: [], prs_text: { role: "note", text: "" }, rows_text: { role: "note", text: "" }, note: { role: "note", text: "" } } };
  await page(data(PAGE), "binks/2");
  run("st.page = 'apps/binks/3'; rlst.page = st.page; rlst.err = 'Could not read releases (HTTP 502): gone'; relst.render()");
  const b = box.innerHTML;
  assert.match(b, /Releases \/ binks \/ 3<\/span>.*<div class="kb-card err">Could not read releases \(HTTP 502\): gone<\/div>/s);
  assert.doesNotMatch(b, /Last read kept/, "release 3 was never read");
  // NEGATIVE CONTROL: the same failure over release 2's own read says it shows the last read.
  run("st.page = 'apps/binks/2'; rlst.page = st.page; relst.render()");
  assert.match(box.innerHTML, /<div class="kb-card err">Last read kept, not read again: Could not read releases \(HTTP 502\): gone<\/div>/);
  run("rlst.err = null");
  relpage = {};
});

test("a version's page draws its status, the rows bar and table, then each app's pipeline", async () => {
  const pipe = { project: "dodginballs", version: "0.5.3", tag: "v0.5.3-dodginballs5", sha: "", at_text: { role: "note", text: "11-19" }, stages: [], channels: [], channels_note: { role: "note", text: "the app declares no channel" },
    workflows: [], cuts: [{ tag: "v0.5.3-dodginballs5", at_text: { role: "note", text: "11-19" }, state: "red", level: "bad", results: [], reached_text: { role: "note", text: "" }, prs_text: { role: "note", text: "" }, href: "#releases/apps/dodginballs%2Fv0.5.3-dodginballs5" }],
    prs_text: { role: "note", text: "" }, rows_text: { role: "note", text: "" }, app_href: "#releases/apps/dodginballs", version_href: "#releases/versions/ucp%2F0.5.3", note: { role: "note", text: "" } };
  verpage = { errors: [], page: {
    project: "ucp", version: "0.5.3", status: "cut", level: "bad", cut_text: { role: "sub", text: "v0.5.3-dodginballs5 11-19" }, opened_text: { role: "sub", text: "2026-11-18" }, due_text: { role: "sub", text: "2026-11-19" },
    bar: { done: 1, doing: 1, open: 0, dropped: 0 }, rows_note: { role: "note", text: "" }, errors: ["notes: slow"], project_href: "#projects/ucp",
  } };
  const rows = [
      { id: "ucp-3", title: { role: "title", text: "wip" }, priority: "low", state: "doing", level: "ok", assignee: "agent-28", assignee_state: "running", assignee_href: "#flow/ar-10", prs: [], href: "#tasks?q=id:=ucp-3" },
      { id: "ucp-1", title: { role: "title", text: "ship menu" }, priority: "high", state: "done", level: "ok", assignee: "", assignee_state: "", assignee_href: "", prs: [{ text: "#12", state: "merged", url: "https://github.com/o/ucp/pull/12" }], href: "#tasks?q=id:=ucp-1" },
  ];
  verpage.page.apps = [
      { app: "ucp", state: "no cut", level: "neutral", tag: "", reached_text: { role: "note", text: "" }, fixing: "", href: "", page: null },
      { app: "dodginballs", state: "red", level: "bad", tag: "v0.5.3-dodginballs5", reached_text: { role: "note", text: "" }, fixing: "agent-31", href: "#releases/apps/dodginballs%2F0.5.3", page: pipe },
  ];
  // The lists the server serves beside the page: an app row without its page, every app's cuts.
  verpage.tables = {
    rows: served(rows, ["id", "title", "state", "priority", "assignee", "prs"], "title", ["id", "state", "assignee"]),
    apps: served(verpage.page.apps.map(({ page, ...a }) => a), ["app", "tag", "state", "reached", "fixing", "cuts"], "app", ["tag", "state"]),
    cuts: served(pipe.cuts.map((c) => ({ app: "dodginballs", ...c })), ["app", "tag", "at", "state", "runs", "wall", "wait", "reached", "prs"], "tag", ["at", "state", "wall"]),
  };
  run("st.tab = 'releases'; st.arg = 'apps'; st.page = 'versions/ucp/0.5.3'");
  asked.length = 0;
  run("TABS.releases").show();
  await settled();
  await settled();
  assert.ok(asked.includes("/api/releases/version?project=ucp&version=0.5.3"), asked.join(" "));
  assert.ok(!asked.some((u) => u.startsWith("/api/releases/release")), "a version page reads no release page");
  const b = box.innerHTML;
  assert.match(b, /Releases \/ <a href="#projects\/ucp">ucp<\/a> \/ <b>0.5.3<\/b> <span class="cchip state bad">Cut<\/span>/);
  assert.match(b, /<b>Cut<\/b> v0.5.3-dodginballs5 11-19 <b>Opened<\/b> 2026-11-18 <b>Due<\/b> 2026-11-19/);
  assert.match(b, /<div class="kbar"><i class="ok" style="flex:1" title="1 done"><\/i><i class="doing" style="flex:1" title="1 doing"><\/i><\/div>/, "an empty state draws no segment");
  assert.match(b, /<td><a href="#flow\/ar-10">agent-28<\/a> <span class="muted">running<\/span><\/td>/, "the assignee opens its queue item");
  assert.match(b, /<a href="https:\/\/github.com\/o\/ucp\/pull\/12" target="_blank" rel="noopener">#12<\/a> <span class="muted">merged<\/span>/);
  assert.match(b, /<td><a href="#releases\/apps\/dodginballs%2F0.5.3">dodginballs<\/a><\/td><td>v0.5.3-dodginballs5<\/td><td><span class="cchip state bad">Red<\/span><\/td><td class="wrap muted">-<\/td><td>agent-31<\/td><td class="n">1<\/td>/, "a red cut names who fixes it and counts its cuts");
  assert.match(b, /<tr class="sel"><td>dodginballs<\/td><td><a href="#releases\/apps\/dodginballs%2Fv0.5.3-dodginballs5">v0.5.3-dodginballs5<\/a><\/td>/, "every app's cuts are one table, each naming its app");
  assert.match(b, /<h2 class="sec bad">dodginballs v0.5.3-dodginballs5<\/h2><h3 class="sec">Pipeline<\/h3>/, "each cut app gets its pipeline");
  assert.ok(!/<h2 class="sec[^"]*">ucp /.test(b), "an app with no cut draws no pipeline");
  assert.match(b, /notes: slow/, "a rows error shows, the rest still draws");
  verpage = {};
  run("st.page = ''");
});

test("a legacy release's neutral level reads muted, apart from ok and from attention", () => {
  const cls = (l) => vm.runInContext(`levelClass(${JSON.stringify(l)})`, ctx);
  assert.deepEqual(["neutral", "ok", "warn", "bad"].map(cls), ["muted", "", "warn", "bad"]);
});

// Queue build: the head's action opens the kit dialog, whose form posts one `mode: job` item
// running the game-build runner. The stub DOM has no dialog, so the tests call the dialog's own
// input and submit handlers.
const buildForm = (o = {}) => {
  run("Object.assign(relBuild, { action: 'cut', version: '', sha: '', tag: '', players: [], when: 'now', at: '', msg: '', done: '' })");
  Object.assign(run("relBuild"), o);
  show();
};
const typed = (bf, value) => ctx.relBuildInput({ target: { dataset: { bf }, tagName: "INPUT", value } });
const queueBuild = async () => { run("relBuildQueue()"); await settled(); };

test("Queue build is the head's action, its form the dialog's: the fields, and the way to the queued jobs", () => {
  buildForm();
  const h = box.innerHTML;
  assert.match(h, /data-dlgopen="rel-new">Queue build<\/button>/);
  assert.doesNotMatch(h, /rel-build-fold|data-bf=|qadd/, "no form drawn on the page");
  const f = run("relBuildFields()");
  assert.match(f, /<label>Version<input data-bf="version" placeholder="0\.5\.6"/);
  assert.match(f, /Queued builds are the Queue tab's job items \(search mode:job\)/);
  // NEGATIVE CONTROL: a resend asks for a tag and players, not a version.
  run("relBuild.action = 'resend'");
  assert.match(run("relBuildFields()"), /<fieldset class="kb-dlg-checks"><legend>Players<\/legend>/);
  assert.doesNotMatch(run("relBuildFields()"), /data-bf="version"/);
});

test("a cut queues a job item that runs game-build with the holds the queue knows", async () => {
  buildForm({ when: "at" });
  typed("version", "0.5.6"); typed("sha", "abc1234"); typed("at", "21:00");
  posted.length = 0;
  await queueBuild();
  assert.deepEqual(posted, [{ url: "/api/action/item-add", body: { project: "unity-core-playground", mode: "job", priority: "normal", tags: "at:21:00 hold:unity", run: "game-build cut 0.5.6 abc1234" } }]);
  // Queued: the fields start over, so a second click cannot queue the same build twice.
  assert.match(run("relBuild.done"), /^Queued: /);
  assert.deepEqual(JSON.parse(run("JSON.stringify([relBuild.version, relBuild.sha, relBuild.msg])")), ["", "", ""]);
  assert.match(box.innerHTML, /<div class="cline muted">Queued: [^<]*<\/div>/, "said under the head");
  await queueBuild();
  assert.equal(posted.length, 1, "the fields started over, so the same build is not queued twice");
});

test("a resend names the tag and the players ticked, and the night window is a tag", async () => {
  buildForm({ action: "resend", when: "night", tag: "v0.5.5-shapecity1", players: ["linux", "mac"] });
  posted.length = 0;
  await queueBuild();
  assert.equal(posted[0].body.run, "game-build resend v0.5.5-shapecity1 linux mac");
  assert.equal(posted[0].body.tags, "night hold:unity");
});

test("a form the runner would refuse posts nothing and says why", async () => {
  for (const [o, why] of [[{ version: "0.5" }, /version is X\.Y\.Z/], [{ version: "0.5.6", sha: "main" }, /sha is a commit/], [{ action: "resend", tag: "0.5.5" }, /tag is vX/], [{ version: "0.5.6", when: "at" }, /Pick the time/]]) {
    buildForm(o);
    posted.length = 0;
    await queueBuild();
    assert.deepEqual(posted, [], JSON.stringify(o));
    assert.match(run("relBuild.msg"), why);
  }
});

// Flags: home-config's app flags, moved here from Settings > Apps. They are read only while the Flags inner tab shows.
const shownText = (text) => ({ role: "note", text });
const flag = (o) => ({ name: "X_ENABLED", value: "true", on: true, gates: shownText("Tool calls in chat."), confirm: false, ...o });
// The read as agent-web serves it (settings::with_flags): each flag file without its items, and
// every flag, app by app, in the flags table.
const flagData = (flags, o = {}) => ({
  error: null, repo: "o/home-config", git_ref: "master",
  apps: [{ app: "a", path: "apps/a/flags.properties", rollout: "pending", rollout_text: shownText("committed, not yet in the cluster"), level: "warn", commit_text: shownText("abc123def, me, 2026-11-30"), commit_what: shownText("flags: first") }],
  links: [{ app: "pmp", label: { role: "name", text: "PMP in-app flags" }, url: "https://pmp.test/admin/flags", note: shownText("In its own admin screen.") }],
  tables: { flags: served(flags.map((f) => ({ app: "a", ...f })), ["app", "name", "value", "gates"], "name", ["value"]) }, ...o,
});
const showFlags = async (d) => {
  appsNow = d; refuseSet = ""; yes = true; prompts.length = 0;
  body = data();
  run("st.tab = 'releases'; st.arg = 'flags'; st.page = ''; relCh = null");
  Object.assign(run("flst"), { data: d, err: null, msg: {} });
  Object.assign(relst, { data: body, err: null, sel: null });
  run("relst.render()");
  await settled();
  return box.innerHTML;
};
const flip = (key, to) => fire("click", { type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-flip]" ? { dataset: { flip: key, to } } : null) } });

test("Flags lists each app's flags with its rollout and commit, a switch per bool flag, and the PMP link", async () => {
  const h = await showFlags(flagData([flag(), flag({ name: "MODE", value: "fast", on: null })]));
  assert.match(h, /<div class="kb-phead"><h2 class="sec" id="sec-flags">Flags <span class="n">2<\/span><\/h2><\/div>/, "the page head counts the flags (ui.md rule 7)");
  assert.match(h, /<span class="sname">a<\/span>.*Committed, not yet in the cluster.*abc123def, me, 2026-11-30/s);
  assert.match(h, /<div data-tbl="rf">/, "the flags are a table with their own view keys");
  assert.match(h, /<tr><td>a<\/td><td>X_ENABLED<\/td><td><b>true<\/b> <button class="btn" data-flip="a\/X_ENABLED" data-to="false" data-pending="flip:a\/X_ENABLED" data-lock="flip">Turn off<\/button><\/td><td class="wrap">Tool calls in chat\.<\/td><\/tr>/, "each flag names its app, its switch sits by its value");
  assert.match(h, /<td>MODE<\/td><td><b>fast<\/b> <span class="muted">change it by a PR<\/span><\/td>/, "a flag that is not true or false has no switch");
  assert.match(h, /<a href="https:\/\/pmp\.test\/admin\/flags"[^>]*>PMP in-app flags<\/a>/);
});

test("a Flags read that failed says so, and one not yet answered says it is reading", async () => {
  assert.match(await showFlags(flagData([], { error: shownText("no token: FORGEJO_TOKEN unset") })), /no token: FORGEJO_TOKEN unset/);
  Object.assign(run("flst"), { data: null, err: null });
  run("relst.render()");
  assert.match(box.innerHTML, /<div class="kb-phead"><h2 class="sec" id="sec-flags">Flags<\/h2><\/div>.*Reading the app flags\.\.\./s, "the head shows while the read is out");
});

test("Turn off runs the flag-set row confirmed by its click, and a guarded flag asks first: declined, nothing is posted", async () => {
  await showFlags(flagData([flag(), flag({ name: "AUTH_DISABLED", value: "false", on: false, confirm: true })]));
  posted.length = 0;
  flip("a/X_ENABLED", "false");
  await settled(); await settled();
  assert.deepEqual(posted[0], { url: "/api/action/flag-set", body: { target: "a/X_ENABLED", value: "false", confirm: true } });
  assert.equal(prompts.length, 0, "an ordinary flag is not asked about");
  asked.length = 0; posted.length = 0; yes = false;
  flip("a/AUTH_DISABLED", "true");
  await settled(); await settled();
  assert.equal(prompts.length, 1);
  assert.match(prompts[0], /AUTH_DISABLED guards auth or compliance/);
  assert.equal(posted.length, 0, "declined, so nothing is committed");
  yes = true;
  flip("a/AUTH_DISABLED", "true");
  await settled(); await settled();
  assert.deepEqual(posted[0], { url: "/api/action/flag-set", body: { target: "a/AUTH_DISABLED", value: "true", confirm: true } });
  assert.ok(asked.includes("/api/settings/apps"), "the page reads the flags again");
});

test("a refused flip shows the server's words on its row", async () => {
  await showFlags(flagData([flag()]));
  refuseSet = "a/X_ENABLED guards nothing";
  flip("a/X_ENABLED", "false");
  await settled(); await settled();
  assert.match(box.innerHTML, /a\/X_ENABLED guards nothing/);
  refuseSet = "";
});

test("an app's page lists its own flags from /api/settings/apps?app=, and a flip there commits and reads that app's again", async () => {
  appFlagsNow = flagData([flag()], { links: [] });
  status = { level: "ok", banner: { role: "note", text: "Operational" }, newest: null, monitor: "", context: [], at: 0, errors: [], checks: [], unchecked: [], groups: ["binks"], tables: { incidents: served([], ["check", "from", "to", "fails"], "check") } };
  run("st.views.releases = ''");
  await page();
  run("TABS.releases").show();
  for (let i = 0; i < 4; i++) await settled();
  assert.ok(asked.includes("/api/settings/apps?app=binks"), asked.join(" "));
  assert.ok(!asked.includes("/api/settings/apps"), "the page reads its own flags, not every app's");
  let h = box.innerHTML;
  assert.match(h, /<h2 class="sec">Flags <span class="n">1<\/span><\/h2>/);
  assert.match(h, /<tr><td>X_ENABLED<\/td><td><b>true<\/b> <button class="btn" data-flip="a\/X_ENABLED" data-to="false" data-pending="flip:a\/X_ENABLED" data-lock="flip">Turn off<\/button>/, "an app's page leaves its app column out");
  assert.ok(h.indexOf('data-label="deployed"') < h.indexOf(">Flags <"), "the channels lead, the flags follow");
  asked.length = 0; posted.length = 0; yes = true;
  flip("a/X_ENABLED", "false");
  await settled(); await settled();
  assert.deepEqual(posted[0], { url: "/api/action/flag-set", body: { target: "a/X_ENABLED", value: "false", confirm: true } });
  assert.ok(asked.includes("/api/settings/apps?app=binks"), asked.join(" "));
  // NEGATIVE CONTROL: an app with no flag file says where every app's are, never a bare empty section.
  Object.assign(run("afst"), { data: noFlags, err: null });
  run("relst.render()");
  h = box.innerHTML;
  assert.match(h, /Flags <span class="n">0<\/span>.*No flag file sits beside this app's channels in o\/home-config\..*Releases &gt; Flags<\/a> lists every app's/s);
  assert.doesNotMatch(h, /data-flip=/);
  appFlagsNow = noFlags;
  status = STATUS;
  Object.assign(run("st"), { page: "", arg: "" });
  run("TABS.releases").show();
  await settled();
});

test("Flags is read only while its inner tab shows", async () => {
  body = data();
  run("st.tab = 'releases'; st.arg = ''; st.page = ''");
  asked.length = 0;
  run("TABS.releases").onEvent({ kind: "builds" });
  await settled();
  assert.ok(!asked.includes("/api/settings/apps"), "with Apps open the flags are not read");
  run("innerGo('releases', 'flags')");
  await settled();
  assert.ok(asked.includes("/api/settings/apps"), asked.join(" "));
  run("st.arg = ''");
});

test("a long Flow lane label is cut with the house ellipsis, keeping its tail, and whole in its title", () => {
  const h = run(`swimlanes([{ label: "sample-mobile-app-android tags", sub: "3 tags", segs: [] }], 0, 1, () => "")`);
  assert.match(h, /title="sample-mobile-app-android tags">sample\.\.\.android tags <i>3 tags<\/i>/);
  assert.doesNotMatch(h, /[^.]\.\.[^.]/, "no two-dot cut");
  assert.match(run(`swimlanes([{ label: "agent-web tags", segs: [] }], 0, 1, () => "")`), />agent-web tags<\/span>/);
});
