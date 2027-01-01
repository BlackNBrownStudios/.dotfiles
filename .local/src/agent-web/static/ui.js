"use strict";
// What every tab shares: fetch helpers, the formatters and the keep-your-place render. When a tab
// reads is query.js's (queryTab). Loaded first; app.js and the tab files (static/*.js) only use
// these, never each other's copies.

const $ = (id) => document.getElementById(id);
// The renderers every kblab site shares are web-kit's (kb-ui.js, loaded before this file): the
// escaper, section head, fold, error block, clamped cells and record list.
const { esc, secHead, pageHead, fold, errPanel, clamp2, clamp1, rec2, tblRec, dialogButton, dialogMount, dialogOpen, dialogClose, dialogSay } = kbUi;
// The empty-state words, hub_core::reading's NOT_READ and NO_DATA; its guard test keeps them equal.
const NOT_READ = "not read", NO_DATA = "no data";
// How long the toast of a click stays, in ms (Settings' switches, Flow's stage switches): a UI timer, there is no event to end it.
const TOAST_MS = 10e3;
// A display::Shown's uncut words; an absent one is empty. Every tab draws a Shown through this one.
const shownFull = (x) => (x ? x.full || x.text : "");

// hub_core::links::WEB_KINDS: the address of each kind a page links to without a server round trip,
// `{}` where its id goes and `{/}` where a slash in it stays one. Written by agent-web's
// `the_mirrored_declarations_are_what_hub_core_writes` (AGENT_WEB_REGEN=1 rewrites it).
const LINK_KINDS = { "tab": "#{}", "section": "#{/}", "project": "#projects/{}", "queue": "#flow/{}", "row": "#projects/rows/{}", "session": "#sessions/sessions/{}", "runner": "#sessions/runners/{}", "pool": "#infra/pools/{}", "app": "#releases/apps/{}", "note": "#daily/{/}", "cost_by": "#costs?by={}", "skill_cost": "#costs?by=skill&q={}", "project_releases": "#releases?q=project:{}", "project_alerts": "#alerts?q=project:{}" };
// hub_core::home::Level::word by tone, in lower case: the word a health pill or chip says (Infra's overall pill,
// its red CI chip, Alerts' health chips). Written by the same test as LINK_KINDS.
const TONE_WORD = { "ok": "ok", "warn": "warn", "bad": "red", "neutral": NO_DATA };
// hub_core::vocab::TILES in lower case: a KPI tile's label by key, which `.kb-tile .tl` uppercases
// (ui.md rule 6); a page types none (text.test.mjs). Written by the same test as LINK_KINDS.
const TILE_WORD = { "started": "started", "reaped": "reaped", "filled": "filled", "agree": "agree", "disagree": "disagree", "deferred": "deferred", "pending": "pending", "unscored": "unscored", "state": "state", "next": "next", "runs_14d": "runs 14d", "calls_24h": "calls 24h", "ci_runs": "ci runs", "failed_main": "failed on main", "failed_branch": "failed on branches", "cancelled": "cancelled", "local_gates": "local gates", "merged": "merged", "open": "open", "waiting": "waiting", "sessions": "sessions", "spend": "spend", "fleet_24h": "fleet 24h", "lazer_direct": "lazer direct", "tests": "tests", "all": "all", "stuck": "stuck", "moved": "moved to archive", "gate": "gate", "filer": "filer", "kinds": "kinds", "tripped": "tripped", "releases": "releases", "checks": "checks", "alerts": "alerts", "merged_today": "merged today", "ideas": "ideas", "briefs": "briefs", "plans": "plans", "epics": "epics", "rows": "rows", "landed": "landed", "verified": "verified", "next_stage": "next stage", "cadence": "cadence", "measured": "measured", "due": "due", "committed": "committed", "delivered": "delivered", "carried": "carried", "dropped": "dropped", "interrupts": "interrupts" };
// A record's address (rule 8), as Link::href draws it: `hrefTo("runner", name)`. No page spells a
// `#tab/...` string for a record; tests/agent-web/links.test.mjs fails on one.
const hrefTo = (kind, id) => {
  const slot = LINK_KINDS[kind];
  if (!slot) throw new Error(`no link kind ${kind}`);
  const nested = slot.includes("{/}");
  const seg = nested ? String(id).split("/").map(encodeURIComponent).join("/") : encodeURIComponent(id);
  return slot.replace(nested ? "{/}" : "{}", () => seg);
};
// A board row's id, `<code>-<n>` (`ar-6518`): what a page may link as a task when the field
// can hold other words too (a sheet need's id, an item's hold).
const ROW_ID = /^[a-z][a-z0-9]*-[0-9]+$/;
// An address with search words added: `?` when it has none yet, `&` after one. `view` is a query
// string, a URLSearchParams or empty, for the page that keeps its tab's view when it opens another.
const withQuery = (href, view) => {
  const q = String(view || "");
  return q ? href + (href.includes("?") ? "&" : "?") + q : href;
};

