// Unit tests for the Settings tab (.local/src/agent-web/static/settings.js and settings-live.js) and
// Flow's intake and dispatch panels drawn from the same read (flow-intake.js, flow-dispatch.js), run by `node --test`
// from tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context; only the
// DOM is a stub. What a key's value, source and schedule are is hub_core::settings_page, tested in
// Rust; this checks the page draws the page it is sent, edits by the key's type, and posts what the
// server's writers expect.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const on = {};
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const box = Object.assign(part(), { addEventListener: (ev, f) => { (on[ev] ||= []).push(f); } });
const gates = part();
const controls = part();
const flowBox = Object.assign(part(), { addEventListener: (ev, f) => { (onFlow[ev] ||= []).push(f); } });
const onFlow = {};
const fire = (ev, e) => (on[ev] || []).forEach((f) => f(e));
const doc = { getElementById: (id) => (id === "settings" ? box : id === "q-gates" ? gates : id === "q-controls" ? controls : id === "flow" ? flowBox : el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
let asked = [];
const done = { ok: true, status: 204, headers: { get: () => "" } };
// Every write is followed by a read of the page, which answers with the page as it stands.
let now = null;
let nowLive = null;
// A read with view keys answers as one without: what each key cuts is settings.rs's, tested there.
const reply = (url, init, write = () => done) => { const path = url.split("?")[0]; return path === "/api/settings" ? json(served(now)) : path === "/api/settings/projects" ? json(servedProjects(now)) : path === "/api/settings/live" ? json(servedLive(nowLive)) : write(url, init); };
let prompts = [], yes = true;
let answer = () => done;
const ctx = vm.createContext({
  console,
  confirm: (m) => { prompts.push(m); return yes; },
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  setTimeout: () => 0,
  clearTimeout() {},
  location: { pathname: "/", hash: "" },
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url, init) => { asked.push([url, init?.body]); return reply(url, init, answer); },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "log.js", "infra.js", "ci.js", "actions.js", "settings-live.js", "setrow.js", "settings.js", "flow-intake.js", "flow-dispatch.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const tick = () => new Promise((r) => setImmediate(r));
const json = (v) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => v });
const refuse = (words) => ({ ok: false, status: 400, headers: { get: () => "text/plain" }, text: async () => words });

const shown = (text) => ({ role: "note", text });
const chip = (text) => ({ role: "chip", text });
const lname = (text) => ({ role: "name", text });
const sub = (text) => ({ role: "sub", text });
// A shared table's summary as settings.rs sends it with no view keys: every row, the chips the rows
// fill (a chip with none hides, as HoldRow's do), the columns of the hub_core::settings_rows row.
const summary = (n, cols, chips = {}) => ({
  q: "", state: "", sort: "", dir: "desc", total: n, shown: n, facets: [],
  states: [{ name: "all", n }, ...Object.entries(chips).filter(([, c]) => c).map(([name, c]) => ({ name, n: c }))],
  columns: cols.map((key, i) => ({ key, role: i ? "" : "lead", sort: null, next_sort: key, next_dir: "desc" })),
});
const cut = (rows, cols, chips) => ({ rows, table: summary(rows.length, cols, chips) });
// What settings.rs answers for a page or the live switches written here in their old one-list
// shape: the projects as Flow's two tables, the holds and watches each with its table and the
// holds' `held`. Data already in the served shape passes through.
// /api/settings carries no projects (they are Flow's own read, /api/settings/projects): a test's page keeps them for its helpers.
// Its Fleet and Bars keys are each one table of SettingRow rows (an item plus its section's title),
// and its groups only Flow's (intake, dispatch).
const SET_COLS = ["setting", "section", "value", "source", "by", "since"];
const setTableOf = (p, inner) => cut(p.groups.filter((g) => g.inner === inner).flatMap((g) => g.items.map((it) => ({ ...it, section: g.title }))), SET_COLS);
const served = (p) => {
  if (!p) return p;
  const { projects, ...rest } = p;
  return rest.fleet ? rest : { ...rest, fleet: setTableOf(p, "fleet"), bars: setTableOf(p, "bars"), groups: p.groups.filter((g) => g.inner === "intake" || g.inner === "dispatch") };
};
const servedProjects = (p) => {
  if (!p?.projects?.rows) return p?.projects;
  const { rows, ...g } = p.projects;
  return { ...g, intake: cut(rows, ["project", "intake", "inbox"]), dispatch: cut(rows, ["project", "stage", "dispatch", "share", "focus"]) };
};
const servedLive = (l) => (!l || l.holds.table ? l : {
  ...l,
  holds: { ...l.holds, ...cut(l.holds.rows, ["resource", "kind", "by", "since", "until", "why"], { standing: l.holds.rows.filter((r) => r.level === "warn").length }), held: l.holds.rows.map(({ resource, by, until, level }) => ({ resource, by, until, level })) },
  watches: { ...l.watches, ...cut(l.watches.rows, ["watch", "state", "severity", "system", "checks", "quarantine"]) },
});
const sched = (o) => ({ value: "300", from: "-", until: "-", by: "hand", state: "In force", start: null, can_end: true, ...o });
const item = (o) => ({
  key: "pace.PACE_SLACK_PCT", label: lname("Pace slack"), kind: "int", value: 9, value_text: "9", default: 5, default_text: "5", source: "override", source_text: sub("override since Mon 09:00"),
  until: null, by: "hand", since: "Mon 09:00", min: 0, max: 50, values: [], range: sub("0 to 50"), description: shown("How far past the line a session may start."), reader: "claude-acct room", scope: "fleet",
  level: "ok", note: shown(""), overridden: true, stale: false, schedule: [sched({ value: "9" }), sched({ value: "5", by: "config file", state: "Default", can_end: false })], ...o,
});
const page = (items, o = {}) => ({
  error: null,
  tally: { total: items.length, overridden: 1, windows: 0, next_end: null, next_end_text: sub(""), stale: 0, unreadable: 0, stale_days: 14, window_max_days: 7 },
  groups: [{ id: "pace", inner: "fleet", title: { role: "title", text: "Pace" }, items }], projects: { error: null, rows: [] }, ...o,
});
const KEY = "pace.PACE_SLACK_PCT";
// `arg` is the inner tab shown: only it is drawn. The page is query.js's answer, as a read leaves
// it, so a write's invalidates and an event mark it stale.
const show = (p, arg = "") => {
  now = p; ctx.__p = served(p);
  run(`st.tab = 'settings'; st.arg = '${arg}'; querySet(settingsPath(), __p)`);
  Object.assign(run("sset"), { data: served(p), err: null, open: {}, draft: {}, msg: {}, row: {}, recent: null, said: {} });
  run("settingsRender()");
  return box.innerHTML;
};
const click = (dataset) => fire("click", { type: "click", target: { closest: (sel) => (sel === "button" ? { dataset } : null) } });
const edit = (sf, value, key = KEY) => fire("change", { target: { dataset: { sk: key, sf }, value } });
// Open a key's row to its detail, as a click on its label does.
const opened = (key = KEY) => { click({ so: key }); return box.innerHTML; };

test("the page opens on the Fleet strip and says what is changed, every key a row of one shared table with its section a column", () => {
  const h = show(page([item()]));
  assert.match(h, /data-itab="fleet"[^>]*>Fleet</);
  assert.match(h, /1 settings, 1 changed from the default/);
  assert.match(h, /<div data-tbl="f">.*?<div class="panel kb-scroll setrows"><table class="tbl">/s, "Fleet is the shared table under its own view keys");
  assert.doesNotMatch(h, /data-k="settings-pace"|id="sec-settings-pace"/, "no section fold: the section is a column");
  assert.match(h, /<tr class="setrow" data-key="pace\.PACE_SLACK_PCT"><td><div class="c1" title="Pace slack"><button type="button" class="slab" data-so="pace\.PACE_SLACK_PCT" aria-expanded="false"[^>]*>Pace slack<\/button><\/div><div class="c1 muted"[^>]*>How far past the line a session may start\.<\/div><\/td><td class="muted">Pace<\/td>/, "the label over its description, then its section");
  assert.match(h, /<td><div class="set-row"><input type="number"[^>]*data-sk="pace\.PACE_SLACK_PCT" data-sf="value" value="9">/, "the value cell is the input");
  assert.doesNotMatch(h, /in force: /, "no draft: the input is the value in force");
  edit("value", "20");
  run("settingsRender()");
  assert.match(box.innerHTML, /value="20">.*?<\/span><\/div><div class="c1 muted">in force: 9<\/div><\/td>/s, "a draft off it says what is in force under the input");
  assert.match(h, /<\/div><\/td><td><span class="cchip state ok">Override<\/span><\/td><td class="muted">hand<\/td><td class="muted">Mon 09:00<\/td><\/tr>/, "its source, who and since, each a cell");
  assert.doesNotMatch(h, /data-k="set:|class="sdet"|data-hist=|data-promote=/, "no fold per key, no detail and no per-key History until a row opens");
  const o = opened();
  assert.match(o, /aria-expanded="true"/);
  assert.match(o, /<tr class="wdet"><td colspan="6"><div class="sdet"><div>How far past the line a session may start\.<\/div><div class="cline"><b>Default<\/b> 5<\/div><div class="cline"><b>Range<\/b> 0 to 50<\/div><div class="cline"><b>Read by<\/b> claude-acct room<\/div><div class="cline"><b>Scope<\/b> fleet<\/div>/);
  assert.match(o, /data-promote="pace\.PACE_SLACK_PCT"[^>]*>Promote<\/button> opens the PR/, "a standing override offers Promote on its opened row");
  assert.doesNotMatch(opened(), /class="sdet"/, "a second click shuts it");
});

test("a row's hover title is its detail when it has one, else its description; the opened row shows the description, then the detail", () => {
  const detail = "Counted against the burn the week sustains, so a high value lets a committed account keep starting sessions.";
  const h = show(page([item({ detail: shown(detail) })]));
  assert.match(h, /<div class="c1 muted" title="Counted against the burn[^"]*">How far past the line a session may start\.<\/div>/, "the line is the description, the hover the detail");
  assert.match(opened(), /<div class="sdet"><div>How far past the line a session may start\.<\/div><div>Counted against the burn[^<]*<\/div><div class="cline"><b>Default<\/b>/);
  const plain = show(page([item()]));
  assert.match(plain, /<div class="c1 muted" title="How far past the line a session may start\.">/, "no detail: the hover repeats the description");
});

test("an opened row shows why its default is what it is under its description, and nothing when the conf gives no reason", () => {
  show(page([item({ why: shown("Human, 2026-12-07: 50 -> 100.\nRevisit in a week.") })]));
  assert.match(opened(), /<div>How far past the line a session may start\.<\/div><div class="cline"><b>Why<\/b> <span class="why">Human, 2026-12-07: 50 -&gt; 100\.\nRevisit in a week\.<\/span><\/div>/);
  show(page([item()]));
  assert.doesNotMatch(opened(), /<b>Why<\/b>/);
});

test("a stale override and an unreadable key are flagged in the tally and on the row", () => {
  const stale = item({ stale: true, level: "warn", note: shown("a standing override since Mon 09:00 is a second default") });
  const bad = item({ key: "pace.RESERVE_PCT", label: lname("Reserve"), source: "unreadable", source_text: sub("unreadable"), level: "bad", note: shown("unreadable: a bad row stops its readers") });
  const h = show(page([stale, bad], { tally: { ...page([]).tally, total: 2, stale: 1, unreadable: 1 } }));
  assert.match(h, /1 standing override older than 14 days: promote or end it/);
  assert.match(h, /1 unreadable: a bad row stops its readers/);
  assert.match(h, /Pace slack<\/button> <span class="cchip state warn">Stale<\/span>/);
  assert.match(h, /<tr class="setrow bad" data-key="pace\.RESERVE_PCT">.*?<span class="cchip state bad">Unreadable<\/span>/s);
  assert.match(opened("pace.RESERVE_PCT"), /<div class="bad">unreadable: a bad row stops its readers<\/div>/, "the opened row says why");
  assert.doesNotMatch(show(page([item()])), /Stale</, "a fresh override is not flagged");
});

test("each key is edited by its registry type: a number in its range, a true/false switch, an enum pick, a list as text", () => {
  const h = show(page([
    item(),
    item({ key: "runner.shepherd.ENABLED", kind: "bool", value: true, value_text: "true", default: true, range: sub("true, false") }),
    item({ key: "x.MODE", kind: "enum", value_text: "fast", values: ["fast", "slow"], range: sub("fast, slow") }),
    item({ key: "x.LIST", kind: "list", value_text: "a,b", range: sub("") }),
    item({ key: "x.RATE", kind: "float", value_text: "0.07", min: 0, max: 1 }),
  ]));
  assert.match(h, /<input type="number" min="0" max="50" step="1" data-sk="pace\.PACE_SLACK_PCT" data-sf="value" value="9">/);
  assert.match(h, /<button type="button" class="btn sm" data-sk="runner\.shepherd\.ENABLED" data-sf="value" data-sv="false" title="true: click for false">true<\/button>/, "a bool is one button that reads its value (ui.md rule 7)");
  assert.match(h, /<select data-sk="x\.MODE" data-sf="value"><option selected>fast<\/option><option>slow<\/option><\/select>/);
  assert.match(h, /<input type="text" data-sk="x\.LIST" data-sf="value" value="a,b" placeholder="comma-separated">/);
  assert.match(h, /<input type="number" min="0" max="1" step="any" data-sk="x\.RATE"/);
  assert.doesNotMatch(h, /<select data-sk="runner\.shepherd\.ENABLED" data-sf="value"/, "never a select of two options");
  const o = opened();
  assert.match(o, /<b>Range<\/b> 0 to 50/);
  assert.match(o, /Times are on this browser's clock.*?A window is at most 7 days\./);
});

test("a true/false switch flips the draft, marks a value off its default, and Set posts it", async () => {
  const B = "runner.shepherd.ENABLED";
  show(page([item({ key: B, kind: "bool", value: true, value_text: "true", default: true })]));
  click({ sk: B, sf: "value", sv: "false" });
  assert.match(box.innerHTML, /data-sk="runner\.shepherd\.ENABLED" data-sf="value" data-sv="true" title="false: click for true"><span class="warn">false<\/span><\/button>/);
  answer = () => done;
  asked = [];
  click({ set: B });
  await tick(); await tick(); await tick();
  assert.deepEqual(asked[0], ["/api/settings/set", JSON.stringify({ key: B, value: "false", from: "", until: "" })]);
});

test("a search in Fleet's table reads the registry under its own view keys, and a runner's keys are rows of section Runners", async () => {
  const runner = item({ key: "runner.ask-judge.ENABLED", label: lname("ask-judge on"), kind: "enum", values: ["yes", "no"], value: "yes", value_text: "yes", default: "yes", default_text: "yes", source: "default", source_text: sub("default"), overridden: false, by: "-", since: "-" });
  const h = show(page([], { groups: [{ id: "pace", inner: "fleet", title: { role: "title", text: "Pace" }, items: [item()] }, { id: "runners", inner: "fleet", title: { role: "title", text: "Runners" }, items: [runner] }] }));
  assert.match(h, /data-key="runner\.ask-judge\.ENABLED"><td>.*?<\/td><td class="muted">Runners<\/td>.*?<td><span class="cchip state">Default<\/span><\/td><td class="muted">-<\/td><td class="muted">-<\/td>/s, "a runner key is a plain row; a default says no who or since");
  assert.doesNotMatch(h, /data-key="runner:|data-qk=/, "no runner rollup and no quick switch");
  run("st.views.settings = ''");
  asked = [];
  run(`fleetT.view({ q: "section:runners" })`);
  await tick(); await tick();
  assert.ok(asked.some(([u]) => u === "/api/settings?fq=section%3Arunners"), JSON.stringify(asked));
  assert.equal(run("settingsPath()"), "/api/settings?fq=section%3Arunners", "Fleet's view rides on the registry read");
  run(`st.views.settings = "kq=judge&hq=x"`);
  assert.equal(run("settingsPath()"), "/api/settings?kq=judge", "Bars' view rides too, and another table's keys do not");
  run(`st.views.settings = ""`);
  assert.equal(run("settingsPath()"), "/api/settings", "no view: the bare read");
});

test("a locked row draws the same cells with a locked pill and no input, and opens to its reason, file and rule; a who: human row says who sets it", () => {
  const lock = item({ key: "hook.release-guard.MODE", label: lname("Release guard"), kind: "locked", value: null, value_text: "-", source: "locked", source_text: sub("locked"),
    range: sub("PR to .claude/hooks/release-guard.py"), who: "", rule: "hook-release-guard", file: ".claude/hooks/release-guard.py", reason: shown("A pushed tag cannot be taken back."), schedule: [] });
  const human = item({ who: "human", rule: "settings-who-human" });
  const h = show(page([human, lock]));
  assert.match(h, /<tr class="setrow" data-key="hook\.release-guard\.MODE">.*?>Release guard<\/button>.*?<td class="muted">Pace<\/td><td class="muted">set by a PR, not here<\/td><td><span class="cchip state">Locked<\/span><\/td>/s);
  assert.doesNotMatch(h, /data-sk="hook\.release-guard\.MODE"|data-set="hook\.release-guard\.MODE"/, "a locked row has no input and no Set");
  const o = opened("hook.release-guard.MODE");
  assert.match(o, /A pushed tag cannot be taken back\./);
  assert.match(o, /a PR to <code>\.claude\/hooks\/release-guard\.py<\/code>/);
  assert.match(o, /<code>hook-release-guard<\/code>/);
  // negative control: the settable row keeps its input and says who sets it
  assert.match(h, /data-sk="pace\.PACE_SLACK_PCT" data-sf="value"/);
  assert.match(h, />Pace slack<\/button> <span class="cchip state">Human<\/span>/);
  assert.match(opened(), /the human, here: the CLI refuses an agent session \(rule <code>settings-who-human<\/code>\)/);
  assert.doesNotMatch(show(page([item({ who: "any" })])), /state">Human/, "an any key has no human pill");
});

test("End on the row ends what is in force; the opened row lists each window with an End by its start, the standing override with none, and the default with no End", () => {
  const w = item({ source: "window", source_text: sub("window to Tue 22:00"), schedule: [sched({ value: "400", from: "Mon 14:02", until: "Tue 22:00", by: "agent-web", start: 1793990000 }), sched({ value: "9", state: "Shadowed" }), sched({ value: "5", by: "config file", state: "Default", can_end: false })] });
  const h = show(page([w]));
  assert.match(h, /data-set="pace\.PACE_SLACK_PCT" data-pending="set:pace\.PACE_SLACK_PCT:set" data-lock="set:pace\.PACE_SLACK_PCT">Set<\/button> <button type="button" class="btn sm" data-end="pace\.PACE_SLACK_PCT" data-from="1793990000" data-pending="set:pace\.PACE_SLACK_PCT:end:1793990000" data-lock="set:pace\.PACE_SLACK_PCT">End<\/button>/, "the row's End is the window in force");
  assert.match(h, /<span class="cchip state warn">Window<\/span><\/div><div class="c1 muted"[^>]*>window to Tue 22:00<\/div><\/td><td class="muted">hand<\/td><td class="muted">Mon 09:00<\/td>/, "a window's source says when it ends");
  const o = opened();
  assert.match(o, /<div class="cline"><b>400<\/b> from Mon 14:02 until Tue 22:00, by agent-web <span class="cchip state ok">In force<\/span> <button type="button" class="btn sm" data-end="pace\.PACE_SLACK_PCT" data-from="1793990000" data-pending="set:pace\.PACE_SLACK_PCT:end:1793990000" data-lock="set:pace\.PACE_SLACK_PCT">End<\/button><\/div>/);
  assert.match(o, /<div class="cline"><b>9<\/b>, by hand <span class="cchip state">Shadowed<\/span> <button type="button" class="btn sm" data-end="pace\.PACE_SLACK_PCT" data-pending="set:pace\.PACE_SLACK_PCT:end:" data-lock="set:pace\.PACE_SLACK_PCT">End<\/button><\/div>/);
  assert.match(o, /<div class="cline"><b>5<\/b>, by config file <span class="cchip state">Default<\/span><\/div>/);
  assert.doesNotMatch(show(page([item({ source: "default", source_text: sub("default"), schedule: [] })])), /data-end=/, "a default has no End");
});

test("Set and End patch the key's row from the answer at once, before the page read behind them lands", async () => {
  show(page([item()]));
  const fresh = item({ value: 12, value_text: "12" });
  const ended = item();
  const held = []; // the page reads behind a write wait here, so only the answer can have moved the row
  const was = ctx.fetch;
  ctx.fetch = async (url, init) => (url === "/api/settings" ? new Promise((r) => held.push(r)) : was(url, init));
  try {
    answer = (url) => (url === "/api/settings/set" ? json(fresh) : json(ended));
    edit("value", "12");
    click({ set: KEY });
    await tick(); await tick(); await tick();
    assert.equal(run(`settingsItemOf("${KEY}").value_text`), "12", "the row is the answer's item");
    assert.match(box.innerHTML, /data-sf="value" value="12"/);
    assert.ok(held.length, "and the page is read again behind it");
    click({ end: KEY });
    await tick(); await tick(); await tick();
    assert.equal(run(`settingsItemOf("${KEY}").value_text`), "9", "End shows what the store holds after it");
  } finally { ctx.fetch = was; held.forEach((r) => r(json(served(now)))); await tick(); answer = () => done; }
});

test("Set posts the typed value as a standing override, and the draft is dropped", async () => {
  show(page([item()]));
  answer = () => done;
  now = page([item({ value: 13, value_text: "13" })]);
  asked = [];
  edit("value", "12");
  click({ set: KEY });
  await tick(); await tick(); await tick();
  assert.deepEqual(asked[0], ["/api/settings/set", JSON.stringify({ key: KEY, value: "12", from: "", until: "" })]);
  assert.ok(asked.some(([u]) => u === "/api/settings"), "the page reads the settings again");
  assert.match(box.innerHTML, /data-sf="value" value="13"/, "the field is the fresh value, not the typed draft");
});

test("a span sends the epoch that many seconds from now, and from-until sends the browser's own minutes as epochs", async () => {
  show(page([item()]));
  answer = () => done;
  asked = [];
  edit("value", "12"); edit("lasts", "3600");
  const before = Math.floor(Date.now() / 1000);
  click({ set: KEY });
  await tick(); await tick(); await tick();
  const sent = JSON.parse(asked[0][1]);
  assert.equal(sent.from, "");
  const until = Number(sent.until.slice(1));
  assert.ok(sent.until.startsWith("@") && until >= before + 3600 && until <= before + 3605, sent.until);
  asked = [];
  edit("value", "12"); edit("lasts", "604800");
  click({ set: KEY });
  await tick(); await tick(); await tick();
  assert.ok(Number(JSON.parse(asked[0][1]).until.slice(1)) <= Math.floor(Date.now() / 1000) + 604800 - 55, "the longest span stays a minute inside window_max_days, so a fast browser clock is not refused");
  asked = [];
  edit("value", "30"); edit("lasts", "until");
  click({ set: KEY });
  await tick();
  assert.deepEqual(asked, [], "from-until with no end sends nothing");
  assert.match(box.innerHTML, /Pick the until time/);
  assert.match(box.innerHTML, /type="datetime-local" data-sk="pace\.PACE_SLACK_PCT" data-sf="from"/, "from-until shows its two fields");
  edit("from", "2026-11-24T22:00"); edit("until", "2026-11-25T06:00");
  click({ set: KEY });
  await tick(); await tick(); await tick();
  const epoch = (m) => `@${new Date(m).getTime() / 1000}`;
  assert.deepEqual(asked[0], ["/api/settings/set", JSON.stringify({ key: KEY, value: "30", from: epoch("2026-11-24T22:00"), until: epoch("2026-11-25T06:00") })]);
});

test("Set with an empty value asks for it and sends nothing; a list may be empty", async () => {
  show(page([item(), item({ key: "x.LIST", kind: "list", value_text: "", range: sub("") })]));
  asked = [];
  edit("value", "");
  click({ set: KEY });
  await tick();
  assert.deepEqual(asked, []);
  assert.match(box.innerHTML, /Type the value\./);
  answer = () => done;
  click({ set: "x.LIST" });
  await tick(); await tick(); await tick();
  assert.deepEqual(asked[0], ["/api/settings/set", JSON.stringify({ key: "x.LIST", value: "", from: "", until: "" })]);
});

test("End posts the window's start, or no start for the standing override, and a refusal shows the server's words on the key", async () => {
  show(page([item()]));
  answer = (url, init) => (init?.body?.includes("1793990001") ? refuse("settings: no window starts at 1793990001") : done);
  asked = [];
  click({ end: KEY, from: "1793990000" });
  await tick(); await tick(); await tick();
  assert.deepEqual(asked[0], ["/api/settings/end", JSON.stringify({ key: KEY, from: 1793990000 })]);
  asked = [];
  click({ end: KEY });
  await tick(); await tick(); await tick();
  assert.deepEqual(asked[0], ["/api/settings/end", JSON.stringify({ key: KEY })]);
  click({ end: KEY, from: "1793990001" });
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /id="set-msg-pace\.PACE_SLACK_PCT">Could not send to settings \(HTTP 400\): settings: no window starts at 1793990001/);
});

test("Recent changes at the foot is every key's history, read when asked, newest first as the server words it, and read again after a write", async () => {
  show(page([item()]));
  assert.match(box.innerHTML, /<details class="cfold" data-k="settings-recent" open><summary><span class="sec">Recent changes<\/span><\/summary><div class="panel"><button type="button" class="btn sm" data-recent="">Read recent changes<\/button>/);
  answer = (url) => (url === "/api/settings/history" ? json(cut([{ when: 2, at: "Tue 10:00", key: KEY, op: "set", by: "agent-web", what: shown("set 12") }, { when: 1, at: "Mon 09:00", key: "pace.RESERVE_PCT", op: "end", by: "hand", what: shown("ended the standing override") }], ["when", "setting", "by", "what"], { set: 1, end: 1 })) : done);
  asked = [];
  click({ recent: "" });
  await tick(); await tick(); await tick();
  assert.equal(asked[0][0], "/api/settings/history", "no key: every key's");
  const h = box.innerHTML;
  assert.match(h, /Recent changes <span class="n">2<\/span>/);
  assert.match(h, /<div data-tbl="ch">/, "the changes are the shared table under the ch view keys");
  assert.match(h, /id="set-recent-q"/, "with its search bar");
  assert.match(h, /<td class="n">Tue 10:00<\/td><td>pace\.PACE_SLACK_PCT<\/td><td class="muted">agent-web<\/td><td class="wrap">set 12<\/td>/);
  assert.ok(h.indexOf("set 12") < h.indexOf("ended the standing override"));
  asked = [];
  click({ end: KEY });
  await tick(); await tick(); await tick(); await tick();
  assert.ok(asked.some(([u]) => u === "/api/settings/history"), "a write reads the changes again once they were read");
  answer = () => refuse("settings: cannot read the history");
  run("sset.recent = null; recentT.data = null");
  click({ recent: "" });
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /cannot read the history/);
  answer = () => done;
});

test("every setting is drawn through setRow: no other file writes a setting's input, a project's switch, a settings row or a fold per key (ratchet)", () => {
  const files = ["settings.js", "flow-intake.js", "flow-dispatch.js", "settings-live.js"].map((f) => [f, readFileSync(new URL(f, dir), "utf8")]);
  for (const [f, src] of files) {
    assert.doesNotMatch(src, /<(?:input|select|button)\b[^>]*data-sk=|cfold\("set:/, `${f} draws a setting's input or fold itself: draw the row with setRow`);
    assert.doesNotMatch(src, /data-pp="\$\{esc\(/, `${f} draws a project's switch itself: use setrow.js setProj with setToggle, setSeg or setPick`);
  }
  // Switches and Watches are settings rows only; settings.js's one hand row is Recent changes, a log, not a setting.
  assert.doesNotMatch(files.find(([f]) => f === "settings-live.js")[1], /<tr(?: [^>]*)?><td/, "settings-live.js builds a row by hand: draw it with setRowOf");
  for (const gone of ["settingsItem", "settingsLocked", "settingsEditor", "settingsSchedule", "settingsHistory", "settingsSwitch", "settingsToggle", "settingsSeg", "settingsPrio", "settingsMode", "settingsLease"]) {
    assert.equal(run(`typeof ${gone}`), "undefined", `${gone} is gone`);
  }
});

test("an unreadable registry draws the error and no editor, and the tab refreshes on its event only while open", async () => {
  const h = show(page([], { error: shown("settings: cannot read the settings registry") }));
  assert.match(h, /settings: cannot read the settings registry/);
  assert.doesNotMatch(h, /data-sk=/);
  now = page([item()]);
  asked = [];
  run("TABS.settings.onEvent({ kind: 'settings' })");
  await tick(); await tick();
  assert.ok(asked.some(([u]) => u === "/api/settings"));
  asked = [];
  run("TABS.settings.onEvent({ kind: 'queue' })");
  run("st.tab = 'stack'");
  run("TABS.settings.onEvent({ kind: 'settings' })");
  await tick(); await tick();
  assert.deepEqual(asked, []);
  run("st.tab = 'settings'; st.arg = 'switches'");
  run("TABS.settings.onEvent({ kind: 'settings' })");
  await tick(); await tick();
  assert.deepEqual(asked, [], "the registry's event is not read while Switches shows");
  run("st.arg = ''");
});

test("each inner tab draws and reads only its own source, and each read runs only while its tab shows", async () => {
  nowLive = live();
  show(page([item()]));
  run(`QUERY.delete("/api/settings")`); // never read yet
  const reads = () => asked.map(([u]) => u).filter((u) => u.startsWith("/api/settings")).sort();
  asked = [];
  run("TABS.settings.show()");
  await tick(); await tick();
  assert.deepEqual(reads(), ["/api/settings"], "Fleet reads the registry alone");
  assert.doesNotMatch(box.innerHTML, /data-in="switches"/, "Fleet draws no other part");
  // Watches shares Switches' read, which is still fresh: it draws from it and reads nothing.
  for (const [id, want, sec] of [["switches", ["/api/settings/live"], "settings-switches"], ["watches", [], "settings-watches"]]) {
    asked = [];
    run(`innerGo("settings", "${id}")`);
    await tick(); await tick();
    assert.deepEqual(reads(), want, `${id} reads ${want.join() || "nothing"} alone`);
    assert.match(box.innerHTML, new RegExp(`<div data-in="${id}"><h2 class="sec" id="sec-${sec}"`));
    assert.equal((box.innerHTML.match(/<div data-in=/g) || []).length, 1, `${id} draws only itself`);
  }
  run(`innerGo("settings", "fleet")`);
  assert.equal(run("settingsShows(SETTINGS_LIVE)"), false);
  run(`innerGo("settings", "watches")`);
  assert.equal(run("settingsShows(SETTINGS_LIVE)"), true, "the live read keeps running on Watches");
  run("st.tab = 'stack'");
  assert.equal(run("settingsShows(SETTINGS_LIVE)"), false, "and stops once the tab is left");
  run("st.tab = 'settings'; st.arg = ''");
});

// Flow's dispatch link picked: its panel is drawn from the settings read.
const showControls = (p) => {
  now = p;
  run("st.tab = 'flow'");
  Object.assign(run("sset"), { data: served(p), projects: servedProjects(p), err: null, open: {}, draft: {}, msg: {}, hist: {}, said: {} });
  run("settingsRender()");
  run("st.tab = 'settings'");
  return controls.innerHTML;
};
const fireFlow = (ev, e) => (onFlow[ev] || []).forEach((f) => f(e));

test("Flow's dispatch panel opens on the Dispatch now block: the last pass, each limit with the binding one marked, the counts, and the projects not taken", () => {
  const now0 = Math.floor(Date.now() / 1000) - 600;
  Object.assign(run("dnow"), { err: null, data: {
    last_pass: { host: "ctl-hel1", epoch: now0, secs: 754, stopped: false, outcome: "BLOCKED", gate: shown("load 5.1 over the 4.0 cap"), started: 0, slowest: { name: shown("reap sessions"), secs: 400 }, stops_in_row: 0, red: false, stale: false },
    pass_error: null, held: shown("load 5.1 over the 4.0 cap"),
    limits: [
      { key: "pace", label: lname("pace"), now: chip("3"), cap: chip("5"), room: chip("2"), binding: false, note: shown("under") },
      { key: "load", label: lname("load"), now: chip("5.1"), cap: chip("4.0"), room: chip("-1.1"), binding: true, note: shown("") },
      { key: "share:personal/demo", label: lname("share personal/demo"), now: chip("2/3"), cap: chip("3"), room: chip("1"), binding: false, note: shown("33% of starts") },
    ], limits_error: null,
    counts: { ready: 4, held: 2, asks: 1 }, counts_error: null,
    waiting: [{ project: "personal/held", dispatch: "off", open: 7 }, { project: "personal/later", dispatch: "backfill", open: 2 }],
  } });
  const h = showControls(page([item()], { projects: { error: null, rows: [], focus_hours: [] } }));
  assert.match(h, /<span class="warn">BLOCKED<\/span> <span class="muted">ctl-hel1, \d\d:\d\d, 10m ago, ran 12m<\/span>/, "the holder, when, how long, and its hue");
  assert.match(h, /load 5\.1 over the 4\.0 cap; slowest step reap sessions 6m/, "the gate, then the slowest step");
  assert.match(h, /Held: load 5\.1 over the 4\.0 cap/);
  assert.match(h, /<div id="q-dnow">/, "the block has its own box, so it repaints while the switch table holds focus");
  assert.match(h, /4 ready, 2 held by a gate, 1 waiting on an ask/);
  assert.match(h, /<tr class="warn"><td class="n">load<\/td><td class="n">5\.1<\/td><td class="n muted">4\.0<\/td><td class="n muted">-1\.1<\/td><td><span class="warn" title="what held the last pass">binding<\/span><\/td><\/tr>/, "only the binding limit is marked");
  assert.equal((h.match(/>binding</g) || []).length, 1);
  assert.match(h, /<span class="n">personal\/held<\/span> <span class="warn" title="starts none of its rows">off<\/span> <span class="muted">7 open<\/span>/);
  assert.match(h, /<span class="muted" title="taken once no other board has a row">backfill<\/span>/);
  // A stopped pass is amber, red with its run of stops when pass_health marks it red, and a stale stop says none ended since.
  const stop = { stopped: true, outcome: null, gate: shown(""), secs: 1800, slowest: { name: shown("reap sessions"), secs: 720 } };
  Object.assign(run("dnow").data.last_pass, stop, { red: true, stops_in_row: 3, stale: false });
  assert.match(showControls(page([item()], { projects: { error: null, rows: [], focus_hours: [] } })), /<span class="bad">stopped<\/span> <span class="muted">ctl-hel1, \d\d:\d\d, 10m ago, at 30m, 3 in a row<\/span>/, "a red stop: its hue and its run");
  Object.assign(run("dnow").data.last_pass, { red: false, stale: true });
  assert.match(showControls(page([item()], { projects: { error: null, rows: [], focus_hours: [] } })), /<span class="warn">stopped<\/span> <span class="muted">ctl-hel1, \d\d:\d\d, 10m ago, at 30m, none ended since<\/span>/, "a stale stop is amber");
  // Each source fails on its own: a failed pass read leaves the limits and the counts drawn.
  Object.assign(run("dnow").data, { pass_error: shown("passes.jsonl: unreadable"), last_pass: null, counts: null, counts_error: shown("queue: no stats") });
  const part = showControls(page([item()], { projects: { error: null, rows: [], focus_hours: [] } }));
  assert.match(part, /passes\.jsonl: unreadable/);
  assert.match(part, /queue: no stats/);
  assert.match(part, /<td class="n">load<\/td>/, "the limits still draw");
  Object.assign(run("dnow").data, { waiting_error: shown("projects: stats failed") });
  assert.match(showControls(page([item()], { projects: { error: null, rows: [], focus_hours: [] } })), /projects: stats failed/, "an unread project list is said, not an empty list");
  Object.assign(run("dnow").data, { waiting_error: null });
  Object.assign(run("dnow").data, { pass_error: null, last_pass: null, counts: { ready: null, held: null, asks: 0 }, counts_error: null });
  const none = showControls(page([item()], { projects: { error: null, rows: [], focus_hours: [] } }));
  assert.match(none, /No dispatch pass is recorded in the dispatch store\./, "no pass is said, not drawn as zero");
  assert.match(none, /- ready, - held by a gate, 0 waiting on an ask/, "an unsent count is a dash, never a zero");
  // A project's switch link searches the switch table for it.
  const picked = [];
  ctx.__picked = picked;
  run("globalThis.__view = controlsT.view; controlsT.view = (v) => { __picked.push(v); }");
  fireFlow("click", { type: "click", preventDefault() {}, target: { closest: (sel) => (sel === "a[data-dnow-pick]" ? { dataset: { dnowPick: "personal/held" } } : null) } });
  run("controlsT.view = __view");
  assert.equal(JSON.stringify(picked), JSON.stringify([{ q: "personal/held" }]));
  run("dnow.data = null");
});

test("Flow's dispatch panel draws each project's switches: dispatch is a segmented on, core, backfill, off whose click posts its word", async () => {
  const row = { profile: "personal", name: "demo", stage: "prod", intake: "paused", inbox: "off", dispatch: "on", share: 33, prio: "normal", focus_until: "" };
  const h = showControls(page([item()], { projects: { error: null, dispatch_words: ["on", "core", "backfill", "off"], rows: [row, { ...row, name: "held", dispatch: "off" }, { ...row, name: "later", dispatch: "backfill" }], focus_hours: [2, 8, 24] } }));
  assert.match(h, /<h3 class="sec">Projects <span class="n">3<\/span><\/h3>/);
  assert.match(h, /<tr class="setrow" data-key="p:personal\/demo"><td><div class="c1" title="demo">demo<\/div><div class="c1 muted" title="personal">personal<\/div><\/td><td class="muted">prod<\/td>/, "a project is a setting row: its name over its profile");
  assert.match(h, /<div class="seg" role="group" aria-label="dispatch"><button class="on" data-pp="personal\/demo" data-pf="dispatch" data-pv="on" aria-pressed="true" data-pending="p:personal\/demo:dispatch:on" data-lock="p:personal\/demo">on<\/button><button data-pp="personal\/demo" data-pf="dispatch" data-pv="core" aria-pressed="false" data-pending="p:personal\/demo:dispatch:core" data-lock="p:personal\/demo">core<\/button><button data-pp="personal\/demo" data-pf="dispatch" data-pv="backfill" aria-pressed="false" data-pending="p:personal\/demo:dispatch:backfill" data-lock="p:personal\/demo">backfill<\/button><button data-pp="personal\/demo" data-pf="dispatch" data-pv="off" aria-pressed="false" data-pending="p:personal\/demo:dispatch:off" data-lock="p:personal\/demo">off<\/button><\/div>/);
  assert.match(h, /<button class="on" data-pp="personal\/held" data-pf="dispatch" data-pv="off" aria-pressed="true"[^>]*><span class="warn">off<\/span><\/button>/, "a state off its default is marked");
  assert.match(h, /<button class="on" data-pp="personal\/later" data-pf="dispatch" data-pv="backfill" aria-pressed="true"[^>]*><span class="warn">backfill<\/span><\/button>/, "backfill is pressed and marked");
  assert.doesNotMatch(h, /data-pf="dispatch" data-pv="[a-z]+" title=/, "no two-state button for a pick of three");
  assert.match(h, /<option value="33" selected>33%<\/option>/, "a share the pick does not list stays shown");
  assert.doesNotMatch(h, /data-pf="intake"|data-pf="inbox"/, "intake and inbox are on Flow's intake link");
  assert.doesNotMatch(h, /pace\.PACE_SLACK_PCT/, "the Fleet groups are not drawn here");
  // Both panels bind Flow's handlers through one guard (queue.js renderQueue): a click posts once.
  run("settingsOnFlow(); settingsOnFlow(); settingsOnFlow()");
  assert.equal((onFlow.click || []).filter((f) => f === run("settingsOnClick")).length, 1, "one click handler on Flow");
  asked = [];
  fireFlow("click", { type: "click", target: { closest: (sel) => (sel === "button" ? { dataset: { pp: "personal/demo", pf: "dispatch", pv: "backfill" } } : null) } });
  await tick(); await tick();
  assert.deepEqual(asked.filter(([u]) => u === "/api/settings/project"), [["/api/settings/project", JSON.stringify({ profile: "personal", name: "demo", field: "dispatch", value: "backfill" })]]);
  doc.activeElement = { dataset: { pp: "personal/demo", pf: "inbox", pv: "off" }, closest: () => null };
  assert.deepEqual([...run("settingsFocus()")], ['[data-pp="personal/demo"][data-pf="inbox"]'], "a toggle keeps focus through its repaint, whichever way it now points");
  doc.activeElement = { dataset: { pp: "personal/demo", pf: "dispatch", pv: "off" }, closest: (s) => (s === ".seg" ? {} : null) };
  assert.deepEqual([...run("settingsFocus()")], ['[data-pp="personal/demo"][data-pf="dispatch"][data-pv="off"]'], "a seg group's button keeps focus on itself, never the group's first");
  doc.activeElement = null;
  asked = [];
  fireFlow("change", { type: "change", target: { dataset: { pp: "personal/demo", pf: "share" }, value: "50" } });
  await tick(); await tick();
  assert.deepEqual(asked.filter(([u]) => u === "/api/settings/project"), [["/api/settings/project", JSON.stringify({ profile: "personal", name: "demo", field: "share", value: "50" })]], "the share stays a pick");
  const failed = showControls(page([item()], { projects: { error: shown("projects: stats failed"), rows: [] } }));
  assert.match(failed, /projects: stats failed/);
});

test("Flow's dispatch panel draws the dispatch, class mix and row kind groups as setting rows, and Settings' Fleet no longer does", () => {
  const p = page([item()], {
    groups: [
      { id: "pace", inner: "fleet", title: { role: "title", text: "Pace" }, items: [item()] },
      { id: "dispatch", inner: "dispatch", title: { role: "title", text: "Dispatch" }, items: [item({ key: "dispatch.LOW_WATER", label: lname("Low water"), value_text: "2" })] },
      { id: "kinds", inner: "dispatch", title: { role: "title", text: "Row kinds" }, items: [item({ key: "kinds.fix.enabled", label: lname("fix"), kind: "bool", value_text: "true" })] },
    ],
  });
  const h = showControls(p);
  assert.match(h, /<h3 class="sec">Dispatch <span class="n">1<\/span><\/h3>/);
  assert.match(h, /<tr class="setrow" data-key="dispatch\.LOW_WATER">/);
  assert.match(h, /<tr class="setrow" data-key="kinds\.fix\.enabled">/);
  assert.doesNotMatch(h, /pace\.PACE_SLACK_PCT/, "Pace stays on Settings' Fleet");
  const fleet = show(p);
  assert.match(fleet, /<tr class="setrow" data-key="pace\.PACE_SLACK_PCT">/);
  assert.doesNotMatch(fleet, /dispatch\.LOW_WATER|kinds\.fix\.enabled|id="sec-settings-dispatch"/, "Settings draws no dispatch group");
});

test("the KPI bars draw on Settings' Bars and not on Fleet, and the old KPI link opens Bars", () => {
  const p = page([item()], {
    groups: [
      { id: "capacity", inner: "fleet", title: { role: "title", text: "Capacity" }, items: [item()] },
      { id: "kpi", inner: "bars", title: { role: "title", text: "KPI bars" }, items: [item({ key: "kpi.judge_precision_min", label: lname("Judge precision"), value_text: "90" })] },
    ],
  });
  const fleet = show(p);
  assert.match(fleet, /data-key="pace\.PACE_SLACK_PCT">.*?<td class="muted">Capacity<\/td>/s);
  assert.doesNotMatch(fleet, /kpi\.judge_precision_min/, "Fleet draws no bar");
  const bars = show(p, "bars");
  assert.match(bars, /<div data-in="bars"/);
  assert.match(bars, /<div data-tbl="k">/, "Bars is its own table under its own view keys");
  assert.match(bars, /data-key="kpi\.judge_precision_min">.*?<td class="muted">KPI bars<\/td>/s);
  assert.match(bars, /<tr class="setrow" data-key="kpi\.judge_precision_min">/);
  assert.doesNotMatch(bars, /pace\.PACE_SLACK_PCT/, "Bars draws only the bars");
  assert.deepEqual([...run(`MOVED["settings/settings-kpi"]`)], ["settings", "bars"]);
});

test("every old Settings link to dispatch's controls opens Flow's dispatch panel", () => {
  for (const old of ["settings-projects", "set-projects", "projects", "settings-dispatch", "settings-classes", "settings-kinds"]) {
    assert.deepEqual([...run(`MOVED["settings/${old}"]`)], ["flow", "controls"], old);
  }
});

const holdRow = (o) => ({ resource: "dispatch", kind: "resource", by: "human", since: "Mon 08:00", until: "Mon 12:00", reason: shown("deploy window"), can_release: true, level: "ok", ...o });
const watchRow = (o) => ({ name: "disk", state: "OK", level: "ok", severity: "high", system: "fleet", what: shown("The disk is under 90 percent"), paused: false, quarantine: null, can_quarantine: false, ...o });
const live = (o = {}) => ({
  holds: { error: null, hours: [1, 4, 12, 24], rows: [], on_flow: [] },
  mode: { error: null, mode: "full", level: "high", by: "clock", part: "day", window: "08:00-22:00", clock_mode: "full", off_clock: false, modes: [{ name: "full", level: "high" }, { name: "quiet", level: "low" }] },
  watches: { error: null, tripped: 0, paused: 0, quarantined: 0, hours: [4, 24, 72, 168], rows: [watchRow()] },
  ...o,
});
const showLive = (l, arg = "switches") => {
  nowLive = l; now = page([item()]);
  run(`st.tab = 'settings'; st.arg = '${arg}'`);
  Object.assign(run("sset"), { data: served(now), err: null, open: {}, draft: {}, msg: {}, hist: {} });
  Object.assign(run("slive"), { data: servedLive(l), err: null, msg: {}, ask: "", draft: { hours: "4", holdReason: "", qHours: "24", qWhy: "" }, qopen: "", toast: null, lease: { out: "", err: "" } });
  run("settingsRender()");
  asked = [];
  answer = () => done;
  return box.innerHTML;
};
const lclick = (lk, la = "", yes = false) => click({ lk, la, ...(yes ? { yes: "" } : {}) });
const posted = () => asked.filter(([u, b]) => b !== undefined);

test("the strip has the four inner tabs, neither Intake nor Projects, and Switches and Watches each draw in their own group", () => {
  const h = showLive(live());
  assert.deepEqual([...h.matchAll(/data-itab="(\w+)"/g)].map((m) => m[1]), ["fleet", "bars", "switches", "watches"]);
  assert.match(h, /<div data-in="switches"[^>]*><h2 class="sec" id="sec-settings-switches">Switches/);
  assert.doesNotMatch(h, /Fleet pause|agentctl pause/, "the runners hold is the stop, shown under Holds");
  assert.match(showLive(live(), "watches"), /<div data-in="watches"[^>]*><h2 class="sec" id="sec-settings-watches">Watches <span class="n">1<\/span>/);
});

// The Hold form names its resource: a stage's hold is its switch on Flow, so none is the default.
const holdOn = (v) => fire("input", { target: { dataset: { lf: "holdResource" }, value: v } });

test("a hold asks for a span and posts the action table's hold-set on the resource named, none unnamed; a held one offers Release, which asks first", async () => {
  let h = showLive(live());
  assert.match(h, /Nothing is held\./);
  fire("change", { target: { dataset: { lf: "hours" }, value: "12" } });
  fire("input", { target: { dataset: { lf: "holdReason" }, value: "deploy" } });
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted(), [], "NEGATIVE CONTROL: no resource named posts nothing");
  assert.match(box.innerHTML, /id="live-msg-hold">Name the resource to hold\. A stage&#39;s switch is on its connector in Flow\./);
  holdOn("unity");
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/action/hold-set", JSON.stringify({ target: "unity", hours: "12", reason: "deploy", confirm: true })]);
  fire("input", { target: { dataset: { lf: "holdResource" }, value: " mac-desktop " } });
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted().at(-1), ["/api/action/hold-set", JSON.stringify({ target: "mac-desktop", hours: "12", reason: "", confirm: true })]);
  fire("input", { target: { dataset: { lf: "holdResource" }, value: "" } });
  h = showLive(live({ holds: { error: null, hours: [1, 4, 12, 24], rows: [holdRow(), holdRow({ resource: "mac-desktop", kind: "claim", can_release: false })] } }));
  assert.match(h, /its holder releases it/, "a claim has no Release");
  assert.equal(h.match(/data-lk="release"/g).length, 1);
  lclick("release", "dispatch");
  assert.deepEqual(posted(), []);
  lclick("release", "dispatch", true);
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/action/hold-release", JSON.stringify({ target: "dispatch", confirm: true })]);
});

test("Switches' Stages is one line to Flow, where each stage's switch and hold are; a held stage is named there, not under Holds (ar-7723)", () => {
  const h = showLive(live({ holds: { ...live().holds, rows: [holdRow({ resource: "unity" })], on_flow: ["promote"] } }));
  assert.match(h, /id="sec-settings-stages">Stages<\/h3>/);
  assert.match(h, /Each stage's switch and its hold are on its connector in <a href="#flow">Flow<\/a>\. Held now: promote\./);
  // NEGATIVE CONTROL: no stage row and no stage button is left here, and the held stage is no Holds row.
  assert.doesNotMatch(h, /data-label="stage"|data-lk="stage-/);
  assert.doesNotMatch(h, /data-key="hold:promote"/);
  assert.match(h, /<tr class="setrow" data-key="hold:unity"><td><div class="c1" title="unity">unity<\/div><\/td><td class="muted">resource<\/td>/, "a hold is a setting row");
  assert.doesNotMatch(showLive(live()), /Held now/, "no stage held says none");
});

test("Switches' Stages line says human in loop while it is on (ar-8563)", () => {
  assert.match(showLive(live({ holds: { ...live().holds, human_in_loop: true } })), /Human in loop: on\./);
  assert.doesNotMatch(showLive(live()), /Human in loop/, "off says nothing");
});

test("the machine mode picks post at once, auto is lit while the clock rules, and a hand switch says so", async () => {
  let h = showLive(live());
  assert.doesNotMatch(h, /<button class="on" data-lk="mode" data-la="full"/, "one button is lit in the group: auto while the clock rules");
  assert.match(h, /<button class="on" data-lk="mode" data-la="auto"/);
  h = showLive(live({ mode: { ...live().mode, mode: "quiet", level: "low", by: "hand", off_clock: true } }));
  assert.match(h, /Set by hand: the clock wants full in the day \(08:00-22:00\)\. Auto gives it back\./);
  assert.doesNotMatch(h, /<button class="on" data-lk="mode" data-la="auto"/);
  lclick("mode", "auto");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/settings/mode", JSON.stringify({ mode: "auto" })]);
});

test("a standing hold a Holds search hides still warns the Switches head: it reads every hold, not the cut", () => {
  const stuck = holdRow({ resource: "gpu", by: "agent-3", until: "-", level: "warn" });
  const all = servedLive(live({ holds: { ...live().holds, rows: [stuck] } }));
  assert.match(showLive(all), /id="sec-settings-switches"[^>]*class="[^"]*warn|class="[^"]*warn[^"]*"[^>]*id="sec-settings-switches"/);
  // NEGATIVE CONTROL: the search cut the rows and the standing chip to none; `held` keeps the hold.
  const hidden = { ...all, holds: { ...all.holds, ...cut([], ["resource", "kind", "by", "since", "until", "why"]) } };
  assert.match(showLive(hidden), /id="sec-settings-switches"[^>]*class="[^"]*warn|class="[^"]*warn[^"]*"[^>]*id="sec-settings-switches"/);
  const calm = { ...hidden, holds: { ...hidden.holds, held: [] } };
  assert.doesNotMatch(showLive(calm), /id="sec-settings-switches"[^>]*class="[^"]*warn|class="[^"]*warn[^"]*"[^>]*id="sec-settings-switches"/);
});

test("a mode, hold or Resume click toasts what it was and what it is, and Undo posts the opposite", async () => {
  // A mode pick: was the clock's full, now quiet; Undo is `machine-mode undo`, which the CLI refuses once the mode moved.
  const undoable = () => live({ mode: { ...live().mode, undo_at: "1764" } });
  showLive(undoable());
  lclick("mode", "quiet");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /<div class="toast" role="status"><span>Machine mode quiet \(was full, set by the clock\)\.<\/span>[^]*data-undo>Undo/);
  fire("click", { target: { closest: (sel) => (sel === "button" ? { dataset: { undo: "" } } : null) } });
  await tick(); await tick(); await tick();
  assert.deepEqual(posted().map(([u, b]) => [u, b]), [["/api/settings/mode", JSON.stringify({ mode: "quiet" })], ["/api/settings/mode", JSON.stringify({ mode: "undo", at: "1764" })]]);
  assert.doesNotMatch(box.innerHTML, /class="toast"/, "an Undo leaves no toast of its own");
  // A switch nothing can take back (no undo_at) toasts with no Undo.
  showLive(live());
  lclick("mode", "quiet");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /class="toast"/);
  assert.doesNotMatch(box.innerHTML, /data-undo/);
  // A newer write drops the toast of the older one.
  holdOn("unity");
  lclick("hold");
  assert.doesNotMatch(box.innerHTML, /Machine mode quiet/);
  // Auto from a hand mode says so; the same pick twice, and auto while the clock rules, change nothing and say nothing.
  const hand = { ...live().mode, mode: "quiet", level: "low", by: "hand" };
  showLive(live({ mode: hand }));
  lclick("mode", "auto");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /Machine mode back on the clock \(was quiet, set by hand\)\./);
  showLive(live({ mode: hand }));
  lclick("mode", "quiet");
  await tick(); await tick(); await tick();
  assert.doesNotMatch(box.innerHTML, /class="toast"/);
  showLive(live());
  lclick("mode", "auto");
  await tick(); await tick(); await tick();
  assert.doesNotMatch(box.innerHTML, /class="toast"/);
  // A hold: Undo releases it.
  showLive(live());
  holdOn("unity");
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /unity held for 4 hours \(was free\)\./);
  fire("click", { target: { closest: (sel) => (sel === "button" ? { dataset: { undo: "" } } : null) } });
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[1], ["/api/action/hold-release", JSON.stringify({ target: "unity", confirm: true })]);
  // A refused write shows no toast; Dismiss drops one.
  showLive(live());
  answer = () => refuse("no mode 'quiet'");
  lclick("mode", "quiet");
  await tick(); await tick(); await tick();
  assert.doesNotMatch(box.innerHTML, /class="toast"/);
  answer = () => done;
  lclick("mode", "quiet");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /class="toast"/);
  fire("click", { target: { closest: (sel) => (sel === "button" ? { dataset: { toastX: "" } } : null) } });
  assert.doesNotMatch(box.innerHTML, /class="toast"/);
});

