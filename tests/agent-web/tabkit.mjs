// A whole agent-web page for the tab tests (tabs-*.test.mjs): every script index.html loads, in its
// order, in one vm context over a stub DOM, a fetch whose reads answer when the test says, a
// localStorage that can hold what this browser kept, and frames the test runs. It checks what
// static/query.js promises a tab on it: a show draws what is kept at once, reads each of its paths
// once, and a show again within the stale time reads nothing.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);
const index = readFileSync(new URL("../src/index.html", dir), "utf8");
// The page's scripts in index.html's order (kb-shell.js is the shell's module, not a tab's code).
export const SCRIPTS = [...index.matchAll(/<script src="\/static\/([\w-]+\.js)\?v=/g)].map((m) => m[1]);

// An element: what a tab paints into it is its innerHTML; anything else it asks of it is inert.
function element(id) {
  const on = {};
  const base = {
    id, innerHTML: "", textContent: "", value: "", hidden: false, open: false, inert: false, scrollTop: 0, scrollLeft: 0,
    scrollHeight: 0, clientHeight: 0, dataset: {}, style: {}, firstChild: null, firstElementChild: null, children: [],
    classList: { add() {}, remove() {}, toggle() {}, contains: () => false },
    on, addEventListener: (ev, f) => { (on[ev] ||= []).push(f); }, removeEventListener() {},
    querySelectorAll: () => [], querySelector: () => null, closest: () => null, matches: () => false, contains: () => false,
    getBoundingClientRect: () => ({ top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 }),
    setAttribute() {}, removeAttribute() {}, getAttribute: () => null, hasAttribute: () => false, toggleAttribute() {},
    appendChild: (c) => c, append() {}, prepend() {}, after() {}, before() {}, remove() {}, replaceChildren() {},
    focus() {}, blur() {}, scrollIntoView() {}, showModal() {}, close() {}, insertAdjacentHTML() {},
  };
  return new Proxy(base, { get: (t, k) => (k in t ? t[k] : typeof k === "symbol" ? undefined : () => element("")) });
}

// page(o): o.kept maps a path's key to the answer this browser kept for it ({ path, v }, or just v
// for the key itself), o.st patches app.js's `st` before anything shows, o.webdriver is what
// navigator.webdriver reads (true in an automated browser).
export function page(o = {}) {
  const els = new Map(), held = [], sent = [], hits = [], frames = [], store = new Map();
  const build = "";
  for (const [key, k] of Object.entries(o.kept || {})) {
    const { path, v } = k && k.v !== undefined && typeof k.path === "string" ? k : { path: key, v: k };
    store.set(`aw:kept:${build}:${key}`, JSON.stringify({ at: Date.now() - 60e3, path, v }));
  }
  const byId = (id) => { if (!els.has(id)) els.set(id, element(id)); return els.get(id); };
  const doc = {
    getElementById: byId, querySelector: () => null, querySelectorAll: () => [], createElement: () => element(""),
    addEventListener() {}, removeEventListener() {}, body: element("body"), documentElement: element("html"), activeElement: null, hidden: false,
    currentScript: null, title: "",
  };
  const ctx = vm.createContext({
    console, URL, URLSearchParams, Promise, JSON, Date, Math, Intl, AbortController, TextDecoder, TextEncoder,
    performance: { now: () => 0 },
    document: doc,
    window: { addEventListener() {}, removeEventListener() {} },
    navigator: { clipboard: {}, webdriver: !!o.webdriver },
    location: { pathname: "/", hash: "", search: "", reload() {} },
    history: { replaceState() {}, pushState() {} },
    localStorage: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k), get length() { return store.size; } },
    matchMedia: () => ({ matches: false, addEventListener() {} }),
    EventSource: function () { return { close() {} }; },
    setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0, clearInterval() {},
    requestAnimationFrame: (f) => frames.push(f),
    CSS: { escape: (s) => s.replace(/[:"\\]/g, "\\$&") },
    customElements: { define() {}, get: () => undefined },
    MutationObserver: class { observe() {} disconnect() {} }, ResizeObserver: class { observe() {} disconnect() {} },
    IntersectionObserver: class { observe() {} disconnect() {} },
    // Each read waits for answer(path, body); a number body is a failed read with that status.
    // The tab-open counter (app.js tabHit) is no read of a tab's: it answers at once and lands in
    // `hits`, not `sent`, so a tab's reads are what it asks for its data.
    fetch: (path, opts) => {
      if (path.startsWith("/api/tab-hit?")) return (hits.push(path), Promise.resolve({ ok: true, status: 204, headers: { get: () => "" } }));
      sent.push(path);
      if (opts && opts.method && opts.method !== "GET") return Promise.resolve({ ok: true, status: 204, headers: { get: () => "" } });
      return new Promise((done) => held.push([path, (body) => done(typeof body === "number"
        ? { ok: false, status: body, statusText: "", headers: { get: () => "text/plain" }, text: async () => "boom" }
        : { ok: true, status: 200, headers: { get: () => (typeof body === "string" ? "text/plain" : "application/json") }, json: async () => body, text: async () => body })]));
    },
  });
  ctx.globalThis = ctx;
  // keptDrop walks Object.keys(localStorage): give it the store's keys.
  Object.defineProperty(ctx.localStorage, "keys", { value: () => [...store.keys()] });
  vm.runInContext("Object.keys = ((keys) => (o) => (o === localStorage ? localStorage.keys() : keys(o)))(Object.keys)", ctx);
  for (const f of SCRIPTS.map((s) => (s === "kb-ui.js" ? "../../web-kit/kb-ui.js" : s))) vm.runInContext(readFileSync(new URL(f, dir), "utf8"), ctx, { filename: f });
  const run = (src) => vm.runInContext(src, ctx);
  run("conn.open = true");
  if (o.st) for (const [k, v] of Object.entries(o.st)) run(`st[${JSON.stringify(k)}] = ${JSON.stringify(v)}`);
  const settle = async () => { for (let i = 0; i < 6; i++) await new Promise((r) => setImmediate(r)); };
  const frame = () => { for (let i = 0; i < 4 && frames.length; i++) for (const f of frames.splice(0)) f(); };
  const p = {
    ctx, run, sent, hits, store, settle, frame,
    el: (id) => byId(id),
    // The reads out now, by path, and the GETs sent since `from`.
    waiting: () => held.map(([path]) => path),
    reads: (from = 0) => sent.slice(from).filter((x) => !x.startsWith("/api/events")),
    // Answer every read out whose path starts with a key of `by` (longest key first) with its body,
    // the others with `rest` (an empty object unless given); then let the page draw.
    async answer(by = {}, rest = {}) {
      const keys = Object.keys(by).sort((a, b) => b.length - a.length);
      while (held.length) {
        for (const [path, f] of held.splice(0)) { const k = keys.find((x) => path.split("?")[0] === x.split("?")[0] && path.startsWith(x)) ?? keys.find((x) => path.split("?")[0] === x); f(k !== undefined ? by[k] : rest); }
        await settle();
      }
      frame();
      await settle();
    },
    // Show `tab` (setTab, as a tab button or link does) at arg with view query; then draw the frame.
    async show(tab, arg, query) {
      run(`setTab(${JSON.stringify(tab)}, ${JSON.stringify(arg ?? "")}, ${JSON.stringify(query ?? "")})`);
      await settle();
      frame();
    },
  };
  return p;
}

// What a tab test checks, for tab at arg: kept maps keys to what this browser kept, `shows` is
// the element whose html shows it and `want` a word only the kept answer draws; `reads` the paths
// (by key, the query string ignored) the show reads. The kept answer draws before any read
// answers, each read goes out once, and a show again once they answered reads nothing.
export async function keptAndOnce({ tab, arg = "", query = "", kept, shows, want, reads, fresh, st }) {
  const p = page({ kept, st });
  const from = p.sent.length;
  await p.show(tab, arg, query);
  const html = p.el(shows).innerHTML;
  assert.ok(html.includes(want), `${tab}/${arg}: the kept answer draws at once (${want}); drew: ${html.slice(0, 400)}`);
  const keys = p.reads(from).map((x) => x.split("?")[0]).sort();
  assert.deepEqual(keys, [...reads].sort(), `${tab}/${arg}: each read once`);
  await p.answer(fresh || {});
  const again = p.sent.length;
  // Away and back. The away tab's reads are left unanswered: an empty answer is not one every tab
  // can draw (Home throws on it), and the check below counts only what the back show sends.
  await p.show("schedules" === tab ? "home" : "schedules");
  const back = p.sent.length;
  await p.show(tab, arg, query);
  assert.deepEqual(p.reads(back), [], `${tab}/${arg}: a show again within the stale time reads nothing`);
  return { p, again };
}
