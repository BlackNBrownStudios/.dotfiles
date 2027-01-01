"use strict";
// The one read layer: every tab on it reads through query(), never api() itself (TanStack Query's
// model in plain JS). One entry per key, the path less its query string, holding the path it was
// last read at, so a search typed into a table never adds keys. A `#name` after the path names a
// second entry for the same route, which the read never sends: a one-off read beside a tab's view
// (a report's body beside Daily's note, one board row beside the Board) never takes its entry, its
// kept copy or its read in flight. A read of the same path already in
// flight is shared; a newer path supersedes it. An entry fresh within its stale time answers from
// memory; a stale one keeps answering what it holds while it is read again, and a failed re-read
// keeps it too, with the error beside it for the tab to draw (errPanel), never only the console.
// Reads still go through api() (ui.js), so the drawn mark agent-web-shot waits on holds.

// How long an answer counts as fresh when a caller names no stale time of its own.
const QUERY_STALE_MS = 30e3;
const QUERY = new Map(), QUERY_TABS = new Set();
// Orders stale marks against read starts: a mark after a read started reads it again once it lands.
let queryClock = 0;
const queryKey = (path) => { const p = String(path), h = p.indexOf("#"); return p.split(/[?#]/)[0] + (h < 0 ? "" : p.slice(h)); };

// An answer kept in this browser, so a page opened again draws it at once while the read runs
// (stale-while-revalidate, as the server's caches do). One key per entry, holding the path it was
// read at and `at`, when. Keys carry the build (`?v=` on this script), so a deploy never draws an
// answer the new code does not know, and the last build's keys go at load. Only an object answer
// with no `error` under KEPT_MAX is kept. Sign-out (app.js) drops them all.
const KEPT_BUILD = (() => { try { return new URL(document.currentScript.src).searchParams.get("v") || ""; } catch { return ""; } })();
const KEPT_ALL = "aw:kept:", KEPT_PRE = `${KEPT_ALL}${KEPT_BUILD}:`, KEPT_MAX = 300e3;
function keptDrop(keep = "") {
  try { for (const k of Object.keys(localStorage)) if (k.startsWith(KEPT_ALL) && !(keep && k.startsWith(keep))) localStorage.removeItem(k); } catch { /* storage off: nothing kept */ }
}
keptDrop(KEPT_PRE);
function keptRead(key) {
  try { const k = JSON.parse(localStorage.getItem(KEPT_PRE + key) || "null"); return k && typeof k.path === "string" && typeof k.at === "number" && k.v && typeof k.v === "object" ? k : null; } catch { return null; }
}
function keptWrite(e) {
  try {
    const s = JSON.stringify({ at: e.at, path: e.path, v: e.data });
    if (e.data && typeof e.data === "object" && !e.data.error && s.length <= KEPT_MAX) localStorage.setItem(KEPT_PRE + e.key, s); else localStorage.removeItem(KEPT_PRE + e.key);
  } catch { /* storage off or full: the next open waits for its read */ }
}
// "2m ago" for an answer's `at`.
const keptAge = (at) => { const s = Math.max(0, Math.round((Date.now() - at) / 1000)); return s < 60 ? `${s}s ago` : s < 3600 ? `${Math.round(s / 60)}m ago` : `${Math.round(s / 3600)}h ago`; };

// The entry for a path's key, made on first use from what this browser kept (stale until read).
function queryEntry(path) {
  const key = queryKey(path);
  let e = QUERY.get(key);
  if (!e) {
    const k = keptRead(key);
    e = { key, path: k ? k.path : path, data: k ? k.v : undefined, at: k ? k.at : 0, from: 0, kept: !!k, err: null, errPath: null, keep: !!k, stale: true, staleAt: 0, seq: 0, rev: 0, fetching: null, fetchPath: null, fetchFrom: 0, pins: [], base: undefined };
    QUERY.set(key, e);
  }
  return e;
}
// A tab hears nothing while the page still parses: its reads() may call a later script's function
// (infra.js's calls ci.js's ciRunId), so what lands before every script has run is held and told
// at DOMContentLoaded, in order.
const queryHeld = [];
function queryEach(f) {
  if (document.readyState === "loading") {
    if (!queryHeld.length) document.addEventListener("DOMContentLoaded", () => { for (const g of queryHeld.splice(0)) queryEach(g); }, { once: true });
    queryHeld.push(f);
    return;
  }
  // A tab that throws on an answer is its own bug (reported as uncaught): the others still hear it.
  for (const t of QUERY_TABS) try { f(t); } catch (err) { (globalThis.reportError || console.error)(err); }
}
// rev counts across every entry, so one made again for a key (the map cleared) never repeats the
// rev a tab last drew and is drawn.
let queryRev = 0;
function queryTell(e) {
  e.rev = ++queryRev;
  queryEach((t) => t.tell(e));
}
// What a key shows for an answer v: v with the patches on top (queryPatch, queryHold), each on a
// copy. A settled write's patch and record stay on until a read that started after it settled
// lands with an answer the server read after the write: its cache answers the copy it kept from
// before (READ_BEFORE_WRITE) while it refreshes. `from` is a landing read's start (queryClock), 0
// for any other answer. v with the settled patches is the base: an undo goes back to it and a
// write's own record is built on it; the patches of writes in flight go on top of it.
function queryPinned(e, v, from = 0) {
  if (from && !READ_BEFORE_WRITE.has(v)) e.pins = e.pins.filter((p) => !(p.settled && p.at < from));
  e.base = e.pins.filter((p) => p.settled).reduce((d, p) => queryApply(p.fn, d), v);
  return e.pins.filter((p) => !p.settled).reduce((d, p) => queryApply(p.fn, d), e.base);
}
// A pin's fn on a copy of d. One that throws on an answer of another shape is reported and skipped,
// so a landing read is never told as a failed one.
function queryApply(fn, d) {
  try { return fn(d === undefined ? undefined : JSON.parse(JSON.stringify(d))); } catch (err) { (globalThis.reportError || console.error)(err); return d; }
}

function queryFetch(e, path) {
  const seq = ++e.seq, from = ++queryClock;
  e.fetchPath = path; e.fetchFrom = from;
  e.fetching = (async () => {
    try {
      const v = await api(path.split("#")[0]);
      // A newer read or a querySet owns the entry now: this answer is its caller's alone.
      if (seq !== e.seq) return v;
      Object.assign(e, { path, data: queryPinned(e, v, from), at: Date.now(), from, kept: false, err: null, errPath: null, stale: e.staleAt > from, fetching: null, fetchPath: null, fetchFrom: 0 });
      if (e.keep) keptWrite(e);
      queryTell(e);
      return v;
    } catch (err) {
      if (seq === e.seq) {
        Object.assign(e, { err: (err && err.message) || String(err), errPath: path, stale: e.staleAt > from, fetching: null, fetchPath: null, fetchFrom: 0 });
        queryTell(e);
      }
      throw err;
    }
  })();
  return e.fetching;
}

// query(path, opts): a Promise of path's answer. A read of the same path in flight is shared; an
// answer read at this path within opts.stale ms (QUERY_STALE_MS) and not marked stale is memory's.
// opts.keep keeps the key's answer in this browser (queryPeek reads it on the next open).
function query(path, opts = {}) {
  const e = queryEntry(path), ms = opts.stale ?? QUERY_STALE_MS;
  if (opts.keep) e.keep = true;
  if (e.fetching && e.fetchPath === path) return e.fetching;
  if (e.data !== undefined && !e.stale && !e.err && e.path === path && Date.now() - e.at < ms) return Promise.resolve(e.data);
  return queryFetch(e, path);
}

// queryPeek(path): what the key holds now, synchronously, from memory or else this browser's kept
// copy, or null: { data, at, err, errPath, fetching, path, kept, from, rev, stale }. `path` is the one the
// data was read at (a search typed since may ask for another: the last answer shows until the new
// one lands), `errPath` the one the error came from;
// `fetching` is the clock its read in flight started at (`from` is the shown answer's), else 0;
// `kept` is true while the data is still the browser's copy from an earlier visit; `stale` that the
// key was marked stale after its read started (one more read is due).
function queryPeek(path) {
  const key = queryKey(path);
  const e = QUERY.get(key) || (keptRead(key) ? queryEntry(path) : null);
  if (!e || (e.data === undefined && !e.err && !e.fetching)) return null;
  return { key, data: e.data, base: e.pins.length ? e.base : e.data, at: e.at, err: e.err, errPath: e.errPath, fetching: e.fetching ? e.fetchFrom : 0, path: e.path, kept: e.kept, from: e.from, rev: e.rev, stale: e.stale };
}

// querySet(path, data): data is the key's answer now (a write's own answer): memory and the kept
// copy take it, a read of it in flight lands on nothing, and every tab holding the key redraws.
// A patch of a write still in flight stays on top of it. Returns what the key shows.
function querySet(path, data) {
  const e = queryEntry(path);
  return queryPut(e, path, queryPinned(e, data));
}
function queryPut(e, path, data) {
  e.seq++;
  Object.assign(e, { path, data, at: Date.now(), from: ++queryClock, kept: false, err: null, errPath: null, stale: false, fetching: null, fetchPath: null, fetchFrom: 0 });
  if (e.keep) keptWrite(e);
  queryTell(e);
  return data;
}

// queryPatch(path, fn): an optimistic write (TanStack Query's onMutate). fn gets a copy of the
// answer and returns the new one, which shows at once. A read in flight lands on nothing, and
// every answer that lands on the key (a read, a querySet) shows with fn on top, so neither a
// re-read that started mid-write nor the server's copy from before the write puts the old value
// back. Returns { settle, undo }: settle when the write answered (fn stays on until a read the
// server answered from after the write lands, which then wins); undo when it failed (the base
// shows without fn, under the other patches). fn may run again on an answer that already holds
// the write, so it sets or drops, never counts or toggles. A fn that throws here pins nothing.
function queryPatch(path, fn) {
  const e = queryEntry(path), was = { data: e.data, at: e.at, stale: e.stale, path: e.path, from: e.from, kept: e.kept };
  if (!e.pins.length) e.base = e.data;
  const base = e.base, pin = { fn }, next = fn(e.data === undefined ? undefined : JSON.parse(JSON.stringify(e.data)));
  e.pins.push(pin);
  queryPut(e, path, next);
  return {
    settle() {
      if (pin.settled || !e.pins.includes(pin)) return;
      Object.assign(pin, { settled: true, at: ++queryClock });
      e.base = queryApply(fn, e.base);
    },
    undo() {
      const i = pin.settled ? -1 : e.pins.indexOf(pin);
      if (i < 0) return;
      e.pins.splice(i, 1);
      // Nothing landed since the patch: the whole answer from before it, as it was.
      if (e.base === base && !e.pins.length) Object.assign(e, was);
      else e.data = queryPinned(e, e.base);
      if (e.keep) keptWrite(e);
      queryTell(e);
    },
  };
}

// queryHold(path, fn): a settled write's own record (mutate's into): fn(copy) builds it on the
// base, under the patches of writes in flight, and it stays on top of the answers the server read
// before the write, as a settled patch does. fn sets or drops, as a patch's does. Returns what the
// key shows.
function queryHold(path, fn) {
  const e = queryEntry(path), v = e.pins.length ? e.base : e.data;
  e.pins.push({ fn, settled: true, at: ++queryClock });
  return queryPut(e, path, queryPinned(e, v));
}

// queryFresh(path, opts): a Promise of an answer whose read started after this call, for a caller
// that must see what is there now (a write that found its row moved, a Refresh). A read already in
// flight is shared and may predate the call; the key marked stale here stays stale when it lands,
// so one more read follows it.
async function queryFresh(path, opts = {}) {
  queryStale(path);
  const d = await query(path, { ...opts, stale: 0 });
  return QUERY.get(queryKey(path))?.stale ? query(path, { ...opts, stale: 0 }) : d;
}

// queryStale(keys): marks entries stale: a key, a list of keys (a path's query is ignored), or a
// predicate fn(key, entry). Those of a shown tab read again now, the others on their next show.
// Returns the keys marked.
function queryStale(pred) {
  const want = typeof pred === "function" ? null : new Set([].concat(pred).filter(Boolean).map(queryKey));
  const at = ++queryClock, keys = [];
  for (const [k, e] of QUERY) if (want ? want.has(k) : pred(k, e)) { e.stale = true; e.staleAt = at; keys.push(k); }
  if (keys.length) queryEach((t) => t.restale(keys));
  return keys;
}

// The task list's caches: /api/tasks and every stage's list under it. /api/flow's queue-state
// counts (up next, running, on a PR) are those lists' totals, so it is stale whenever a list is; it
// also draws the queue verdict's lines. Its inbox, backlog and done nodes read the snapshot and the
// shipped count, which these caches do not move.
const TASK_CACHES = ["queue", "inbox", "queue-candidates", "board"];
const FLOW_CACHES = [...TASK_CACHES, "queue-verdict"];
// The review and active stages' on-a-PR rows also read the PR store (tasks.rs `reads_prs`).
const PR_STAGE_CACHES = [...TASK_CACHES, "pr-store"];
// The server caches (cache.rs names, the SSE `ready` event's `of`) each read's answer is made from:
// a cache that landed a refresh marks only the keys made from it stale.
const QUERY_READY = {
  "/api/home": ["home", "infra", "queue"],
  "/api/briefing": ["briefing"],
  "/api/flow": FLOW_CACHES,
  "/api/log/intake/hours": ["intake"],
  "/api/settings": ["settings"],
  "/api/settings/projects": ["settings-projects"],
  "/api/projects": ["projects"],
  // Both list Home's Needs you on their `human` chip.
  "/api/board": ["queue", "board", "board-stats", "home", "infra"],
  "/api/tasks": [...TASK_CACHES, "home", "infra"],
  "/api/tasks/review": PR_STAGE_CACHES,
  "/api/tasks/active": PR_STAGE_CACHES,
  "/api/alerts": ["alerts", "infra"],
  "/api/costs": ["costs"],
  "/api/schedules": ["schedules", "alerts", "infra"],
  "/api/jobs": ["jobs"],
  "/api/infra": ["infra", "providers"],
  "/api/infra/machine": ["machine-page"],
  "/api/infra/pool": ["pool-page"],
  "/api/builds": ["builds", "queue"],
  "/api/pipelines": ["pipelines", "builds", "queue"],
  "/api/tests": ["builds", "queue", "suites-newest", "suites"],
  "/api/tests/cases": ["builds", "queue", "suites-newest", "suites"],
  "/api/fleet": ["judge-eval"],
  "/api/fleet/runner": ["judge-eval"],
  "/api/actions": ["actions", "queue", "alerts"],
  "/api/tasks/work": ["queue-ever", "board"],
  "/api/log/intake": ["intake"],
  "/api/log/bench": ["log-bench"],
  "/api/log/changes": ["watch"],
  "/api/outbox/handled": ["outbox-steps"],
  "/api/intake/dropped": ["intake-dropped"],
  "/api/releases": ["builds", "queue", "releases-checks"],
  "/api/releases/lanes": ["builds", "queue"],
  "/api/releases/app": ["app-page"],
  "/api/releases/changelog": ["changelog"],
  "/api/releases/release": ["builds", "queue"],
  "/api/releases/version": ["builds", "queue"],
  "/api/settings/apps": ["settings-apps"],
  "/api/settings/live": ["settings-live"],
  "/api/reports": ["reports"],
  "/api/reports/today": ["reports"],
  "/api/reports/archive": ["reports"],
  "/api/shepherd": ["shepherd-stats"],
  "/api/sessions/table": ["session-table", "agents", "queue"],
  "/api/sessions/capacity": ["session-capacity"],
  "/api/dispatch/now": ["session-capacity", "queue", "queue-stats", "settings"],
  "/api/sessions/snapshot": ["session-snapshot"],
  "/api/watch": ["watch"],
  "/api/lanes": ["lanes"],
  "/api/coverage": ["departments"],
  "/api/stages": ["stages"],
  "/api/stages/requirements": ["stages"],
  "/api/deliverables": ["epics"],
  "/api/sprints": ["sprints-past", "queue", "queue-stats", "projects", "board", "board-stats"],
  "/api/sprints/page": ["sprints-page", "queue", "queue-stats"],
  "/api/sprints/across": ["sprints-across", "queue", "queue-stats"],
  "/api/vitals": ["infra"],
  "/api/opening": ["providers", "infra", "queue", "queue-stats", "queue-verdict", "session-table", "agents", "alerts", "costs", "schedules", "projects", "board", "releases-card", "home"],
  "/api/home/waiting": ["home", "infra", "queue", "queue-stats", "board"],
  "/api/agents": ["agents"],
  "/api/queue/history": ["item-history"],
  "/api/task/page": ["task-page"],
};
// A stage's list (`/api/tasks/<stage>`, Flow's tables) is the task list narrowed, made from its caches.
const queryMadeOf = (k) => QUERY_READY[k] || (k.startsWith("/api/tasks/") ? TASK_CACHES : []);
const queryReady = (name) => queryStale((k) => queryMadeOf(k).includes(name));

// queryTab(tab, o): a tab's reads, for TABS[tab]. o.reads() lists the paths the tab shows now (a
// falsy one is skipped); o.draw() paints from what they hold. Optional:
//   got(peek, path)  hands the tab each change to a key it owns (its reads', and o.keys), shown or
//                    not, so its own state follows; path is the tab's read of that key, else null
//   kinds            SSE kinds that mark its reads stale: a list (all of them), or { kind: [keys] }
//   ms               while shown and the page visible, marks o.every (else all its reads) stale on
//                    this cadence: for a source that pushes nothing. A tick while hidden sets
//                    `behind`, so coming back resyncs (app.js)
//   shown()          whether it shows (default: it is the open tab); stale: ms an answer is fresh
// show() draws at once from what is held (kept included), reads every read that is stale, missing,
// failed or older than the stale time, all at once, and redraws once per frame as each lands; it
// resolves when they have. Returns { show, onEvent, read, refresh, settle }.
function queryTab(tab, o) {
  const shown = o.shown || (() => st.tab === tab);
  const ms = o.stale ?? QUERY_STALE_MS;
  const taken = new Map();
  // The drawn mark waits on this queryTab's frame, not its tab name's: a tab with several parts
  // (Log, Settings, Sessions) has one per part, and one part's paint must not clear another's.
  let timer = null, frame = false;
  const mark = { tab };
  const reads = () => (o.reads() || []).filter(Boolean);
  const keys = () => reads().map(queryKey);
  const pathOf = (key) => reads().find((p) => queryKey(p) === key) || null;
  const owns = (key) => (o.keys || []).includes(key) || keys().includes(key);
  const give = (key, force) => {
    if (!o.got) return;
    const p = queryPeek(key);
    if (!p) return;
    const was = taken.get(key);
    if (!force && was && was.rev === p.rev && was.fetching === p.fetching) return;
    taken.set(key, p);
    o.got(p, pathOf(key));
  };
  const giveAll = () => { for (const k of new Set([...(o.keys || []), ...keys()])) give(k, true); };
  // Whether path needs a read: "show" also reads a failed or old answer, "land" only a stale,
  // missing or moved one (never a path that just failed, which would loop).
  const need = (path, mode) => {
    const e = QUERY.get(queryKey(path));
    if (!e) return true;
    if (e.fetching) return e.fetchPath !== path;
    if (e.data === undefined && !e.err) return true;
    if (e.stale) return true;
    if (e.err) return mode === "show" || e.errPath !== path;
    if (e.path !== path) return true;
    return mode === "show" && Date.now() - e.at >= ms;
  };
  const fire = (mode) => (shown() ? reads().filter((p) => need(p, mode)).map((p) => query(p, { stale: 0, keep: o.keep !== false }).catch(() => null)) : []);
  // Until none of its reads is in flight (a landing can start the next: a panel the answer opened).
  const settle = async () => {
    for (let i = 0; i < 8; i++) {
      const f = reads().map((p) => QUERY.get(queryKey(p))?.fetching).filter(Boolean);
      if (!f.length) return;
      await Promise.all(f.map((x) => x.catch(() => null)));
    }
  };
  // One paint per frame however many reads land in it; the drawn mark waits for it (drawnFrames).
  const redraw = () => {
    if (!shown()) return;
    if (typeof requestAnimationFrame !== "function") { o.draw(); return; }
    if (frame) return;
    frame = true; drawnFrames.add(mark);
    requestAnimationFrame(() => { frame = false; drawnFrames.delete(mark); if (shown()) o.draw(); drawnCheck(); });
  };
  const tick = () => {
    if (!shown()) { clearInterval(timer); timer = null; return; }
    if (document.hidden) { behind = true; return; }
    queryStale(o.every || keys());
  };
  const t = {
    tell(e) {
      if (!owns(e.key)) return;
      give(e.key);
      if (shown()) { fire("land"); redraw(); }
    },
    restale(ks) { if (ks.some((k) => keys().includes(k))) fire("land"); },
  };
  QUERY_TABS.add(t);
  const read = () => { giveAll(); fire("land"); giveAll(); return settle(); };
  return {
    show() {
      giveAll();
      fire("show");
      giveAll();
      o.draw();
      if (o.ms && !timer) timer = setInterval(tick, o.ms);
      return settle();
    },
    // What changed or is stale is read now; the rest stays memory's (a view change, a pick).
    read,
    // Every read again, whatever its age (after a write).
    refresh() { queryStale(keys()); return read(); },
    settle,
    onEvent(ev) {
      const k = o.kinds || [];
      if (ev.kind === "resync") { queryStale([...keys(), ...(Array.isArray(k) ? [] : Object.values(k).flat())]); return; }
      const ks = Array.isArray(k) ? (k.includes(ev.kind) ? keys() : []) : k[ev.kind] || [];
      if (ks.length) queryStale(ks);
    },
  };
}