// A hold over one already in force replaces it (agent-hold set keeps one file per resource), so the
// toast says what it was, and offers no Undo: a release would drop the earlier hold as well.
test("a hold on a resource already held toasts the hold it replaced and offers no Undo", async () => {
  showLive(live({ holds: { ...live().holds, rows: [holdRow({ resource: "unity", by: "ucp-3442", until: "Tue 09:00" })] } }));
  holdOn("unity");
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.doesNotMatch(box.innerHTML, /was free/);
  assert.match(box.innerHTML, /unity held for 4 hours \(was held by ucp-3442 until Tue 09:00\)\./);
  assert.doesNotMatch(box.innerHTML, /data-undo/);
});

test("a hold on a stage already held from Flow names it replaced and offers no Undo", async () => {
  showLive(live({ holds: { ...live().holds, on_flow: ["promote"] } }));
  holdOn("promote");
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.doesNotMatch(box.innerHTML, /was free/);
  assert.match(box.innerHTML, /promote held for 4 hours \(replaced its hold on the Flow tab\)\./);
  assert.doesNotMatch(box.innerHTML, /data-undo/);
});

test("the machine mode row links Infra and CI", () => {
  const h = showLive(live());
  assert.match(h, /<a href="#infra\/machines">Infra<\/a> and <a href="#ci">CI<\/a>/);
});

