// Unit tests for the Settings tab (.local/src/agent-web/static/settings.js and settings-live.js), run by `node --test`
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
const fire = (ev, e) => (on[ev] || []).forEach((f) => f(e));
const doc = { getElementById: (id) => (id === "settings" ? box : el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
let asked = [];
const done = { ok: true, status: 204, headers: { get: () => "" } };
// Every write is followed by a read of the page, which answers with the page as it stands.
let now = null;
let nowLive = null;
let appsNow = null;
const reply = (url, init, write = () => done) => (url === "/api/settings" ? json(now) : url === "/api/settings/live" ? json(nowLive) : url === "/api/settings/apps" ? json(appsNow) : write(url, init));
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
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "actbar.js", "md.js", "charts.js", "app.js", "log.js", "table.js", "infra.js", "actions.js", "settings-live.js", "settings.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const tick = () => new Promise((r) => setImmediate(r));
const json = (v) => ({ ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => v });
const refuse = (words) => ({ ok: false, status: 400, headers: { get: () => "text/plain" }, text: async () => words });

const shown = (text) => ({ role: "note", text });
const sched = (o) => ({ value: "300", from: "-", until: "-", by: "hand", state: "In force", start: null, can_end: true, ...o });
const item = (o) => ({
  key: "pace.PACE_SLACK_PCT", label: "Pace slack", kind: "int", value: 9, value_text: "9", default: 5, default_text: "5", source: "override", source_text: "override since Mon 09:00",
  until: null, by: "hand", since: "Mon 09:00", min: 0, max: 50, values: [], range: "0 to 50", description: "How far past the line a session may start.", reader: "claude-acct room", scope: "fleet",
  level: "ok", note: shown(""), overridden: true, stale: false, schedule: [sched({ value: "9" }), sched({ value: "5", by: "config file", state: "Default", can_end: false })], ...o,
});
const page = (items, o = {}) => ({
  error: null,
  tally: { total: items.length, overridden: 1, windows: 0, next_end: null, next_end_text: "", stale: 0, unreadable: 0, stale_days: 14, window_max_days: 7 },
  groups: [{ id: "pace", title: { role: "title", text: "Pace" }, items }], projects: { error: null, rows: [] }, ...o,
});
const KEY = "pace.PACE_SLACK_PCT";
// `arg` is the inner tab shown: only it is drawn.
const show = (p, arg = "") => { now = p; run(`st.tab = 'settings'; st.arg = '${arg}'`); Object.assign(run("sset"), { data: p, err: null, open: {}, draft: {}, msg: {}, busy: "", hist: {}, said: {} }); run("settingsRender()"); return box.innerHTML; };
const click = (dataset) => fire("click", { type: "click", target: { closest: (sel) => (sel === "button" ? { dataset } : null) } });
const edit = (sf, value, key = KEY) => fire("change", { target: { dataset: { sk: key, sf }, value } });

test("the page opens on the Fleet strip and says what is changed, with its group head and one fold per key", () => {
  const h = show(page([item()]));
  assert.match(h, /data-itab="fleet"[^>]*>Fleet</);
  assert.match(h, /1 settings, 1 changed from the default/);
  assert.match(h, /id="sec-settings-pace">Pace <span class="n">1<\/span>/);
  assert.match(h, /<details class="cfold" data-k="set:pace\.PACE_SLACK_PCT"><summary><span class="sname">Pace slack<\/span> <span class="muted">pace\.PACE_SLACK_PCT<\/span> <b>9<\/b> <span class="ok">override since Mon 09:00<\/span>/);
  assert.match(h, /data-promote="pace\.PACE_SLACK_PCT"[^>]*>Promote<\/button> opens the PR/, "a standing override offers Promote");
});

test("a stale override and an unreadable key are flagged in the tally and on the row", () => {
  const stale = item({ stale: true, level: "warn", note: shown("a standing override since Mon 09:00 is a second default") });
  const bad = item({ key: "pace.RESERVE_PCT", label: "Reserve", source: "unreadable", source_text: "unreadable", level: "bad", note: shown("unreadable: a bad row stops its readers") });
  const h = show(page([stale, bad], { tally: { ...page([]).tally, total: 2, stale: 1, unreadable: 1 } }));
  assert.match(h, /1 standing override older than 14 days: promote or end it/);
  assert.match(h, /1 unreadable: a bad row stops its readers/);
  assert.match(h, /<span class="pill warn">stale<\/span>/);
  assert.match(h, /<div class="bad">unreadable: a bad row stops its readers<\/div>/);
  assert.doesNotMatch(show(page([item()])), /pill warn">stale/, "a fresh override is not flagged");
});

test("each key is edited by its registry type: a number in its range, a bool or enum pick, a list as text", () => {
  const h = show(page([
    item(),
    item({ key: "runner.shepherd.ENABLED", kind: "bool", value: true, value_text: "true", range: "true, false" }),
    item({ key: "x.MODE", kind: "enum", value_text: "fast", values: ["fast", "slow"], range: "fast, slow" }),
    item({ key: "x.LIST", kind: "list", value_text: "a,b", range: "" }),
    item({ key: "x.RATE", kind: "float", value_text: "0.07", min: 0, max: 1 }),
  ]));
  assert.match(h, /<input type="number" min="0" max="50" step="1" data-sk="pace\.PACE_SLACK_PCT" data-sf="value" value="9">/);
  assert.match(h, /<select data-sk="runner\.shepherd\.ENABLED" data-sf="value"><option selected>true<\/option><option>false<\/option><\/select>/);
  assert.match(h, /<select data-sk="x\.MODE" data-sf="value"><option selected>fast<\/option><option>slow<\/option><\/select>/);
  assert.match(h, /<input type="text" data-sk="x\.LIST" data-sf="value" value="a,b" placeholder="comma-separated">/);
  assert.match(h, /<input type="number" min="0" max="1" step="any" data-sk="x\.RATE"/);
  assert.match(h, /Range: 0 to 50\. Times are on this browser's clock/);
  assert.match(h, /A window is at most 7 days\./);
});

test("a locked row shows its reason, file and rule and no editor; a who: human row says who sets it", () => {
  const lock = item({ key: "hook.release-guard.MODE", label: "Release guard", kind: "locked", value: null, value_text: "-", source: "locked", source_text: "locked",
    range: "PR to .claude/hooks/release-guard.py", who: "", rule: "hook-release-guard", file: ".claude/hooks/release-guard.py", reason: "A pushed tag cannot be taken back.", schedule: [] });
  const human = item({ who: "human", rule: "settings-who-human" });
  const h = show(page([human, lock]));
  assert.match(h, /<span class="sname">Release guard<\/span> <span class="muted">hook\.release-guard\.MODE<\/span> <span class="cchip state">Locked<\/span>/);
  assert.match(h, /A pushed tag cannot be taken back\./);
  assert.match(h, /a PR to <code>\.claude\/hooks\/release-guard\.py<\/code>/);
  assert.match(h, /<code>hook-release-guard<\/code>/);
  assert.doesNotMatch(h, /data-sk="hook\.release-guard\.MODE"/, "a locked row has no editor");
  // negative control: the settable row keeps its editor and says who sets it
  assert.match(h, /data-sk="pace\.PACE_SLACK_PCT" data-sf="value"/);
  assert.match(h, /pace\.PACE_SLACK_PCT<\/span> <b>9<\/b> <span class="ok">override since Mon 09:00<\/span> <span class="cchip state">Human<\/span>/);
  assert.match(h, /the human, here: the CLI refuses an agent session \(rule <code>settings-who-human<\/code>\)/);
  assert.doesNotMatch(show(page([item({ who: "any" })])), /state">Human/, "an any key has no human pill");
});

test("the schedule lists each window with an End by its start, the standing override with none, and the default with no End", () => {
  const w = item({ schedule: [sched({ value: "400", from: "Mon 14:02", until: "Tue 22:00", by: "agent-web", start: 1793990000 }), sched({ value: "9" }), sched({ value: "5", by: "config file", state: "Default", can_end: false })] });
  const h = show(page([w]));
  assert.match(h, /<td class="n">400<\/td><td>Mon 14:02<\/td><td>Tue 22:00<\/td><td>agent-web<\/td><td class="ok">In force<\/td><td><button class="btn" data-end="pace\.PACE_SLACK_PCT" data-from="1793990000">End<\/button>/);
  assert.match(h, /<td class="n">9<\/td>.*?<button class="btn" data-end="pace\.PACE_SLACK_PCT">End<\/button>/s);
  assert.match(h, /<td>config file<\/td><td class="muted">Default<\/td><td><\/td>/);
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
  show(page([item(), item({ key: "x.LIST", kind: "list", value_text: "", range: "" })]));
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

test("History is read on demand, for the key asked, and drawn newest first as the server words it", async () => {
  show(page([item()]));
  assert.match(box.innerHTML, /<button class="btn" data-hist="pace\.PACE_SLACK_PCT">History<\/button>/);
  answer = (url) => json([{ when: 2, at: "Tue 10:00", op: "set", by: "agent-web", what: shown("set 12") }, { when: 1, at: "Mon 09:00", op: "end", by: "hand", what: shown("ended the standing override") }]);
  asked = [];
  click({ hist: KEY });
  await tick(); await tick(); await tick();
  assert.equal(asked[0][0], "/api/settings/history?key=pace.PACE_SLACK_PCT");
  const h = box.innerHTML;
  assert.match(h, /<td class="n">Tue 10:00<\/td><td class="muted">agent-web<\/td><td class="wrap">set 12<\/td>/);
  assert.ok(h.indexOf("set 12") < h.indexOf("ended the standing override"));
  answer = () => refuse("'x' is not a setting key");
  run("delete sset.hist[Object.keys(sset.hist)[0]]");
  click({ hist: KEY });
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /is not a setting key/);
});

test("an unreadable registry draws the error and no editor, and the tab refreshes on its event only while open", async () => {
  const h = show(page([], { error: "settings: cannot read the settings registry" }));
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

test("each inner tab draws and reads only its own source, and each poll runs only while its tab shows", async () => {
  nowLive = live(); appsNow = apps([flag()]);
  show(page([item()]));
  const reads = () => asked.map(([u]) => u).filter((u) => u.startsWith("/api/settings")).sort();
  asked = [];
  run("TABS.settings.show()");
  await tick(); await tick();
  assert.deepEqual(reads(), ["/api/settings"], "Fleet reads the registry alone");
  assert.doesNotMatch(box.innerHTML, /data-in="switches"|data-in="apps"/, "Fleet draws no other part");
  for (const [id, url, sec] of [["switches", "/api/settings/live", "settings-switches"], ["watches", "/api/settings/live", "settings-watches"], ["apps", "/api/settings/apps", "set-apps"], ["intake", "/api/settings", "set-intake"], ["projects", "/api/settings", "set-projects"]]) {
    asked = [];
    run(`innerGo("settings", "${id}")`);
    await tick(); await tick();
    assert.deepEqual(reads(), [url], `${id} reads ${url} alone`);
    assert.match(box.innerHTML, new RegExp(`<div data-in="${id}"><h2 class="sec" id="sec-${sec}"`));
    assert.equal((box.innerHTML.match(/<div data-in=/g) || []).length, 1, `${id} draws only itself`);
  }
  assert.equal(run("settingsShows(SETTINGS_LIVE)"), false);
  run(`innerGo("settings", "watches")`);
  assert.equal(run("settingsShows(SETTINGS_LIVE)"), true, "the live poll keeps running on Watches");
  run("st.tab = 'stack'");
  assert.equal(run("settingsShows(SETTINGS_LIVE)"), false, "and stops once the tab is left");
  run("st.tab = 'settings'; st.arg = ''");
});

test("the Projects tab draws each project's switches: dispatch is one button that reads its state and posts the other", async () => {
  const row = { profile: "personal", name: "demo", stage: "prod", intake: "paused", inbox: "off", dispatch: "on", share: 33, prio: "normal", focus_until: "" };
  const h = show(page([item()], { projects: { error: null, rows: [row, { ...row, name: "held", dispatch: "off" }], focus_hours: [2, 8, 24] } }), "projects");
  assert.match(h, /id="sec-set-projects">Projects <span class="n">2<\/span>/);
  assert.match(h, /<td class="n">personal\/demo<\/td>/);
  assert.match(h, /<button class="btn sm" data-pp="personal\/demo" data-pf="dispatch" data-pv="off" title="dispatch on: click for off">on<\/button>/);
  assert.match(h, /data-pp="personal\/held" data-pf="dispatch" data-pv="on" title="dispatch off: click for on"><span class="warn">off<\/span><\/button>/, "a state off its default is marked");
  assert.match(h, /<option value="33" selected>33%<\/option>/, "a share the pick does not list stays shown");
  assert.doesNotMatch(h, /data-pf="intake"|data-pf="inbox"/, "intake and inbox are on the Intake tab");
  assert.doesNotMatch(h, /pace\.PACE_SLACK_PCT/, "the Fleet groups are not drawn here");
  asked = [];
  click({ pp: "personal/demo", pf: "dispatch", pv: "off" });
  await tick(); await tick();
  assert.deepEqual(asked.find(([u]) => u === "/api/settings/project"), ["/api/settings/project", JSON.stringify({ profile: "personal", name: "demo", field: "dispatch", value: "off" })]);
  doc.activeElement = { dataset: { pp: "personal/demo", pf: "dispatch", pv: "off" } };
  assert.deepEqual([...run("settingsFocus()")], ['[data-pp="personal/demo"][data-pf="dispatch"]'], "the switch keeps focus through its repaint, whichever way it now points");
  doc.activeElement = null;
  asked = [];
  fire("change", { type: "change", target: { dataset: { pp: "personal/demo", pf: "share" }, value: "50" } });
  await tick(); await tick();
  assert.deepEqual(asked.find(([u]) => u === "/api/settings/project"), ["/api/settings/project", JSON.stringify({ profile: "personal", name: "demo", field: "share", value: "50" })], "the share stays a pick");
  const failed = show(page([item()], { projects: { error: "projects: stats failed", rows: [] } }), "projects");
  assert.match(failed, /projects: stats failed/);
});

const holdRow = (o) => ({ resource: "dispatch", kind: "resource", by: "human", since: "Mon 08:00", until: "Mon 12:00", reason: shown("deploy window"), can_release: true, level: "ok", ...o });
const watchRow = (o) => ({ name: "disk", state: "OK", level: "ok", severity: "high", system: "fleet", what: shown("The disk is under 90 percent"), paused: false, quarantine: null, can_quarantine: false, ...o });
const live = (o = {}) => ({
  holds: { error: null, hours: [1, 4, 12, 24], dispatch_held: false, rows: [] },
  pause: { error: null, paused: false, since: "", reason: shown(""), level: "" },
  mode: { error: null, mode: "full", level: "high", by: "clock", part: "day", window: "08:00-22:00", clock_mode: "full", dispatch_held_by: "", off_clock: false, modes: [{ name: "full", level: "high" }, { name: "quiet", level: "low" }] },
  watches: { error: null, tripped: 0, paused: 0, quarantined: 0, hours: [4, 24, 72, 168], rows: [watchRow()] },
  ...o,
});
const showLive = (l, arg = "switches") => {
  nowLive = l; now = page([item()]);
  run(`st.tab = 'settings'; st.arg = '${arg}'`);
  Object.assign(run("sset"), { data: now, err: null, open: {}, draft: {}, msg: {}, busy: "", hist: {} });
  Object.assign(run("slive"), { data: l, err: null, msg: {}, ask: "", busy: "", draft: { hours: "4", holdReason: "", pauseReason: "", qHours: "24", qWhy: "" }, qopen: "", toast: null, lease: { busy: false, out: "", err: "" } });
  run("settingsRender()");
  asked = [];
  answer = () => done;
  return box.innerHTML;
};
const lclick = (lk, la = "", yes = false) => click({ lk, la, ...(yes ? { yes: "" } : {}) });
const posted = () => asked.filter(([u, b]) => b !== undefined);

test("the strip has the six inner tabs, and Switches and Watches each draw in their own group", () => {
  const h = showLive(live());
  assert.deepEqual([...h.matchAll(/data-itab="(\w+)"/g)].map((m) => m[1]), ["fleet", "intake", "projects", "apps", "switches", "watches"]);
  assert.match(h, /<div data-in="switches"[^>]*><h2 class="sec" id="sec-settings-switches">Switches/);
  assert.match(showLive(live(), "watches"), /<div data-in="watches"[^>]*><h2 class="sec" id="sec-settings-watches">Watches <span class="n">1<\/span>/);
});

test("a running fleet offers Pause, which asks a second click and posts its reason", async () => {
  let h = showLive(live());
  assert.match(h, /<span class="ok">Running<\/span>/);
  assert.doesNotMatch(h, /Sure\?/);
  fire("input", { target: { dataset: { lf: "pauseReason" }, value: "  rebooting " } });
  lclick("pause");
  assert.deepEqual(posted(), [], "the first click only asks");
  assert.match(box.innerHTML, /Sure\? <button class="btn sm primary" data-lk="pause" data-la="" data-yes>Yes/);
  click({ keep: "" });
  assert.doesNotMatch(box.innerHTML, /Sure\?/, "Keep it drops the ask");
  lclick("pause"); lclick("pause", "", true);
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/settings/pause", JSON.stringify({ reason: "rebooting" })]);
  assert.ok(asked.some(([u]) => u === "/api/settings/live"), "the switches are read again");
});

test("a paused fleet says since when and why, and Resume posts at once", async () => {
  const h = showLive(live({ pause: { error: null, paused: true, since: "Mon 07:00", reason: shown("rebooting"), level: "warn" } }));
  assert.match(h, /Paused since Mon 07:00: rebooting/);
  lclick("resume");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/settings/resume", "{}"]);
});

test("a hold asks for a span and posts the action table's hold-set, dispatch unless another resource is named; a held dispatch offers Release, which asks first", async () => {
  let h = showLive(live());
  assert.match(h, /Nothing is held\./);
  fire("change", { target: { dataset: { lf: "hours" }, value: "12" } });
  fire("input", { target: { dataset: { lf: "holdReason" }, value: "deploy" } });
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/action/hold-set", JSON.stringify({ target: "dispatch", hours: "12", reason: "deploy", confirm: true })]);
  fire("input", { target: { dataset: { lf: "holdResource" }, value: " mac-desktop " } });
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.deepEqual(posted().at(-1), ["/api/action/hold-set", JSON.stringify({ target: "mac-desktop", hours: "12", reason: "", confirm: true })]);
  fire("input", { target: { dataset: { lf: "holdResource" }, value: "" } });
  h = showLive(live({ holds: { error: null, hours: [1, 4, 12, 24], dispatch_held: true, rows: [holdRow(), holdRow({ resource: "mac-desktop", kind: "claim", can_release: false })] } }));
  assert.match(h, /Dispatch is held: release it above/);
  assert.match(showLive(live({ holds: { error: null, hours: [1, 4, 12, 24], dispatch_held: true, rows: [holdRow({ kind: "claim", can_release: false })] } })), /held by a session's claim: its holder releases it/);
  showLive(live({ holds: { error: null, hours: [1, 4, 12, 24], dispatch_held: true, rows: [holdRow(), holdRow({ resource: "mac-desktop", kind: "claim", can_release: false })] } }));
  assert.match(h, /its holder releases it/, "a claim has no Release");
  assert.equal(h.match(/data-lk="release"/g).length, 1);
  lclick("release", "dispatch");
  assert.deepEqual(posted(), []);
  lclick("release", "dispatch", true);
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[0], ["/api/action/hold-release", JSON.stringify({ target: "dispatch", confirm: true })]);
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
  // A hold: Undo releases dispatch.
  showLive(live());
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /Dispatch held for 4 hours \(was running\)\./);
  fire("click", { target: { closest: (sel) => (sel === "button" ? { dataset: { undo: "" } } : null) } });
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[1], ["/api/action/hold-release", JSON.stringify({ target: "dispatch", confirm: true })]);
  // Resume: Undo pauses again with the reason it had.
  showLive(live({ pause: { error: null, paused: true, since: "Mon 07:00", reason: shown("rebooting"), level: "warn" } }));
  lclick("resume");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /Fleet resumed \(was paused since Mon 07:00: rebooting\)\./);
  fire("click", { target: { closest: (sel) => (sel === "button" ? { dataset: { undo: "" } } : null) } });
  await tick(); await tick(); await tick();
  assert.deepEqual(posted()[1], ["/api/settings/pause", JSON.stringify({ reason: "rebooting" })]);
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

test("the machine mode row links Infra and CI", () => {
  const h = showLive(live());
  assert.match(h, /<a href="#infra\/machines">Infra<\/a> and <a href="#ci">CI<\/a>/);
});

test("a watch's pause asks first and its resume does not, each posting the name and the state wanted", async () => {
  let h = showLive(live({ watches: { error: null, tripped: 1, paused: 1, quarantined: 0, hours: [4, 24], rows: [watchRow({ state: "TRIP", level: "bad" }), watchRow({ name: "lag", paused: true })] } }), "watches");
  assert.match(h, /1 tripped, 1 paused|2 watches, 1 tripped, 1 paused/);
  assert.match(h, /paused \(was OK\)/);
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
  answer = () => refuse("say what the red waits on");
  lclick("quarantine", "disk");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /say what the red waits on/);
  assert.equal(run("slive.qopen"), "disk");
});

test("a project's focus is a pick on the Projects tab's own route: normal clears it, focus takes a length", async () => {
  const on = { profile: "personal", name: "demo", stage: "prod", intake: "open", inbox: "on", dispatch: "on", share: null, prio: "focus", focus_until: "12-01 14:30" };
  const off = { ...on, name: "calm", prio: "normal", focus_until: "" };
  const h = show(page([item()], { projects: { error: null, rows: [on, off], focus_hours: [2, 8, 24] } }), "projects");
  assert.match(h, /data-pp="personal\/demo" data-pf="prio">.*<option value="keep" selected>focus until 12-01 14:30<\/option>/);
  assert.match(h, /data-pp="personal\/calm" data-pf="prio"><option value="normal" selected>normal<\/option><option value="focus">focus<\/option><option value="focus:2">focus 2h<\/option>/);
  const pick = (name, value) => fire("change", { type: "change", target: { dataset: { pp: `personal/${name}`, pf: "prio" }, value } });
  const sent = async (name, value) => { asked = []; pick(name, value); await tick(); await tick(); return asked.find(([u]) => u === "/api/projects/prio"); };
  assert.deepEqual(await sent("calm", "focus:8"), ["/api/projects/prio", JSON.stringify({ profile: "personal", name: "calm", prio: "focus", hours: 8 })]);
  assert.deepEqual(await sent("calm", "focus"), ["/api/projects/prio", JSON.stringify({ profile: "personal", name: "calm", prio: "focus" })]);
  assert.deepEqual(await sent("demo", "normal"), ["/api/projects/prio", JSON.stringify({ profile: "personal", name: "demo", prio: "normal" })]);
});

test("a refused write shows the server's words under its section, and a section that cannot be read says so", async () => {
  showLive(live());
  answer = () => refuse("agent-hold: dispatch is not held");
  lclick("hold");
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /id="live-msg-hold">Could not send to action \(HTTP 400\): agent-hold: dispatch is not held/);
  const h = showLive(live({ pause: { error: "agentctl/PAUSED: permission denied", paused: false, since: "", reason: shown(""), level: "" }, holds: { error: "holds: permission denied", hours: [], dispatch_held: false, rows: [] } }));
  assert.match(h, /not read: the pause flag: agentctl\/PAUSED: permission denied/);
  assert.match(h, /not read: the holds: holds: permission denied/);
  assert.doesNotMatch(h, /Nothing is held/, "an unread store is never shown as free");
});

const flag = (o) => ({ name: "X_ENABLED", value: "true", on: true, gates: shown("Tool calls in chat."), confirm: false, ...o });
const apps = (flags, o = {}) => ({
  error: null, repo: "o/home-config", git_ref: "master",
  apps: [{ app: "a", path: "apps/a/flags.properties", rollout: "pending", rollout_text: shown("committed, not yet in the cluster"), level: "warn", commit_text: "abc123def, me, 2026-11-30", commit_what: shown("flags: first"), items: flags }],
  links: [{ app: "pmp", label: "PMP in-app flags", url: "https://pmp.test/admin/flags", note: shown("In its own admin screen.") }], ...o,
});
const showApps = (a) => { appsNow = a; show(page([item()]), "apps"); Object.assign(run("sapps"), { data: a, err: null, msg: {}, busy: "" }); run("settingsRender()"); return box.innerHTML; };

test("Apps lists each app's flags with its rollout and commit, a switch per bool flag, and the PMP link", () => {
  const h = showApps(apps([flag(), flag({ name: "MODE", value: "fast", on: null })]));
  assert.match(h, /id="sec-set-apps">Apps <span class="n">1<\/span>/);
  assert.match(h, /<span class="sname">a<\/span>.*Committed, not yet in the cluster.*abc123def, me, 2026-11-30/s);
  assert.match(h, /X_ENABLED<\/td><td><b>true<\/b><\/td><td class="wrap">Tool calls in chat\.<\/td><td><button class="btn" data-flip="a\/X_ENABLED" data-to="false">Turn off<\/button>/);
  assert.match(h, /MODE<\/td><td><b>fast<\/b><\/td>.*change it by a PR/s, "a flag that is not true or false has no switch");
  assert.match(h, /<a href="https:\/\/pmp\.test\/admin\/flags"[^>]*>PMP in-app flags<\/a>/);
});

test("an Apps read that failed says so, and one not yet answered says it is reading", () => {
  const h = showApps(apps([], { error: "no token: FORGEJO_TOKEN unset" }));
  assert.match(h, /no token: FORGEJO_TOKEN unset/);
  assert.doesNotMatch(h, /id="sec-settings-pace"/, "the registry groups are on Fleet");
  assert.match(showApps(null), /Reading the app flags\.\.\./);
});

test("Turn off commits the flip, and a guarded flag asks first: declined, nothing is posted", async () => {
  showApps(apps([flag(), flag({ name: "AUTH_DISABLED", value: "false", on: false, confirm: true })]));
  answer = () => done;
  asked = []; prompts = []; yes = true;
  click({ flip: "a/X_ENABLED", to: "false" });
  await tick(); await tick(); await tick();
  assert.deepEqual(asked[0], ["/api/settings/apps/set", JSON.stringify({ app: "a", name: "X_ENABLED", value: "false", confirm: false })]);
  assert.equal(prompts.length, 0, "an ordinary flag is not asked about");
  assert.ok(asked.some(([u]) => u === "/api/settings/apps"), "the page reads the flags again");
  asked = []; yes = false;
  click({ flip: "a/AUTH_DISABLED", to: "true" });
  await tick(); await tick();
  assert.equal(prompts.length, 1);
  assert.match(prompts[0], /AUTH_DISABLED guards auth or compliance/);
  assert.equal(asked.filter(([u]) => u === "/api/settings/apps/set").length, 0, "declined, so nothing is committed");
  yes = true;
  click({ flip: "a/AUTH_DISABLED", to: "true" });
  await tick(); await tick(); await tick();
  assert.deepEqual(asked.find(([u]) => u === "/api/settings/apps/set"), ["/api/settings/apps/set", JSON.stringify({ app: "a", name: "AUTH_DISABLED", value: "true", confirm: true })]);
});

test("a refused flip shows the server's words on its row", async () => {
  showApps(apps([flag()]));
  answer = (u) => (u === "/api/settings/apps/set" ? refuse("a/X_ENABLED guards nothing") : done);
  click({ flip: "a/X_ENABLED", to: "false" });
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /a\/X_ENABLED guards nothing/);
  answer = () => done;
});

const INTAKE_OPEN = (o) => item({ key: "intake.open", label: "Intake", kind: "enum", value: "open", value_text: "open", default: "open", default_text: "open", source: "default", source_text: "default", by: "-", since: "-", values: ["open", "paused"], range: "open, paused", description: "paused closes every board.", overridden: false, schedule: [sched({ value: "open", by: "config file", state: "In force", can_end: false })], ...o });
const intakePage = (fleet, o = {}) => page([item()], {
  groups: [
    { id: "pace", title: { role: "title", text: "Pace" }, items: [item()] },
    { id: "intake", inner: "intake", title: { role: "title", text: "Intake" }, items: [fleet, item({ key: "intake.daily_cap", label: "Daily intake cap", kind: "int", value_text: "10", source: "default", source_text: "default", overridden: false })] },
    { id: "queue", inner: "intake", title: { role: "title", text: "Queue" }, items: [item({ key: "queue.cap", label: "Queue cap", kind: "int", value_text: "30", source: "default", source_text: "default", overridden: false })] },
  ],
  projects: { error: null, focus_hours: [], rows: [{ profile: "personal", name: "demo", stage: "prod", intake: "open", inbox: "on", dispatch: "on", share: null, prio: "normal", focus_until: "" }, { profile: "personal", name: "calm", stage: "prod", intake: "paused", inbox: "off", dispatch: "on", share: null, prio: "normal", focus_until: "" }] },
  intake: { error: null, date: "2026-11-30", admitted: 14, refused: 42, rows: [{ project: "demo", admitted: 14, refused: 42 }] },
  ...o,
});

test("the Intake tab draws the fleet switch, both caps with today's counts, and each project's intake and inbox with its own counts", () => {
  const h = show(intakePage(INTAKE_OPEN()), "intake");
  assert.match(h, /id="sec-set-intake">Intake <span class="n">2<\/span>/);
  assert.match(h, /<b>Fleet intake<\/b> <span class="ok">Open<\/span>/);
  assert.match(h, /data-intake="close">Close intake<\/button> <span class="muted">today \(2026-11-30\): 14 admitted, 42 refused<\/span>/);
  assert.doesNotMatch(h, /pace\.PACE_SLACK_PCT/, "a group outside Intake is on Fleet");
  assert.doesNotMatch(show(intakePage(INTAKE_OPEN())), /id="sec-settings-queue"|data-k="set:queue\.cap"/, "the queue cap sits under Intake, not under a Fleet heading of its own");
  assert.match(h, /data-k="set:queue\.cap"/);
  assert.match(h, /intake\.daily_cap<\/span> <b>10<\/b> <span class="muted">default<\/span> <span class="muted">today 14 admitted, 42 refused<\/span>/);
  assert.match(h, /<td class="n">personal\/demo<\/td>.*?data-pf="intake" data-pv="paused"[^>]*>open<\/button>.*?<td class="n">14<\/td><td class="n warn">42<\/td>/s);
  assert.match(h, /<td class="n">personal\/calm<\/td>.*?data-pf="intake" data-pv="open" title="intake paused: click for open"><span class="warn">paused<\/span>.*?data-pf="inbox" data-pv="on"[^>]*><span class="warn">off<\/span>.*?<td class="n">0<\/td><td class="n">0<\/td>/s, "a project with no line has zero counts");
});

test("a closed fleet switch says so and offers to open; a counts read that failed is not zero", () => {
  const closed = INTAKE_OPEN({ value: "paused", value_text: "paused", source: "override", source_text: "override since Mon 09:00", by: "agent-web", overridden: true });
  const h = show(intakePage(closed, { intake: { error: "notes: boom", date: "", admitted: 0, refused: 0, rows: [] } }), "intake");
  assert.match(h, /<span class="bad">Closed: every board refuses new agent rows<\/span>/);
  assert.match(h, /data-intake="open">Open intake<\/button>/);
  assert.match(h, /not read: today's counts: notes: boom/);
  assert.doesNotMatch(h, /0 admitted, 0 refused/);
  assert.match(show(page([item()]), "intake"), /intake\.open is not in the settings registry/, "a registry without the row says so");
});

test("Close posts intake.open paused as a standing override; Open ends the window and the standing override and nothing else", async () => {
  show(intakePage(INTAKE_OPEN()), "intake");
  answer = () => done;
  asked = [];
  click({ intake: "close" });
  await tick(); await tick(); await tick();
  assert.deepEqual(asked[0], ["/api/settings/set", JSON.stringify({ key: "intake.open", value: "paused", from: "", until: "" })]);
  const w = sched({ value: "paused", from: "Mon 14:02", until: "Tue 22:00", by: "agent-web", start: 1793990000 });
  const closed = INTAKE_OPEN({ value: "paused", value_text: "paused", source: "window", overridden: true, schedule: [w, sched({ value: "paused" }), sched({ value: "open", by: "config file", state: "Default", can_end: false })] });
  show(intakePage(closed), "intake");
  answer = () => done;
  asked = [];
  click({ intake: "open" });
  await tick(); await tick(); await tick();
  assert.deepEqual(asked.filter(([u]) => u === "/api/settings/end"), [
    ["/api/settings/end", JSON.stringify({ key: "intake.open", from: 1793990000 })],
    ["/api/settings/end", JSON.stringify({ key: "intake.open" })],
  ]);
});

test("a refused fleet switch shows the server's words under the switch", async () => {
  show(intakePage(INTAKE_OPEN()), "intake");
  answer = () => refuse("settings: intake.open is not a registry key");
  click({ intake: "close" });
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /id="set-msg-intake">Could not send to settings \(HTTP 400\): settings: intake.open is not a registry key/);
});

test("Open keeps ending past a refused row and names the hand command; with nothing endable it says so", async () => {
  const w = sched({ value: "paused", from: "Mon 14:02", until: "Tue 22:00", by: "agent-web", start: 1793990000 });
  const closed = INTAKE_OPEN({ value: "paused", value_text: "paused", source: "window", overridden: true, schedule: [w, sched({ value: "paused" })] });
  show(intakePage(closed), "intake");
  let n = 0;
  answer = () => (n++ === 0 ? refuse("settings: the window already ended") : done);
  asked = [];
  click({ intake: "open" });
  await tick(); await tick(); await tick(); await tick();
  assert.equal(asked.filter(([u]) => u === "/api/settings/end").length, 2);
  assert.match(box.innerHTML, /1 of 2 overrides were not ended[^<]*settings end intake\.open/);
  show(intakePage(INTAKE_OPEN({ value: "paused", value_text: "paused", source: "window", overridden: true, schedule: [] })), "intake");
  answer = () => done;
  click({ intake: "open" });
  await tick(); await tick(); await tick();
  assert.match(box.innerHTML, /No override of intake\.open can be ended here; end it by hand: settings end intake\.open/);
});

test("Promote runs the action table's promote once confirmed and shows what it printed; a no runs nothing", async () => {
  show(page([item()]));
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
  assert.match(box.innerHTML, /<b>Fleet lease<\/b> <button class="btn" data-renew>Renew lease</);
  prompts = []; yes = true;
  answer = (url) => (url === "/api/action/renew" ? json({ action: "lease.renewed", output: "held by this machine\nuntil 05:10" }) : done);
  click({ renew: "" });
  await tick(); await tick(); await tick();
  assert.equal(prompts.length, 1);
  assert.deepEqual(posted()[0], ["/api/action/renew", JSON.stringify({ confirm: true })]);
  assert.match(box.innerHTML, /held by this machine<br>until 05:10/);
  answer = () => done;
});