// The answer to one request. A fetch that got none (agent-web restarting or down, the network
// gone) says that, never the browser's bare "NetworkError"; an abort stays an abort.
async function reach(path, opts) {
  try {
    return await fetch(path, Object.assign({ credentials: "same-origin" }, opts));
  } catch (e) {
    if (e && e.name === "AbortError") throw e;
    console.warn(path, e);
    throw new Error(`agent-web did not answer ${path.split("?")[0]} (${(e && e.message) || e}). It may be restarting: retry in a few seconds.`);
  }
}
// One open of a tab or inner tab, to the tab-open counter (src/tab_hits.rs, README "Tab opens").
// Not a query(): it is read by no tab and must not be cached or deduped as one. A lost hit costs
// one count, so it is sent once, unawaited, and its answer ignored. A driven browser (agent-web-shot,
// the deploy check, Playwright) says so in navigator.webdriver and is not counted: the file counts
// what a person opens. Only the page can tell; such a browser's requests look like anyone's.
function countOpen(tab, inner) {
  if (globalThis.navigator?.webdriver) return;
  reach(`/api/tab-hit?tab=${encodeURIComponent(tab)}&inner=${encodeURIComponent(inner)}`, { cache: "no-store" }).catch(() => {});
}

// How a sheet row closes (`notes ptask done` or `drop`), shared by the board's form and Home's sheet
// cards: each verb's kinds with their labels, what an empty field is told, and the row a write names.
const CLOSE_HOW = { done: [["proof", "proof"], ["unverified", "unverified, because"]], drop: [["why", "why"], ["dup", "duplicate of id"]] };
const CLOSE_NEED = { proof: "Give the proof (pr:N or a URL).", unverified: "Say why it is unverified.", why: "Say why it is dropped.", dup: "Give the id of the row it duplicates." };
const rowTarget = (r) => ({ profile: r.profile, project: r.project, owner: r.owner, raw: r.raw });

// Whether the shown tab has drawn: #main carries data-drawn="<tab>" once the stream is open (its
// reads, the sessions and asks, have started) and every path read since the tab was shown has
// answered at least once, and the frame after the last answer asked for no new one: all the tab
// asked for has painted (a placeholder shows only until its first answer). agent-web-shot waits
// on it. A refetch of a path answered since (a timed or pushed re-read) does not count: on a busy
// fleet those overlap and would hold the mark off forever. A first read takes it off; setTab
// (drawnReset) takes it off and forgets what was heard, and the stream's open checks again.
const drawnWait = new Set(), drawnHeard = new Set();
// Tabs with a redraw due in the next frame (query.js queryTab): the mark waits for its paint.
const drawnFrames = new Set();
let drawnGone = false; // signed out: the page is reloading to sign in, and never draws
function drawnCheck() {
  if (typeof requestAnimationFrame !== "function") return; // a test's vm context without frames
  // The frame comes after every microtask, so a read chained on the last one (`await api(a);
  // await api(b)`) has started by then and holds the mark off.
  // drawnAt is the page's own clock (performance.now) at that frame, so agent-web-shot --time reads
  // when the tab drew, not when its timer next looked.
  requestAnimationFrame(() => {
    if (drawnWait.size || drawnFrames.size || !conn.open || drawnGone) return;
    const m = $("main");
    if (m.dataset.drawn !== st.tab) m.dataset.drawnAt = Math.round(performance.now());
    m.dataset.drawn = st.tab;
  });
}
function drawnReset() { drawnHeard.clear(); delete $("main").dataset.drawn; delete $("main").dataset.drawnAt; }