test("a watch's pause asks first and its resume does not, each posting the name and the state wanted", async () => {
  let h = showLive(live({ watches: { error: null, tripped: 1, paused: 1, quarantined: 0, hours: [4, 24], rows: [watchRow({ state: "TRIP", level: "bad" }), watchRow({ name: "lag", paused: true })] } }), "watches");
  assert.match(h, /1 tripped, 1 paused|2 watches, 1 tripped, 1 paused/);
  assert.match(h, /<span class="cchip state">Paused \(was OK\)<\/span>/);
  lclick("watch-pause", "disk");
  assert.deepEqual(posted(), []);
  lclick("watch-pause", "disk", true);
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/settings/watch", JSON.stringify({ name: "disk", paused: true })]);
  asked = [];
  lclick("watch-resume", "lag");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/settings/watch", JSON.stringify({ name: "lag", paused: false })]);
});

test("a red watch takes a quarantine with a span and a reason, and a quarantined one ends it", async () => {
  const red = watchRow({ name: "disk", state: "TRIP", level: "bad", can_quarantine: true });
  const held = watchRow({ name: "lag", state: "TRIP", level: "bad", can_quarantine: true, quarantine: { until: "Tue 1 Dec 14:30", owner: "human", why: shown("waits on the vendor") } });
  const calm = watchRow({ name: "ok-one" });
  let h = showLive(live({ watches: { error: null, tripped: 2, paused: 0, quarantined: 1, hours: [4, 24, 72, 168], rows: [red, held, calm] } }), "watches");
  assert.match(h, /2 tripped, 0 paused, 1 quarantined/);
  assert.equal(h.match(/data-qopen="disk"/g).length, 1, "only the red, unquarantined watch offers one");
  assert.doesNotMatch(h, /data-qopen="ok-one"/);
  assert.match(h, /quarantined until Tue 1 Dec 14:30 by human/);
  assert.match(h, /TRIP\/Q/, "a quarantined red is marked");
  assert.match(h, /data-lk="unquarantine" data-la="lag"/);
  click({ qopen: "disk" });
  h = box.innerHTML;
  assert.match(h, /<option value="168">7 days<\/option>/);
  assert.match(h, /data-lf="qWhy"/);
  fire("input", { type: "input", target: { dataset: { lf: "qHours" }, value: "72" } });
  fire("input", { type: "input", target: { dataset: { lf: "qWhy" }, value: "  waits on the upstream fix " } });
  lclick("quarantine", "disk");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/settings/quarantine", JSON.stringify({ name: "disk", hours: 72, why: "waits on the upstream fix" })]);
  assert.equal(run("slive.qopen"), "", "the form closes once it was taken");
  asked = [];
  lclick("unquarantine", "lag");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/settings/unquarantine", JSON.stringify({ name: "lag" })]);
  // Negative control: a refusal stays under the watches, and the form stays open with its words.
  showLive(live({ watches: { error: null, tripped: 1, paused: 0, quarantined: 0, hours: [4, 24], rows: [red] } }), "watches");
  click({ qopen: "disk" });
  fire("input", { type: "input", target: { dataset: { lf: "qWhy" }, value: "flaky" } });
  answer = () => refuse("no watch named disk");
  lclick("quarantine", "disk");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /no watch named disk/);
  assert.equal(run("slive.qopen"), "disk");
});

