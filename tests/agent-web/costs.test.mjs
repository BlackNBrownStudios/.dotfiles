// Unit tests for the Costs tab (.local/src/agent-web/static/costs.js), run by `node --test` from
// tests/unit/agent_web_queue.bats. The page's real scripts load into one vm context; only the DOM
// is a stub. Which rows a cut, window or query keeps, and their order, is hub_core::costs::board,
// tested in Rust; this checks the page draws the board it is sent and asks for the view clicked.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

// A display::Shown as the page sends it.
const sh = (text) => ({ role: "note", text });
const chip = (text) => ({ role: "chip", text });

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {} } : k === "dataset" ? {} : k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});
const on = {};
const part = () => Object.assign(el(), { innerHTML: "", scrollTop: 0, querySelectorAll: () => [] });
const box = Object.assign(part(), { addEventListener: (ev, f) => { (on[ev] ||= []).push(f); } });
const fire = (ev, e) => (on[ev] || []).forEach((f) => f(e));
const doc = { getElementById: (id) => (id === "costs" ? box : el()), addEventListener() {}, querySelector: el, querySelectorAll: () => [], createElement: el, body: el(), activeElement: null };
let asked = [];
let body = {};
// A search waits for typing to pause (TBL_SEARCH_MS); `typed()` is that pause.
const timers = [];
const typed = () => { for (const f of timers.splice(0)) f?.(); };
const ctx = vm.createContext({
  console,
  setTimeout: (f) => timers.push(f),
  clearTimeout: (i) => { timers[i - 1] = null; },
  document: doc,
  window: { addEventListener() {} },
  URLSearchParams,
  setInterval: () => 0,
  clearInterval() {},
  location: { pathname: "/", hash: "" },
  history: { url: "", replaceState(a, b, u) { this.url = u; } },
  fetch: async (url) => { asked.push(url); return { ok: true, status: 200, headers: { get: () => "application/json" }, json: async () => body }; },
});
for (const f of ["../../web-kit/kb-ui.js", "ui.js", "query.js", "actbar.js", "md.js", "charts.js", "app.js", "table.js", "log.js", "infra.js", "actions.js", "jobs.js", "ci.js", "costs.js"]) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
const run = (src) => vm.runInContext(src, ctx);
const cost = run("cost");
const tick = () => new Promise((r) => setImmediate(r));

const col = (key, sort = null, next = [key, "desc"]) => ({ key, sort, next_sort: next[0], next_dir: next[1] });
const line = (o) => ({ session: null, title: null, tool: null, kind: null, project: null, harness: null, model: null, runner: null, sessions: null, calls: null, tokens: null, cost: 0, share: 0, landed: null, redo: null, reverts: null, per_pr: null, src: null, ...o });
// The shape hub_core::costs::Board serializes to: the model cut over 7d, sorted by cost ascending.
const MODEL_COLS = ["model", "harness", "sessions", "tokens", "cost", "share", "landed", "redo", "reverts", "per_pr", "src"];
// The table's columns are every Line column in Line::COLUMNS order, whatever the cut.
const LINE_COLS = ["session", "tool", "kind", "project", "harness", "model", "runner", "title", "sessions", "calls", "tokens", "cost", "share", "landed", "redo", "reverts", "per_pr", "src"];
// hub_core::burn::Burn as serialized: the 2026-11-06 fleet, 3.3x over what the weeks carry.
// A source row: a Claude account unless `o` says otherwise; used_text is what burn::used_text prints.
const acct = (name, o) => {
  const a = { name, kind: "claude", unpaced: false, reserve: null, parent: null, state: "ok", room: { ok: true, reasons: [], headroom: 4.2, text: "room, 4 points spare" }, live: 0, used: 10, gone: 5, burn: 1, sustain: 2, over: 0.5, idle_at: 1794003600, burn_at: null, run_out: null, resets: 1794200000, ...o };
  // What hub-core serves with the row (burn::Account): the note a figureless row says, and the two "back" cells.
  const NOTES = { unreadable: ["usage unreadable", "bad"], stale: ["stale, claude-acct's textfile is not fresh (timer claude-acct-usage)", "bad"], idle: ["no usage read yet", "neutral"] };
  const [note, note_level] = NOTES[a.state] || ["", "ok"];
  const back = (at) => (a.unpaced ? { word: null, at: null } : at == null ? { word: sh("after reset"), at: null } : { word: null, at });
  return { note: sh(note), note_level, is_over: !a.unpaced && a.sustain != null && a.burn > a.sustain, burn_back: back(a.burn_at), idle_back: back(a.idle_at), ...a,
    used_text: sh(a.used_text ?? (a.used == null ? "-" : `${Math.floor(a.used)}%`)), room: a.room && { ...a.room, text: sh(a.room.text) } };
};
// burn::Burn as serialized: its words fields are each a Shown, whatever words `o` gives.
const burn = (o = {}) => shownBurn({
  no_data: "no data from claude-acct", at: 1794000000, level: "bad", head: "4.5 pts/h vs 1.4 sustainable, 3.3x OVER, 39 live, carries ~11", drip_line: "15 started in 1h, 349 in 24h",
  accounts: [acct("alt", { live: 9, used: 55, gone: 25, burn: 1.04, sustain: 0.36 }), acct("bnb", { live: 17, used: 7, gone: 1, burn: 1.97, sustain: 0.56 }), acct("main", { live: 13, used: 33, gone: 12, burn: 1.51, sustain: 0.45, burn_at: 1794000600 })],
  fleet: { live: 39, burn: 4.52, sustain: 1.37, over: 3.3, rate: 0.116, carries: 11 },
  drip: { hour: 15, day: 349, held: "fleet-assess says HOLD" },
  pace: { on_pace: false, at_burn: [["main", 1794000600]], idle_all_by: 1794003600, idle_rest_after_reset: false },
  legend: [["pts/h", "points of a weekly limit an hour"], ["GONE", "the share of the week gone"]], ...o,
});
const shownBurn = (b) => ({ ...b, no_data: sh(b.no_data), head: sh(b.head), drip_line: sh(b.drip_line), stale: b.stale == null ? null : sh(b.stale),
  drip: { ...b.drip, held: b.drip.held == null ? null : sh(b.drip.held) }, keys: b.keys && { ...b.keys, head: sh(b.keys.head) } });
