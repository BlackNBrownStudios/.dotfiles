// The hop between kblab sites (app.js leaveFor), run from tests/unit/agent_web_queue.bats: every
// page script in index.html's order, in one vm context per page load, over a stub page whose
// `kb-site` meta names the host's site. A browser is a chain of page loads: each load that
// navigates opens the next, so a bounce between two hosts shows as more than one hop.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const dir = new URL("../../.local/src/agent-web/static/", import.meta.url);
const index = readFileSync(new URL("../src/index.html", dir), "utf8");
const scripts = [...index.matchAll(/<script src="\/static\/([^"?]+)/g)].map((m) => (m[1] === "kb-ui.js" ? "../../web-kit/kb-ui.js" : m[1]));
const sources = scripts.map((f) => [f, readFileSync(new URL(f, dir), "utf8")]);

// The meta as assets.rs `index_for` writes it: its site id under "site", which src/tests.rs
// `each_host_serves_its_own_tabs_and_the_brand_goes_to_the_front` pins on the server side.
const SITE_KEY = "site";

const ORIGINS = { kblab: "https://kblab.test", work: "https://work.kblab.test", agents: "https://agents.kblab.test", ops: "https://ops.kblab.test" };
const siteOf = (origin) => Object.keys(ORIGINS).find((k) => ORIGINS[k] === origin);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {}, contains: () => false } : k === "dataset" ? {} : k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});

// The elements the last page load asked for by id: the write-off banner is read from here.
let page = {};

// One page load of `url`, as the site `as` (the host's own by default): returns the URL it
// navigated to, or null when it stayed.
async function load(url, as) {
  const u = new URL(url);
  let went = null;
  const heard = {};
  const store = new Map();
  page = {};
  const location = {
    origin: u.origin, host: u.host, hash: u.hash, pathname: u.pathname, search: u.search, href: u.href,
    assign(to) { went ??= String(to); }, replace(to) { went ??= String(to); }, reload() { went ??= u.href; },
  };
  const meta = { content: JSON.stringify({ [SITE_KEY]: as ?? siteOf(u.origin), origins: ORIGINS, stale: false }) };
  const doc = {
    getElementById: (id) => (page[id] ??= id === "write-off" ? { hidden: true, innerHTML: "" } : el()), addEventListener(ev, f) { (heard[ev] ??= []).push(f); },
    querySelector: (q) => (q === 'meta[name="kb-site"]' ? meta : el()), querySelectorAll: () => [],
    createElement: () => Object.assign(el(), { innerHTML: "" }), body: el(), documentElement: el(), hidden: false,
  };
  const ctx = vm.createContext({
    console: { ...console, error() {}, warn() {} }, document: doc, location, URLSearchParams, URL,
    window: { addEventListener() {}, matchMedia: () => ({ matches: false, addEventListener() {} }) },
    history: { replaceState() {}, pushState() {} }, navigator: { userAgent: "test" },
    sessionStorage: { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k) },
    localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
    // A read never answers: the hop is decided before any read returns, and no board draws on stub data.
    fetch: () => new Promise(() => {}),
    EventSource: function () { return el(); }, setTimeout: () => 0, clearTimeout() {}, setInterval: () => 0, clearInterval() {},
    MutationObserver: function () { this.observe = () => {}; }, IntersectionObserver: function () { this.observe = () => {}; },
    ResizeObserver: function () { this.observe = () => {}; }, requestAnimationFrame: () => 0, customElements: { define() {}, get: () => undefined },
    HTMLElement: class {}, matchMedia: () => ({ matches: false, addEventListener() {} }),
  });
  for (const [f, src] of sources) {
    // A board script that needs a browser API the stub lacks may throw; app.js, which routes, may not,
    // else no hop would run and every case would pass on nothing.
    try { vm.runInContext(src, ctx, { filename: f }); } catch (e) { if (f === "app.js") throw e; }
    if (went) return went;
  }
  assert.equal(vm.runInContext("typeof leaveFor", ctx), "function", "app.js did not load: no hop ran");
  for (const f of heard.DOMContentLoaded || []) { try { f(); } catch (e) { /* a board's first draw on stub data */ } if (went) return went; }
  await new Promise((r) => setImmediate(r));
  return went;
}

// Follows a page's navigations up to `max` loads; returns every URL opened.
async function browse(url, max = 6) {
  const seen = [url];
  for (let i = 0; i < max; i++) {
    const to = await load(seen.at(-1));
    if (!to) return seen;
    seen.push(new URL(to, seen.at(-1)).href);
  }
  return seen;
}

const hosts = (seen) => seen.map((s) => new URL(s).host);



for (const site of Object.keys(ORIGINS)) {
  test(`a bare ${site} address stays on its own host`, async () => {
    assert.deepEqual(hosts(await browse(ORIGINS[site] + "/")), [new URL(ORIGINS[site]).host]);
  });
}

for (const hash of ["#flow", "#sessions", "#kblab", "#home", "#reports", "#infra", "#settings", "#nope", "#queue", "#fleet", "#jobs", "#agents", "#ops"]) {
  for (const site of Object.keys(ORIGINS)) {
    test(`${site} opened at ${hash} settles after at most one hop`, async () => {
      const seen = await browse(ORIGINS[site] + "/" + hash);
      assert.ok(seen.length <= 2, `bounced: ${seen.join(" -> ")}`);
    });
  }
}

// A write is accepted only from the origin the server builds for the host (hosts.rs same_origin):
// a page at another address says so at the top and links the one that works.
test("a page at an address the server refuses writes from says so, and the host's own address does not", async () => {
  await load("http://10.0.0.5:8799/", "agents");
  assert.equal(page["write-off"].hidden, false);
  assert.match(page["write-off"].innerHTML, /http:\/\/10\.0\.0\.5:8799 are refused/);
  assert.match(page["write-off"].innerHTML, /href="https:\/\/agents\.kblab\.test\//);
  await load(ORIGINS.agents + "/");
  assert.equal(page["write-off"].hidden, true, "no banner on the address writes come from");
});