test("a project's focus on Flow's dispatch panel is a pick on the Projects tab's own route: normal clears it, focus takes a length", async () => {
  const on = { profile: "personal", name: "demo", stage: "prod", intake: "open", inbox: "on", dispatch: "on", share: null, prio: "focus", focus_until: "12-01 14:30" };
  const off = { ...on, name: "calm", prio: "normal", focus_until: "" };
  const h = showControls(page([item()], { projects: { error: null, rows: [on, off], focus_hours: [2, 8, 24] } }));
  assert.match(h, /data-pp="personal\/demo" data-pf="prio"[^>]*>.*<option value="keep" selected>focus until 12-01 14:30<\/option>/);
  assert.match(h, /data-pp="personal\/calm" data-pf="prio" data-pending="p:personal\/calm:prio" data-lock="p:personal\/calm"><option value="normal" selected>normal<\/option><option value="focus">focus<\/option><option value="focus:2">focus 2h<\/option>/);
  run("settingsOnFlow()");
  const pick = (name, value) => fireFlow("change", { type: "change", target: { dataset: { pp: `personal/${name}`, pf: "prio" }, value } });
  const sent = async (name, value) => { asked = []; pick(name, value); await tick(); await tick(); return asked.find(([u]) => u === "/api/projects/prio"); };
  assert.deepEqual(await sent("calm", "focus:8"), ["/api/projects/prio", JSON.stringify({ profile: "personal", name: "calm", prio: "focus", hours: 8 })]);
  assert.deepEqual(await sent("calm", "focus"), ["/api/projects/prio", JSON.stringify({ profile: "personal", name: "calm", prio: "focus" })]);
  assert.deepEqual(await sent("demo", "normal"), ["/api/projects/prio", JSON.stringify({ profile: "personal", name: "demo", prio: "normal" })]);
});

