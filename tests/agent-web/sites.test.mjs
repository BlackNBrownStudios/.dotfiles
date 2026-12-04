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

// The meta's site key, as assets.rs `index_for` writes it (`json!({ "<key>": site.id, ... })`).
const assets = readFileSync(new URL("../src/assets.rs", dir), "utf8");
const SITE_KEY = assets.match(/json!\(\{ "(\w+)": site\.id, "origins"/)?.[1];

const ORIGINS = { kblab: "https://kblab.test", work: "https://work.kblab.test", agents: "https://agents.kblab.test", ops: "https://ops.kblab.test" };
const siteOf = (origin) => Object.keys(ORIGINS).find((k) => ORIGINS[k] === origin);

const el = () => new Proxy({}, {
  get: (t, k) => (k in t ? t[k] : k === "classList" ? { add() {}, remove() {}, toggle() {}, contains: () => false } : k === "dataset" ? {} : k === "style" ? {} : () => el()),
  set: (t, k, v) => { t[k] = v; return true; },
});

// One page load of `url`: returns the URL it navigated to, or null when it stayed.
async function load(url) {
  const u = new URL(url);
  let went = null;
  const heard = {};
  const store = new Map();
  const location = {
    origin: u.origin, host: u.host, hash: u.hash, pathname: u.pathname, search: u.search, href: u.href,
    assign(to) { went ??= String(to); }, replace(to) { went ??= String(to); }, reload() { went ??= u.href; },
  };
  const meta = { content: JSON.stringify({ [SITE_KEY]: siteOf(u.origin), origins: ORIGINS, stale: false }) };
  const doc = {
    getElementById: () => el(), addEventListener(ev, f) { (heard[ev] ??= []).push(f); },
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
    try { vm.runInContext(src, ctx, { filename: f }); } catch (e) { /* a stub the script needs is missing: the routing still runs */ }
    if (went) return went;
  }
  for (const f of heard.DOMContentLoaded || []) { try { f(); } catch (e) { /* as above */ } if (went) return went; }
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

test("the server's kb-site meta still names the site under the key this test writes", () => {
  assert.ok(SITE_KEY, "assets.rs index_for no longer builds the kb-site meta as json!({ \"<key>\": site.id, \"origins\" ...")
});

for (const site of Object.keys(ORIGINS)) {
  test(`a bare ${site} address stays on its own host`, async () => {
    assert.deepEqual(hosts(await browse(ORIGINS[site] + "/")), [new URL(ORIGINS[site]).host]);
  });
}

for (const hash of ["#flow", "#sessions", "#kblab", "#home", "#reports", "#infra", "#settings", "#nope", "#queue", "#fleet", "#jobs"]) {
  for (const site of Object.keys(ORIGINS)) {
    test(`${site} opened at ${hash} settles after at most one hop`, async () => {
      const seen = await browse(ORIGINS[site] + "/" + hash);
      assert.ok(seen.length <= 2, `bounced: ${seen.join(" -> ")}`);
    });
  }
}
