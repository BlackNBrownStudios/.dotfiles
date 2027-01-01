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
// What /api/releases/app answers for the app's page (hub_core::releases::page::status): no section.
const STATUS = { page: [] };
let status = STATUS;
let lanes = {};
let relpage = {};
let verpage = {};
let appsNow = null;
// What /api/settings/apps?app= answers for an app with no flag file (hub_core::releases::page::flags).
const noFlags = { page: [{ id: "flags", head: { name: { role: "title", text: "Flags" }, count: "0", tone: "plain" }, parts: [{ kind: "line", runs: [
  { text: { role: "note", text: "No flag file sits beside this app's channels in o/home-config." }, tone: "dim" },
  { text: { role: "note", text: "Releases > Flags" }, tone: "plain", href: "#releases/flags" }, { text: { role: "note", text: "lists every app's." }, tone: "dim" }] }] }] };
let appFlagsNow = noFlags;
let refuseSet = "";
const loc = { pathname: "/", hash: "" };
const ctx = vm.createContext({
  console,
  document: doc,
  window: { addEventListener() {} },
  CSS: { escape: (s) => s },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: loc,
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url, o) => {
    asked.push(url);
    if (o?.method === "POST") posted.push({ url, body: JSON.parse(o.body) });
    if ((url === "/api/action/flag-set" || url === "/api/action/build-queue") && refuseSet) return { ok: false, status: 400, headers: { get: () => "text/plain" }, text: async () => refuseSet };
    const text = url.startsWith("/api/builds/log");
    const json = url.startsWith("/api/builds/detail") ? detail : url.startsWith("/api/builds") ? builds : url.startsWith("/api/releases/changelog") ? cl : url.startsWith("/api/releases/app") ? status : url.startsWith("/api/releases/lanes") ? lanes : url.startsWith("/api/releases/release") ? relpage : url.startsWith("/api/releases/version") ? verpage : url === "/api/settings/apps" ? appsNow : url.startsWith("/api/settings/apps?app=") ? appFlagsNow : body;
    return { ok: true, status: 200, headers: { get: () => (text ? "text/plain" : "application/json") }, json: async () => json, text: async () => "FAIL: step 3 exited 1" };
  },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "changelog.js", "charts.js", "app.js", "table.js", "select.js", "log.js", "infra.js", "actions.js", "jobs.js", "ci.js", "page.js", "schedules.js", "releases.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx);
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
// A list as the server serves it (hub_core::table::Summary over one Row): every row on one page,
// each column with the role its Row gives it.
const served = (rows, keys, lead, glance = []) => ({ rows, table: {
  q: "", state: "", sort: "", dir: "", total: rows.length, shown: rows.length, states: [{ name: "all", n: rows.length }],
  columns: keys.map((k) => ({ ...col(k), role: k === lead ? "lead" : glance.includes(k) ? "glance" : "" })), facets: [],
} });
// The Apps page as hub_core::releases::page describes it (hub_core::view), tested in Rust for what
// each line and cell says; these tests pin how releases.js wires it around the shared table.
const note = (text) => ({ role: "note", text });
const vrun = (text, tone = "plain", href) => ({ text: note(text), tone, ...(href ? { href } : {}) });
const vline = (...runs) => ({ kind: "line", runs });
// An app's page as /api/releases?app= serves it, hub_core::releases::page::app (tested in Rust for
// what each line and cell says; these pin how releases.js wires it): its head, then its channels,
// history and builds, each a table with its own view keys.
const vtable = (pre, keys, lead, rows, title, says, empty) => ({ kind: "table", pre, id: "rel-" + pre, hint: "search",
  head: { name: { role: "title", text: title }, count: String(rows.length), tone: "plain", ...(says ? { says: note(says) } : {}) },
  view: served(rows, keys, lead).table, cols: keys.map((key) => ({ key, name: key })), rows: rows.map((cells) => ({ cells })), empty: note(empty) });
const CHANNELS = vtable("rc", ["channel", "id", "live", "pinned", "status", "where"], "channel", [
  [{ v: "prod" }, { v: "binks-prod" }, { v: "v1", tone: "bad" }, { v: "v2" }, { v: "drift", tone: "bad" }, { v: "home-k3s", tone: "dim" }],
  [{ v: "beta" }, { v: "binks-steam-beta" }, { v: "?" }, { v: "-" }, { v: "not read", tone: "warn" }, { v: "steam GetAppBetas failed", tone: "warn" }],
], "Channels", "1 drift, 1 not read", "No channel pins this app.");
const APP_PAGE = [
  { id: "app", head: { name: { role: "name", text: "binks" }, tone: "bad", says: note("v1 prod, drift") }, parts: [
    { kind: "field", label: "Stage", runs: [vrun("alpha: no alpha target deployed", "warn")] }, { kind: "field", label: "Coverage", runs: [vrun("prev 1/1, deployed 1/2", "dim")] }] },
  { id: "channels", parts: [CHANNELS, { kind: "fold", fold: { key: "rel-channel-detail" }, name: { role: "title", text: "Each channel's sides, deploys and watches" },
    parts: [{ kind: "field", label: "Pinned", runs: [vrun("v2 from manifest")] }] }] },
  { id: "history", parts: [vtable("rh", ["tag", "at", "prev", "reached", "prs", "rows"], "tag", [[{ v: "binks-v2", href: "#releases/apps/binks%2Fbinks-v2" }, { v: "11-05" }, { v: "binks-v1", tone: "dim" }, { v: "binks-prod 11-06" }, { v: "#12, #14" }, { v: "ar-7" }]], "History", "release tags", "No tags read.")] },
  { id: "builds", parts: [vtable("rb", ["tag", "workflow", "state", "started", "ended"], "tag", [], "Builds", "", "No build run joined to a tag in the last 30 days.")] },
];
const VCOLS = [["project", "app"], ["stage", "stage"], ["live", "deployed"], ["status", "status"], ["checks", "checks"], ["channels", "channels"], ["released", "released"], ["last_deploy", "last deploy"]].map(([key, name]) => ({ key, name }));
const binksRow = { go: { key: "app", pick: "binks", how: "set" }, cells: [
  { v: "binks", href: "#projects/binks" }, { v: "alpha", tone: "warn", tip: note("alpha: no alpha target deployed") }, { v: "v1 prod" }, { v: "drift", tone: "bad" },
  { v: "Partial outage: chat", tone: "bad" }, { v: "1 drift, 1 not read", tone: "warn" }, { v: "v2 11-05" }, { v: "11-06 15:00 fail", tone: "warn" },
] };
// A figure tile as hub_core::view::Tile::figure serializes it: a tone only when judged.
const vtile = (label, value, tone, sub = [], href) => ({ label: note(label), value: note(value), hue: "c-other", ...(tone ? { tone } : {}), sub, ...(href ? { href } : {}) });
const LEAD = [{ kind: "tiles", tiles: [vtile("apps", "2"), vtile("drift", "1", "bad"), vtile("ok", "1", "ok")] }, vline(vrun("refreshed 10:58 (2m ago)", "dim")), vline(vrun("1 channel not read: steam GetAppBetas failed (1)", "warn"))];
const RUNS_READING = vline(vrun("Release runs: reading...", "dim"));
// The Queue build form as hub_core::releases::build describes it (its fields are tested there
// to be the build-queue row's params).
const txt = (key, label, ph, shows, o = {}) => ({ key, label, entry: { kind: "text", ph, list: o.list || [] }, shows, ...(o.focus ? { focus: true } : {}) });
const pick = (key, label, opts) => ({ key, label, entry: { kind: "pick", opts: opts.map(([value, name]) => ({ value, name })) } });
const CUT = { key: "action", is: "cut" }, RESEND = { key: "action", is: "resend" };
const buildFormPart = (tags = ["binks-v2", "binks-v1"]) => ({
  kind: "form", id: "rel-new", name: "Queue build", submit: "Queue", done: "Queued", action: "build-queue",
  rows: [
    [pick("action", "Build", [["cut", "Cut a version"], ["resend", "Resend a tag"]]), pick("when", "When", [["now", "As soon as it can"], ["night", "In the night window"], ["at", "At a time"]]),
      { key: "at", label: "Time", entry: { kind: "time" }, shows: { key: "when", is: "at" } }],
    [txt("version", "Version", "0.5.6", CUT, { focus: true }), txt("sha", "Commit", "newest green main", CUT)],
    [txt("tag", "Tag", "v0.5.5", RESEND, { focus: true, list: tags })],
    [{ key: "players", label: "Players", entry: { kind: "checks", opts: ["linux", "windows", "server", "mac"] }, shows: RESEND }],
  ],
  notes: [{ text: "A cut tags the newest green Tests (all) commit of main.", shows: CUT }, { text: "Resend builds an existing tag again.", shows: RESEND },
    { text: "Held while urgent game work holds the pool. Queued builds are the Queue tab's job items (search mode:job)." }],
});
const appsPage = ({ tone = "warn", count = "1", lead = LEAD, rows = [binksRow], empty = "No app matches.", view = table, coverage = "prev 2/2, deployed 1/2", runs = RUNS_READING } = {}) => [{
  id: "table", head: { name: { role: "title", text: "Apps" }, count, tone, says: note("What is deployed where, and which builds made it?") },
  parts: [...lead, buildFormPart(), { kind: "table", pre: "", id: "rel", hint: "search, or stage:alpha channel:prod status:drift", view, cols: VCOLS, rows, empty: note(empty) },
    ...(coverage ? [{ kind: "fold", fold: { key: "rel-coverage" }, name: { role: "title", text: "Coverage" }, parts: [vline(vrun(coverage))] }] : []), runs],
}];
const data = (o = {}) => ({ errors: [], page: appsPage(o.apps), ...o });

const target = (attrs, tr = null) => ({
  dataset: attrs,
  closest: (sel) => (sel === 'tr[data-vk="app"]' ? tr : sel === "[data-ts]" && "ts" in attrs ? { dataset: attrs } : null),
});
const show = (d = data()) => {
  run("st.tab = 'releases'; st.page = ''");
  Object.assign(relst, { data: d, err: null, sel: null });
  Object.assign(run("relcl"), { project: null, tag: "", data: null, err: null });
  run("relst.render()");
};
const APP = { dataset: { vk: "app", vv: "binks" } };
const clickApp = () => fire("click", { type: "click", target: target({}, APP) });
// The app's page as the router opens it (`#releases/apps/<name>`): the read asks for the app,
// whose changelog is read once it lands.
const PAGE = { app: APP_PAGE, app_links: { project: "#projects/binks" } };
const page = async (d = data(PAGE), name = "binks", log = changelog()) => {
  forget();
  run(`st.tab = 'releases'; st.arg = 'apps'; st.page = 'apps/${name}'; relOpened = null`);
  Object.assign(run("relcl"), { project: null, tag: "", data: null, err: null });
  Object.assign(relst, { data: null, err: null });
  // The server echoes the app it was asked for (releases::Shown::asked).
  [body, cl] = [{ asked: name, ...d }, log];
  asked.length = 0;
  await run("TABS.releases.show()");
  await settled();
};

test("the head is the page's with the Queue build action, then its question and the lines over the apps; Coverage and the runs count under them", () => {
  show();
  const h = box.innerHTML;
  assert.match(h, /<div class="kb-phead"><h2 class="sec warn" id="sec-releases">Apps <span class="n">1<\/span><\/h2><div class="kb-pact"><button type="button" class="btn primary" data-dlgopen="rel-new">Queue build<\/button><\/div><\/div><div class="cline cbody">What is deployed where, and which builds made it\?<\/div><div class="kb-tiles roomy"><div class="kb-tile" style="--c:[^"]*"><span class="tl">apps<\/span><span class="tv">2<\/span><\/div><div class="kb-tile" data-tone="bad"><span class="tl">drift<\/span><span class="tv">1<\/span><\/div><div class="kb-tile" data-tone="ok"><span class="tl">ok<\/span><span class="tv">1<\/span><\/div><\/div><div class="cline"><span class="muted">refreshed 10:58 \(2m ago\)<\/span><\/div><div class="cline cbody"><span class="warn">1 channel not read: steam GetAppBetas failed \(1\)<\/span><\/div>/);
  assert.match(h, /<details class="cfold" data-k="rel-coverage"><summary>Coverage<\/summary><div class="cline cbody">prev 2\/2, deployed 1\/2<\/div><\/details>/);
  const app = h.indexOf('data-vv="binks"');
  assert.ok(app > 0 && h.indexOf("rel-coverage") > app, "Coverage after the apps");
  assert.ok(h.indexOf("Release runs: reading...") > h.indexOf("rel-coverage"), "the runs count last");
  assert.doesNotMatch(h, /REFRESHED/, "a time is not a count");
  show(data({ apps: { tone: "plain" } }));
  assert.match(box.innerHTML, /<h2 class="sec" id="sec-releases">Apps /, "a plain head");
});

test("no snapshot draws the page's unread line and its empty words, never a stale table", () => {
  const lead = [{ kind: "tiles", tiles: [vtile("apps", "-")] }, vline(vrun("unread: release-state show: no snapshot yet", "warn"))];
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
  assert.match(b, /<div class="bhead"><span>Releases \/ binks<\/span><span><a class="btn sm" href="#releases\/apps\?s=attention">All apps<\/a> <a class="btn sm" href="#projects\/binks">Project page<\/a><\/span><\/div><h2 class="sec bad" id="sec-app">binks<\/h2><div class="cline cbody">v1 prod, drift<\/div>/, "the way back, then the head hub-core describes");
  assert.doesNotMatch(b, /rel-q|data-vk="app"|Release runs:/, "no search bar, list or Release runs line under a page");
  assert.match(b, /<div class="cline"><b>Stage<\/b> <span class="warn">alpha: no alpha target deployed<\/span><\/div><div class="cline"><b>Coverage<\/b> <span class="muted">prev 1\/1, deployed 1\/2<\/span><\/div>/);
  run("st.views.releases = ''");
});

test("an app the snapshot does not have says so, with its read errors, not a blank page", async () => {
  await page(data({ errors: ["release-state show: no snapshot yet"] }), "nope");
  const b = box.innerHTML;
  assert.match(b, /<div class="bhead"><span>Releases \/ nope<\/span><span><a class="btn sm" href="#releases\/apps">All apps<\/a><\/span><\/div>/);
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

test("an app's page draws its channels, each one's detail in one fold, its history and builds, each a table with its own view keys, then the changelog", async () => {
  await page();
  const b = box.innerHTML;
  assert.match(b, /<div id="sec-channels"><h3 class="sec">Channels <span class="n">2<\/span><\/h3><div class="cline muted">1 drift, 1 not read<\/div>/);
  assert.match(b, /<tr><td>prod<\/td><td>binks-prod<\/td><td class="bad">v1<\/td><td>v2<\/td><td class="bad">drift<\/td><td class="muted">home-k3s<\/td><\/tr>/);
  assert.match(b, /<details class="cfold" data-k="rel-channel-detail"><summary>Each channel&#39;s sides, deploys and watches<\/summary><div class="cline"><b>Pinned<\/b> v2 from manifest<\/div><\/details>/, "shut until opened");
  assert.match(b, /<td><a href="#releases\/apps\/binks%2Fbinks-v2">binks-v2<\/a><\/td>/);
  assert.match(b, /No build run joined to a tag in the last 30 days\./);
  const at = ["rel-rc-body", "rel-channel-detail", "rel-rh-body", "rel-rb-body", "<b>Changelog</b>"].map((k) => b.indexOf(k));
  assert.ok(at.every((x, i) => x > 0 && (i === 0 || x > at[i - 1])), `in order: ${at}`);
});

test("a view change on an app's channels reads them again with its own keys, the other lists' left alone", async () => {
  await page();
  run("st.views.releases = ''");
  asked.length = 0;
  run("VIEW_TABS.get('rel-rc')").view({ s: "drift" });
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
  run("st.tab = 'releases'; st.arg = 'apps'; st.page = 'apps/binks'");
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
// The Apps page's last part: the Release runs count (hub_core::builds::release_line) as a linked tile.
const runsTile = (value, tone, sub) => ({ kind: "tiles", tiles: [vtile("Release runs", value, tone, [sub], "#infra/runs?bq=release:*")] });
const showApps = (d = data({ apps: { runs: runsTile("3", "bad", vrun("in 30d, 1 failed", "dim")) } })) => { show(d); };

test("the Apps table ends in the served Release runs count, linking to Infra's Runs with the release facet", () => {
  showApps();
  const b = box.innerHTML;
  assert.match(b, /<div class="kb-tiles roomy"><a class="kb-tile" href="#infra\/runs\?bq=release:\*" title="in 30d, 1 failed" data-tone="bad"><span class="tl">Release runs<\/span><span class="tv">3<\/span><span class="ts1"><span class="muted">in 30d, 1 failed<\/span><\/span><\/a><\/div>/);
  assert.ok(b.indexOf("Release runs") > b.indexOf('data-vv="binks"'), "after the apps");
  assert.doesNotMatch(b, /relrun|sec-runs|<tr class="br/, "no run table here: Infra's Runs is its one home");
});

test("a failed builds read shows the count line as not read, never a zero", () => {
  const NOT_READ = run("NOT_READ");
  showApps(data({ apps: { runs: runsTile("-", "warn", vrun(NOT_READ, "warn")) } }));
  assert.match(box.innerHTML, new RegExp(`<span class="tl">Release runs</span><span class="tv">-</span><span class="ts1"><span class="warn">${NOT_READ}</span>`));
  assert.doesNotMatch(box.innerHTML, /<span class="tv">0</);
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

// An app's status as /api/releases/app serves it, hub_core::releases::page::status (tested in Rust for
// what each line, bar and cell says; this pins how releases.js wires it).
test("an app's page leads with its status from /api/releases/app, as hub-core describes it: banner, watches, checks, day bars, incidents, then its channels", async () => {
  const bars = Array.from({ length: 90 }, (_, i) => ({ key: "d" + i, bar_label: "", tip: note(`day ${i}`), segs: [{ v: 1, hue: i < 80 ? "c-other" : "idle" }] }));
  status = { page: [
    { id: "app-status", head: { name: { role: "title", text: "Status" }, tone: "bad", says: note("Partial outage: chat") },
      parts: [{ kind: "field", label: "Firing", runs: [{ text: note("binks-chat-spend"), tone: "warn", href: "#alerts/binks-chat-spend" }] }] },
    { id: "app-checks", head: { name: { role: "title", text: "Checks" }, count: "1", tone: "plain" },
      parts: [{ kind: "chart", id: "rel-days-chat", go: "", name: note("Last 90 days"), height: 34, sel: "", every: 30, bars, legend: [], unit: "none", phone: 30 }] },
    { id: "incidents", parts: [vtable("ri", ["check", "from", "to", "fails"], "check", [[{ v: "chat" }, { v: "10:00" }, { v: "ongoing", tone: "bad" }, { v: "3" }]], "Incidents", "", "No incidents in 7 days.")] },
  ] };
  run("st.views.releases = ''");
  await page();
  run("TABS.releases").show();
  for (let i = 0; i < 4; i++) await settled();
  assert.ok(asked.includes("/api/releases/app?app=binks"), asked.join(" "));
  const h = box.innerHTML;
  assert.match(h, /Partial outage: chat/);
  assert.match(h, /href="#alerts\/binks-chat-spend">binks-chat-spend<\/a>/, "a firing watch links to Alerts");
  assert.match(h, /<h2 class="sec" id="sec-app-checks">Checks <span class="n">1<\/span><\/h2>/);
  assert.equal(h.match(/class="cc"/g).length, 90, "a bar a day");
  assert.equal(h.match(/background:var\(--c-other\)/g).length, 80, "a bar takes its hue");
  assert.match(h, /data-tip="day 85"/);
  ctx.matchMedia = () => ({ matches: true });
  run("relst.render()");
  assert.equal(box.innerHTML.match(/class="cc"/g).length, 30, "a phone keeps the newest 30 days");
  assert.match(box.innerHTML, /data-key="d60"/);
  delete ctx.matchMedia;
  assert.match(h, /class="bad"[^>]*>ongoing</, "the incidents table draws through its own view");
  assert.ok(h.indexOf("Partial outage") < h.indexOf('id="sec-channels"'), "the status leads, the channels follow");
  Object.assign(run("apst"), { page: "apps/other", data: null, err: null });
  run("relst.render()");
  assert.match(box.innerHTML, /<h2 class="sec">Status<\/h2><div class="empty">reading\.\.\.<\/div>/, "no status read yet says reading, never Operational");
  Object.assign(run("st"), { page: "", arg: "" });
  status = STATUS;
  run("TABS.releases").show();
  await settled();
});

// hub_core::lanes::Flow as served: its words are Shown (lane label a name, sub a sub, the rest notes).
// What /api/releases/lanes answers (hub_core::releases::page::flow_read): the pickers' choices and
// the Timeline page hub-core describes (tested in Rust for what it says), built here from its parts.
const MARKS = [["red", "failed", "wait"], ["green", "passed", "idle"], ["tag", "tagged", "c5"], ["reached", "reached the channel", "c6"]].map(([key, name, hue]) => ({ key, name, hue, ch: "x", tone: "plain" }));
const flowRead = ({ ci, release, ci_empty, release_empty, clipped, t0, t1, ...o }) => ({ ...o, page: [{ id: "swimlanes", head: { name: { role: "title", text: "Timeline" }, tone: "plain" }, parts: [
  { kind: "ctl", ctl: "rel-flow", target: o.project }, { kind: "legend", marks: MARKS },
  ...(clipped ? [vline(vrun(clipped, "warn"))] : []),
  ...[["CI", ci, ci_empty], ["Release", release, release_empty]].map(([name, l, empty]) => ({ kind: "lanes", name: note(name), t0, t1, from: "", to: "now", marks: MARKS, lanes: l, empty: note(empty) })),
] }] });
test("Flow reads /api/releases/lanes only while it shows, draws CI and Release lanes whose segments open their records, and a pick re-reads", async () => {
  const T = 1_800_000_000;
  const seg = (a, key, link) => ({ a, b: a + 120, key, title: { role: "note", text: `${key} run` }, link, n: 1 });
  let flowAt = {
    project: "unity-core-playground", window: "7d", clipped: "", keep_days: 30, t0: T - 604800, t1: T, projects: ["trader", "unity-core-playground"], windows: ["24h", "7d", "30d"],
    ci: [{ label: { role: "name", text: "Checks" }, sub: { role: "sub", text: "2 runs, 1 red" }, segs: [seg(T - 3600, "green", "#infra/runs/unity-core-playground%2F1"), seg(T - 1800, "red", "#infra/runs/unity-core-playground%2F2")] }],
    release: [{ label: { role: "name", text: "dodginballs-steam-development" }, sub: { role: "sub", text: "alpha" }, segs: [{ a: T - 600, b: T - 600, key: "reached", title: { role: "note", text: "v0.5.0-dodginballs7 reached" }, link: "#releases/apps/dodginballs", n: 1 }] }],
    ci_empty: "", release_empty: "",
  };
  lanes = flowRead(flowAt);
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
  assert.match(h, /<div class="kb-phead"><h2 class="sec" id="sec-swimlanes">Timeline<\/h2><\/div><div class="cline"><select class="rel-flow"/, "Timeline's page head, then its pickers (ui.md rule 7)");
  assert.match(h, /<option selected>unity-core-playground<\/option>/);
  assert.match(h, /<button class="on" data-flow-win="7d">7d<\/button>/);
  assert.match(h, /<input type="date" class="tdate" data-flow-from value="" min="\d{4}-\d\d-\d\d" max=/, "no day pair is picked on a named window");
  assert.match(h, /<h3 class="sec">CI <span class="n">1<\/span><\/h3>/);
  assert.match(h, /<a href="#infra\/runs\/unity-core-playground%2F2"><rect [^>]*fill="var\(--wait\)">/, "a red run opens its record");
  assert.match(h, /<a href="#releases\/apps\/dodginballs"><rect [^>]*fill="var\(--c6\)">/, "a reach opens the app");
  assert.match(h, /<span style="left:[\d.]+%">\d\d-\d\d<\/span>/, "a week's axis is days");
  lanes = flowRead(flowAt = { ...flowAt, window: "24h" });
  asked.length = 0;
  fire("click", { type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-flow-win]" ? { dataset: { flowWin: "24h" } } : null) } });
  await settled();
  assert.deepEqual(asked, ["/api/releases/lanes?project=unity-core-playground&window=24h"]);
  // A day pair picked reads that pair; the answer says what it clipped, and fills the pickers.
  lanes = flowRead(flowAt = { ...flowAt, window: "2026-10-01..2026-11-10", clipped: "the ledger keeps 30 days, drawn from 2026-10-22" });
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
  lanes = flowRead(flowAt = { ...flowAt, window: "24h", clipped: "" });
  fire("click", { type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-flow-win]" ? { dataset: { flowWin: "24h" } } : null) } });
  await settled();
  assert.match(box.innerHTML, /data-flow-from value="" min=/);
  lanes = flowRead(flowAt = { ...flowAt, project: "trader", ci: [], release: [], ci_empty: "no CI runs in 24h", release_empty: "no release joins" });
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

// A release's and a version's page as hub_core::releases::page describes them (tested in Rust for
// what each row says); these pin how releases.js reads, guards and wires them.
const vhead = (text, tone = "plain", says) => ({ name: { role: "name", text }, tone, ...(says ? { says: note(says) } : {}) });
const PIPE = { kind: "table", pre: "", id: "", hint: "", cols: [{ key: "stage", name: "stage" }, { key: "run", name: "run" }], rows: [{ cells: [{ v: "The cut", tone: "dim" }, { v: "Cut", href: "#infra/runs/binks%2F8" }] }] };
const CUT_COLS = ["tag", "at", "state", "runs", "wall", "wait", "reached", "prs"];
const cutsTable = (rows) => ({ kind: "table", pre: "rk", id: "rel-rk", hint: "search, or state:red", head: { name: { role: "title", text: "Cuts" }, count: String(rows.length), tone: "plain", says: note("the first timed against 1") },
  view: served(rows, CUT_COLS, "tag", ["at", "state", "wall"]).table, cols: CUT_COLS.map((key) => ({ key, name: key })),
  rows: rows.map((r) => ({ kind: r.sel ? "sel" : "plain", cells: [{ v: r.tag, href: `#releases/apps/binks%2F${r.tag}` }, { v: "11-05" }, { v: r.state, tone: r.state === "red" ? "bad" : "ok" }, { v: "Release builds red 12m" }, { v: "14m", more: [vrun("+2m", "bad")] }, { v: "40s" }, { v: "" }, { v: "#12" }] })) });
const RELEASE = [
  { id: "release", head: vhead("Release binks 2", "bad", "red, binks-v2 tagged 11-05"), parts: [vline(vrun("binks", "plain", "#releases/apps/binks"), vrun("every app's cut of 2, and its rows", "plain", "#releases/versions/binks%2F2")), PIPE] },
  { id: "cuts", parts: [cutsTable([{ tag: "binks-v2", state: "red", sel: true }, { tag: "binks-v2b", state: "green" }])] },
];

test("a release's page draws the sections hub-core describes, its cuts a table with their own view keys", async () => {
  relpage = { asked: "2", errors: [], page: RELEASE };
  await page(data(PAGE), "binks/2");
  assert.deepEqual(asked.filter((u) => u.startsWith("/api/releases/")), ["/api/releases/release?app=binks&version=2"], "the show reads the release, never the app's status");
  const b = box.innerHTML;
  assert.match(b, /<h2 class="sec bad" id="sec-release">Release binks 2<\/h2><div class="cline cbody">red, binks-v2 tagged 11-05<\/div>/);
  assert.match(b, /<a href="#releases\/versions\/binks%2F2">every app&#39;s cut of 2, and its rows<\/a>/, "a release page links up to its version page");
  assert.match(b, /<a href="#infra\/runs\/binks%2F8">Cut<\/a>/, "a pipeline run opens its run's page");
  assert.match(b, /<div data-tbl="rk">/, "the cuts are a table with their own view keys");
  assert.match(b, /<tr class="sel">/, "the cut on show is picked in the cuts table");
  assert.match(b, /the first timed against 1/);
  run("st.views.releases = ''");
  asked.length = 0;
  run("VIEW_TABS.get('rel-rk')").view({ s: "red" });
  await settled();
  assert.ok(asked.includes("/api/releases/release?app=binks&version=2&rks=red"), asked.join(" "));
  run("st.views.releases = ''");
  relpage = {};
});

test("a release page whose first read failed says why, never that it shows the last read of another release", async () => {
  relpage = { asked: "2", errors: [], page: RELEASE };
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

test("a version's page draws its sections, its rows and apps tables with their own view keys, and its read errors", async () => {
  const ROW_COLS = ["id", "title", "state", "priority", "assignee", "prs"];
  verpage = { asked: "ucp/0.5.3", errors: ["notes: slow"], page: [
    { id: "version", head: vhead("Version ucp 0.5.3", "bad", "cut, v0.5.3-dodginballs5 11-19"), parts: [vline(vrun("ucp", "plain", "#projects/ucp")), { kind: "field", label: "Cut", runs: [vrun("v0.5.3-dodginballs5 11-19")] }] },
    { id: "rows", parts: [{ kind: "table", pre: "rv", id: "rel-rv", hint: "search, or state:open assignee:agent-3", head: { name: { role: "title", text: "Rows" }, count: "1", tone: "plain" },
      view: served([{}], ROW_COLS, "title").table, cols: ROW_COLS.map((key) => ({ key, name: key })),
      rows: [{ cells: [{ v: "ucp-3", href: "#tasks?q=id:=ucp-3" }, { v: "wip" }, { v: "doing" }, { v: "low" }, { v: "agent-28", href: "#flow/ar-10", more: [vrun("running", "dim")] }, { v: "" }] }] }] },
  ] };
  run("st.tab = 'releases'; st.arg = 'apps'; st.page = 'versions/ucp/0.5.3'");
  asked.length = 0;
  run("TABS.releases").show();
  await settled();
  await settled();
  assert.ok(asked.includes("/api/releases/version?project=ucp&version=0.5.3"), asked.join(" "));
  assert.ok(!asked.some((u) => u.startsWith("/api/releases/release")), "a version page reads no release page");
  const b = box.innerHTML;
  assert.match(b, /<h2 class="sec bad" id="sec-version">Version ucp 0.5.3<\/h2>/);
  assert.match(b, /<a href="#projects\/ucp">ucp<\/a>/);
  assert.match(b, /<div data-tbl="rv">/, "the rows are a table with their own view keys");
  assert.match(b, /<a href="#flow\/ar-10">agent-28<\/a>/, "the assignee opens its queue item");
  assert.match(b, /notes: slow/, "a read error shows, the rest still draws");
  // Each of its lists reads under the view its own keys ask for.
  run("st.views.releases = 'rvs=open&ras=red&rks=red'");
  asked.length = 0;
  run("TABS.releases").show();
  await settled();
  const read = asked.find((u) => u.startsWith("/api/releases/version"));
  for (const k of ["rvs=open", "ras=red", "rks=red"]) assert.ok(read?.includes(k), `${k} is not sent: ${read}`);
  verpage = {};
  run("st.page = ''; st.views.releases = ''");
});

test("a legacy release's neutral level reads muted, apart from ok and from attention", () => {
  const cls = (l) => vm.runInContext(`levelClass(${JSON.stringify(l)})`, ctx);
  assert.deepEqual(["neutral", "ok", "warn", "bad"].map(cls), ["muted", "", "warn", "bad"]);
});

// Queue build: the head's action opens the kit dialog, whose form posts the build-queue row (it
// words the job item and says why a form is wrong, tested in Rust). The stub DOM has no dialog, so
// the tests call the dialog's own input and submit handlers.
const BUILD = "viewFormOf('rel-new')";
const buildForm = (vals = {}) => {
  Object.assign(run(BUILD), { vals, done: "" });
  show();
};
const typed = (bf, value) => ctx.viewFormInput(run(BUILD), { target: { dataset: { bf }, tagName: "INPUT", type: "text", value } });
const queueBuild = async () => { run(`viewFormQueue(${BUILD})`); await settled(); };
const fields = () => run(`viewFormBody(${BUILD}.f, ${BUILD})`);

test("Queue build is the head's action, its form the dialog's: the fields, and the way to the queued jobs", () => {
  buildForm();
  const h = box.innerHTML;
  assert.match(h, /data-dlgopen="rel-new">Queue build<\/button>/);
  assert.doesNotMatch(h, /rel-build-fold|data-bf=|qadd/, "no form drawn on the page");
  const f = fields();
  assert.match(f, /<label>Version<input data-bf="version" placeholder="0\.5\.6"/);
  assert.match(f, /Queued builds are the Queue tab&#39;s job items \(search mode:job\)/);
  assert.doesNotMatch(f, /type="time"/, "the time shows only for a build at a time");
  // NEGATIVE CONTROL: a resend asks for a tag and players, not a version.
  buildForm({ action: "resend", when: "at" });
  const g = fields();
  assert.match(g, /<fieldset class="kb-dlg-checks"><legend>Players<\/legend>/);
  assert.match(g, /<datalist id="rel-new-tag"><option value="binks-v2"><option value="binks-v1"><\/datalist>/, "the tags the page offers");
  assert.match(g, /type="time"/);
  assert.doesNotMatch(g, /data-bf="version"/);
});

test("a cut posts the build-queue row the fields that show, and starts the typed lines over", async () => {
  buildForm({ when: "at" });
  typed("version", "0.5.6"); typed("sha", "abc1234"); typed("at", "21:00");
  posted.length = 0;
  await queueBuild();
  assert.deepEqual(posted, [{ url: "/api/action/build-queue", body: { action: "cut", when: "at", at: "21:00", version: "0.5.6", sha: "abc1234" } }]);
  assert.match(run(`${BUILD}.done`), /^Queued$/);
  assert.deepEqual(JSON.parse(run(`JSON.stringify([${BUILD}.vals.version, ${BUILD}.vals.sha])`)), [null, null]);
  assert.match(box.innerHTML, /<div class="cline muted">Queued[^<]*<\/div>/, "said under the head");
});

test("a resend posts its tag and the players ticked, never the cut's leftover fields", async () => {
  buildForm({ action: "resend", when: "night", tag: "v0.5.5-shapecity1", players: ["linux", "mac"], version: "0.5.6" });
  posted.length = 0;
  await queueBuild();
  assert.deepEqual(posted[0].body, { action: "resend", when: "night", tag: "v0.5.5-shapecity1", players: "linux mac" });
});

test("a build the row refuses keeps what was typed and says nothing is queued", async () => {
  buildForm({ version: "0.5" });
  refuseSet = "A version is X.Y.Z, or 0.0.0-test.";
  posted.length = 0;
  await queueBuild();
  assert.equal(posted.length, 1);
  assert.equal(run(`${BUILD}.done`), "");
  assert.equal(run(`${BUILD}.vals.version`), "0.5", "the line is kept to be fixed");
});

// Flags: home-config's app flags, moved here from Settings > Apps. They are read only while the Flags inner tab shows.
const shownText = (text) => ({ role: "note", text });
const flag = (o) => ({ name: "X_ENABLED", value: "true", on: true, gates: shownText("Tool calls in chat."), confirm: false, ...o });
// The read as agent-web serves it (hub_core::releases::page::flags, tested in Rust for what it
// says): where a flip commits, each flag file, the in-app flag screens, then every flag in one
// table, its app column left out on an app's page (`one`).
const flagData = (flags, o = {}) => {
  const { error, links = [vline(vrun("PMP in-app flags", "plain", "https://pmp.test/admin/flags"), vrun("In its own admin screen.", "dim"))], one } = o;
  const head = { name: { role: "title", text: "Flags" }, tone: error ? "bad" : "plain", ...(error ? {} : { count: String(flags.length) }) };
  if (error) return { page: [{ id: "flags", head, parts: [vline(vrun(error.text, "bad"))] }] };
  const keys = ["app", "name", "value", "gates"].filter((k) => !(one && k === "app"));
  const value = (f) => ({ v: f.value, tone: "head", ...(f.on == null ? { more: [vrun("change it by a PR", "dim")] } : { ctl: { ctl: "rel-flip", target: `a/${f.name}`, flip: { to: !f.on, confirm: f.confirm } } }) });
  const rows = flags.map((f) => ({ cells: [...(one ? [] : [{ v: "a" }]), { v: f.name }, value(f), { v: f.gates.text }] }));
  const table = { kind: "table", pre: "rf", id: "rel-rf", hint: "search, or app:site", view: served(rows, keys, "name", ["value"]).table,
    cols: keys.map((key) => ({ key, name: key === "name" ? "flag" : key, ...(key === "gates" ? { flex: 12 } : {}) })), rows, empty: note("No flag in these files.") };
  return { page: [{ id: "flags", head, parts: [
    vline(vrun("Flips commit to", "dim"), vrun("o/home-config"), vrun("master", "dim")),
    vline(vrun("a", "head"), vrun("committed, not yet in the cluster", "warn"), vrun("abc123def, me, 2026-11-30", "dim"), vrun("apps/a/flags.properties"), vrun("flags: first", "dim")),
    ...links, table] }] };
};
const showFlags = async (d) => {
  appsNow = d; refuseSet = "";
  body = data();
  run("st.tab = 'releases'; st.arg = 'flags'; st.page = ''");
  Object.assign(run("flst"), { data: d, err: null, msg: {} });
  Object.assign(relst, { data: body, err: null, sel: null });
  run("relst.render()");
  await settled();
  return box.innerHTML;
};
// A click on a plain flag's switch, its dataset as the button carries it.
const flip = (key, to) => fire("click", { type: "click", target: { dataset: {}, closest: (sel) => (sel === "[data-flip]" ? { dataset: { flip: key, to } } : null) } });

test("Flags lists each app's flags with its rollout and commit, a switch per bool flag, and the PMP link", async () => {
  const h = await showFlags(flagData([flag(), flag({ name: "MODE", value: "fast", on: null })]));
  assert.match(h, /<div class="kb-phead"><h2 class="sec" id="sec-flags">Flags <span class="n">2<\/span><\/h2><\/div>/, "the page head counts the flags (ui.md rule 7)");
  assert.match(h, /<div class="cline cbody">a <span class="warn">committed, not yet in the cluster<\/span> <span class="muted">abc123def, me, 2026-11-30<\/span>/, "each flag file's rollout and commit");
  assert.match(h, /<div data-tbl="rf">/, "the flags are a table with their own view keys");
  assert.match(h, /<tr><td>a<\/td><td>X_ENABLED<\/td><td>true <button class="btn" data-flip="a\/X_ENABLED" data-to="false" data-pending="flip:a\/X_ENABLED" data-lock="flip">Turn off<\/button><\/td><td class="wrap">Tool calls in chat\.<\/td><\/tr>/, "each flag names its app, its switch sits by its value");
  assert.match(h, /<td>MODE<\/td><td>fast <span class="muted">change it by a PR<\/span><\/td>/, "a flag that is not true or false has no switch");
  assert.match(h, /<a href="https:\/\/pmp\.test\/admin\/flags"[^>]*>PMP in-app flags<\/a>/);
});

test("a Flags read that failed says so, and one not yet answered says it is reading", async () => {
  assert.match(await showFlags(flagData([], { error: shownText("no token: FORGEJO_TOKEN unset") })), /class="[^"]*bad[^"]*"[^>]*>[^<]*no token: FORGEJO_TOKEN unset/);
  Object.assign(run("flst"), { data: null, err: null });
  run("relst.render()");
  assert.match(box.innerHTML, /<div class="kb-phead"><h2 class="sec" id="sec-flags">Flags<\/h2><\/div>.*Reading the app flags\.\.\./s, "the head shows while the read is out");
});

test("Turn off runs the flag-set row confirmed by its click, and a guarded flag asks first: declined, nothing is posted", async () => {
  ctx.flagRows = [{ name: "flag-set", label: "Set a flag", describe: "commit it", danger: false, confirm: "once", on: "flag", params: [{ name: "target", required: true }, { name: "value", required: true }] }];
  run("AB.rows = flagRows");
  const h = await showFlags(flagData([flag(), flag({ name: "AUTH_DISABLED", value: "false", on: false, confirm: true })]));
  assert.match(h, /data-abar="flip:a\/AUTH_DISABLED:true"><button class="btn sm danger" data-abn="flag-set"[^>]*>Turn on<\/button>/, "a guarded flag's switch is the danger one and asks");
  assert.doesNotMatch(h, /data-flip="a\/AUTH_DISABLED"/, "and it is no plain flip");
  const BAR = "flip:a/AUTH_DISABLED:true", press = (d) => run(`abPress("${BAR}", ${JSON.stringify(d)})`);
  posted.length = 0;
  flip("a/X_ENABLED", "false");
  await settled(); await settled();
  assert.deepEqual(posted[0], { url: "/api/action/flag-set", body: { target: "a/X_ENABLED", value: "false", confirm: true } });
  asked.length = 0; posted.length = 0;
  press({ abn: "flag-set" });
  await settled();
  assert.match(run(`abInner("${BAR}")`), /AUTH_DISABLED guards auth or compliance/);
  press({ abno: "" });
  await settled();
  assert.equal(posted.length, 0, "declined, so nothing is committed");
  press({ abn: "flag-set" });
  press({ abgo: "" });
  await settled(); await settled();
  assert.deepEqual(posted[0], { url: "/api/action/flag-set", body: { target: "a/AUTH_DISABLED", value: "true", confirm: true } });
  assert.ok(asked.includes("/api/settings/apps"), "the page reads the flags again");
  run("AB.rows = null");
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
  appFlagsNow = flagData([flag()], { links: [], one: true });
  status = STATUS;
  run("st.views.releases = ''");
  await page();
  run("TABS.releases").show();
  for (let i = 0; i < 4; i++) await settled();
  assert.ok(asked.includes("/api/settings/apps?app=binks"), asked.join(" "));
  assert.ok(!asked.includes("/api/settings/apps"), "the page reads its own flags, not every app's");
  let h = box.innerHTML;
  assert.match(h, /<h2 class="sec" id="sec-flags">Flags <span class="n">1<\/span><\/h2>/);
  assert.match(h, /<tr><td>X_ENABLED<\/td><td>true <button class="btn" data-flip="a\/X_ENABLED" data-to="false" data-pending="flip:a\/X_ENABLED" data-lock="flip">Turn off<\/button>/, "an app's page leaves its app column out");
  assert.ok(h.indexOf('data-label="deployed"') < h.indexOf(">Flags <"), "the channels lead, the flags follow");
  asked.length = 0; posted.length = 0;
  flip("a/X_ENABLED", "false");
  await settled(); await settled();
  assert.deepEqual(posted[0], { url: "/api/action/flag-set", body: { target: "a/X_ENABLED", value: "false", confirm: true } });
  assert.ok(asked.includes("/api/settings/apps?app=binks"), asked.join(" "));
  // NEGATIVE CONTROL: an app with no flag file says where every app's are, never a bare empty section.
  Object.assign(run("afst"), { data: noFlags, err: null });
  run("relst.render()");
  h = box.innerHTML;
  assert.match(h, /Flags <span class="n">0<\/span>.*No flag file sits beside this app(&#39;|')s channels in o\/home-config\..*Releases &gt; Flags<\/a> <span class="muted">lists every app(&#39;|')s/s);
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