test("a refused write shows the server's words under its section, and a section that cannot be read says so", async () => {
  showLive(live());
  answer = () => refuse("agent-hold: dispatch is not held");
  holdOn("dispatch");
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /id="live-msg-hold">Could not send to action \(HTTP 400\): agent-hold: dispatch is not held/);
  const h = showLive(live({ mode: { error: "machine-mode: no state file" }, holds: { error: "holds: permission denied", hours: [], rows: [] } }));
  assert.match(h, /not read: the machine mode: machine-mode: no state file/);
  assert.match(h, /not read: the holds: holds: permission denied/);
  assert.doesNotMatch(h, /Nothing is held/, "an unread store is never shown as free");
});

const intakePage = (o = {}) => page([item()], {
  groups: [
    { id: "pace", inner: "fleet", title: { role: "title", text: "Pace" }, items: [item()] },
    { id: "queue", inner: "intake", title: { role: "title", text: "Queue" }, items: [item({ key: "queue.AQ_HELD_DAYS", label: lname("Admission window"), kind: "int", value_text: "7", source: "default", source_text: sub("default"), overridden: false })] },
  ],
  projects: { error: null, focus_hours: [], rows: [{ profile: "personal", name: "demo", stage: "prod", intake: "open", inbox: "on", dispatch: "on", share: null, prio: "normal", focus_until: "" }, { profile: "personal", name: "calm", stage: "prod", intake: "paused", inbox: "off", dispatch: "on", share: null, prio: "normal", focus_until: "" }] },
  ...o,
});