// hub_core::settings::View as serialized: the allowance at 400% from a window ending Tue 22:00. The
// schedule and every other pace key are Settings' (settings_page), not Costs'.
const pace = (o = {}) => ({
  error: null,
  allowance: {
    key: "pace.BURN_OVER_PCT", in_force: { role: "chip", text: "400%" }, source: "window to Tue 22:00", default: { role: "chip", text: "200%" }, level: "warn", lagging: false, allowed: 5.5, sustain: 1.37, burn: 4.52, spare: 3, as_of: 1793999400,
    note: sh("Loosens only committed: pace, reserve, 5-hour and capped still refuse on their own."),
  },
  ...o,
});
const board = (o = {}) => ({
  at: 1794000000, by: "model", window: "7d",
  cuts: ["session", "model", "harness", "tool", "project", "runner", "kind"], windows: ["24h", "7d", "30d"],
  totals: [{ window: "7d", usd: 40, estimated: 0, sessions: 9, days: 7, through: "2026-11-14" }, { window: "30d", usd: 90, estimated: 0, sessions: 20, days: 0, through: "" }],
  live: { claude_24h: 11 },
  direct: { usd: 1.25, unpriced: 1, note: "opencode lazer/*, nightly; other direct use unseen" },
  sources: [{ name: "token snapshot", as_of: 1793990000, stale: false }, { name: "calls", as_of: null, stale: true }],
  errors: [], columns: MODEL_COLS, source: "fleet-cost session rows: the live file for 24h, the nightly snapshot days for 7d and 30d", eval_days: 7, unpriced: null,
  rows: [
    line({ model: "gpt-5-codex", harness: "codex", sessions: 2, tokens: 1500000, cost: 4, share: 0.1, landed: 0.5, redo: 1, reverts: 0, per_pr: 4, src: "mixed" }),
    line({ model: "opus-5-5", harness: "claude", sessions: 7, tokens: 9e9, cost: 36, share: 0.9, landed: 0.875, redo: 0, reverts: 1, per_pr: 5.14, src: "outcomes" }),
  ],
  shown_usd: 40,
  table: { q: "", state: "", sort: "cost", dir: "asc", total: 2, shown: 2, states: [], columns: LINE_COLS.map((k) => (k === "cost" ? col(k, "asc", ["", "desc"]) : col(k))), facets: [{ key: "harness", on: null, clear: "", values: [{ value: "codex", n: 1, q: "harness:codex" }] }] },
  grafana: "https://grafana.example/d/kb-agents-overview", burn: burn(), pace: pace(), ...o,
});
// A section table's summary as hub_core::table sends it: every row shown, no state but all.
const view = (rows, keys) => ({ q: "", state: "", sort: "", dir: "", total: rows.length, shown: rows.length, states: [{ name: "all", n: rows.length }], columns: keys.map((k) => col(k)), facets: [] });
// What agent-web's costs.rs serves for each section table (Budget::view, DayView::view_groups,
// History::view, Burn::view, Tokens::view), applied to a fixture that does not set it itself.
function served(d) {
  if (d.burn && !d.burn.table) {
    const accounts = d.burn.accounts.filter((a) => !a.nested);
    d.burn = { ...d.burn, accounts, table: view(accounts, ["source", "kind", "live", "bar", "used", "gone", "reserve", "room", "burn", "keeps", "at_burn", "if_idle", "runs_out", "resets", "five_hour", "five_hour_resets", "cost_24h"]) };
  }
  if (d.budget && !d.budget.why && !d.budget.table) {
    const rows = d.budget.groups.flatMap((g) => g.bills.map((b) => ({ group: g.name, ...b })));
    d.budget = { ...d.budget, rows, groups: d.budget.groups.map((g) => ({ ...g, bills: [] })), table: view(rows, ["bill", "group", "kind", "cap", "spent", "month", "note"]) };
  }
  if (d.history && !d.history.why && !d.history.table) d.history = { ...d.history, table: view(d.history.rows, ["period", "total", "days", "per_day", "per_session", "vs_prev", "est", "landed", "per_pr", "fleet"]) };
  if (d.day?.total && !d.day.group_table) d.day = { ...d.day, group_table: view(d.day.groups, ["name", "sessions", "cost", "share", "per_session", "est"]) };
  if (d.tokens) d.tokens = servedTokens(d.tokens);
  return d;
}
function servedTokens(t) {
  if (!t) return t;
  const split = (w) => (w.table ? w : { ...w, tools: w.tools.map((r, i) => ({ ...r, slot: r.other ? null : i })), table: view(w.tools, ["tool", "calls", "output", "share", "carried", "time", "avg"]) });
  const lf = t.langfuse?.figures && !t.langfuse.table ? { ...t.langfuse, table: view(t.langfuse.figures.tools, ["tool", "calls", "p50", "p95", "total"]) } : t.langfuse;
  return { ...t, week: split(t.week), day: split(t.day), ...(lf ? { langfuse: lf } : {}) };
}
// The header labels of the section table under prefix `pre`, in the order they are drawn.
const heads = (h, pre) => { const b = h.slice(h.indexOf(`data-tbl="${pre}"`)); return [...b.slice(0, b.indexOf("</tr>")).matchAll(/data-label="([^"]*)"/g)].map((m) => m[1]); };
const show = (d) => { run("st.tab = 'costs'"); Object.assign(cost, { data: served(d), err: null }); run("cost.render()"); return box.innerHTML; };
// `tbl` is the section table the target sits in (its block's data-tbl), blank for the main one.
const target = ({ tbl = "", ...attrs }) => ({ dataset: attrs, closest: (sel) => (sel === "[data-tbl]" ? (tbl ? { dataset: { tbl } } : null) : (sel === "[data-tsort]" && "tsort" in attrs) || (sel === "[data-ts]" && "ts" in attrs) || (sel === "[data-cv]" && "cv" in attrs) ? { dataset: attrs } : null) });

test("the model cut draws the server's columns, order and sort, with its evaluation", () => {
  const h = show(board());
  for (const k of ["model", "harness", "sess", "tokens", "landed", "redo", "rev", "\\$/PR", "src"]) assert.match(h, new RegExp(`>${k}</button></th>`), `header ${k}`);
  assert.doesNotMatch(h, /data-tsort="runner"/, "a column the cut does not name is not drawn");
  const heads = [...h.matchAll(/title="sort by ([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(heads.slice(0, 2), ["model", "harness"], "the header is in the cut's order, as the cells are");
  assert.match(h, /aria-sort="ascending"[^>]*><button class="thsort" data-tsort="" data-tdir="desc" title="sort by cost">cost \^/, "the sorted header says its direction");
  assert.ok(h.indexOf("gpt-5-codex") < h.indexOf("opus-5-5"), "the server's order is kept");
  assert.match(h, /<td class="n">\$5\.14<\/td>/, "$ per PR");
  assert.match(h, /<td class="n">0\.88<\/td>/, "landed rate");
  assert.match(h, /<td class=" warn">mixed<\/td>/, "a joined evaluation is flagged");
  assert.match(h, /<td class="n">9\.0B<\/td>/);
  assert.match(h, /<div class="muted fold">2 of 2 rows, \$40\.00<\/div><div class="muted fold">landed, redo, rev and \$\/PR over 7d<\/div>/, "a row each: what the columns count is the README's");
  assert.match(h, /<button class="on" data-cv="by" data-cval="model">model<\/button>/);
  assert.match(h, /<button class="on" data-cv="w" data-cval="7d">7d<\/button>/);
  assert.match(h, /href="https:\/\/grafana\.example\/d\/kb-agents-overview"/);
});

test("the head says spend, the live gauges and how old each source is", () => {
  const h = show(board());
  assert.match(h, /<span class="tl">spend 7d<\/span><span class="tv">\$40\.00<\/span><\/div>/, "a tile is its figure: what a window counts is the README's, not a sub line");
  assert.doesNotMatch(h, /nightly days to|7d and 30d are whole nightly days/, "no caption explains the tiles");
  assert.match(h, /spend 30d<\/span><span class="tv">-<\/span><span class="ts1"><span class="warn">no nightly day in 30d</, "a window with no nightly day says so, never \$0");
  assert.doesNotMatch(h, /LAZER (POOL|RESERVE|GLM)/, "the pool and its keys are Burn rows, not tiles");
  assert.match(h, /lazer direct<\/span><span class="tv">\$1\.25<\/span><span class="ts1"><span class="warn">\+1 unpriced<\/span><\/span>/, "only the warning is a sub line");
  assert.match(show(board({ direct: { usd: 1.25, unpriced: 0, note: "opencode lazer/*" } })), /lazer direct<\/span><span class="tv">\$1\.25<\/span><\/div>/);
  assert.match(h, /<span class="warn">calls no data<\/span>/, "a stale source is amber");
  assert.match(h, /<span class="muted">token snapshot /);
});

test("with no direct rows the direct tile says unknown, never $0 or blank", () => {
  const h = show(board({ live: {}, direct: undefined }));
  assert.match(h, /lazer direct<\/span><span class="tv">-<\/span><span class="ts1">not read</, "no direct figure says so");
  assert.doesNotMatch(h, /unpriced<\/span>, /);
});

test("Burn points at Consumers for the keys inside a pool, and lists the pool only", () => {
  const key = acct("reserve", { kind: "litellm-key", unpaced: true, used: 96, used_text: "96% $48/$50", gone: null, reserve: 15, parent: "lazer", nested: true });
  const pool = acct("lazer", { kind: "litellm-team", unpaced: true, used: 90, used_text: "90% $226/$250", gone: null });
  const paced = acct("alt", { used: 80, gone: 64 });
  const page = (level) => show(board({ burn: burn({ accounts: [paced, pool, key], keys: { head: "1 in lazer, 0 live, tightest reserve 96%", level } }) }));
  const quiet = page("ok");
  assert.match(quiet, /<span class="muted">Keys<\/span> <span class="muted">1 in lazer, 0 live, tightest reserve 96%<\/span> <a href="#costs\/consumers">rows in Consumers<\/a>/);
  assert.ok(quiet.includes("<td>lazer</td>"), "the pool is a Burn row");
  assert.doesNotMatch(quiet, /<td>reserve<\/td>/, "the key is a Consumers row, not a Burn one");
  assert.match(quiet, /<td>alt<\/td>.*?width:80\.0%[^>]*><\/span><i style="left:min\(64\.0%,calc\(100% - 2px\)\)"><\/i>/, "a paced row has its tick, held inside the box");
  assert.match(page("warn"), /Keys<\/span> <span class="warn">/, "a key refusing on its own is amber");
  assert.equal(ctx.route("#costs/consumers").arg, "limits", "the pointer opens the inner tab holding Consumers");
});

// hub_core::gateway::Consumers as serialized: one runner on the core key, one on the low pool.
const consumer = (o) => ({ consumer: "version-summary", kind: "runner", priority: "must", runs_on: "raw fast via gateway-fast", budget: sh("lazer-core (key comms-triage)"), spent: sh("$0.02/$25.00 30d"), fallback: sh("gemini-flash"), status: "ok", who: null, mismatch: false, level: "ok", ...o });
const CONSUMER_COLS = ["consumer", "priority", "runs_on", "budget", "spent", "fallback", "status"];
const consumers = (o = {}) => ({
  head: sh("2 consumers: must 1, low 1 | lazer-core $0.50/$200"), level: "ok", stale: null, errors: [], columns: CONSUMER_COLS,
  headers: ["CONSUMER", "PRI", "RUNS ON", "BUDGET", "SPENT", "FALLBACK", "STATUS"],
  rows: [consumer(), consumer({ consumer: "claude-reserve", kind: "key", priority: "low", budget: sh("lazer-pool"), status: "team at cap" })],
  pools: ["team must lazer-core $0.50/$200 per 1mo", "team low lazer-pool $228/$50.00 AT CAP per 1mo"],
  routes: sh("aliases: fast -> gpt-oss-120b; fallbacks: gpt-oss-120b -> gemini-flash"),
  legend: [["PRI", "the priority its conf declares (must, low) or its key declares (must, low, off)"]],
  table: { q: "", state: "", sort: "", dir: "", total: 2, shown: 2, states: [], columns: CONSUMER_COLS.map((k) => col(k)), facets: [] }, ...o,
});

test("Consumers start open after Burn, green or red, and the reader's fold stays", () => {
  const quiet = show(board({ consumers: consumers() }));
  assert.match(quiet, /<details class="csec" data-k="consumers" id="sec-consumers" open><summary><h2 class="sec">Consumers <span class="n">2<\/span><\/h2><\/summary>/, "green is open, its head a count");
  assert.doesNotMatch(quiet, /MISMATCH:/, "no mismatch, no line");
  assert.ok(quiet.indexOf("sec-burn") < quiet.indexOf("sec-consumers") && quiet.indexOf("sec-consumers") < quiet.indexOf('data-in="tokens"'), "after Burn, before Tokens");
  for (const h of ["consumer", "pri", "runs on", "budget", "spent", "fallback", "status"]) assert.match(quiet, new RegExp(`data-tsort="[a-z_]+" data-tdir="desc" title="sort by ${h}">${h}</button>`), `header ${h}`);
  assert.match(quiet, /<div data-tbl="c"><div id="costs-cons-tiles"><\/div><div class="tqbar"><input id="costs-cons-q" data-tsearch placeholder="search, or priority:low -status:ok"/, "its own search bar, flush on its rows");
  assert.match(quiet, /<div id="costs-cons-body" class="tbl-body"><div class="panel kb-scroll"><table class="tbl">/);
  assert.match(quiet, /<tr><td>version-summary<\/td><td>must<\/td><td>raw fast via gateway-fast<\/td><td>lazer-core \(key comms-triage\)<\/td><td>\$0\.02\/\$25\.00 30d<\/td><td>gemini-flash<\/td><td>ok<\/td><\/tr>/);
  assert.match(quiet, /<div>team low lazer-pool \$228\/\$50\.00 AT CAP per 1mo<\/div><div>aliases: fast -&gt; gpt-oss-120b; fallbacks: gpt-oss-120b -&gt; gemini-flash<\/div>/);
  const red = consumers({ level: "bad", head: sh("1 MISMATCH | 2 consumers: must 2"), rows: [consumer({ consumer: "nightly-thing", budget: sh("lazer-pool (key claude-reserve)"), status: "MISMATCH: lazer-pool is low priority", mismatch: true, level: "bad" })] });
  red.table = { ...red.table, total: 1, shown: 1, states: [{ name: "all", n: 1 }, { name: "mismatch", n: 1, tone: "warn", means: sh("a runner on a budget of another priority") }] };
  const h = show(board({ consumers: red }));
  assert.match(h, /data-k="consumers" id="sec-consumers" open><summary><h2 class="sec bad">Consumers <span class="n">1<\/span><\/h2><\/summary>/);
  assert.match(h, /<button class="kb-tile" data-tone="warn" data-ts="mismatch" title="a runner on a budget of another priority"><span class="tl">mismatch<\/span><span class="tv">1<\/span><\/button>/, "a mismatch is its table's amber tile");
  assert.doesNotMatch(h, /MISMATCH: a runner/, "and no line beside it says it again");
  assert.match(h, /<td class="bad">nightly-thing<\/td>.*?<td class="bad">MISMATCH: lazer-pool is low priority<\/td>/);
  // negative control: the reader's fold wins over the open default, and a stale read says why
  cost.open.consumers = false;
  const stale = show(board({ consumers: consumers({ level: "warn", stale: sh("stale: the gateway snapshot is 3h old (claude-acct gateway, timer claude-acct-usage)") }) }));
  assert.match(stale, /data-k="consumers" id="sec-consumers"><summary>/);
  assert.match(stale, /<div class="warn">stale: the gateway snapshot is 3h old/);
  delete cost.open.consumers;
  assert.doesNotMatch(show(board()), /sec-consumers/, "no Consumers data draws no section");
  // negative control: a search that keeps nothing says so, and the bar stays to clear it
  const none = consumers({ rows: [] });
  none.table = { ...none.table, q: "zzz", shown: 0 };
  assert.match(show(board({ consumers: none })), /id="costs-cons-q"[\s\S]*<div id="costs-cons-body" class="tbl-body"><div class="panel muted">No consumer matches\.<\/div>/);
});

test("a Consumers header, search or tile is its own view, apart from the main table", async () => {
  asked = [];
  body = board({ consumers: consumers() });
  run("st.tab = 'costs'; st.views.costs = 'q=harness%3Acodex&sort=cost'");
  fire("click", { type: "click", target: target({ tsort: "priority", tdir: "desc", tbl: "c" }) });
  await tick();
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&sort=cost&csort=priority");
  fire("click", { type: "click", target: target({ tsort: "priority", tdir: "asc", tbl: "c" }) });
  await tick();
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&sort=cost&csort=priority&cdir=asc");
  fire("input", { type: "input", target: { ...target({ tsearch: "", tbl: "c" }), value: "priority:low" } });
  typed();
  await tick();
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&sort=cost&cq=priority%3Alow&csort=priority&cdir=asc");
  fire("click", { type: "click", target: target({ ts: "mismatch", tbl: "c" }) });
  await tick();
  assert.match(asked.at(-1), /&cs=mismatch/);
  // negative control: the same header click in the main table is the main table's sort
  fire("click", { type: "click", target: target({ tsort: "harness", tdir: "desc" }) });
  await tick();
  assert.match(asked.at(-1), /^\/api\/costs\?q=harness%3Acodex&sort=harness&cq=/);
});

test("a dollar source is a burn row with its kind, dollars and reserve, and no pace cells", () => {
  const key = acct("reserve", { kind: "litellm-key", unpaced: true, used: 41, used_text: "41% $41/$100", gone: null, reserve: 15, parent: "lazer", burn: 9, sustain: 1, idle_at: null, resets: null });
  const h = show(board({ burn: burn({ accounts: [acct("main", { reserve: 15 }), key] }) }));
  const cols = heads(h, "a");
  assert.deepEqual(cols.slice(0, 8), ["source", "kind", "live", "bar", "used", "gone", "reserve", "room"]);
  assert.equal(cols.at(-1), "$24h", "the pool column is gone: a key nests under its pool");
  assert.match(h, /data-label="used" data-named>/, "used names itself on a phone row");
  assert.match(h, /<td>reserve<\/td><td>litellm-key<\/td><td class="n">0<\/td><td>.*?<\/td><td class="n">41% \$41\/\$100<\/td><td class="n">-<\/td><td class="n">15%<\/td>/);
  // negative control: its 9 pts/h over a 1 pts/h line would be amber on a paced row
  assert.match(h, /<td class="n">-<\/td><td class="n">-<\/td><td>-<\/td><td>-<\/td><td>-<\/td><td>-<\/td>/, "burn, keeps and both pace cells say nothing");
  assert.doesNotMatch(h, /<td class="n warn">9\.00/);
  assert.match(h, /<td>main<\/td><td>claude<\/td><td class="n">0<\/td><td>.*?<\/td><td class="n">10%<\/td><td class="n">5%<\/td><td class="n">15%<\/td>/);
});

test("the tool cut with no allocated dollars prints no dollars", () => {
  const note = "no snapshot in this window allocates dollars to tools yet: calls and tokens only";
  const h = show(board({ by: "tool", columns: ["tool", "calls", "tokens", "cost", "share"], unpriced: note, rows: [line({ tool: "Bash", calls: 40, tokens: 2e6, cost: 0, share: 0 })], table: { ...board().table, columns: LINE_COLS.map((k) => col(k)), sort: "", dir: "desc", total: 1, shown: 1 } }));
  assert.match(h, /<td class="n">-<\/td><td class="n">-<\/td><\/tr>/, "cost and share are unknown, not zero");
  assert.match(h, new RegExp(`<div class="warn">${note}</div>`));
  assert.match(h, /1 of 1 rows, -</, "no dollars, so nothing says they are allocated");
  const paid = show(board({ by: "tool", columns: ["tool", "calls", "tokens", "cost", "share"], rows: [line({ tool: "Bash", calls: 40, tokens: 2e6, cost: 40, share: 100 })], table: { ...board().table, columns: LINE_COLS.map((k) => col(k)), sort: "", dir: "desc", total: 1, shown: 1 } }));
  assert.match(paid, /1 of 1 rows, \$40\.00, allocated, not metered</);
  assert.doesNotMatch(paid, /\$\/PR over/, "only the model and harness cuts have an evaluation window");
});

test("an empty query result is told apart from an empty window", () => {
  const none = { ...board().table, q: "harness:nope", total: 2, shown: 0 };
  assert.match(show(board({ rows: [], shown_usd: 0, table: none })), /Nothing matches the query\./);
  assert.match(show(board({ rows: [], shown_usd: 0, table: { ...none, total: 0 } })), /Nothing spent in this window\./);
});

test("a click becomes the view keys in the URL and the request", async () => {
  asked = [];
  body = board();
  run("st.tab = 'costs'; st.views.costs = 'q=harness%3Acodex&sort=cost&dir=asc'");
  fire("click", { type: "click", target: target({ cv: "w", cval: "24h" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?q=harness%3Acodex&sort=cost&dir=asc&w=24h", "a window keeps the query and sort");
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&sort=cost&dir=asc&w=24h");
  fire("click", { type: "click", target: target({ cv: "by", cval: "runner" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?q=harness%3Acodex&w=24h&by=runner", "a new cut drops the old cut's sort");
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&by=runner&w=24h");
  fire("click", { type: "click", target: target({ tsort: "cost", tdir: "asc" }) });
  await tick();
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&sort=cost&dir=asc&by=runner&w=24h");
  fire("input", { type: "input", target: { ...target({ tsearch: "" }), value: "-model:opus" } });
  typed();
  await tick();
  assert.equal(asked.at(-1), "/api/costs?q=-model%3Aopus&sort=cost&dir=asc&by=runner&w=24h");
});

test("a failed read says why instead of drawing an empty table", () => {
  run("st.tab = 'costs'");
  Object.assign(cost, { data: null, err: "502 bad gateway" });
  run("cost.render()");
  assert.match(box.innerHTML, /<div class="kb-card err">502 bad gateway<\/div>/);
});

test("the burn section leads the tab: headline, drip with its hold link, pace and a row per source", () => {
  const h = show(board());
  assert.ok(h.indexOf("sec-burn") > h.indexOf("sec-totals"), "burn leads Limits, which follows Spend");
  assert.match(h, /<span class="burn bad">4\.5 pts\/h vs 1\.4 sustainable, 3\.3x OVER, 39 live, carries ~11<\/span>/);
  assert.match(h, /<details class="csec" data-k="burn" id="sec-burn" open>/, "red starts open");
  assert.match(h, /15 started in 1h, 349 in 24h <a class="warn" href="#sessions" title="fleet-assess says HOLD">dispatch held -> Sessions<\/a>/);
  assert.match(h, /at this burn: main [^;]+; if idle: all by /);
  assert.match(h, /<td>bnb<\/td><td>claude<\/td><td class="n">17<\/td><td>.*?<\/td><td class="n">7%<\/td><td class="n">1%<\/td><td class="n">-<\/td><td class="ok">room, 4 points spare<\/td><td class="n warn">1\.97<\/td><td class="n">0\.56<\/td><td>after reset<\/td>/, "an account over its sustainable rate is amber; burn that never gets there is after the reset");
  assert.doesNotMatch(h, /<td class="n warn">0\.45/, "keeps/h is never amber");
  assert.doesNotMatch(h, /points of a weekly limit an hour|the priority its conf declares/, "the terms are the README's (ar-11133)");
});

test("every term hub-core's burn::LEGEND defines, bar the headline's unit, is a column this page prints", () => {
  const src = readFileSync(new URL("../../hub-core/src/burn.rs", dir), "utf8");
  const block = src.slice(src.indexOf("pub const LEGEND"), src.indexOf("];", src.indexOf("pub const LEGEND")));
  const terms = [...block.matchAll(/\(\s*"([^"]+)",\s*"/g)].map((m) => m[1]);
  assert.ok(terms.length > 5, `read ${terms.length} terms`);
  const h = show(board());
  for (const t of terms.filter((t) => t !== "pts/h")) {
    assert.ok(heads(h, "a").includes(t.toLowerCase()), `${t} is not a column`);
  }
});

test("a green burn starts open like every section, and a fold the reader set is kept", () => {
  const ok = board({ burn: burn({ level: "ok", head: "0.5 pts/h vs 1.4 sustainable, 0.4x, 5 live" }) });
  assert.match(show(ok), /<details class="csec" data-k="burn" id="sec-burn" open><summary>/, "green starts open");
  cost.open.burn = false;
  assert.match(show(ok), /<details class="csec" data-k="burn" id="sec-burn"><summary>/, "the reader's fold wins");
  cost.open = {};
});

test("an account claude-acct could not read is named, and no data says so", () => {
  const b = burn({ accounts: [acct("old", { state: "unreadable" }), acct("new", { state: "idle" })] });
  const h = show(board({ burn: b }));
  assert.match(h, /<td>old<\/td><td colspan="16" class="bad">usage unreadable<\/td>/);
  assert.match(h, /<td>new<\/td><td colspan="16" class="muted">no usage read yet<\/td>/);
  const key = show(board({ burn: burn({ accounts: [acct("reserve", { kind: "litellm-key", state: "idle" })] }) }));
  assert.match(key, /<td>reserve<\/td><td colspan="16" class="muted">no usage read yet<\/td>/, "a key reads the same idle note as an account");
  assert.match(show(board({ burn: burn({ accounts: [] }) })), /<div class="panel muted">no data from claude-acct<\/div>/);
});

test("the room column prints claude-acct's verdict: points past the line, the reserve, a stale textfile", () => {
  const room = (o) => ({ ok: false, reasons: ["pace"], headroom: -19.5, text: "no room: pace 20 points past the line", ...o });
  const b = burn({ stale: "stale, claude-acct's textfile is not fresh", accounts: [
    acct("a", { room: room({}) }),
    acct("b", { room: room({ reasons: ["reserve", "five_hour"], headroom: 3, text: "no room: reserve, five hour" }) }),
    acct("c", { state: "stale" }),
    acct("d", { room: null }),
  ] });
  const h = show(board({ burn: b }));
  assert.match(h, /<td class="bad">no room: pace 20 points past the line<\/td>/);
  assert.match(h, /<td class="bad">no room: reserve, five hour<\/td>/);
  assert.match(h, /<td>c<\/td><td colspan="16" class="bad">stale, claude-acct&#39;s textfile is not fresh \(timer claude-acct-usage\)<\/td>/);
  assert.match(h, /<td class="muted">-<\/td>/, "an account with no published verdict shows none, never a derived one");
});

// hub_core::sections::Block as serialized: All PRs, then the rows as printed cells.
const SEC_KEYS = ["section", "prs", "first_try", "reds_per_pr", "gate_min_per_pr", "gate_h", "green_lost", "cost_per_pr", "tokens_per_pr", "work_min_per_pr"];
const sections = (sort = null) => ({
  days: 7, head: "598 PRs in 7d, 52% first try, 145 gate min per PR, 116 greens lost", columns: SEC_KEYS, headers: ["section", "PRs", "first try", "gate reds/PR", "gate min/PR", "gate h", "greens lost", "cost/PR", "tokens/PR", "work min/PR"],
  all: ["All PRs", "598", "52%", "0.98", "145", "1109", "116", "$7.33", "14M", "34"],
  rows: [["Assets/Playground/Tests", "417", "48%", "1.07", "156", "1035", "107", "$6.96", "13M", "36"], ["docs", "472", "45%", "1.13", "163", "1002", "103", "-", "-", "-"]],
  notes: [sh("Cost, tokens and work min cover only the PRs a session claims (339 of 598 in All PRs).")],
  table: { ...board().table, total: 2, shown: 2, columns: SEC_KEYS.map((k) => (k === sort ? col(k, "desc", [k, "asc"]) : col(k, null, [k, "desc"]))) },
});

test("the Sections block starts open with its window, All PRs on top and both caveats", () => {
  const h = show(board({ sections: sections() }));
  assert.match(h, /<details class="csec" data-k="sections" id="sec-sections" open><summary><h2 class="sec">Sections <span class="n">2<\/span><\/h2><\/summary><div data-tbl="s">/, "open, a count on the head");
  assert.match(h, /<div class="tqbar"><input id="costs-sec-q" data-tsearch placeholder="search, or section:agent-web"/, "its own search bar");
  assert.match(h, /<div id="costs-sec-body" class="tbl-body"><div class="panel kb-scroll"><div><b>window<\/b> last 7d<\/div>/, "the window in the body");
  assert.match(h, /<tr class="allrow"><td class="">All PRs<\/td><td class="n">598<\/td><td class="n">52%<\/td><td class="n">0\.98<\/td><td class="n">145<\/td><td class="n">1109<\/td><td class="n">116<\/td>/, "the old headline's PRs, first try, gate min and greens lost are the All PRs row");
  for (const k of ["section", "PRs", "first try", "gate reds/PR", "gate min/PR", "gate h", "greens lost", "cost/PR", "tokens/PR", "work min/PR"]) assert.match(h, new RegExp(`title="sort by ${k.replace("/", "\\/")}"`), `header ${k}`);
  assert.match(h, /data-tbl="s">[\s\S]*data-tsort="prs" data-tdir="desc"/, "its headers sort in its own block, apart from the main table's");
  assert.ok(h.indexOf("All PRs</td>") < h.indexOf("Assets/Playground/Tests</td>"), "All PRs is first");
  assert.ok(h.indexOf("Assets/Playground/Tests</td>") < h.indexOf("docs</td>"), "the server's order is kept");
  assert.match(h, /tr class="allrow"/);
  assert.match(h, /only the PRs a session claims \(339 of 598/);
  assert.match(h, /<td class="n">-<\/td><td class="n">-<\/td><td class="n">-<\/td><\/tr>/, "no claimed session is a dash");
});

test("the spend table and Sections draw the server's page and a pager each, and a page pick asks for it", async () => {
  const paged = (t, shown) => ({ ...t, shown, pager: { page: 1, pages: 2, per: 50 } });
  const d = board({ table: paged(board().table, 52), sections: { ...sections(), table: paged(sections().table, 51) } });
  const h = show(d);
  assert.equal((h.match(/<nav class="tpager"/g) || []).length, 2, "one pager under each table");
  assert.match(h, /rows 1-50 of 52/);
  assert.match(h, /<div id="costs-sec-body" class="tbl-body">[\s\S]*rows 1-50 of 51<\/span><\/nav><\/div><\/div>/, "Sections' pager is in its own block");
  assert.ok(h.includes("gpt-5-codex") && h.includes("opus-5-5"), "every row sent is drawn, the page is the server's");
  asked = [];
  body = d;
  run("st.views.costs = ''");
  const pick = (tbl) => ({ dataset: { tpg: "2" }, closest: (sel) => (sel === "[data-tbl]" ? (tbl ? { dataset: { tbl } } : null) : sel === "[data-tpg]" ? { dataset: { tpg: "2" } } : null) });
  fire("click", { type: "click", target: pick("s") });
  await tick();
  assert.equal(asked.at(-1), "/api/costs?spg=2");
  fire("click", { type: "click", target: pick("") });
  await tick();
  assert.equal(asked.at(-1), "/api/costs?pg=2&spg=2");
});

test("a header click sorts the Sections block both ways without touching the main table", async () => {
  asked = [];
  body = board({ sections: sections() });
  run("st.tab = 'costs'; st.views.costs = 'q=harness%3Acodex&sort=cost'");
  fire("click", { type: "click", target: target({ tsort: "gate_h", tdir: "desc", tbl: "s" }) });
  await tick();
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&sort=cost&ssort=gate_h");
  fire("click", { type: "click", target: target({ tsort: "gate_h", tdir: "asc", tbl: "s" }) });
  await tick();
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&sort=cost&ssort=gate_h&sdir=asc");
  fire("click", { type: "click", target: target({ tsort: "", tdir: "desc", tbl: "s" }) });
  await tick();
  assert.equal(asked.at(-1), "/api/costs?q=harness%3Acodex&sort=cost", "the third click is the default order");
});

test("a poll while a section table's search has focus repaints only that table, so the typing stays", () => {
  const d = board({ sections: sections() });
  show(d);
  box.innerHTML = "whole tab";
  doc.activeElement = { id: "costs-sec-q" };
  run("cost.render()");
  assert.equal(box.innerHTML, "whole tab", "the tab is not redrawn around the search box");
  // negative control: with focus elsewhere the poll redraws the tab
  doc.activeElement = null;
  run("cost.render()");
  assert.match(box.innerHTML, /id="sec-sections"/);
});

// hub_core::service_cpu::Block as serialized: the headline, then one printed row per run and service.
const CPU_KEYS = ["unit", "run", "at", "runs", "cpu_s", "wall_h", "cores", "change"];
const cpu = () => ({
  head: sh("agent-web.service: 0.93 cores at P2 (2026-12-07), 0.10 at P91 (2026-12-21), -89%"), columns: CPU_KEYS, headers: ["service", "run", "at", "runs", "cpu s", "wall h", "cores", "vs base"],
  rows: [["agent-web.service", "P91", "2026-12-21 17:30", "1*", "8640", "24.0", "0.10", "-89%"], ["agent-web.service", "P2", "2026-12-07 11:47", "54", "80564", "-", "0.93", "base"]],
  notes: [sh("razer: no reading before 12-20")],
  table: { ...board().table, total: 2, shown: 2, columns: CPU_KEYS.map((k) => col(k, null, [k, "desc"])) },
});

test("the CPU block draws the headline, its own search and one row per run, and nothing with no run", () => {
  const h = show(board({ cpu: cpu() }));
  assert.match(h, /data-k="cpu" id="sec-cpu"[^>]*><summary><h2 class="sec">Service CPU <span class="n">2<\/span>/, "a count on the head");
  assert.match(h, /<div class="panel">agent-web\.service: 0\.93 cores at P2 \(2026-12-07\), 0\.10 at P91 \(2026-12-21\), -89%<\/div>/);
  assert.match(h, /<input id="costs-cpu-q" data-tsearch placeholder="search, or unit:agent-web"/);
  assert.match(h, /<td class="">agent-web\.service<\/td><td class="">P91<\/td><td class="">2026-12-21 17:30<\/td><td class="n">1\*<\/td>[\s\S]*<td class="n">-89%<\/td>/);
  assert.match(h, /<summary>Notes<\/summary><div class="muted">razer: no reading before 12-20<\/div>/, "a run's note is in the shut Notes fold");
  assert.doesNotMatch(show(board()), /sec-cpu/);
  assert.doesNotMatch(show(board({ cpu: { ...cpu(), rows: [], table: null } })), /sec-cpu/);
});

test("no Sections data draws no block", () => {
  assert.doesNotMatch(show(board()), /sec-sections/);
  assert.doesNotMatch(show(board({ sections: { days: 7, head: "", columns: SEC_KEYS, headers: [], all: [], rows: [], notes: [], table: null } })), /sec-sections/);
});

test("a Sections fold the reader closed stays closed through the repaint a sort click causes", () => {
  run("st.tab = 'costs'");
  Object.assign(cost, { open: {} });
  const d = board({ sections: sections() });
  assert.match(show(d), /id="sec-sections" open/, "starts open");
  box.querySelectorAll = () => [{ dataset: { k: "sections" }, open: false }];
  run("cost.render()");
  assert.doesNotMatch(box.innerHTML, /id="sec-sections" open/, "the reader's fold survives the repaint");
  box.querySelectorAll = () => [{ dataset: { k: "sections" }, open: true }];
  run("cost.render()");
  assert.match(box.innerHTML, /id="sec-sections" open/, "and so does one they opened again");
  box.querySelectorAll = () => [];
});

test("a burn row carries the 5h window, when it resets and the day's dollars", () => {
  const h = show(board({ burn: burn({ accounts: [acct("main", { five_hour: 61.4, five_hour_resets: 1794007200, cost_24h: 12.5 }), acct("alt", { state: "idle" })] }) }));
  assert.deepEqual(heads(h, "a").slice(-4), ["resets", "5h", "5h resets", "$24h"]);
  assert.match(h, /<td class="n">61%<\/td><td>[^<-][^<]*<\/td><td class="n">\$12\.50<\/td><\/tr>/);
  assert.match(h, /<td>alt<\/td><td colspan="16" class="muted">no usage read yet/, "a note row spans every column");
  const none = show(board({ burn: burn({ accounts: [acct("main", {})] }) }));
  assert.match(none, /<td class="n">-<\/td><td>-<\/td><td class="n">-<\/td><\/tr>/, "the control: no figures, no numbers");
});

test("the burn table ends on hub-core's total row, and has none without one", () => {
  const total = { live: 39, burn: 4.52, sustain: 1.37, over: true, run_out: null, cost_24h: 42.5 };
  const h = show(board({ burn: burn({ total }) }));
  assert.match(h, /<tr class="tot"><td><b>total<\/b><\/td><td>-<\/td><td class="n">39<\/td>/);
  assert.match(h, /<td class="n warn">4\.52<\/td><td class="n">1\.37<\/td>/, "over its line is amber");
  assert.match(h, /<td class="n">\$42\.50<\/td><\/tr><\/table>/, "the dollars close the row");
  assert.doesNotMatch(show(board({ burn: burn() })), /class="tot"/, "the control: no total, no row");
});

test("the token and Langfuse folds follow the Spend sections, in the Tokens inner tab", () => {
  run("cost.open = {}");
  const h = show(board({ tokens: tokens({ langfuse: { figures: lfFigures(), why: null } }), sections: null }));
  const at = (id) => h.indexOf(`id="${id}"`);
  assert.ok(at("sec-totals") >= 0 && at("sec-totals") < at("sec-burn") && at("sec-burn") < at("sec-tokens") && at("sec-tokens") < at("sec-langfuse"), "the DOM order is the layout order");
  assert.match(show(board()), /<h2 class="sec warn" id="sec-tokens">Where the tokens go<\/h2><div class="cline warn">no snapshot/);
});

test("a new token snapshot re-reads Costs while it is shown, and not from another tab", async () => {
  asked = [];
  run("st.tab = 'fleet'");
  run("TABS.costs").onEvent({ kind: "costs" });
  await tick();
  assert.equal(asked.length, 0, "the control: not shown, not read");
  run("st.tab = 'costs'");
  run("TABS.costs").onEvent({ kind: "fleet" });
  await tick();
  assert.equal(asked.length, 0, "another tab's event is not Costs'");
  run("TABS.costs").onEvent({ kind: "costs" });
  await tick();
  assert.equal(asked.length, 1);
  assert.match(asked[0], /^\/api\/costs/);
});

test("a Fleet link to a moved section opens Costs at that section", () => {
  const r = ctx.route("#fleet/tokens");
  assert.equal(r.tab, "costs");
  assert.equal(r.section, "tokens");
  assert.equal(ctx.route("#fleet/LANGFUSE").section, "langfuse");
  assert.deepEqual([ctx.route("#fleet/accounts").tab, ctx.route("#fleet/accounts").section], ["costs", "burn"]);
  const runner = ctx.route("#fleet/inbox-triage");
  assert.deepEqual([runner.tab, runner.arg, runner.page, runner.section], ["sessions", "runners", "runners/inbox-triage", undefined], "the control: a runner page opens on Sessions' Runners");
});

// Where the tokens go: hub_core::tokens's sums, open until the reader folds it.
const tokenRow = (name, chars, share, other = false, parts) => ({ name, calls: 141812, chars, share, carried_tokens: 2550000000, ms: 0, timed: 0, other, ...(parts ? { parts } : {}) });
const bashParts = () => ["sed -n", "grep", "cat", "rg", "git show", "ls"].map((n, i) => tokenRow(n, 1000 - i, 0.1)).concat(tokenRow("Other", 5, 0.01, true));
const tokenSplit = (context) => ({ days: 7, partial: 0, context, per_response: 120000, carried_share: 0.15,
  tools: [tokenRow("Bash", 331000000, 0.823, false, bashParts()), tokenRow("Other (22)", 10000000, 0.026, true, [tokenRow("Edit", 9, 0.001, false, [tokenRow("code .rs", 8, 0.001)]), tokenRow("Write", 1, 0)])] });
const tokens = (o = {}) => ({ date: "2026-11-05", generated_at: 1793942659, stale: false, week: tokenSplit(18000000000), day: tokenSplit(3900000000), ...o });
const tsec = (t) => ctx.tokensSection({ tokens: servedTokens(t) });
const lsec = (t) => ctx.langfuseSection({ tokens: servedTokens(t) });
// `opened` is the view's tok key, the open rows' paths.
const tail = (t, opened = "") => { const f = run("cost"); f.open = {}; f.tokWin = "week"; run(`st.views.costs = ${JSON.stringify(opened && "tok=" + encodeURIComponent(opened))}`); return ctx.tokensSection({ tokens: servedTokens(t) }); };

test("the tokens section starts open while fresh, with the week in its body", () => {
  const h = tail(tokens());
  assert.match(h, /<details class="csec" data-k="tokens" id="sec-tokens" open><summary><h2 class="sec">Where the tokens go<\/h2><\/summary><div class="panel"><div class="seg fseg">/);
  assert.match(h, /data-tbl="t"><div id="costs-tok-tiles">/, "the tool rows search and sort under their own keys");
  assert.match(h, /7d: 18\.0B context, [^,]+, tools 15%<\/div>/);
  assert.match(h, /by tool/);
  assert.doesNotMatch(h, /by Bash command/, "the commands table moved into the Bash row");
  assert.match(h, /82\.3%/);
  assert.match(h, /href="#costs\?by=tool&w=7d"/);
});

test("a tool row with parts opens to every one of them, and Other opens to each tool it holds", () => {
  const shut = tail(tokens());
  assert.match(shut, /<tr data-tokpart="Bash" class="tokpart"><td><span class="muted">\+<\/span> Bash<\/td>/);
  assert.doesNotMatch(shut, /sed -n/, "closed, no parts drawn");
  const h = tail(tokens(), "Bash");
  assert.match(h, /data-tokpart="Bash" class="tokpart sel"><td><span class="muted">-<\/span> Bash/);
  for (const n of ["sed -n", "grep", "cat", "rg", "git show", "ls"]) assert.match(h, new RegExp(`padding-left:1\\.5em">${n}<`), `${n} is named`);
  assert.match(h, /padding-left:1\.5em">ls<\/td>.*background:var\(--c-other\)/, "past the four slots, a named row is grey");
  // Keyed "Other", not its label: the count differs between windows and snapshots.
  const nested = tail(tokens(), "Other,Other/Edit");
  assert.match(nested, /data-tokpart="Other\/Edit"/);
  assert.match(nested, /padding-left:3em">code \.rs</);
  assert.doesNotMatch(nested, /data-tokpart="Other\/Write"/, "nothing splits Write, so it does not open");
});

test("a click opens a row into the view's tok key and a second click closes it, the rest of the view kept", () => {
  const f = run("cost");
  tail(tokens());
  f.data = served(board({ tokens: tokens() }));
  run("st.tab = 'costs'; st.views.costs = 'by=tool&tok=Other'");
  const click = (p) => fire("click", { target: { closest: (sel) => (sel === "tr[data-tokpart]" ? { dataset: { tokpart: p } } : null) } });
  click("Bash");
  assert.equal(run("st.views.costs"), "by=tool&tok=Other%2CBash");
  assert.match(box.innerHTML, /data-tokpart="Bash" class="tokpart sel"/, "the click repainted the tab");
  click("Other");
  click("Bash");
  assert.equal(run("st.views.costs"), "by=tool", "nothing open, no key");
});

test("a row shows its wall time and the mean per timed call, and a row with none timed reads -", () => {
  const t = tokens();
  Object.assign(t.week.tools[0], { ms: 9000000, timed: 3000 });
  Object.assign(t.week.tools[1], { ms: 480, timed: 40 });
  const h = tail(t, "Bash");
  assert.match(h, /data-label="time"><button[^>]*>time<\/button><\/th><th class="n" data-role="" data-label="avg">/);
  assert.match(h, /Bash<\/td>.*?<td class="n">2\.5B<\/td><td class="n">2h30m<\/td><td class="n">3\.0s<\/td><\/tr>/);
  assert.match(h, /Other \(22\)<\/td>.*?<td class="n">480ms<\/td><td class="n">12ms<\/td><\/tr>/, "under a second reads in ms, never 0s");
  assert.match(h, />sed -n<\/td>.*?<td class="n">-<\/td><td class="n">-<\/td><\/tr>/, "a snapshot from before the timing");
});

test("a snapshot from before the parts still draws its tool table, with nothing to open", () => {
  const old = tokens();
  old.week.tools = old.week.tools.map(({ parts, ...r }) => r);
  const h = tail(old, "Bash");
  assert.match(h, /<tr><td>Bash<\/td>/);
  assert.doesNotMatch(h, /data-tokpart/);
});

test("a named row takes its chart slot and Other its grey", () => {
  const h = tail(tokens());
  assert.match(h, /background:var\(--c1\)/);
  assert.match(h, /background:var\(--c-other\)/);
  assert.doesNotMatch(h, /background:var\(--c2\)/);
});

test("a stale snapshot opens the section with an amber head, until the human shuts it", () => {
  const h = tail(tokens({ stale: true }));
  assert.match(h, /id="sec-tokens" open>/);
  assert.match(h, /<h2 class="sec warn">Where the tokens go<\/h2><\/summary><div class="cline warn">stale: newest snapshot 2026-11-05<\/div>/);
  run("cost").open.tokens = false;
  assert.doesNotMatch(tsec(tokens({ stale: true })), /id="sec-tokens" open>/);
});

test("no snapshot is an amber head with nothing to open", () => {
  const h = tail(null);
  assert.match(h, /<h2 class="sec warn" id="sec-tokens">Where the tokens go<\/h2><div class="cline warn">no snapshot/);
  assert.doesNotMatch(h, /<details/);
});

test("the window switch picks yesterday, and a partial window says so", () => {
  const f = run("cost");
  tail(tokens());
  f.data = served(board({ tokens: tokens({ day: { ...tokenSplit(3900000000), days: 1, partial: 1 } }) }));
  run("st.tab = 'costs'");
  fire("click", { target: { closest: (sel) => (sel === "[data-tokwin]" ? { dataset: { tokwin: "day" } } : null) } });
  assert.equal(f.tokWin, "day");
  const h = ctx.tokensSection(f.data);
  assert.match(box.innerHTML, /yesterday: 3\.9B context/, "the click repainted the tab");
  assert.match(h, /yesterday: 3\.9B context/);
  assert.match(h, /class="warn">, 1 of 1 partial/);
  f.tokWin = "week";
});

test("a stale day names its date, not yesterday", () => {
  const f = run("cost");
  f.open = {};
  f.tokWin = "day";
  const h = tsec(tokens({ stale: true }));
  assert.match(h, /2026-11-05: 3\.9B context/);
  assert.doesNotMatch(h, /yesterday: /);
  f.tokWin = "week";
});

test("the fold keeps what paint remembered, fresh or stale, under one key", () => {
  const f = run("cost");
  f.open = { tokens: true };
  assert.match(tsec(tokens()), /id="sec-tokens" open>/);
  f.open = { tokens: false };
  assert.doesNotMatch(tsec(tokens()), /id="sec-tokens" open>/);
  assert.doesNotMatch(tsec(tokens({ stale: true })), /id="sec-tokens" open>/, "going stale does not undo the reader's fold");
  assert.match(tsec(tokens({ stale: true })), /data-k="tokens" id="sec-tokens"><summary><h2 class="sec warn">/, "the folded head still wears amber");
  f.open = {};
});

// What Langfuse sees: the newest snapshot's `.langfuse`, open until the reader folds it.
const lfFigures = () => ({
  tools: [{ tool: "Bash", calls: 35243, p50_ms: 99, p95_ms: 17487, total_s: 224341 }],
  tool_executions: 38947, tool_errors: 854, tool_error_share: 0.0219, tool_error_classes: [{ name: "ShellError", n: 781 }], tool_error_line: { role: "note", text: "ShellError 781" },
  gateway_calls: 194, gateway_errors: 26, gateway_error_share: 0.134, gateway_error_classes: [{ name: "invalid_key", n: 16 }], gateway_error_line: { role: "note", text: "invalid_key 16" },
  gateway_cost_usd: 3.59, gateway_tokens: 2271863, gateway_models: [{ model: "claude-sonnet-5.5", calls: 33, errors: 0, cost_usd: 3.45 }], gateway_other_models: 14, truncated: false,
});
const lfTail = (t) => { const f = run("cost"); f.open = {}; return ctx.langfuseSection({ tokens: servedTokens(t) }); };

test("the langfuse section starts open while it reads, with both error shares and the gateway's cost first in its body", () => {
  const h = lfTail(tokens({ langfuse: { figures: lfFigures(), why: null } }));
  assert.match(h, /id="sec-langfuse" open><summary><h2 class="sec">What Langfuse sees<\/h2><\/summary><div class="panel"><div><b>tool errors<\/b> 2%, <b>gateway errors<\/b> 13%, <b>gateway cost<\/b> \$3\.59<\/div>/);
  assert.doesNotMatch(h, /cline warn/, "fresh, no warn line");
});

test("open, it draws the slowest tools, the error classes and the dearest models", () => {
  const f = run("cost");
  f.open = { langfuse: true };
  const h = lsec(tokens({ langfuse: { figures: lfFigures(), why: null } }));
  assert.match(h, /<td><a href="#costs\/tokens\?tok=Bash">Bash<\/a><\/td><td class="n">35,243<\/td><td class="n">99ms<\/td><td class="n">17\.5s<\/td>/, "Bash links to its commands, each with its time");
  assert.match(h, /<details class="cfold" data-k="langfuse-counts"><summary>Errors by class, and the gateway<\/summary>/, "the classes are a closed fold");
  assert.match(h, /854 of 38,947 executions \(ShellError 781\)/);
  assert.match(h, /194 calls, 26 errors \(invalid_key 16\)/);
  assert.match(h, /claude-sonnet-5\.5 \$3\.45, 14 more/);
  f.open = {};
});

test("no figures is an amber head that says why; a stale snapshot is amber too; a fold the reader closed stays closed", () => {
  const none = lfTail(tokens({ langfuse: { figures: null, why: { role: "note", text: "no key (rbw langfuse-api)" } } }));
  assert.match(none, /data-k="langfuse" id="sec-langfuse" open>/);
  assert.match(none, /<h2 class="sec warn">What Langfuse sees<\/h2><\/summary><div class="cline warn">no figures in snapshot 2026-11-05<\/div>/);
  assert.match(none, /no key \(rbw langfuse-api\)/);
  const stale = lfTail(tokens({ stale: true, langfuse: { figures: lfFigures(), why: null } }));
  assert.match(stale, /data-k="langfuse" id="sec-langfuse" open>/);
  assert.match(stale, /<h2 class="sec warn">What Langfuse sees<\/h2><\/summary><div class="cline warn">stale: newest snapshot 2026-11-05<\/div>/);
  const f = run("cost");
  f.open = { langfuse: false };
  assert.match(lsec(tokens({ stale: true, langfuse: { figures: lfFigures(), why: null } })), /data-k="langfuse" id="sec-langfuse"><summary>/);
  f.open = {};
});

test("a snapshot from before the reader has no langfuse key and still draws the amber head", () => {
  assert.match(lfTail(tokens()), /no figures in snapshot/);
  assert.equal(ctx.langfuseSection({ tokens: null }), "");
});

test("the fleet figure is Spend's first tile, and its coverage words sit under the spend table; every % is of the fleet", () => {
  const fleet_cost = { why: null, usd: chip("$849"), cash: chip("$310"), burn: chip("$538"), as_of: 1700000000, stale: false,
    coverage: sh("71% of tokens estimated, in 280 of 458 sessions"),
    unpriced: [sh("32M tokens of claude-sonnet-4-6 in 3 sessions not in the total, no billed sessions")],
    foot: sh("% is of the whole fleet's figure for the day. \"est.\" is priced from tokens at rates fitted to measured sessions.") };
  const h = show(board({ fleet_cost, day: liveDay() }));
  assert.ok(h.indexOf("fleet 24h") < h.indexOf("spend 7d") && h.indexOf("sec-sessions") < h.indexOf("sec-burn"), "the whole figure is the first answer");
  assert.match(h, /<span class="tl">fleet 24h<\/span><span class="tv">about \$849<\/span><\/div>/, "a shared tile, its figure only while fresh");
  assert.match(h, /<div class="muted">71% of tokens estimated, in 280 of 458 sessions/, "the live day carries the coverage words");
  assert.match(h, /not in the total/);
  assert.doesNotMatch(h, /% is of the whole fleet/, "how a figure is made is the README's");
  assert.doesNotMatch(h, /sec-fleet|Who spent the 24h/, "the fleet section is gone: the table is the one place");
  assert.match(show(board({ fleet_cost: { ...fleet_cost, stale: true }, day: liveDay() })), /class="warn">stale, as of /);
  // a snapshot day is not the live figure: no coverage words
  const past = show(board({ fleet_cost, day: { ...liveDay(), day: "2026-11-09", live: false } }));
  assert.doesNotMatch(past, /71% of tokens estimated/);
  // negative control: nothing read says so, never a $0 table
  const none = show(board({ fleet_cost: { why: sh("nothing read: no file") }, day: liveDay() }));
  assert.match(none, /fleet 24h<\/span><span class="tv">-<\/span><span class="ts1"><span class="warn">nothing read: no file/);
});

// hub_core::spend_history::DayView as serialized: the live day grouped by who.
const tot = (name, sessions, cost, share, per_session, est = 0) => ({ name, sessions, cost, share, est, per_session });
const liveDay = (o = {}) => ({
  day: "24h", head: sh("last 24h"), why: null, group: "who", cuts: ["who", "project", "harness", "account", "sessions"], live: true, has_live: true,
  in_group: "", open: null, outside: sh("+$10 not in a session row (helper calls and the gateway)"), more: 0, shown_usd: chip("$0.00"), rows: [], table: null, series: null,
  total: tot("total", 4, 120, 92.3, 30, 25),
  groups: [tot("queue items", 2, 90, 69.2, 45, 30), tot("dream", 1, 10, 7.7, 10)], ...o,
});

test("the spend table opens grouped with the total row on top; a group row opens its sessions, the total row goes back, and a cut regroups", async () => {
  const h = show(board({ day: liveDay() }));
  const t = h.slice(h.indexOf('id="sec-sessions"'), h.indexOf('id="sec-table"'));
  assert.match(t, /<h2 class="sec">Spend table <span class="n">2<\/span><\/h2>/, "a count of the groups");
  assert.doesNotMatch(t, /of the day&#39;s|of the day's|\$130/, "the day's figure is the FLEET 24H tile's alone");
  assert.equal(t.match(/not in a session row/g)?.length, 1, "one line says why the tile and the total row differ");
  assert.match(t, /<div class="muted">\+\$10 not in a session row \(helper calls and the gateway\)<\/div>/);
  assert.equal(t.match(/last 24h/g)?.length, 1, "the switch alone names the day");
  assert.doesNotMatch(show(board({ day: liveDay({ outside: sh("") }) })), /not in a session row/, "no gap, no line");
  assert.match(t, /<div class="seg fseg"><span class="muted">group<\/span><button class="on" data-cv="g" data-cval="who">who<\/button><button class="" data-cv="g" data-cval="project">project<\/button>/);
  assert.match(t, /<button class="on" data-cv="day" data-cval="">last 24h<\/button>/, "the live day is the one on");
  assert.ok(t.indexOf("<td>total</td>") < t.indexOf("<td>queue items</td>"), "the total row is on top");
  assert.match(t, /<tr class="allrow"><td>total<\/td><td class="n">4<\/td><td class="n">\$120<\/td><td class="n">92%<\/td><td class="n">\$30\.00<\/td><td class="n">25%<\/td><\/tr>/);
  assert.match(t, /<tr data-grp="queue items" class=""><td>queue items<\/td>/, "a group row opens it");
  assert.doesNotMatch(t, /data-sid/, "groups, not sessions");
  assert.match(t, /<div data-tbl="gr"><div id="costs-grp-tiles"><\/div><div class="tqbar"><input id="costs-grp-q" data-tsearch/, "the groups search and sort under their own keys");
  assert.doesNotMatch(t, /data-grp=""/, "nowhere to go back to from the groups");
  // an opened group: the total row (back), the group's row, then its sessions
  const srow = (sid, session, cost) => ({ sid, session, who: "queue items", project: "dotfiles", harness: "claude", cost, share: cost, est: 0, days: 2 });
  const open = liveDay({ in_group: "queue items", open: tot("queue items", 2, 90, 69.2, 45, 30), groups: [], rows: [srow("a", "big run", 60), srow("b", "small run", 30)], shown_usd: chip("$90.00"),
    table: { q: "", state: "", sort: "", dir: "desc", total: 2, shown: 2, states: [], columns: ["session", "who", "project", "harness", "cost", "share", "est", "days"].map((k) => col(k)), facets: [] } });
  const o = show(board({ day: open }));
  const ot = o.slice(o.indexOf('id="sec-sessions"'), o.indexOf('id="sec-table"'));
  assert.match(ot, /<tr data-grp="" class="allrow"><td>total<\/td>/, "the total row goes back");
  assert.match(ot, /<tr class="sel"><td>queue items<\/td><td class="n">2<\/td>/, "the opened group's row, with no click of its own");
  assert.ok(ot.indexOf("data-grp=\"\"") < ot.indexOf("big run") && ot.indexOf("big run") < ot.indexOf("small run"), "the sessions follow, as the server ranked them");
  assert.match(ot, /data-tbl="d">[\s\S]*data-tsort="cost"/, "the sessions sort in their own block, on their own keys");
  // the sessions cut keeps the total row on top, with nowhere to go back to
  const bySess = show(board({ day: { ...open, group: "sessions", in_group: "", open: null } }));
  const st = bySess.slice(bySess.indexOf('id="sec-sessions"'), bySess.indexOf('id="sec-table"'));
  assert.match(st, /<tr class="allrow"><td>total<\/td>/);
  assert.ok(st.indexOf("<td>total</td>") < st.indexOf("big run"), "the total row is above the sessions");
  // a priced share that rounds to nothing reads <1%, never 0%
  assert.match(show(board({ day: liveDay({ groups: [tot("tiny", 1, 0.3, 0.2, 0.3)] }) })), /<td>tiny<\/td><td class="n">1<\/td><td class="n">\$0\.30<\/td><td class="n">&lt;1%<\/td>/);
  // clicks write the group and cut keys, and the cut clears the opened group and session
  asked = [];
  body = board({ day: liveDay() });
  run("st.tab = 'costs'; st.views.costs = ''");
  const at = (sel, data) => ({ dataset: data, closest: (q) => (q === sel ? { dataset: data } : null) });
  fire("click", { type: "click", target: at("tr[data-grp]", { grp: "queue items" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?gv=queue+items");
  assert.match(asked.at(-1), /gv=queue\+items/);
  fire("click", { type: "click", target: at("[data-cv]", { cv: "g", cval: "project" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?g=project", "a new cut drops the old cut's opened group");
  fire("click", { type: "click", target: at("tr[data-grp]", { grp: "" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?g=project", "the total row clears the group");
  // a snapshot day offers the way back to the live one
  const past = show(board({ day: liveDay({ day: "2026-11-09", live: false }) }));
  assert.match(past, /<button class="" data-cv="day" data-cval="">last 24h<\/button><button class="on" data-cv="day" data-cval="2026-11-09">2026-11-09<\/button>/);
  // no live file: no live button, only the snapshot
  const only = show(board({ day: liveDay({ day: "2026-11-09", head: sh("2026-11-09"), has_live: false, live: false }) }));
  assert.doesNotMatch(only, /data-cv="day"/);
  assert.match(only, /<span class="muted">day<\/span> 2026-11-09<\/div>/, "with no switch the day is still named");
  // negative control: no day says why
  assert.match(show(board({ day: { day: "", why: sh("no snapshot keeps session rows yet"), head: sh("") } })), /no snapshot keeps session rows yet/);
});

test("spend: the 30-day chart and month bars, period rows with $/session, then the table's sessions with no chips, search or dropdowns", async () => {
  const p = (kind, period, total, days, per_day, per_session, vs_prev, est, landed = "-", per_pr = "-", fleet = "-") => ({ kind, period, total, days, per_day: chip(per_day), per_session: chip(per_session), vs_prev: chip(vs_prev), est: chip(est), landed: chip(landed), per_pr: chip(per_pr), fleet: chip(fleet) });
  const bar = (key, usd, measured, estimated) => ({ key, label: key.slice(5), usd, measured, estimated, tip: sh(usd == null ? `${key}: no figure` : `${key}: $${usd}`) });
  const chart = [bar("2026-11-07", 30, 20, 10), bar("2026-11-08", null, 0, 0), bar("2026-11-09", 100, 60, 40)];
  const history = { why: null, month: "Nov $1,579/day vs Oct $1,102/day (+43%)", last_day: "11-09 $1,312 vs 7d median $1,120 (+17%)",
    rows: [p("year", "2026", "$61,300", 54, "$1,135", "$2.40", "-", "38%"), p("month", "2026-11", "$14,210", 9, "$1,579", "$2.51", "+43%", "21%"),
      p("day", "11-09", "$1,312", 1, "$1,312", "-", "+69%", "21%", "8", "$164", "35%")],
    older: 3, missing: 2, stale: false, note: sh("est. is the share priced from tokens"), chart, months: [bar("2026-11", 130, 80, 50)],
    table: { q: "", state: "", sort: "", dir: "desc", total: 3, shown: 3, states: [], columns: ["period", "total", "days", "per_day", "per_session", "vs_prev", "est", "landed", "per_pr", "fleet"].map((k) => col(k)), facets: [] } };
  const srow = (sid, session, cost) => ({ sid, session, who: "dream", project: "dotfiles", harness: "claude", cost, share: cost, est: 0, days: 2 });
  const day = { ...liveDay({ day: "2026-11-09", live: false, group: "sessions", head: sh("2026-11-09"), outside: sh("+$5 not in a session row"), groups: [], in_group: "" }),
    rows: [srow("c", "big run", 90), srow("b", "shepherd", 5)], shown_usd: chip("$95"),
    table: { q: "", state: "", sort: "", dir: "desc", total: 2, shown: 2, states: [], columns: ["session", "who", "project", "harness", "cost", "share", "est", "days"].map((k) => col(k)), facets: [] },
    series: { sid: "b", session: "shepherd", total: "$15", bars: [bar("2026-11-07", 10, 10, 0), bar("2026-11-08", null, 0, 0), bar("2026-11-09", 5, 5, 0)] } };
  const h = show(board({ history, day }));
  assert.ok(h.indexOf("sec-totals") < h.indexOf("sec-sessions") && h.indexOf("sec-sessions") < h.indexOf("sec-spend") && h.indexOf("sec-spend") < h.indexOf('id="sec-table"'), "the tiles, the spend table, the chart, then the outcomes table");
  assert.match(h, /<details class="csec" data-k="spend" id="sec-spend" open><summary><h2 class="sec">Spend<\/h2><\/summary>/, "open until the reader folds it");
  assert.match(h, /<div><span class="muted">Month<\/span> Nov \$1,579\/day vs Oct \$1,102\/day \(\+43%\)<\/div><div><span class="muted">Last day<\/span> 11-09 \$1,312 vs 7d median \$1,120 \(\+17%\)<\/div>/, "the headline is two facts in the chart's box");
  const days = h.slice(h.indexOf('id="spend-days"'), h.indexOf("By month"));
  assert.match(days, /class="cc sel" data-key="2026-11-09"/, "the picked day is marked");
  assert.match(days, /data-key="2026-11-08" data-tip="2026-11-08: no figure"><div class="cs"><\/div>/, "a day with no figure is an empty column, never a $0 bar");
  assert.match(days, /height:60%;background:var\(--c1\)"><\/i><i style="height:40%;background:var\(--c-other\)/, "billed under estimated");
  assert.match(h, /By month<\/h3>.*data-key="2026-11"/s);
  assert.match(h, /id="sec-sessions" open><summary><h2 class="sec">Spend table <span class="n">2<\/span><\/h2><\/summary>/);
  const sess = h.slice(h.indexOf('id="sec-sessions"'), h.indexOf('id="sec-spend"'));
  assert.doesNotMatch(sess, /of the day&#39;s|of the day's/, "a snapshot day's sum is the total row's alone");
  assert.equal(sess.match(/\+\$5 not in a session row/g)?.length, 1, "one line for what the rows miss");
  assert.doesNotMatch(sess, /spend-dq|data-dq|tfacet|<select/, "no search box, no dropdowns over the sessions");
  assert.match(sess, /<th[^>]*data-label="who"/, "who is a column of the sessions");
  assert.doesNotMatch(sess, /data-label="origin"|data-label="agent"/, "origin and agent are who now");
  assert.ok(h.indexOf("big run") < h.indexOf('<tr data-sid="b"'), "the server's ranking is kept");
  assert.match(h, /<tr data-sid="b" class="sel">/, "the opened session's row is marked");
  assert.match(h, /data-tbl="d">[\s\S]*data-tsort="cost"/, "the day table sorts in its own block, on its own keys");
  assert.match(h, /shepherd <span class="muted">\$15 in the chart's 30 days/);
  assert.ok(h.indexOf("Year, month and day rows") > h.indexOf("big run"), "the spend table comes before the period rows");
  const per = h.slice(h.indexOf('data-tbl="h"'));
  assert.equal(per.match(/data-label="\$\/session"/g)?.length, 1, "one $/session column");
  assert.match(h, /<tr class="allrow"><td>2026-11<\/td><td class="n">\$14,210<\/td><td class="n">9<\/td><td class="n">\$1,579<\/td><td class="n">\$2\.51<\/td><td class="n">\+43%<\/td><td class="n">21%<\/td><td class="n">-<\/td><td class="n">-<\/td><td class="n">-<\/td><\/tr>/);
  assert.match(h, /<tr class=""><td>11-09<\/td>.*?<td class="n">21%<\/td><td class="n">8<\/td><td class="n">\$164<\/td><td class="n">35%<\/td><\/tr>/, "a day row carries its landed items, $ per PR and fleet share");
  for (const label of ["landed", "$/PR", "fleet"]) assert.ok(per.includes(`data-label="${label}"`), `the ${label} column`);
  assert.match(h, /<td>11-09<\/td><td class="n">\$1,312<\/td><td class="n">1<\/td><td class="n">\$1,312<\/td><td class="n">-<\/td>/, "a day with no session rows is -, never $0");
  assert.match(h, /\+3 older/);
  assert.match(h, /2 days in the range have no figure and are not counted/);
  assert.match(show(board({ history: { ...history, stale: true }, day })), /<h2 class="sec warn">Spend<\/h2><\/summary><div class="cline warn">stale: no snapshot for yesterday<\/div>/);
  // a click on a day or a row is the day or sid key in the URL and the request
  asked = [];
  body = board({ history, day });
  run("st.tab = 'costs'; st.views.costs = ''");
  const at = (sel, data) => ({ dataset: data, closest: (q) => (q === sel ? { dataset: data } : null) });
  const dayBar = { dataset: { key: "2026-11-07" }, closest: (q) => (q === "#spend-days" || q.includes("#spend-days [data-key]") ? dayBar : null) };
  fire("click", { type: "click", target: dayBar });
  assert.equal(run("st.section"), "sessions", "a chart click scrolls up to the spend table");
  await tick();
  assert.equal(ctx.history.url, "#costs?day=2026-11-07");
  assert.match(asked.at(-1), /day=2026-11-07/);
  fire("click", { type: "click", target: at("tr[data-sid]", { sid: "c" }) });
  await tick();
  assert.equal(ctx.history.url, "#costs?day=2026-11-07&sid=c");
  fire("click", { type: "click", target: at("tr[data-sid]", { sid: "c" }) });
  await tick();
  assert.doesNotMatch(ctx.history.url, /sid=c/, "the open row again closes it");
  // negative control: no snapshot says so, never a $0 chart
  const none = show(board({ history: { why: sh("no snapshot with a fleet figure yet"), rows: [] } }));
  assert.match(none, /id="sec-spend"><h2 class="sec">Spend<\/h2><div class="panel muted">no snapshot with a fleet figure yet/);
  assert.doesNotMatch(none, /spend-days/);
});

// Inner tabs: the five behaviours of fleet-platform's device-tabs.test.ts, over hub_core::layout's groups.
const innerOn = (arg) => { run(`st.arg = ${JSON.stringify(arg)}; st.section = null`); return show(board()); };
const shown = (h, id) => !new RegExp(`data-in="${id}" hidden`).test(h) && new RegExp(`data-in="${id}"`).test(h);

test("a URL that names an inner tab opens it, and the others stay hidden", () => {
  assert.equal(ctx.route("#costs/tokens").arg, "tokens");
  const h = innerOn("tokens");
  assert.ok(shown(h, "tokens") && !shown(h, "spend") && !shown(h, "limits"));
  assert.match(h, /data-itab="tokens" class="on" aria-selected="true"/);
  assert.match(h, /data-itab="spend" class="" aria-selected="false"/);
});

test("a missing or unknown inner tab opens Spend, and the fleet figure shows on no other inner tab", () => {
  for (const hash of ["#costs", "#costs/nonsense"]) assert.equal(ctx.route(hash).arg, "", hash);
  const fleet = ctx.route("#costs/fleet");
  assert.deepEqual([fleet.arg, fleet.section], ["", undefined], "the retired fleet link opens Spend, which holds the table now");
  run("st.arg = ''; st.section = null");
  const h = show(board({ fleet_cost: { why: null, usd: chip("$9"), cash: chip("$0"), burn: chip("$9"), as_of: 1700000000, stale: false, coverage: sh(""), unpriced: [], foot: sh("") }, day: liveDay() }));
  assert.ok(shown(h, "spend") && !shown(h, "limits") && !shown(h, "tokens"));
  const groupOf = (needle) => { const at = h.indexOf(needle); return h.slice(h.lastIndexOf("data-in=", at), at).match(/data-in="([a-z]+)"/)[1]; };
  assert.equal(groupOf("fleet 24h"), "spend", "the tile is in Spend's group");
  assert.equal(groupOf('id="sec-sessions"'), "spend", "the spend table is in Spend's group");
  // the control: Limits hides Spend's group, and with it every fleet figure
  const lim = innerOn("limits");
  assert.ok(shown(lim, "limits") && !shown(lim, "spend"));
});

test("the strip is the first element of the page, on every inner tab", () => {
  for (const arg of ["", "spend", "tokens"]) assert.match(innerOn(arg), /^<div id="costs-head"><div class="seg fseg istrip kb-scroll" role="tablist">/, arg || "first");
});

test("an old section link opens the inner tab that holds the section, and still scrolls to it", () => {
  const burn = ctx.route("#costs/burn");
  assert.deepEqual([burn.arg, burn.section], ["limits", "burn"]);
  // an inner id that is also a section id (tokens) is the inner tab holding it, with no scroll
  const tok = ctx.route("#costs/TOKENS");
  assert.deepEqual([tok.arg, tok.section], ["tokens", undefined]);
  // the inner tab's old name opens it, at its first section
  const old = ctx.route("#costs/models");
  assert.deepEqual([old.tab, old.arg, old.section], ["costs", "tokens", "tokens"]);
  const moved = ctx.route("#fleet/tokens");
  assert.deepEqual([moved.tab, moved.arg, moved.section], ["costs", "tokens", "tokens"]);
  assert.equal(ctx.route("#fleet/accounts").arg, "limits");
  // an inner id that is also a section id (spend) is the inner tab holding it
  assert.equal(ctx.route("#costs/spend").arg, "spend");
});

test("a count shows beside an inner tab only when above zero", () => {
  const strip = (amber) => { run("st.arg = ''"); return run(`innerStrip("costs", ${JSON.stringify(amber)})`); };
  assert.doesNotMatch(strip([]), /pill/);
  assert.doesNotMatch(run(`innerStrip("costs")`), /pill/);
  const h = strip(["burn", "tokens", "langfuse"]);
  assert.match(h, />Limits <span class="pill warn">1<\/span>/);
  assert.match(h, />Tokens <span class="pill warn">2<\/span>/);
  assert.doesNotMatch(h, />Spend <span/);
});

test("a link can name an inner tab and a section on another one, and the page switches", () => {
  innerOn("limits");
  run("st.tab = 'costs'; st.section = 'langfuse'");
  run("seekSection()");
  assert.equal(run("st.arg"), "tokens", "a section on a hidden inner tab opens its tab first");
  run("st.section = null; st.arg = ''");
});

test("switching an inner tab flips the groups in place, with no repaint", () => {
  const mk = (id) => ({ dataset: { in: id }, hidden: id !== "limits" });
  const groups = ["limits", "spend", "tokens"].map(mk);
  const btn = (id) => ({ dataset: { itab: id }, classList: { toggle() {} }, setAttribute() {}, tabIndex: 0 });
  const board = { querySelectorAll: (q) => (q === "[data-in]" ? groups : q === "[data-itab]" ? ["limits", "spend", "tokens"].map(btn) : []) };
  const prev = doc.getElementById;
  doc.getElementById = (id) => (id === "costs" ? Object.assign(box, board) : prev(id));
  run("st.tab = 'costs'");
  run("innerGo('costs', 'tokens')");
  doc.getElementById = prev;
  assert.deepEqual(groups.map((g) => g.hidden), [true, true, false]);
  assert.equal(run("st.arg"), "tokens");
});

test("a tab button brings back the inner tab that tab last showed; a link without one opens the first", () => {
  run("lastInner.costs = 'tokens'");
  run("setTab('costs')");
  assert.equal(run("st.arg"), "tokens");
  run("setTab('costs', '')");
  assert.equal(run("st.arg"), "", "a link to #costs names no inner tab");
  run("setTab('costs')");
  assert.equal(run("st.arg"), "", "and that is what the button brings back");
  run("setTab('fleet')");
  assert.equal(run("st.arg"), "", "a tab with no inner tabs keeps no memory");
});

test("the Budget inner tab is this month's cash: head, what needs a look, the bills grouped agents, CI, infra, the split", () => {
  const chip = (text) => ({ role: "chip", text });
  const head = (text) => ({ role: "title", text });
  const budget = { why: null, month: "Nov, day 11 of 30", spent: chip("$838"), projected: chip("~$1,304"), caps: chip("$1,445"), partial: [], as_of: 1700000000, stale: false,
    needs: [{ role: "next", text: "github unread: gh: no answer" }],
    groups: [
      { id: "agents", name: head("Agents"), spent: chip("$200"), month: "~$200", bills: [
        { name: "max4", kind: "subscription", cap: chip("$200"), spent: chip("$200"), month: "$200", note: sh("$1,126 list work (6x)"), status: "ok" },
      ] },
      { id: "ci", name: head("CI"), spent: chip("$113"), month: "~$380", bills: [
        { name: "github", kind: "github", cap: chip("-"), spent: chip("-"), month: "-", note: sh("unread, gh: no answer"), status: "unread" },
        { name: "do", kind: "digitalocean", cap: chip("$100"), spent: chip("$150"), month: "$150", note: sh("over"), status: "over" },
        { name: "aws", kind: "aws", cap: chip("$600"), spent: chip("$113"), month: "$380", note: sh("AWS's own forecast"), status: "ok" },
      ] },
    ],
    by_lane: [sh("Agents: queue $175"), sh("CI: ci $141")],
    by_project: [{ name: "unity-core-playground", usd: chip("$334") }, { name: "unattributed", usd: chip("$91") }],
    foot: sh("Cash: what we pay, not list price.") };
  assert.equal(ctx.route("#costs/budget").arg, "budget", "the Infra Cloud card's link lands here");
  run("st.arg = 'budget'; st.section = null");
  const h = show(board({ budget }));
  assert.ok(shown(h, "budget") && !shown(h, "limits"));
  const b = h.slice(h.indexOf('id="sec-budget"'));
  assert.match(b, /^id="sec-budget">Budget<\/h2><div class="panel"><div><b>So far<\/b> \$838, <b>by month end<\/b> ~\$1,304, <b>month<\/b> Nov, day 11 of 30, <b>caps<\/b> \$1,445, <b>as of<\/b> /);
  assert.ok(b.indexOf("Needs a look 1") < b.indexOf("<table"), "what needs a look leads the bills");
  assert.match(b, /<tr><td class="warn">github<\/td>/, "a bill off ok is amber");
  assert.match(b, /<tr><td class="warn">do<\/td><td class="muted">CI<\/td><td class="muted">digitalocean<\/td><td class="n">\$100<\/td><td class="n warn">\$150<\/td>/, "a bill over its cap is amber");
  assert.doesNotMatch(b, /lazer/, "a bill someone else pays is a Limits row, not a Budget bill");
  assert.match(b, /<tr><td class="">max4<\/td>.*<td class="n ">\$200<\/td>/, "an ok bill is not amber");
  assert.match(b, /<b>By project<\/b> unity-core-playground \$334, unattributed \$91/);
  assert.match(b, /<b>By group<\/b> Agents \$200 so far, ~\$200 by month end; CI \$113 so far, ~\$380 by month end/, "each group's cash leads the bills");
  assert.match(b, /<td class="">max4<\/td><td class="muted">Agents<\/td>/, "each bill names its group");
  assert.match(b, /<div data-tbl="b"><div id="costs-bill-tiles">/, "the bills search and filter under their own keys");
  assert.match(b, /<b>By lane<\/b> Agents: queue \$175, CI: ci \$141/);
  assert.match(b, /<tr><th data-role="" data-label="bill">/, "the bill leads the header");
  assert.doesNotMatch(b, /of \$\d[\d,]*\/mo/, "no list price shown as a share of a fee");
  assert.match(show(board({ budget: { ...budget, stale: true } })), /<h2 class="sec warn" id="sec-budget">Budget<\/h2><div class="cline warn">stale, as of /);
  // negative control: no file says so, never a $0 table
  const none = show(board({ budget: { why: sh("no budget file: the fleet-budget runner has not run") } }));
  assert.match(none, /<h2 class="sec warn" id="sec-budget">Budget<\/h2><div class="panel"><span class="warn">no budget file/);
  run("st.arg = ''");
});

test("every Costs section is drawn in the layout's order, so each inner tab's group reads top to bottom", () => {
  run("st.arg = ''; st.section = null; cost.open = {}");
  const fleet_cost = { why: null, usd: chip("$9"), cash: chip("$0"), burn: chip("$9"), as_of: 1700000000, stale: false, coverage: sh(""), unpriced: [], foot: sh("") };
  const h = show(board({ fleet_cost, day: liveDay(), tokens: tokens({ langfuse: { figures: lfFigures(), why: null } }) }));
  const order = JSON.parse(run("JSON.stringify(INNER_TABS.costs.tabs.flatMap((t) => t[2]))"));
  const drawn = order.filter((id) => h.includes(`id="sec-${id}"`));
  assert.ok(drawn.length >= 6, `most sections drawn: ${drawn}`);
  const at = drawn.map((id) => h.indexOf(`id="sec-${id}"`));
  assert.deepEqual(at, [...at].sort((a, b) => a - b), `DOM order ${drawn} at ${at}`);
});

test("Allowance draws what is in force and what it lets through, and links to Settings for the change", () => {
  run("st.arg = ''; cost.open = {}");
  const h = show(board());
  assert.ok(h.indexOf("sec-burn") >= 0 && h.indexOf("sec-allowance") > h.indexOf("sec-burn"), "burn, then allowance");
  assert.match(h, /400% \(window to Tue 22:00\), default 200%/);
  assert.match(h, /<span class="burn warn">4\.52\/h now<\/span> against 1\.37\/h sustainable and 5\.50\/h allowed, 3 spare sessions/, "over sustainable and within the allowance is amber");
  assert.match(show(board({ pace: pace({ allowance: { ...pace().allowance, level: "bad" } }) })), /<span class="burn bad">4\.52\/h now/, "the view's verdict hues the figure, as the hub's does");
  assert.match(show(board({ pace: pace({ allowance: { ...pace().allowance, lagging: true } }) })), /<span class="warn">figures from [^<]*, before this allowance<\/span>/, "a figure from before the change says so");
  const again = show(board());
  assert.match(again, /<div class="muted fold">figures from [^<]*, change it in <a /);
  assert.match(again, /<a href="#settings">Settings<\/a>/, "the edit lives on Settings");
});

test("Costs no longer holds the pace config table, the schedule or the form: those are Settings'", () => {
  const h = show(board());
  assert.doesNotMatch(h, /sec-pace|Pace config|pace-set|data-pace-end|pace-value|data-sk=/);
  assert.equal(run("typeof paceAct"), "undefined");
  assert.deepEqual(JSON.parse(run("JSON.stringify(INNER_TABS.costs.tabs.find((t) => t[0] === 'limits')[2])")), ["burn", "allowance", "consumers", "cpu"]);
});

test("an unreadable pace config says why in the allowance, and an old server's board draws none", () => {
  const h = show(board({ pace: { error: sh("settings: cannot read the settings registry"), allowance: null } }));
  assert.match(h, /id="sec-allowance">Allowance<\/h2><div class="kb-card err">settings: cannot read the settings registry/);
  const old = show(board({ pace: undefined }));
  assert.doesNotMatch(old, /sec-allowance/);
  show(board());
});

test("an overrides change refreshes Costs' allowance line, and another tab's does not", async () => {
  run("st.tab = 'costs'");
  asked.length = 0;
  run("TABS.costs.onEvent({ kind: 'settings' })");
  await tick(); await tick();
  assert.ok(asked.some((u) => u.startsWith("/api/costs")), `asked ${asked}`);
  asked.length = 0;
  run("st.tab = 'flow'");
  run("TABS.costs.onEvent({ kind: 'settings' })");
  await tick(); await tick();
  assert.deepEqual(asked, []);
  run("st.tab = 'costs'");
});