async function api(path, opts) {
  if (!drawnHeard.has(path)) { drawnWait.add(path); delete $("main").dataset.drawn; }
  try { return await apiRead(path, opts); }
  finally { drawnHeard.add(path); if (drawnWait.delete(path) && !drawnWait.size) drawnCheck(); }
}
async function apiRead(path, opts) {
  const r = await reach(path, opts);
  if (r.status === 401) signedOut();
  if (!r.ok) throw await refusal(path, r, "read");
  const v = await answerOf(r);
  if (v && typeof v === "object" && r.headers.get("x-before-write") === "1") READ_BEFORE_WRITE.add(v);
  return v;
}
// Answers a server cache kept from before a write it made (`x-before-write`, cache.rs `stamped`):
// the patch of a settled write stays on top of them (query.js queryPinned). Only an object answer
// can be marked; every key a write patches holds one.
const READ_BEFORE_WRITE = new WeakSet();
function signedOut() { drawnGone = true; location.reload(); throw new Error("Signed out. Reloading to sign in again."); }
const answerOf = async (r) => (r.status === 204 ? null : (r.headers.get("content-type") || "").includes("json") ? r.json() : r.text());
// What failed first, then the server's own words, then what to do (comms-standard, UI text).
async function refusal(path, r, verb) {
  const what = path.replace(/^\/api\//, "").split(/[/?]/)[0] || "the page";
  const said = ((await r.text()) || r.statusText).trim().slice(0, 300);
  const words = `Could not ${verb} ${what} (HTTP ${r.status})${said ? ": " + said : ""}. Retry, or check the agent-web log.`;
  return Object.assign(new Error(words), { status: r.status });
}

// An action row's required params the write leaves blank, from the table's own rows (actbar.js
// abRow, the one copy of them): the words the server would answer with, said before any request
// goes, so no page needs its own list of what a row requires. "" when none is missing, or the
// rows are not read yet (the server still refuses then).
function missingParams(name, params) {
  const row = typeof abRow === "function" ? abRow(name) : null;
  const blank = row ? (row.params ?? []).filter((p) => p.required && String(params?.[p.name] ?? "") === "").map((p) => p.name) : [];
  return blank.length ? `${row.label} needs ${blank.join(" and ")}.` : "";
}

// The one write layer, TanStack Query's useMutation in plain JS: every POST, PUT and DELETE in
// static/ goes through mutate (text.test.mjs refuses one anywhere else). o:
//   action       an action-table row (POST /api/action/<name>, hub_core::action_table), or
//   route        a write route ("/api/focus"), sent as o.method (POST unless named)
//   params       the body (an action row's required params left blank are refused here, with no
//                request: missingParams), or an async fn giving it for a write that reads first (Home's sheet
//                close reads its row): the control is pending through that read, and a throw in
//                it is the write's failure; such a write is told apart from another only by pending,
//                so one with no pending is refused
//   ask          the row's confirm: a prompt, [first, second] for a row that asks twice, or true
//                when the page already asked (a two-click card), which sends the confirm unasked
//   pending      the id of the control the write runs from, drawn with pendingAttrs(id): every
//                control drawn with it is disabled and aria-busy="true" in the click itself, and
//                a redraw while the write runs draws it so again, until the write settles
//   patch        { key: fn(copy) }: the new answer of a kept key, shown at once (queryPatch), on
//                top of every answer that lands on the key until a read the server answered from
//                after the write lands, and put back on a failure
//   into         { key: fn(copy, answer) }: the changed record the server answered, written into
//                the kept key and held as a settled patch is (queryHold); a fn that returns
//                undefined leaves the key as it is
//   after        fn(answer) awaited on success before the control is freed, TanStack's onSuccess
//                returning its refetch: a write whose row the re-read removes (Home's Accept)
//                stays pending until that read lands, so no second click reaches the old row; a
//                throw in it is reported, never told as a failed write
//   invalidates  the keys marked stale once it answers (queryStale): each tab showing one reads
//                it again, and nothing else is read
//   say          fn(words): where a failure is told; without one, the page's write toast says it
//   repeat       each call is sent, the same one in flight or not (a keystroke sent twice)
//   throws       a failure is thrown to the caller instead of said, for a caller whose try/catch
//                already tells it (the patches are still put back first)
//   base         a write over a hash (`notes put --base`): a 409 answers { stale: true, doc } with
//                the doc as it is now, any other answer { stale: false, doc }
// A failure, a refusal most often (a row that moved under kept data), puts every patch back, says
// why, and marks the invalidates stale too, so the key is read as it really is. The same write
// while one is in flight (a double click), or any write from a control still pending, sends
// nothing. Resolves the answer ({} when the server sent none), or null: a prompt said no, the same
// write in flight, or a failure (said). With o.throws, the same write in flight and a failure are
// thrown instead.
const MUTATING = new Set(), MUTATE_PENDING = new Set();
async function mutate(o) {
  const path = o.action ? `/api/action/${encodeURIComponent(o.action)}` : o.route, method = o.method || "POST";
  const id = o.pending || null, one = o.repeat || typeof o.params === "function" ? null : `${method} ${path} ${JSON.stringify(o.params ?? null)}`;
  if (typeof o.params === "function" && !id) throw new Error(`mutate ${path}: a write that reads first needs a pending id`);
  if ((one && MUTATING.has(one)) || (id && MUTATE_PENDING.has(id))) {
    if (o.throws) throw new Error("The same write is still running; try again when it answers.");
    return null;
  }
  // A plain body is checked before any confirm is asked: no one confirms a write that cannot go.
  const lacks = o.action && typeof o.params !== "function" && missingParams(o.action, o.params);
  if (lacks) { if (o.throws) throw new Error(lacks); (o.say || mutateToast)(lacks); return null; }
  const asks = o.ask == null || o.ask === true ? [] : [].concat(o.ask);
  for (const q of asks) if (!confirm(q)) return null;
  if (one) MUTATING.add(one);
  if (id) { MUTATE_PENDING.add(id); mutateMark(id, true); }
  // The control is freed before anything redraws from the answer, so that redraw draws it free.
  const settled = () => { MUTATING.delete(one); if (id && MUTATE_PENDING.delete(id)) mutateMark(id, false); };
  const pins = [];
  try {
    mutatePatch(o.patch, pins);
    const params = typeof o.params === "function" ? await o.params() : o.params;
    const need = o.action && typeof o.params === "function" && missingParams(o.action, params);
    if (need) throw new Error(need);
    const body = o.action && (asks.length || o.ask === true) ? { ...params, confirm: true } : params;
    const r = await reach(path, { method, headers: { "content-type": "application/json" }, body: JSON.stringify(body ?? {}) });
    if (r.status === 401) signedOut();
    const based = o.base && (r.ok || r.status === 409);
    if (!r.ok && !based) throw await refusal(path, r, "send to");
    const v = based ? { stale: r.status === 409, doc: await r.json() } : (await answerOf(r)) ?? {};
    if (o.after) try { await o.after(v); } catch (e) { (globalThis.reportError || console.error)(e); }
    settled();
    for (const p of pins) p.settle();
    if (!based) mutateInto(o.into, v);
    return v;
  } catch (e) {
    settled();
    for (const p of pins.reverse()) p.undo();
    if (o.throws) throw e;
    (o.say || mutateToast)((e && e.message) || String(e));
    return null;
  } finally {
    mutateStale(o.invalidates);
  }
}
// The patches, each pinned until a read from after the write lands: a kept key at the path it
// was read at (a key with nothing held has nothing to patch). Each pin goes into `pins` as its
// patch lands, so a patch that throws still has the earlier ones put back.
function mutatePatch(patch, pins) {
  for (const [k, fn] of Object.entries(patch || {})) {
    const p = queryPeek(k);
    if (p && p.data !== undefined) pins.push(queryPatch(p.path, (d) => { const n = fn(d); return n === undefined ? d : n; }));
  }
}
// The server's record into each kept key (queryHold), built on its base so the patches of writes
// still in flight go on top once, and held over the answers the server read before the write. The
// write is done by now: a fn that throws on an odd answer is reported and the key left to its
// invalidate, never told as a failed write.
function mutateInto(into, v) {
  for (const [k, fn] of Object.entries(into || {})) {
    try {
      const p = queryPeek(k);
      if (p && p.base !== undefined && fn(JSON.parse(JSON.stringify(p.base)), v) !== undefined) queryHold(p.path, (d) => fn(d, v) ?? d);
    } catch (e) { (globalThis.reportError || console.error)(e); }
  }
}
function mutateStale(inv) {
  const keys = [].concat(inv || []);
  if (keys.length) queryStale(keys);
}
// A control a write may run from, as attributes for its HTML: data-pending names it (mutate's
// o.pending), and while a write from it runs it is drawn disabled and aria-busy, which app.css
// spins. A draw reads it each time, so a redraw mid-write keeps the mark. o.lock names a group
// (an id prefix, as mutating takes it) whose writes disable it too, unspun: one write at a time
// over a whole panel, only the clicked control spinning. o.off disables it for its own reason,
// drawn as data-off so the mark a write leaves on it keeps it disabled.
// Every per-tab busy flag lives here: text.test.mjs refuses one, or an aria-busy, anywhere else.
// mutating(key) is true while a write whose pending id is key, or under it (key + ":..."), runs:
// TanStack's useIsMutating, whose keys match by prefix the same way.
const mutating = (key) => { for (const id of MUTATE_PENDING) if (id === key || id.startsWith(key + ":")) return true; return false; };
const pendingAttrs = (id, o = {}) => ` data-pending="${esc(id)}"${o.lock ? ` data-lock="${esc(o.lock)}"` : ""}${o.off ? " data-off" : ""}` +
  (MUTATE_PENDING.has(id) ? ' disabled aria-busy="true"' : o.off || (o.lock && mutating(o.lock)) ? " disabled" : "");
// The controls drawn with id on the page now, and those locked by a group it is under, marked in
// the click and freed when the write settles (a redraw between draws them through pendingAttrs);
// one off for its own reason (data-off) stays disabled when freed.
function mutateMark(id, on) {
  for (const b of document.querySelectorAll ? document.querySelectorAll("[data-pending]") : []) {
    const lock = b.dataset.lock, off = "off" in b.dataset;
    if (b.dataset.pending === id) {
      b.disabled = on || off;
      if (on) b.setAttribute("aria-busy", "true"); else b.removeAttribute("aria-busy");
    } else if (lock && (id === lock || id.startsWith(lock + ":"))) b.disabled = on || off;
  }
}
// A failure no tab says itself: a toast at the foot of the page until dismissed or the next one.
function mutateToast(words) {
  let el = $("mutate-say");
  if (!el && document.body) {
    el = document.createElement("div");
    el.id = "mutate-say"; el.className = "toast mutate-say"; el.setAttribute("role", "alert");
    el.addEventListener("click", (e) => { if (e.target.closest("[data-mutate-x]")) el.hidden = true; });
    document.body.append(el);
  }
  if (!el) return;
  el.innerHTML = `<span>${esc(words)}</span> <button class="btn sm" data-mutate-x>Dismiss</button>`;
  el.hidden = false;
}

// Epoch milliseconds as HH:MM local time.
const clock = (ms) => { const d = new Date(ms); return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`; };
// When a tab's data was read (epoch seconds), as a quiet line at its foot: a time is not a count,
// so it is never a tile (dashboards.md). `more` is trusted HTML.
const readLine = (at, more = "") => `<div class="muted fold">Read ${at ? clock(at * 1e3) : "-"}${more ? `, ${more}` : ""}.</div>`;
// A hub level (a row's tone, hub_core::vocab::Level) as the class of hued text that is not a state word
// (a note, a sentence line, a number, a time): "bad", "warn", "neutral" (a legacy release, grey) as
// muted, "" for the rest. A state word is statePill, never a levelClass cell (ui.md rule 4, look.test.mjs).
const levelClass = (level) => (level === "bad" ? "bad" : level === "warn" ? "warn" : level === "neutral" ? "muted" : "");
// A row's tone as the class of a chip, tile, bar run or banner, which wears green for ok and stays
// plain for neutral (no data).
const toneClass = (tone) => (tone === "ok" || tone === "warn" || tone === "bad" ? tone : "");

// A time (epoch seconds, or an ISO string) as HH:MM today, with its weekday within six days,
// and with its MM-DD past that, where a weekday would name the wrong week.
function when(t) {
  if (!t) return "-";
  const d = new Date(typeof t === "number" ? t * 1e3 : t);
  if (isNaN(d)) return esc(t);
  if (d.toDateString() === new Date().toDateString()) return clock(d.getTime());
  const pad = (n) => String(n).padStart(2, "0");
  return Math.abs(d - Date.now()) < 6 * 86400e3
    ? `${d.toLocaleDateString([], { weekday: "short" })} ${clock(d.getTime())}`
    : `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${clock(d.getTime())}`;
}
// One labelled line of a record's page, and a hub_core page Part (session_page, machine_page)
// drawn as one: its link opens in place, or a URL outside the hub in a new tab.
const pageRow = (label, html, warn) => `<div class="pgrow"><span class="pgk">${esc(label)}</span><span class="pgv${warn ? " capwarn" : ""}">${html}</span></div>`;
function pagePart(p) {
  const out = p.link && !p.link.startsWith("#") ? ' target="_blank" rel="noopener"' : "";
  const text = esc(shownFull(p.text));
  return pageRow(p.label, p.link ? `<a href="${esc(p.link)}"${out}>${text}</a>` : text, p.warn);
}
// A time (epoch seconds, or an ISO string) as epoch milliseconds, NaN when it is neither.
const tms = (t) => new Date(typeof t === "number" ? t * 1e3 : t).getTime();
// A time as HH:MM today, "Tue 3 Nov HH:MM" on another day.
function stamp(t) {
  const m = tms(t);
  if (!t || isNaN(m)) return t ? esc(t) : "-";
  const d = new Date(m);
  if (d.toDateString() === new Date().toDateString()) return clock(m);
  return `${d.toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" })} ${clock(m)}`;
}
// Minutes as an age: dur, and past two days "2.8d". Every number below reads as agent_core::fmt
// does (`age_min`, `dur_min`, `dur_secs`, `tokens`, `usd`): tests/agent-web/fmt.test.mjs holds each
// to agent-core's fmt-vectors.json, the file fmt.rs is tested against.
// n to d decimals as Rust's `{:.d}` writes it: an exact tie goes to the even digit (2500 -> "2k"), where toFixed and Math.round go up.
function fixed(n, d) {
  const full = n.toFixed(d + 30);
  const cut = full.slice(0, -30).replace(/\.$/, "");
  return /^50*$/.test(full.slice(-30)) && Number(cut.slice(-1)) % 2 === 0 ? cut : n.toFixed(d);
}
function ageMin(min) {
  if (min == null || isNaN(min)) return "";
  min = Math.max(0, min);
  return min >= 2880 ? `${fixed(min / 1440, 1)}d` : dur(min);
}
// How long ago a time was, as ageMin words.
const ago = (t) => ageMin((Date.now() - tms(t)) / 60000);
// How long since a time, exact: the dur words.
const waited = (t) => dur(Math.max(0, Date.now() - tms(t)) / 60000);
// Seconds as "45s", "36m", "2h28m", "3d4h"; "-" for none.
function durSecs(s) {
  if (!isFinite(s) || s < 0) return "-";
  s = Math.trunc(s);
  if (s < 60) return `${s}s`;
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}m`;
  return `${Math.floor(s / 86400)}d${Math.floor((s % 86400) / 3600)}h`;
}
// Minutes as durSecs; "-" for none.
function dur(min) {
  if (min == null || isNaN(min)) return "-";
  min = Math.round(min);
  return min < 60 ? `${Math.max(0, min)}m` : durSecs(min * 60);
}

const pct = (v) => (v == null ? "-" : Math.round(v * 100) + "%");
// A token or call count in words: "950", "12k", "3.4M", "61M", "1.2B".
const kfmt = (n) => (n == null ? "-" : n >= 1e9 ? fixed(n / 1e9, 1) + "B" : n >= 1e7 ? fixed(n / 1e6, 0) + "M" : n >= 1e6 ? fixed(n / 1e6, 1) + "M" : n >= 1e3 ? fixed(n / 1e3, 0) + "k" : fixed(n, 0));
// Dollars: cents under $100, whole dollars above; a missing figure is "-".
const usd = (n) => (n == null ? "-" : "$" + (n >= 100 ? fixed(n, 0) : fixed(n, 2)));
const secs = (s) => (s == null || !(s > 0) ? "-" : durSecs(s));
// One labelled line of a detail card: `<b>key</b> value`, the value as HTML; an empty one draws nothing.
const kvLine = (k, v) => (v ? `<div class="cline"><b>${k}</b> ${v}</div>` : "");
// A table cell that carries its column's label, so a phone stacks a row into labelled lines; `v` is HTML.
const labelCell = (label, v, cls = "") => `<td data-label="${label}"${cls ? ` class="${cls}"` : ""}>${v}</td>`;
// A headline number with its label, coloured by --c.
// A tile with an href is a link to that page; the href is passed raw and escaped here.
// A tone (ok, warn, bad) hues it by verdict in place of c.
const tile = (l, v, c, sub, href, tone) => {
  // The kit cuts a linked state tile's reason at two lines, so its title holds the whole of it.
  const whole = tone && sub ? ` title="${sub.replace(/<[^>]*>/g, "")}"` : "";
  const [open, close] = href ? [`<a class="kb-tile" href="${esc(href)}"${whole}`, "</a>"] : ['<div class="kb-tile"', "</div>"];
  return `${open} ${tone ? `data-tone="${tone}"` : `style="--c:${c}"`}><span class="tl">${l}</span><span class="tv">${v}</span>${sub ? `<span class="ts1">${sub}</span>` : ""}${close}`;
};

// A tile's colour by tone (hub_core Level's ok, warn, bad, neutral); a count with no verdict is blue.
const KPI_TONE = { ok: "var(--b-done)", warn: "var(--b-stalled)", bad: "var(--b-needs)", neutral: "var(--c-other)" };
// Card pieces for the tabs whose rows are cards (Queue, Waiting): a title row with chips, one
// quiet line, then folds for what the human rarely needs. Every argument named html is already
// escaped; text arguments are escaped here.
// A small label tinted by cls: waiting, running, ok, bad, or prio with urgent or high.
const cchip = (cls, html, tip) => `<span class="cchip ${cls}"${tip ? ` title="${esc(tip)}"` : ""}>${html}</span>`;
// A state word as ui.md rule 4's soft pill: a dot and the word in sentence case, in the hue of
// level (ok, warn, bad), grey with any other (neutral, info) or none; "-" for no word.
const statePill = (word, level) => {
  const w = word == null ? "" : String(word);
  return w ? cchip(`state${level ? ` ${level}` : ""}`, esc(w[0].toUpperCase() + w.slice(1))) : "-";
};
// A forge run or job conclusion's pill level: a failure (agent_core::ci::failed) is bad, a cancel or
// a stale run warn, success ok, and none (still running), a skip or one waiting on approval grey.
const conclusionLevel = (c) =>
  c === "failure" || c === "timed_out" || c === "startup_failure" ? "bad"
    : c === "success" ? "ok" : c === "cancelled" || c === "stale" ? "warn" : "neutral";
// A word in a status pill (ui.md rule 6): sentence case, whatever case the vocabulary sends it in.
const pillWord = (w) => { const t = String(w ?? "").toLowerCase(); return t[0] ? t[0].toUpperCase() + t.slice(1) : t; };
// The card's title (text) and its chips (html); tip is the title's tooltip.
const cardHead = (title, chips, tip) =>
  `<div class="chead"><span class="ctitle"${tip ? ` title="${esc(tip)}"` : ""}>${esc(title)}</span>${chips.join("")}</div>`;
// One quiet line from the parts (html) that are there.
function cardLine(parts) {
  const p = parts.filter(Boolean);
  return p.length ? `<div class="cline">${p.join(", ")}</div>` : "";
}
// Whether section k is open: every section starts open, and one the reader folded stays folded,
// because paint records each fold's state in `open` (dashboards rule 4).
const secOpen = (open, k) => !open || open[k] !== false;
// A fold keyed by k, open when open[k] says so (paint or a toggle listener keeps open current).
// A per-row detail starts shut; a section (`section` true) starts open, as secOpen says.
const cfold = (k, summary, inner, open, section) =>
  fold("cfold", summary, inner, { k, open: section ? secOpen(open, k) : open && open[k] });
// A page that has not drawn yet: the read's error (text) as an error card, else the wait word (text).
const readPanel = (err, wait) => (err ? errPanel(err, { card: true }) : `<div class="empty">${esc(wait)}</div>`);
// One error's words: a display::Shown's full words, or a plain string from a source still sending one.
const errText = (e) => (typeof e === "string" ? e : shownFull(e));
// Plain text lines, one block each, every one in the class `cls`.
const pLines = (lines, cls) => lines.map((l) => `<div${cls ? ` class="${cls}"` : ""}>${esc(l)}</div>`).join("");
// The errors an answer carries (its `errors`, a source that was not read), one error card each.
const errCard = (e) => errPanel(e, { card: true });
const errPanels = (errs) => (errs || []).map(errText).filter(Boolean).map(errCard).join("");
// A page drawn from its last good read whose re-read failed: says so and why (text), above what it
// kept; nothing when the last read was good.
const stalePanel = (err) => (err ? errPanel(`Last read kept, ${NOT_READ} again: ${err}`, { card: true }) : "");
// A part of a tab that a phone folds to one line, so what needs attention comes first; a wider
// screen always shows it and never sees the summary (app.css). summary is html and says the part's
// state, because it is all a phone shows. PFOLD holds what was opened, so no tab keeps its own map.
const PHONE_WIDTH = "(max-width: 760px)";
const isPhone = () => typeof matchMedia === "function" && matchMedia(PHONE_WIDTH).matches;
const PFOLD = {};
const pfoldOpen = (k) => !isPhone() || !!PFOLD[k];
// `head`: the summary is the part's section head, so a wide screen shows it as the head (app.css .hfold)
// and a phone taps it; one markup for both sides, so crossing the width needs no redraw.
const pfold = (k, summary, inner, head = false) =>
  fold(`pfold${head ? " hfold" : ""}`, summary, inner, { attrs: ` data-pf="${esc(k)}"`, open: pfoldOpen(k) });
// Crossing the width: every drawn fold, on every tab, takes the state for the new side.
const pfoldFit = () => document.querySelectorAll("details.pfold").forEach((d) => { d.open = pfoldOpen(d.dataset.pf); });
// The facts that have a value, as a name/value grid for a fold: text, or `{ html }` a page drew
// (a record's link).
function facts(rows) {
  const r = rows.filter(([, v]) => v);
  return r.length ? `<dl>${r.map(([k, v]) => `<dt>${esc(k)}</dt><dd>${v.html ?? esc(v)}</dd>`).join("")}</dl>` : "";
}
// A session's estimate from its plan phases (fleet-bench through fleet-sessions): "ETA 14:30",
// or "overdue 2h" (how long its open phase has run) when fleet-sessions' verdict `p.overdue` is set:
// the one rule the shepherd nudges by and Home's Overdue chip counts, never this page's clock.
// A verdict shows with no estimate too. Empty with neither.
function etaText(p) {
  const o = p && p.overdue;
  const eta = p && p.eta_epoch ? `ETA ${stamp(p.eta_epoch)}` : "";
  if (o) return `<span class="qlate" title="estimate ${esc(shownFull(p.eta) || "-")}; ${esc(o.phase || "")} open ${ageMin(o.age_min)}, expected ${ageMin(o.expected_min)}">overdue ${ageMin(o.age_min)}${eta ? ` (${eta})` : ""}</span>`;
  return eta ? `<span title="estimate ${esc(shownFull(p.eta))}">${eta}</span>` : "";
}
// A linked count served by hub_core::count_line::CountLine: its words are the link to the fact's one
// full home (`href` is the hub_core::links address), hued by its level, and an unread source says so.
const countLine = (c) => `<div class="cline"><a${c.level === "bad" || c.level === "warn" ? ` class="${c.level}"` : ""} href="${esc(c.href)}">${esc(shownFull(c.says))}</a></div>`;
// Redraw answer cards (sel matches them) without eating a reply being typed into one: the
// card is found again by its session target or ask id, and the text and focus go back.
function keepTyping(sel, draw) {
  const f = document.activeElement, card = f && f.closest && f.closest(sel);
  const keep = card && f.matches("[data-free]") ? { k: card.dataset.t || card.dataset.id || card.dataset.close, v: f.value } : null;
  draw();
  if (!keep) return;
  const again = [...document.querySelectorAll(sel)].find((c) => (c.dataset.t || c.dataset.id || c.dataset.close) === keep.k);
  const input = again && again.querySelector("[data-free]");
  if (input) { input.value = keep.v; input.focus(); }
}

// Follow a scrolling log: is the reader at its end, and put them there.
const atBottom = (el) => el.scrollHeight - el.scrollTop - el.clientHeight < 40;
const toBottom = (el) => { el.scrollTop = el.scrollHeight; };

// Replace a board's HTML without moving the reader. Three rules keep a board still:
//  - the folds: each fold with a data-k is remembered in the `open` map its root was painted with,
//    by the one document-level toggle listener below, so a fold opened since the last paint is
//    drawn open by the next build, on every tab, with no listener of its own;
//  - unchanged html is not painted again, so the scroll, the folds and a draft in an input all stay;
//  - a native select in use (focused, not yet picked) holds its root's paint, and the pending html
//    draws on the select's focusout, because a repaint closes an open dropdown.
// tests/agent-web/paint.test.mjs checks all three; the rule is dashboards.md's Folded section.
// A text input is not held (a frozen page while typing): its tab restores the value and caret.
const PAINT_OPEN = new WeakMap(); // root el -> the fold map it was painted with
const PAINT_LAST = new WeakMap(); // root el -> { html, first }: what it shows, and its first node then
const PAINT_HELD = new Map(); // root el -> { html, open }: the paint a select in use is holding
const PAINT_PICKED = new WeakSet(); // selects that changed since they took focus: their dropdown is shut
const selectIn = (el) => {
  const a = typeof document !== "undefined" && document.activeElement;
  return a && a.tagName === "SELECT" && !PAINT_PICKED.has(a) && el.contains(a) ? a : null;
};
// The panels a shared table scrolls its rows in on a desk (app.css .tbl-body), by their body's id, in
// el or el itself: paint keeps each one's place across a repaint, as it keeps el's own.
function tblPanels(el) {
  const bodies = [...(el.matches?.(".tbl-body") ? [el] : []), ...(el.querySelectorAll?.(".tbl-body") || [])];
  return bodies.map((b) => [b.id, b.firstElementChild]).filter(([id, p]) => id && p?.classList?.contains("kb-scroll"));
}
function paint(el, html, open) {
  // A paint with no map leaves its root unregistered, so folds another tab's html drew there never reach a stale map.
  if (open) PAINT_OPEN.set(el, open); else PAINT_OPEN.delete(el);
  const map = PAINT_OPEN.get(el);
  if (selectIn(el)) { PAINT_HELD.set(el, { html, open }); return; }
  PAINT_HELD.delete(el);
  const last = PAINT_LAST.get(el);
  // The first node guards a root another writer replaced since: only this paint's own result is skipped.
  if (last && last.html === html && last.first === el.firstChild) return;
  const y = el.scrollTop, rows = tblPanels(el).map(([id, p]) => [id, p.scrollTop]);
  if (map) el.querySelectorAll("details[data-k]").forEach((d) => { map[d.dataset.k] = d.open; });
  el.innerHTML = html;
  el.scrollTop = y;
  const now = new Map(tblPanels(el));
  for (const [id, top] of rows) if (top && now.has(id)) now.get(id).scrollTop = top;
  PAINT_LAST.set(el, { html, first: el.firstChild });
  stripInView(el);
}
if (typeof document !== "undefined" && document.addEventListener) {
  // toggle does not bubble; a capture listener sees every fold open and close. The nearest painted
  // root above the fold owns it, so a root inside another (a pane in a page) keeps its own map.
  document.addEventListener("toggle", (e) => {
    const d = e.target, k = d.dataset && d.dataset.k;
    if (!k || !d.matches || !d.matches("details")) return;
    for (let n = d.parentNode; n; n = n.parentNode) {
      const m = PAINT_OPEN.get(n);
      if (m) { m[k] = d.open; return; }
    }
  }, true);
  document.addEventListener("change", (e) => { if (e.target && e.target.tagName === "SELECT") PAINT_PICKED.add(e.target); }, true);
  // Opening the same select again (a click or a key) after a pick holds again, though it kept focus.
  for (const t of ["focusin", "mousedown", "keydown"]) document.addEventListener(t, (e) => { if (e.target && e.target.tagName === "SELECT") PAINT_PICKED.delete(e.target); }, true);
  document.addEventListener("focusout", (e) => {
    if (!e.target || e.target.tagName !== "SELECT") return;
    PAINT_PICKED.delete(e.target);
    for (const [el, p] of [...PAINT_HELD]) if (el.contains(e.target)) { PAINT_HELD.delete(el); paint(el, p.html, p.open); }
  }, true);
}
// A phone or a narrow window shows a few of an inner tab strip's tabs (Infra has six) or a table's
// state tiles (Tasks has eleven), so a repaint scrolls the open tab or the lit tile, which holds the
// row count, into its strip; the strip is new html each paint and starts scrolled to its left end.
function stripInView(el) {
  for (const s of el.querySelectorAll ? el.querySelectorAll(".istrip, .stiles") : []) {
    const b = s.querySelector?.("button.on");
    if (!b?.getBoundingClientRect) continue;
    const r = s.getBoundingClientRect(), o = b.getBoundingClientRect();
    if (o.right > r.right || o.left < r.left) s.scrollLeft += o.left - r.left - (r.width - o.width) / 2;
  }
}

// How many older rows a list left out, under it.
const older = (n) => (n > 0 ? `<div class="muted more">+${n} older</div>` : "");