const hoursRead = (hours) => ({ errors: [], hours: hours.map(([at, came_in, admitted, refused, started, done]) => ({ at, came_in, admitted, refused, started, done })) });
// Flow's intake link picked: its panel is drawn from the settings read and the hours.
const showGates = (p, hours = hoursRead([])) => {
  now = p;
  run("st.tab = 'flow'");
  Object.assign(run("sset"), { data: served(p), projects: servedProjects(p), err: null, open: {}, draft: {}, msg: {}, row: {}, recent: null, said: {} });
  Object.assign(run("fin"), { hours, err: null });
  run("settingsRender()");
  run("st.tab = 'settings'");
  return gates.innerHTML;
};

test("Flow's intake panel draws the admission window and each project's intake and inbox, and leaves today's counts to the intake link's lines", () => {
  const h = showGates(intakePage());
  assert.match(h, /<h3 class="sec">Gates <span class="n">2 boards<\/span><\/h3><div class="panel kb-scroll setrows">/, "the gates are setting rows");
  assert.doesNotMatch(h, /data-intake=|Fleet intake/, "no settings switch for intake: the hold is the one switch");
  assert.doesNotMatch(h, /pace\.PACE_SLACK_PCT/, "a group outside intake stays on Settings' Fleet");
  assert.doesNotMatch(show(intakePage()), /id="sec-settings-queue"|data-key="queue\.AQ_HELD_DAYS"/, "Settings draws no intake group");
  assert.match(h, /<tr class="setrow" data-key="queue\.AQ_HELD_DAYS">.*?data-sf="value" value="7">.*?<td><span class="cchip state">Default<\/span><\/td>/s);
  assert.match(h, /<tr class="setrow" data-key="p:personal\/demo">.*?data-pf="intake" data-pv="paused"[^>]*>open<\/button>/s);
  assert.match(h, /<tr class="setrow" data-key="p:personal\/calm">.*?data-pf="intake" data-pv="open" title="intake paused: click for open"[^>]*><span class="warn">paused<\/span>.*?data-pf="inbox" data-pv="on"[^>]*><span class="warn">off<\/span>/s);
  assert.doesNotMatch(h, /admitted<\/th><th title="new agent rows its cap|today \d+ admitted/, "today's counts are the intake link's lines, not a second copy here");
});

test("Flow's intake panel says per hour what came in, what the gate did, and what started and finished, newest first", () => {
  const h = showGates(intakePage(), hoursRead([[7200, 3, 2, 1, 1, 0], [3600, 0, 0, 0, 0, 2]]));
  assert.match(h, /<h3 class="sec warn">Last 2 hours <span class="n">3 in, 2 done<\/span><\/h3>/, "a refused line hues the head");
  const rows = [...h.matchAll(/<tr><td class="n">(\d\d):00<\/td>((?:<td[^>]*>\d+<\/td>){5})<\/tr>/g)].map((m) => [...m[2].matchAll(/>(\d+)</g)].map((n) => Number(n[1])));
  assert.deepEqual(rows, [[3, 2, 1, 1, 0], [0, 0, 0, 0, 2]]);
  assert.match(h, /<td class="n warn">1<\/td>/, "a refused count is amber");
  assert.match(h, /Every line is in the trace below\./, "every line is the trace under the same panel, no link away");
});

test("a failed hours read says so and still draws the gates", () => {
  const h = showGates(intakePage(), null);
  assert.match(h, /Reading the intake record/);
  run("st.tab = 'flow'"); run("fin.err = 'notes log: boom'"); run("intakePaint()"); run("st.tab = 'settings'");
  assert.match(gates.innerHTML, /notes log: boom/);
  assert.match(gates.innerHTML, /data-key="queue\.AQ_HELD_DAYS"/);
  run("fin.err = null");
});

test("a failed hours re-read keeps the last hours under a stale panel, and the record's own errors are card panels", () => {
  const read = { ...hoursRead([[3600, 1, 1, 0, 0, 0]]), errors: ["intake.jsonl line 4: bad json"] };
  showGates(intakePage(), read);
  run("st.tab = 'flow'"); run("fin.err = 'notes log: boom'"); run("intakePaint()"); run("st.tab = 'settings'");
  const h = gates.innerHTML;
  assert.match(h, /kb-card err">Last read kept, not read again: notes log: boom/);
  assert.match(h, /Last 1 hours/, "the hours read before stay drawn");
  assert.match(h, /kb-card err">intake\.jsonl line 4: bad json/);
  run("fin.err = null");
});


test("Promote runs the action table's promote once confirmed and shows what it printed; a no runs nothing", async () => {
  show(page([item()]));
  opened();
  asked = []; prompts = []; yes = false;
  click({ promote: KEY });
  await tick();
  assert.equal(prompts.length, 1);
  assert.deepEqual(posted(), [], "a no runs nothing");
  yes = true;
  answer = (url) => (url === "/api/action/promote" ? json({ action: "setting.promoted", output: "opened PR #9" }) : done);
  click({ promote: KEY });
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/action/promote", JSON.stringify({ target: KEY, confirm: true })]);
  assert.match(box.innerHTML, /opened PR #9/);
  answer = () => done;
});

test("Renew lease asks, runs the action table's renew and shows what fleet-lease said", async () => {
  showLive(live());
  assert.match(box.innerHTML, /<tr class="setrow" data-key="lease"><td><div class="c1" title="Fleet lease">Fleet lease<\/div><\/td><td><button class="btn sm" data-renew data-pending="live:renew">Renew lease<\/button><\/td><td><\/td><\/tr>/);
  prompts = []; yes = true;
  answer = (url) => (url === "/api/action/renew" ? json({ action: "lease.renewed", output: "held by this machine\nuntil 05:10" }) : done);
  click({ renew: "" });
  await tick(); await tick(); await tick();
  assert.equal(prompts.length, 1);
  assert.deepEqual(posted()[0], ["/api/action/renew", JSON.stringify({ confirm: true })]);
  assert.match(box.innerHTML, /data-key="lease">.*?<div class="c1" title="held by this machine">held by this machine<\/div><div class="c1 muted" title="until 05:10">until 05:10<\/div>/, "what fleet-lease said is the row's in force cell");
  answer = () => done;
});

test("a quarantine with no reason typed posts nothing and says so under the watches, the form open", async () => {
  const red = watchRow({ name: "disk", state: "TRIP", level: "bad", can_quarantine: true });
  showLive(live({ watches: { error: null, tripped: 1, paused: 0, quarantined: 0, hours: [4, 24], rows: [red] } }), "watches");
  click({ qopen: "disk" });
  fire("input", { type: "input", target: { dataset: { lf: "qWhy" }, value: "   " } });
  lclick("quarantine", "disk");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted(), [], "a blank reason is not sent");
  assert.match(box.innerHTML, /id="live-msg-watch">Say what the red waits on\./);
  assert.equal(run("slive.qopen"), "disk", "the form stays open");
});

test("a failed re-read of the switches keeps them and says above them that they were not read", () => {
  showLive(live());
  run(`slive.err = "Could not read settings (HTTP 502)."; settingsRender()`);
  const h = box.innerHTML;
  assert.match(h, /<div class="kb-card err">Last read kept, not read again: Could not read settings \(HTTP 502\)\.<\/div>/);
  assert.ok(h.indexOf("Last read kept") < h.indexOf("Machine mode"), "above the switches it kept");
  run("slive.err = null");
});

test("a mode write whose re-read fails toasts with no Undo and says why", async () => {
  showLive(live({ mode: { ...live().mode, undo_at: "1764" } }));
  const real = ctx.fetch;
  ctx.fetch = async (url, init) => (url === "/api/settings/live"
    ? { ok: false, status: 502, statusText: "", headers: { get: () => "text/plain" }, text: async () => "gone" } : real(url, init));
  try { lclick("mode", "quiet"); await tick(); await tick(); await tick(); } finally { ctx.fetch = real; }
  assert.match(box.innerHTML, /Machine mode quiet \(was full, set by the clock\)\. No Undo: the mode was not read again: Could not read settings \(HTTP 502\): gone\./);
  assert.doesNotMatch(box.innerHTML, /data-undo/);
});

test("Holds and Watches are shared tables, each reading the live switches with its own view keys and the other's kept", async () => {
  const h = showLive(live({ holds: { ...live().holds, rows: [holdRow({ resource: "unity" })] } }));
  assert.match(h, /<div data-tbl="h">/, "the holds' bar and rows are one block with their prefix");
  assert.match(h, /id="set-holds-q"/, "the holds have a search box");
  assert.match(h, /data-tsort="resource"/, "the holds' header sorts");
  run("st.views.settings = ''");
  asked = [];
  run(`liveHoldT.view({ q: "kind:claim" })`);
  await tick(); await tick();
  assert.ok(asked.some(([u]) => u === "/api/settings/live?hq=kind%3Aclaim"), JSON.stringify(asked));
  asked = [];
  run(`liveWatchT.view({ s: "red" })`);
  await tick(); await tick();
  assert.ok(asked.some(([u]) => u === "/api/settings/live?hq=kind%3Aclaim&ws=red"), JSON.stringify(asked));
  run("st.views.settings = ''");
});

test("a hold's toast names the hold it replaced even when the holds' view hides it", async () => {
  const l = servedLive(live({ holds: { ...live().holds, rows: [holdRow({ resource: "unity", by: "ucp-3442", until: "Tue 09:00" })] } }));
  showLive({ ...l, holds: { ...l.holds, rows: [], table: summary(0, ["resource"]) } });
  run(`slive.draft.holdResource = "unity"`);
  await run(`settingsLiveAct("hold", "")`);
  assert.match(run("slive.toast.text"), /was held by ucp-3442 until Tue 09:00/);
});

test("Flow's two project tables read /api/settings/projects with their own view keys", async () => {
  const row = { profile: "personal", name: "demo", stage: "prod", intake: "open", inbox: "on", dispatch: "on", share: null, prio: "normal", focus_until: "" };
  const h = showControls(page([item()], { projects: { error: null, rows: [row], focus_hours: [] } }));
  assert.match(h, /<div data-tbl="dp">/);
  run("st.tab = 'flow'; st.views.flow = ''");
  asked = [];
  run(`controlsT.view({ q: "dispatch:off" })`);
  await tick(); await tick();
  assert.ok(asked.some(([u]) => u === "/api/settings/projects?dpq=dispatch%3Aoff"), JSON.stringify(asked));
  asked = [];
  run(`gatesT.view({ s: "paused" })`);
  await tick(); await tick();
  assert.ok(asked.some(([u]) => u === "/api/settings/projects?gbs=paused&dpq=dispatch%3Aoff"), JSON.stringify(asked));
  run("st.views.flow = ''; st.tab = 'settings'");
});

test("a prio set here marks Projects' list stale too (its cards show the prio); another field marks only the registry", async () => {
  show(page([item()]));
  answer = () => done;
  run(`querySet("/api/projects", { cards: [] })`);
  run(`settingsProjectSet("home/dotfiles", "prio", "focus")`);
  await tick(); await tick(); await tick();
  assert.equal(run(`queryPeek("/api/projects").stale`), true, "Projects reads again on its next show");
  run(`querySet("/api/projects", { cards: [] })`);
  run(`settingsProjectSet("home/dotfiles", "intake", "off")`);
  await tick(); await tick(); await tick();
  assert.equal(run(`queryPeek("/api/projects").stale`), false);
});
