#!/usr/bin/env node
// Renders every agent-web table tab at phone width and records whether a phone can read it.
// No server and no auth: the page is assets::index() (dumped by an ignored Rust test), the
// static files are the checkout's, and /api/* is fixtures.mjs, all through Playwright routing.
//   node tests/agent-web/phone/render.mjs [--out dir] [--control] [--no-kit] [--wide] [--dark] [--api origin]
// The rows check: at 1280px every row of Home, Sessions and Releases is at most two lines tall; under --control the
// clamp of a long cell is taken off and it must be reported.
// --wide draws every tab at 1280px for a before-and-after look; it skips the phone checks.
// --dark draws every page in the dark colour scheme (ui.md rule 14); the checks are the same.
// --api answers /api/* from a running agent-web instead of the fixtures, so a change is seen on
// real data (lessons dotfiles.md: fixtures alone hide what real rows do); the session cookie is
// $AGENT_WEB_SESSION. The fixed clock is off, since the rows are live.
// --control forces body min-width 900px and fails unless every tab reports the overflow.
// The height budget: at a desktop size each tab and each of its inner tabs (app.js INNER_TABS), and
// each inner tab of a project page as big as the one that read 33,558 px (fixtures.mjs BIG_PROJECT),
// and each runner page in fixtures.mjs RUNNER_PAGES stays under BUDGET_SCREENS screens.
// --control opens every fold and shows every inner tab at once, the page before #1983, and fails
// unless the big project page reports it.
// The nav check (web-kit's <kb-shell>): at phone width the menu button shows, the list is hidden,
// a tap opens every group and tab, Escape closes it; at a desktop width the sidebar shows.
// The apps check (web-kit's `.kb-apps`): a page with an apps block shows its links as plain anchors when kb-shell.js
// does not load; with it, the Apps button opens and closes the list, by keyboard too (Tab reaches the button, Enter
// opens, Escape closes and returns focus), and aria-expanded follows. The block is injected into agent-web's page.
// --no-kit answers kb-shell.js with a 404 and fails unless the nav check reports no menu button.
// The cards check: Home at phone width shows every card, two across, and Needs you's head inside the
// first screen, and at phone and desk width each card starts one gap under the card above it; under
// --control it forces one card per row and the unpacked grid, and fails unless both are reported.
// The dialog check: each page head's dialog (Board's New row, Queue's Add to queue, Releases' Queue build) at
// phone and desk width (dialogCheck); under --control their phone layout is undone, and it fails unless that is reported.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { availableParallelism, homedir } from "node:os";
import { extname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { BIG_PROJECT, FIXTURES, NOW, RUNNER_PAGES, STACK_RULE_ROWS, pageRows } from "./fixtures.mjs";

const VIEWPORT = { width: 390, height: 844 };
const ORIGIN = "https://agent-web.invalid";
const WAIT_MS = 15000; // A guard on a tab that never draws, not a pacing delay.
const SCRATCH = join(homedir(), ".cache/agent-web-phone");
const ROOT = fileURLToPath(new URL("../../../", import.meta.url));
const WEB = join(ROOT, ".local/src/agent-web");
const STATIC = join(WEB, "static");
const KIT = join(ROOT, ".local/src/web-kit");
const WIDE = { width: 1280, height: 800 };
const NAV = { menu: "kb-shell .kb-menu", nav: "kb-shell .kb-nav", group: ".kb-nav .kb-group", item: ".kb-nav > [id^=tab-]", cur: "kb-shell .kb-cur", script: "kb-shell.js" };
const CONTROL_CSS = "body { min-width: 900px !important; }";
const DESK = { width: 1400, height: 900 };
const BUDGET_SCREENS = 3; // dashboards.md rule 4: no tab past three screens at 1400x900.
const UNFOLD_CSS = "[data-pin][hidden], [data-in][hidden] { display: block !important; }";

// Each tab's first data row; a tab with several tables names the one the brief measures, and a
// tab with inner tabs (app.js INNER_TABS) opens the one holding it (`inner`, `#tab/inner`). A second
// table on a tab is its own entry (`name`), scrolled to so its screenshot shows it.
const DATA_ROW = "tr:has(> td):not(.tfilters)";
const TABS = [
  { tab: "home", row: `#home tr.jr` },
  { tab: "reports", row: `#reports tr.wr` },
  { tab: "flow", row: `#flow tr.qr` },
  { tab: "projects", row: `#p-cards tr.jr` },
  { tab: "projects", name: "projects-all", inner: "all", row: `#p-all tr.jr` },
  { tab: "projects", name: "projects-coverage", inner: "coverage", row: `#p-cov tr.jr` },
  { tab: "projects", name: "projects-ladder", inner: "ladder", row: `#p-lstages tr.jr` },
  { tab: "projects", name: "projects-requirements", inner: "ladder", row: `#p-lreqs ${DATA_ROW}` },
  { tab: "sessions", row: `#ov-sessions tr.click` },
  { tab: "sessions", inner: "runners", name: "sessions-runners", row: `#ov-runners tr.wr` },
  { tab: "alerts", row: `#alerts tr.jr` },
  { tab: "infra", inner: "jobs", row: `#jobs tr.jr` },
  { tab: "infra", inner: "runs", name: "infra-runs", row: `#ci-runs tr.br` },
  { tab: "infra", inner: "pipelines", name: "infra-pipelines", row: `#ci-pipelines tr.pipr` },
  { tab: "infra", inner: "tests", name: "infra-tests", row: `#ci-tests tr.sr` },
  { tab: "infra", inner: "tests", name: "infra-flake", row: `#ci-tests [data-tbl="f"] ${DATA_ROW}` },
  { tab: "log", row: `#log-work ${DATA_ROW}` },
  { tab: "schedules", row: `#schedules tr.jr` },
  { tab: "costs", inner: "spend", row: `#costs-body ${DATA_ROW}` },
  { tab: "stack", inner: "skills", row: `#stack tr.jr` },
  { tab: "stack", inner: "flows", name: "stack-flows", row: `#stack tr.jf` },
  { tab: "releases", row: `#releases tr.jr` },
  { tab: "settings", inner: "intake", name: "settings-intake", row: `#settings [data-in="intake"] ${DATA_ROW}` },
  { tab: "settings", inner: "projects", name: "settings-projects", row: `#settings [data-in="projects"] ${DATA_ROW}` },
  { tab: "settings", inner: "switches", name: "settings-switches", row: `#settings [data-in="switches"] ${DATA_ROW}` },
  { tab: "settings", inner: "watches", name: "settings-watches", row: `#settings [data-in="watches"] ${DATA_ROW}` },
];

// The height pass: each tab, every inner tab of one (app.js INNER_TABS, read from the file so a new
// inner tab is measured with no edit here), then the big project page's inner tabs (PROJECT_PAGE).
// A tab is waited on by its TABS row, an inner tab by its own shown group, a project inner tab by
// its first section's heading.
const INNER = JSON.parse(readFileSync(join(STATIC, "app.js"), "utf8").match(/^const INNER_TABS = (.*);$/m)[1]);
const PAGE_HEAD = { overview: "p-needs", rows: "p-rows", deliverables: "p-build", releases: "p-versions", stage: "p-stage", activity: "p-shipped" };
const TALL = [
  ...TABS.filter((t) => !t.name).flatMap((t) => INNER[t.tab]
    ? INNER[t.tab].tabs.map(([id]) => ({ name: `${t.tab}/${id}`, hash: `${t.tab}/${id}`, el: t.tab, ready: `#${t.tab} [data-in="${id}"]:not([hidden])` }))
    : [{ name: t.tab, hash: t.tab, el: t.tab, ready: t.row }]),
  ...Object.entries(PAGE_HEAD).map(([inner, sec]) => ({ name: `project/${inner}`, big: true, hash: `projects/${BIG_PROJECT.profile}/${BIG_PROJECT.name}/${inner}`, el: "projects", ready: `#sec-${sec}` })),
  ...Object.keys(RUNNER_PAGES).map((name) => ({ name: `runner/${name}`, hash: `sessions/runners/${name}`, el: "sessions", ready: "#ov-runners .tiles" })),
];

const args = process.argv.slice(2);
const control = args.includes("--control");
const noKit = args.includes("--no-kit");
const wide = args.includes("--wide");
const dark = args.includes("--dark");
const apiAt = args.indexOf("--api");
const api = apiAt >= 0 ? args[apiAt + 1].replace(/\/$/, "") : null;
if (api && !process.env.AGENT_WEB_SESSION) throw new Error("--api needs AGENT_WEB_SESSION, the agent_web cookie of that instance");
const outAt = args.indexOf("--out");
const out = outAt >= 0 ? args[outAt + 1] : join(SCRATCH, (control ? "control" : noKit ? "no-kit" : wide ? "wide" : "out") + (dark ? "-dark" : ""));

// The versions npx pins do not match the cached browser, so both are named outright.
function playwright() {
  // PLAYWRIGHT_CORE_DIR is the pinned one tests/Dockerfile installs, which CI runs this in; set,
  // it is the only root, so a newer copy elsewhere cannot outrank the pin.
  const pinned = process.env.PLAYWRIGHT_CORE_DIR;
  if (pinned) return createRequire(join(pinned, "package.json"))("playwright-core");
  const npx = join(homedir(), ".npm/_npx");
  const roots = [join(SCRATCH, "node/node_modules/playwright-core"), ...(existsSync(npx) ? readdirSync(npx).map((d) => join(npx, d, "node_modules/playwright-core")) : [])].filter(existsSync);
  const version = (p) => JSON.parse(readFileSync(join(p, "package.json"), "utf8")).version;
  const root = roots.sort((a, b) => version(b).localeCompare(version(a), undefined, { numeric: true }))[0];
  if (!root) throw new Error(`no playwright-core under ${npx} or ${SCRATCH}/node`);
  return createRequire(join(root, "package.json"))("playwright-core");
}
// The test image installs the browser its pinned playwright-core names (tests/Dockerfile, under
// PLAYWRIGHT_BROWSERS_PATH), so that one wins when it is there.
function chromium(pw) {
  const own = pw.chromium.executablePath();
  if (own && existsSync(own)) return own;
  const path = ["chromium-1208", "chromium-1200"].map((d) => join(homedir(), ".cache/ms-playwright", d, "chrome-linux64/chrome")).find(existsSync);
  if (!path) throw new Error("no cached chromium-1208 or chromium-1200 under ~/.cache/ms-playwright");
  return path;
}

// The page and CSP exactly as the server fills them, never a dump left over from another checkout:
// each run dumps into its own directory, so harness runs from two worktrees at once never read each
// other's page. The target is the crate's own, which CI also uses, so no copy under SCRATCH piles up unreaped.
function dumpIndex() {
  mkdirSync(SCRATCH, { recursive: true });
  const dir = mkdtempSync(join(SCRATCH, "dump-"));
  const path = join(dir, "index.html");
  const r = spawnSync("cargo", ["test", "--quiet", "assets::tests::dump_index_for_phone_harness", "--", "--ignored", "--exact"], { cwd: WEB, env: { ...process.env, AGENT_WEB_INDEX_OUT: path, CARGO_TARGET_DIR: process.env.CARGO_TARGET_DIR || join(WEB, "target") }, encoding: "utf8" });
  try {
    if (r.status !== 0) throw new Error(`dumping assets::index() failed:\n${r.stdout}\n${r.stderr}`);
    return { index: readFileSync(path, "utf8"), csp: readFileSync(`${path}.csp`, "utf8"), roles: JSON.parse(readFileSync(`${path}.roles`, "utf8")) };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

// The server's Column carries each column's phone role; the fixtures name only the keys, so the
// roles come from hub-core itself, matched on the table's whole column list. A fixture table that
// matches none has drifted from the server; it is named with the hub-core table nearest it.
function withRoles(body, roles, drift) {
  const byColumns = new Map(roles.map((t) => [[...t.columns].sort().join(), t]));
  const walk = (v) => {
    if (Array.isArray(v)) return v.map(walk);
    if (!v || typeof v !== "object") return v;
    const out = Object.fromEntries(Object.entries(v).map(([k, x]) => [k, walk(x)]));
    if (!Array.isArray(v.columns) || !v.columns[0]?.key) return out;
    const keys = v.columns.map((c) => c.key);
    const t = byColumns.get([...keys].sort().join());
    if (t) out.columns = out.columns.map((c) => ({ ...c, role: c.key === t.lead ? "lead" : t.glance.includes(c.key) ? "glance" : "" }));
    else drift.add(driftLine(keys, roles));
    return out;
  };
  return walk(body);
}
function driftLine(keys, roles) {
  const near = roles.map((t) => ({ t, shared: t.columns.filter((k) => keys.includes(k)).length })).sort((a, b) => b.shared - a.shared)[0]?.t;
  if (!near) return `fixture columns [${keys}] match no hub-core table`;
  const missing = near.columns.filter((k) => !keys.includes(k)), extra = keys.filter((k) => !near.columns.includes(k));
  return `fixture columns [${keys}] match no hub-core table; nearest (lead ${near.lead}) ${missing.length ? `lacks [${missing}]` : ""}${extra.length ? ` has extra [${extra}]` : ""}`;
}

const JS = "text/javascript; charset=utf-8";
const TYPES = { ".css": "text/css; charset=utf-8", ".js": JS, ".woff2": "font/woff2", ".html": "text/html; charset=utf-8" };
const NOSNIFF = { "x-content-type-options": "nosniff", "referrer-policy": "same-origin" };

// agent-web serves its own static files and web-kit's under one flat /static/ (assets.rs FILES).
function staticFile(name) {
  if (noKit && name === NAV.script) return { status: 404, contentType: "text/plain", body: "no-kit control", headers: NOSNIFF };
  const path = [join(STATIC, name), join(KIT, name)].find(existsSync) || join(STATIC, name);
  if (!existsSync(path)) return { status: 404, contentType: "text/plain", body: `no ${name}`, headers: NOSNIFF };
  const raw = readFileSync(path);
  const body = name.endsWith(".css") ? raw.toString("utf8").replaceAll("{{v}}", "harness") : raw;
  return { status: 200, contentType: TYPES[extname(name)], body, headers: NOSNIFF };
}

async function wire(context, page, { index, csp, roles }, seen) {
  await context.route("**/*", async (route) => {
    const url = new URL(route.request().url());
    if (url.origin !== ORIGIN) return route.abort();
    const path = url.pathname;
    if (api && path.startsWith("/api/")) {
      const headers = { cookie: `agent_web=${process.env.AGENT_WEB_SESSION}` };
      return route.fulfill({ response: await route.fetch({ url: api + path + url.search, headers }) });
    }
    if (path === "/") return route.fulfill({ status: 200, contentType: TYPES[".html"], body: index, headers: { ...NOSNIFF, "content-security-policy": csp } });
    if (path.startsWith("/static/")) return route.fulfill(staticFile(path.slice("/static/".length)));
    // A fixture keyed with its query (`/api/queue/candidates?counts=1`) answers that read only.
    const key = (path + url.search) in FIXTURES ? path + url.search : path;
    if (!(key in FIXTURES) && path.startsWith("/api/")) seen.unfixtured.add(path);
    const body = key in FIXTURES ? FIXTURES[key] : {};
    return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(withRoles(body, roles, seen.drift)) });
  });
  page.on("pageerror", (e) => seen.errors.push(`pageerror: ${e.message}`));
  page.on("console", (m) => { if (m.type() === "error") seen.errors.push(`console: ${m.text()}`); });
}

// Runs in the page. Every width is against the viewport constant: a phone zooms out to fit a page
// that is too wide, which grows innerWidth to match and would read as no overflow.
function measure({ width, row: selector }) {
  // A closed fold keeps its boxes in layout (content-visibility), so it is ruled out by name.
  const shown = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && !e.closest("details:not([open])"); };
  const scrollBox = (e) => {
    for (let p = e.parentElement; p; p = p.parentElement) if (["auto", "scroll"].includes(getComputedStyle(p).overflowX)) return p;
    return e.parentElement;
  };
  let widest = null;
  for (const t of document.querySelectorAll("table")) if (shown(t) && (!widest || t.scrollWidth > widest.scrollWidth)) widest = t;
  const row = [...document.querySelectorAll(selector)].find(shown) || null;
  const marked = row && row.querySelector('td[data-role="lead"]');
  const lead = marked || (row && [...row.children].sort((a, b) => b.textContent.trim().length - a.textContent.trim().length)[0]);
  const box = lead && lead.getBoundingClientRect();
  return {
    pageOverflowX: document.documentElement.scrollWidth - width,
    firstRowTop: row ? Math.round(row.getBoundingClientRect().top + window.scrollY) : null,
    tableOverflowX: widest ? widest.scrollWidth - scrollBox(widest).clientWidth : null,
    leadVisible: box ? box.left >= 0 && box.right <= width : null,
    leadMethod: marked ? "data-role" : lead ? "widest-text" : null,
    badText: document.body.innerText.match(/.{0,50}(\b(undefined|NaN)\b|\[object ).{0,20}/)?.[0] ?? null,
  };
}

// A fresh page at a viewport with the clock fixed, the live stream stubbed and every request
// answered by wire(); every check opens its pages through this.
async function openPage(browser, page0, viewport, phone) {
  const context = await browser.newContext({ viewport, deviceScaleFactor: phone ? 2 : 1, hasTouch: phone, isMobile: phone, locale: "en-US", timezoneId: "America/Los_Angeles", colorScheme: dark ? "dark" : "light" });
  const page = await context.newPage();
  const seen = { errors: [], unfixtured: new Set(), drift: new Set() };
  if (!api) await context.clock.setFixedTime(new Date(NOW * 1000));
  await page.addInitScript(() => {
    window.EventSource = class {
      constructor(url) { this.url = url; this.readyState = 1; setTimeout(() => { if (this.onopen) this.onopen({}); }, 0); }
      addEventListener() {}
      close() { this.readyState = 2; }
    };
  });
  await wire(context, page, page0, seen);
  return { context, page, seen };
}

async function renderTab(browser, spec, page0) {
  const { context, page, seen } = await openPage(browser, page0, wide ? WIDE : VIEWPORT, !wide);
  const result = { tab: spec.name || spec.tab, pageOverflowX: null, firstRowTop: null, tableOverflowX: null, leadVisible: null, leadMethod: null };
  try {
    await page.goto(`${ORIGIN}/#${spec.tab}${spec.inner ? "/" + spec.inner : ""}`, { waitUntil: "load" });
    if (control) await page.addStyleTag({ content: CONTROL_CSS });
    await page.waitForLoadState("networkidle");
    if (spec.open) await page.evaluate((id) => { document.getElementById(id).open = true; }, spec.open);
    await page.waitForSelector(spec.row, { state: "visible", timeout: WAIT_MS });
    await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
    if (spec.name) await page.locator(spec.row).first().scrollIntoViewIfNeeded();
    const { badText, ...numbers } = await page.evaluate(measure, { width: (wide ? WIDE : VIEWPORT).width, row: spec.row });
    Object.assign(result, numbers);
    if (badText) seen.errors.push(`a fixture field is missing: the page shows "${badText}"`);
  } catch (e) {
    seen.errors.push(`no row: ${e.message.split("\n")[0]}`);
  }
  await page.screenshot({ path: join(out, `${spec.name || spec.tab}.png`) }).catch((e) => seen.errors.push(`screenshot: ${e.message}`));
  await context.close();
  seen.errors.push(...seen.drift);
  if (seen.unfixtured.size) seen.errors.push(`no fixture, answered {}: ${[...seen.unfixtured].join(", ")}`);
  return { ...result, errors: seen.errors };
}

// One page's height at a desktop size: the document's, or its tab element's when that scrolls
// inside its own box. Under --control every fold is opened and every inner tab shown first.
// A drifted fixture fails it, and so does any read the page makes with no fixture (renderTab
// likewise): a page answered {} draws short and passes the budget for the wrong reason, or throws
// in a coalesced refresh that only warns, and then draws or not by which read lands first.
async function heightOf(browser, spec, page0) {
  const { context, page, seen } = await openPage(browser, page0, DESK, false);
  const result = { page: spec.name, big: !!spec.big, height: null, errors: seen.errors };
  try {
    await page.goto(`${ORIGIN}/#${spec.hash}`, { waitUntil: "load" });
    await page.waitForLoadState("networkidle");
    await page.waitForSelector(spec.ready, { state: "visible", timeout: WAIT_MS });
    if (control) {
      await page.addStyleTag({ content: UNFOLD_CSS });
      await page.evaluate(() => { for (const d of document.querySelectorAll("details")) d.open = true; });
    }
    await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
    result.height = await page.evaluate((id) => Math.max(document.documentElement.scrollHeight, document.getElementById(id)?.scrollHeight || 0), spec.el);
  } catch (e) {
    seen.errors.push(`no page: ${e.message.split("\n")[0]}`);
  }
  await page.screenshot({ path: join(out, `tall-${spec.name.replace("/", "-")}.png`) }).catch((e) => seen.errors.push(`screenshot: ${e.message}`));
  await context.close();
  seen.errors.push(...seen.drift);
  if (seen.unfixtured.size) seen.errors.push(`no fixture, answered {}: ${[...seen.unfixtured].join(", ")}`);
  return result;
}

// One row, one height (ui.md rule 9): at 1280px a data row of Home, Sessions and Releases is at most two
// lines of text, however long its cells are, so 50 rows still fit a screen. ROW_MAX_PX is two 13px lines at 1.5
// plus the cell padding and the hairline, with a little room. `css` is the --control breakage: the clamp of a
// long cell taken off, which must be reported.
const ROW_MAX_PX = 58;
const ROWS_CHECKED = [["home", "#home tr.jr"], ["sessions", "#ov-sessions tr.click"], ["releases", "#releases tr.jr"]];
const ROWS_CONTROL_CSS = ".c2, .c12 { display: block !important; -webkit-line-clamp: unset !important; white-space: normal !important; max-width: 14ch !important; }";
async function rowsCheck(browser, page0, css) {
  const errors = [];
  for (const [tab, row] of ROWS_CHECKED) {
    const { context, page, seen } = await openPage(browser, page0, WIDE, false);
    try {
      await page.goto(`${ORIGIN}/#${tab}`, { waitUntil: "load" });
      await page.waitForLoadState("networkidle");
      await page.waitForSelector(row, { state: "visible", timeout: WAIT_MS });
      if (css) await page.addStyleTag({ content: css });
      await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
      const tall = await page.evaluate(({ row, max }) => [...document.querySelectorAll(row)]
        .map((tr) => ({ px: Math.round(tr.getBoundingClientRect().height), what: tr.textContent.trim().replace(/\s+/g, " ").slice(0, 40) }))
        .filter((r) => r.px > max), { row, max: ROW_MAX_PX });
      if (tall.length) errors.push(`${tab}: ${tall.length} row(s) taller than ${ROW_MAX_PX}px at 1280px, the tallest ${Math.max(...tall.map((r) => r.px))}px ("${tall[0].what}")`);
    } catch (e) {
      errors.push(`${tab}: ${e.message.split("\n")[0]}`);
    }
    await context.close();
    errors.push(...seen.errors);
  }
  return errors;
}

// The dialog check (ui.md rule 7, web-kit's dialog): Board's New row opens it. At phone width it is a
// bottom sheet the width of the screen, nothing in it scrolls sideways, its submit button is on the
// screen and every field's text is at least 16px (under that iOS zooms on focus). At a desktop width
// it is a panel at most DLG_MAX_PX wide, centred. At both, Escape closes it and a reopen keeps the
// draft. `css` is the --control breakage: the phone block undone, which must be reported.
const DLG_MAX_PX = 560;
// Each dialog a page head opens: the page, its id, and the field that takes focus and the typed draft.
const DLGS = [
  { name: "new-row", hash: "projects/all", id: "b-new", field: "#b-text" },
  { name: "flow", hash: "flow", id: "q-new", field: "#q-task" },
  { name: "build", hash: "releases", id: "rel-new", field: '[data-bf="version"]' },
];
const DLG_CONTROL_CSS = "dialog.kb-dlg { width: 560px !important; max-width: none !important; margin: auto !important; } dialog.kb-dlg input, dialog.kb-dlg select { font-size: 13px !important; }";
async function dialogCheck(browser, page0, css) {
  const errors = [];
  for (const D of DLGS) {
    const open = `[data-dlgopen="${D.id}"]`, dlg = `dialog#${D.id}`;
    for (const [width, viewport, phone] of [["phone", VIEWPORT, true], ["desk", WIDE, false]]) {
      const name = `${D.name} ${width}`;
      const { context, page, seen } = await openPage(browser, page0, viewport, phone);
      try {
        await page.goto(`${ORIGIN}/#${D.hash}`, { waitUntil: "load" });
        await page.waitForLoadState("networkidle");
        if (css) await page.addStyleTag({ content: css });
        await page.click(open, { timeout: WAIT_MS });
        await page.waitForSelector(`${dlg}[open]`, { state: "visible", timeout: WAIT_MS });
        await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
        await page.screenshot({ path: join(out, `dialog-${D.name}-${width}.png`) });
        const m = await page.evaluate(({ dlg, field }) => {
          const d = document.querySelector(dlg), r = d.getBoundingClientRect();
          const go = d.querySelector("button[type=submit]").getBoundingClientRect();
          const small = [...d.querySelectorAll("input:not([type=checkbox]), select, textarea")].map((f) => parseFloat(getComputedStyle(f).fontSize)).filter((px) => px < 16);
          const wide = [...d.querySelectorAll("*")].filter((el) => el.scrollWidth > el.clientWidth + 1 && getComputedStyle(el).overflowX !== "visible").length;
          const f = document.activeElement;
          return { left: r.left, right: r.right, width: r.width, bottom: r.bottom, vw: innerWidth, vh: innerHeight, goBottom: go.bottom, goRight: go.right, small, wide, focused: !!f && f.matches(field), on: f ? f.id || f.tagName : "" };
        }, { dlg, field: D.field });
        if (phone) {
          if (Math.abs(m.left) > 1 || Math.abs(m.right - m.vw) > 1) errors.push(`${name}: the dialog spans ${Math.round(m.left)}..${Math.round(m.right)}px, not the screen's 0..${m.vw}px`);
          if (Math.abs(m.bottom - m.vh) > 1) errors.push(`${name}: the dialog ends at ${Math.round(m.bottom)}px, not on the screen's bottom edge ${m.vh}px`);
          if (m.goBottom > m.vh || m.goRight > m.vw) errors.push(`${name}: the submit button is off the screen`);
          if (m.small.length) errors.push(`${name}: ${m.small.length} field(s) under 16px text (${m.small[0]}px), so iOS zooms on focus`);
        } else {
          if (m.width > DLG_MAX_PX) errors.push(`${name}: the dialog is ${Math.round(m.width)}px wide, over ${DLG_MAX_PX}px`);
          if (Math.abs(m.left - (m.vw - m.right)) > 2) errors.push(`${name}: the dialog is not centred (${Math.round(m.left)}px left, ${Math.round(m.vw - m.right)}px right)`);
        }
        if (m.wide) errors.push(`${name}: ${m.wide} element(s) in the dialog scroll sideways`);
        if (!m.focused) errors.push(`${name}: the first field is not focused on open (${m.on || "nothing"})`);
        await page.fill(D.field, "9.9.9");
        await page.keyboard.press("Escape");
        if (await page.locator(`${dlg}[open]`).count()) errors.push(`${name}: Escape did not close the dialog`);
        await page.click(open);
        if ((await page.inputValue(D.field)) !== "9.9.9") errors.push(`${name}: the draft was lost on reopen`);
      } catch (e) {
        errors.push(`${name}: ${e.message.split("\n")[0]}`);
      }
      await context.close();
      errors.push(...seen.errors);
    }
  }
  return errors;
}

// The shell at phone width, closed then open then Escaped, and at a desktop width. Each failed
// expectation is one error line; screenshots go beside the tabs' (nav-*.png).
async function navCheck(browser, page0) {
  const errors = [];
  const expect = (ok, what) => { if (!ok) errors.push(what); };
  const shown = (page, sel) => page.locator(sel).first().isVisible().catch(() => false);
  for (const [name, viewport, phone] of [["phone", VIEWPORT, true], ["wide", WIDE, false]]) {
    const { context, page, seen } = await openPage(browser, page0, viewport, phone);
    try {
      await page.goto(`${ORIGIN}/#home`, { waitUntil: "load" });
      await page.waitForLoadState("networkidle");
      await page.evaluate(async () => { await document.fonts.ready; });
      const items = await page.locator(NAV.item).count();
      const groups = await page.locator(NAV.group).count();
      expect(items >= 2 && groups >= 1, `${name}: ${items} tabs and ${groups} group headings in the nav`);
      if (phone) {
        expect(await shown(page, NAV.menu), `${name}: no menu button`);
        expect(!(await shown(page, NAV.nav)), `${name}: the tab list shows before the menu is opened`);
        const cur = (await page.locator(NAV.cur).first().textContent().catch(() => "")) || "";
        expect(cur.trim() === "Home", `${name}: current tab label is "${cur.trim()}", not Home`);
        await page.screenshot({ path: join(out, `nav-${name}-closed.png`) });
        if (await shown(page, NAV.menu)) {
          await page.locator(NAV.menu).first().click();
          expect(await shown(page, NAV.nav), `${name}: the menu did not open the tab list`);
          const visible = await page.locator(NAV.item).evaluateAll((es) => es.filter((e) => e.getBoundingClientRect().height > 0).length);
          expect(visible === items, `${name}: ${visible} of ${items} tabs visible in the open menu`);
          const groupsShown = await page.locator(NAV.group).evaluateAll((es) => es.filter((e) => e.getBoundingClientRect().height > 0).length);
          expect(groupsShown === groups, `${name}: ${groupsShown} of ${groups} group headings visible in the open menu`);
          await page.screenshot({ path: join(out, `nav-${name}-open.png`) });
          await page.keyboard.press("Escape");
          expect(!(await shown(page, NAV.nav)), `${name}: Escape did not close the menu`);
        }
      } else {
        expect(await shown(page, NAV.nav), `${name}: the sidebar is not shown`);
        expect(!(await shown(page, NAV.menu)), `${name}: the menu button shows on a wide screen`);
        await page.screenshot({ path: join(out, `nav-${name}.png`) });
      }
      const over = await page.evaluate((w) => document.documentElement.scrollWidth - w, viewport.width);
      expect(over <= 0, `${name}: the page scrolls sideways by ${over}px`);
    } catch (e) {
      errors.push(`${name}: ${e.message.split("\n")[0]}`);
    }
    errors.push(...[...seen.errors, ...seen.drift].filter(() => !noKit).map((e) => `${name}: ${e}`));
    await context.close();
  }
  return errors;
}

// A page carrying a `.kb-apps` block, the markup contract in web-kit/README.md. agent-web has none of its own, so
// the harness adds one beside the brand; a site's real app list lives only in its own HTML.
const APPS_FIXTURE = ["Hub", "Trader", "Notes"];
const APPS = { btn: "kb-shell .kb-apps-btn", links: "kb-shell > .kb-apps > a" };
const withApps = (page0) => ({ ...page0, index: page0.index.replace('<h1 class="kb-brand">', `<nav class="kb-apps" aria-label="Apps">${APPS_FIXTURE.map((n) => `<a href="#app-${n.toLowerCase()}">${n}</a>`).join("")}</nav><h1 class="kb-brand">`) });

// Each width twice: without kb-shell.js every link is a visible anchor and there is no button; with it the button
// is the only thing shown until it opens the list. Each failed expectation is one error line.
async function appsCheck(browser, page0) {
  const errors = [];
  const expect = (ok, what) => { if (!ok) errors.push(what); };
  const shown = (page, sel) => page.locator(sel).first().isVisible().catch(() => false);
  const visibleLinks = (page) => page.locator(APPS.links).evaluateAll((es) => es.filter((e) => e.getBoundingClientRect().height > 0 && e.getBoundingClientRect().width > 0).length);
  const state = (page) => page.evaluate((sel) => ({ attr: document.querySelector("kb-shell").hasAttribute("apps-open"), expanded: document.querySelector(sel).getAttribute("aria-expanded"), focused: document.activeElement === document.querySelector(sel) }), APPS.btn);
  for (const [width, viewport, phone] of [["phone", VIEWPORT, true], ["wide", WIDE, false]]) {
    for (const script of [false, true]) {
      const name = `${width} ${script ? "with" : "without"} script`;
      const { context, page, seen } = await openPage(browser, withApps(page0), viewport, phone);
      try {
        if (!script) await page.route(/\/static\/kb-shell\.js/, (route) => route.fulfill({ status: 404, contentType: "text/plain", body: "no script" }));
        await page.goto(`${ORIGIN}/#home`, { waitUntil: "load" });
        await page.waitForLoadState("networkidle");
        await page.evaluate(async () => { await document.fonts.ready; });
        const total = await page.locator(APPS.links).count();
        expect(total === APPS_FIXTURE.length, `${name}: ${total} app links in the page, not ${APPS_FIXTURE.length}`);
        if (!script) {
          expect(!(await shown(page, APPS.btn)), `${name}: an Apps button shows with no script`);
          const vis = await visibleLinks(page);
          expect(vis === total, `${name}: ${vis} of ${total} app links visible as plain anchors`);
          await page.screenshot({ path: join(out, `apps-${width}-no-js.png`) });
        } else {
          expect(await shown(page, APPS.btn), `${name}: no Apps button`);
          expect((await visibleLinks(page)) === 0, `${name}: the app links show before the button is used`);
          expect((await state(page)).expanded === "false", `${name}: aria-expanded is not false when closed`);
          let reached = false;
          // The walk starts at the top of the page: a blur alone leaves Chromium's Tab start at the
          // `#home` fragment once its section is shown, and Home holds more links than the walk.
          await page.evaluate(() => { const b = document.body; document.activeElement?.blur(); b.tabIndex = -1; b.focus(); b.removeAttribute("tabindex"); });
          for (let i = 0; i < 40 && !reached; i++) { await page.keyboard.press("Tab"); reached = (await state(page)).focused; }
          expect(reached, `${name}: Tab does not reach the Apps button`);
          if (reached) {
            await page.keyboard.press("Enter");
            const open = await state(page);
            expect(open.attr && open.expanded === "true", `${name}: Enter did not open the menu with aria-expanded true (open ${open.attr}, expanded ${open.expanded})`);
            const vis = await visibleLinks(page);
            expect(vis === total, `${name}: ${vis} of ${total} app links visible in the open menu`);
            await page.screenshot({ path: join(out, `apps-${width}-open.png`) });
            await page.keyboard.press("Escape");
            const shut = await state(page);
            expect(!shut.attr && shut.expanded === "false", `${name}: Escape did not close the menu with aria-expanded false (open ${shut.attr}, expanded ${shut.expanded})`);
            expect(shut.focused, `${name}: Escape did not return focus to the Apps button`);
            expect((await visibleLinks(page)) === 0, `${name}: the app links still show after Escape`);
            await page.locator(APPS.btn).first().click();
            expect((await state(page)).attr, `${name}: a click on the button did not open the menu`);
            await page.mouse.click(viewport.width / 2, viewport.height - 20);
            const away = await state(page);
            expect(!away.attr && away.expanded === "false", `${name}: a click outside did not close the menu (open ${away.attr}, expanded ${away.expanded})`);
            await page.locator(APPS.btn).first().click();
            await page.locator(APPS.links).first().evaluate((a) => a.addEventListener("click", (e) => e.preventDefault(), { once: true }));
            await page.locator(APPS.links).first().click();
            const pick = await state(page);
            expect(!pick.attr && pick.focused, `${name}: picking an app did not close the menu with focus on the button (open ${pick.attr}, focused ${pick.focused})`);
          }
        }
        const over = await page.evaluate((w) => document.documentElement.scrollWidth - w, viewport.width);
        expect(over <= 0, `${name}: the page scrolls sideways by ${over}px`);
      } catch (e) {
        errors.push(`${name}: ${e.message.split("\n")[0]}`);
      }
      errors.push(...seen.errors.filter((e) => script || !e.startsWith("console:")).map((e) => `${name}: ${e}`));
      await context.close();
    }
  }
  return errors;
}

// Home's cards at phone width: every card shown (none inside a closed fold), two across, the whole
// grid and the Needs you head under it inside the first screen (dashboards.md, Tile and Needs-you patterns).
// At phone and desk width each card starts one gap under the card above it in its column (cards.js
// packCards), never under the tallest card of a grid row. `css` is the --control breakage: one card
// per row on the phone and the unpacked grid on the desk, each of which must be reported.
const CARDS_CONTROL_CSS = "#home .kgrid { grid-template-columns: 1fr !important; }";
const PACK_CONTROL_CSS = "#home .kgrid.packed { grid-auto-rows: auto !important; row-gap: 10px !important; } #home .kcard { grid-row-end: auto !important; }";
async function homeCards(browser, page0, viewport, phone, css, shot, judge) {
  const errors = [];
  const { context, page, seen } = await openPage(browser, page0, viewport, phone);
  try {
    await page.goto(`${ORIGIN}/#home`, { waitUntil: "load" });
    await page.waitForLoadState("networkidle");
    await page.waitForSelector("#home .kcard", { state: "attached", timeout: WAIT_MS });
    if (css) await page.addStyleTag({ content: css });
    await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
    const c = await page.evaluate(() => {
      const all = [...document.querySelectorAll("#home .kcard")];
      const box = (e) => e.getBoundingClientRect();
      const shown = all.filter((e) => box(e).height > 0 && !e.closest("details:not([open])")).map((e) => ({ card: e.dataset.card, b: box(e) }));
      const grid = document.querySelector("#home .kgrid");
      const gap = grid ? parseFloat(getComputedStyle(grid).columnGap) || 0 : 0;
      const col = (x) => Math.round(x.b.left);
      // Each card's space above it: to the bottom of the nearest card above it in its column.
      const gaps = shown.map((x) => {
        const above = shown.filter((o) => col(o) === col(x) && o.b.bottom <= x.b.top + 0.5);
        return above.length ? { card: x.card, px: Math.round(x.b.top - Math.max(...above.map((o) => o.b.bottom))) } : null;
      }).filter((g) => g && g.px > gap + 1.5);
      const need = document.getElementById("home-need-head");
      return { all: all.length, shown: shown.length, cols: new Set(shown.map(col)).size, gap, gaps,
        bottom: shown.length ? Math.round(Math.max(...shown.map((x) => x.b.bottom + window.scrollY))) : null,
        need: need ? Math.round(box(need).bottom + window.scrollY) : null };
    });
    errors.push(...judge(c));
    for (const g of c.gaps) errors.push(`${viewport.width}px: the ${g.card} card starts ${g.px}px under the card above it, not one ${c.gap}px gap`);
  } catch (e) {
    errors.push(e.message.split("\n")[0]);
  }
  await page.screenshot({ path: join(out, shot) }).catch((e) => errors.push(`screenshot: ${e.message}`));
  errors.push(...seen.errors, ...seen.drift);
  await context.close();
  return errors;
}
const cardsCheck = (browser, page0, css = null) => homeCards(browser, page0, VIEWPORT, true, css, "home-cards.png", (c) => [
  ...(c.shown < c.all || !c.all ? [`${c.shown} of ${c.all} cards shown`] : []),
  ...(c.shown > 1 && c.cols !== 2 ? [`${c.shown} cards in ${c.cols} column(s), not two across`] : []),
  ...(c.bottom > VIEWPORT.height ? [`the cards end at ${c.bottom}px, past the first screen (${VIEWPORT.height}px)`] : []),
  ...(c.need == null || c.need > VIEWPORT.height ? [`the Needs you head ends at ${c.need}px, not inside the first screen`] : []),
]);
const packCheck = (browser, page0, css = null) => homeCards(browser, page0, DESK, false, css, "home-cards-desk.png", (c) => (c.all ? [] : ["no cards drawn"]));

// The shared pager (table.js tblPager over hub_core::table::page), on Stack Rules: the server's
// first page only, every page reachable, next reads page 2 with the page in the URL, and a search
// opens page 1 again. Under --control the summary loses its pager, which must be reported.
async function pagerCheck(browser, page0, strip = false) {
  const errors = [];
  const { context, page, seen } = await openPage(browser, page0, VIEWPORT, true);
  if (strip) await page.route("**/api/stack*", async (route) => {
    const u = new URL(route.request().url()), key = (u.pathname + u.search) in FIXTURES ? u.pathname + u.search : u.pathname;
    const body = structuredClone(FIXTURES[key] || {});
    for (const t of [body.table, body.agents?.table, body.hooks?.table, body.rules?.table]) if (t) delete t.pager;
    await route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(body) });
  });
  const per = pageRows("rules"), pages = Math.ceil(STACK_RULE_ROWS.length / per);
  const block = `#stack [data-tbl="r"]`;
  const look = () => page.evaluate((block) => {
    const b = document.querySelector(block), nav = b?.querySelector(".tpager");
    return { rows: [...(b?.querySelectorAll("table.tbl tr[title]") || [])].map((tr) => tr.cells[2]?.textContent), pager: nav ? nav.textContent : null,
      nums: nav ? [...nav.querySelectorAll("button")].map((x) => x.textContent).filter((x) => /^\d+$/.test(x)) : [], hash: location.hash,
      under: !!nav?.previousElementSibling?.querySelector("table.tbl") };
  }, block);
  try {
    await page.goto(`${ORIGIN}/#stack/rules`, { waitUntil: "load" });
    await page.waitForSelector(`${block} table.tbl tr[title]`, { state: "attached", timeout: WAIT_MS });
    let v = await look();
    if (v.pager == null) throw new Error(`no pager under Rules (${v.rows.length} rows drawn)`);
    if (v.rows.length !== per) errors.push(`page 1 draws ${v.rows.length} rows, not ${per}`);
    if (!v.under) errors.push("the pager is not directly under its table");
    if (!v.nums.includes(String(pages))) errors.push(`the pager does not reach page ${pages}: ${v.pager}`);
    if (!v.pager.includes(`rows 1-${per} of ${STACK_RULE_ROWS.length}`)) errors.push(`page 1 reads "${v.pager}"`);
    await page.click(`${block} .tpager button:text-is("next")`);
    await page.waitForFunction(({ block, from }) => document.querySelector(`${block} .tpager`)?.textContent.includes(`rows ${from}-`), { block, from: per + 1 }, { timeout: WAIT_MS });
    v = await look();
    if (v.rows[0] !== STACK_RULE_ROWS[per].number) errors.push(`page 2 starts on number ${v.rows[0]}, not ${STACK_RULE_ROWS[per].number}`);
    if (!v.hash.includes("rpg=2")) errors.push(`page 2 is not in the URL: ${v.hash}`);
    await page.locator(`${block} .tpager`).scrollIntoViewIfNeeded();
    await page.screenshot({ path: join(out, "pager-stack-rules.png") });
    await page.fill("#stk-r-q", "x");
    v = await look();
    if (v.hash.includes("rpg=")) errors.push(`a search keeps the page: ${v.hash}`);
  } catch (e) {
    errors.push(e.message.split("\n")[0]);
  }
  errors.push(...seen.errors, ...seen.drift);
  await context.close();
  return errors;
}

function print(results) {
  const cols = ["tab", "pageOverflowX", "firstRowTop", "tableOverflowX", "leadVisible", "leadMethod"];
  const cells = [cols, ...results.map((r) => cols.map((c) => String(r[c])))];
  const widths = cols.map((_, i) => Math.max(...cells.map((row) => row[i].length)));
  for (const row of cells) console.log(row.map((c, i) => c.padEnd(widths[i])).join("  "));
  for (const r of results) for (const e of r.errors) console.log(`ERROR ${r.tab}: ${e}`);
}

// Every check opens its own context and reads no other's state, so they run PAGES_AT_ONCE at a time.
// One after another they took 64 s, the slowest step of the rust job, itself the gate's critical
// path in half its pull-request runs (ar-3036). Each list keeps its order, so the output does too.
// Never more than the cores, so WAIT_MS stays a hang guard on a small runner; one at a time against
// a live --api instance, which serves real reads.
const PAGES_AT_ONCE = api ? 1 : Math.min(4, availableParallelism());
function limiter(n) {
  let free = n;
  const queue = [];
  return async (fn) => {
    if (free) free--;
    else await new Promise((go) => queue.push(go));
    try {
      return await fn();
    } finally {
      const go = queue.shift();
      if (go) go();
      else free++;
    }
  };
}

async function main() {
  mkdirSync(out, { recursive: true });
  const page = dumpIndex();
  const pw = playwright();
  const browser = await pw.chromium.launch({ headless: true, executablePath: chromium(pw) });
  const slot = limiter(PAGES_AT_ONCE);
  // --control proves the overflow detector alone; the nav check has its own control, --no-kit.
  const [appsErrors, navErrors, phoneCardErrors, deskCardErrors, pagerErrors, rowErrors, dialogErrors, results, heights] = await Promise.all([
    control || wide || noKit ? [] : slot(() => appsCheck(browser, page)),
    control || wide ? [] : slot(() => navCheck(browser, page)),
    wide || noKit ? [] : slot(() => cardsCheck(browser, page, control ? CARDS_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => packCheck(browser, page, control ? PACK_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => pagerCheck(browser, page, control)),
    wide || noKit ? [] : slot(() => rowsCheck(browser, page, control ? ROWS_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => dialogCheck(browser, page, control ? DLG_CONTROL_CSS : null)),
    noKit ? [] : Promise.all(TABS.map((spec) => slot(() => renderTab(browser, spec, page)))),
    noKit ? [] : Promise.all(TALL.map((spec) => slot(() => heightOf(browser, spec, page)))),
  ]);
  await browser.close();
  const cardErrors = [...phoneCardErrors, ...deskCardErrors];
  for (const e of appsErrors) console.log(`APPS ${e}`);
  for (const e of navErrors) console.log(`NAV ${e}`);
  for (const e of cardErrors) console.log(`CARDS ${e}`);
  for (const e of pagerErrors) console.log(`PAGER ${e}`);
  for (const e of rowErrors) console.log(`ROWS ${e}`);
  for (const e of dialogErrors) console.log(`DIALOG ${e}`);
  if (control && !pagerErrors.some((e) => e.includes("no pager"))) { console.log("FAIL: --control: the pager check did not report the missing pager"); process.exit(1); }
  if (control && !rowErrors.some((e) => e.includes("taller than"))) { console.log("FAIL: --control: the row-height check did not report an unclamped long cell"); process.exit(1); }
  const unreported = DLGS.filter((d) => !dialogErrors.some((e) => e.startsWith(`${d.name} phone:`) && e.includes("not the screen's")));
  if (control && unreported.length) { console.log(`FAIL: --control: the dialog check did not report ${unreported.map((d) => d.name).join(", ")} with no phone layout`); process.exit(1); }
  if (control && !cardErrors.some((e) => e.includes("not two across"))) { console.log("FAIL: --control: the cards check did not report one card per row"); process.exit(1); }
  if (control && !deskCardErrors.some((e) => e.includes("under the card above it"))) { console.log("FAIL: --control: the cards check did not report the unpacked grid's gaps"); process.exit(1); }
  if (noKit) {
    if (!navErrors.some((e) => e.includes("no menu button"))) { console.log("FAIL: --no-kit control: the nav check did not report the missing menu button"); process.exit(1); }
    console.log("no-kit control ok: the nav check reported the missing menu button");
    return;
  }
  const fail = [];
  if (navErrors.length) fail.push(`nav check, ${navErrors.length} error(s)`);
  else if (!control && !wide) console.log("nav ok: phone menu opens and closes, wide sidebar shows");
  if (appsErrors.length) fail.push(`apps check, ${appsErrors.length} error(s)`);
  else if (!control && !wide) console.log("apps ok: .kb-apps links show as anchors without the script; with it the Apps button opens and closes them by keyboard");
  if (!control && cardErrors.length) fail.push(`Home cards check, ${cardErrors.length} error(s)`);
  else if (!control && !wide) console.log("cards ok: Home's cards show two across, they and the Needs you head inside the first screen, each one gap under the card above it");
  if (!control && pagerErrors.length) fail.push(`pager check, ${pagerErrors.length} error(s)`);
  else if (!control && !wide) console.log(`pager ok: Stack Rules pages ${pageRows("rules")} rows at a time, next reads page 2 into the URL, a search opens page 1`);
  if (!control && rowErrors.length) fail.push(`row height check, ${rowErrors.length} error(s)`);
  else if (!control && !wide) console.log(`rows ok: Home, Sessions and Releases rows stay under ${ROW_MAX_PX}px at ${WIDE.width}px`);
  if (!control && dialogErrors.length) fail.push(`dialog check, ${dialogErrors.length} error(s)`);
  else if (!control && !wide) console.log(`dialog ok: ${DLGS.map((d) => d.name).join(", ")} each open a full-width bottom sheet at ${VIEWPORT.width}px with 16px fields and a centred panel under ${DLG_MAX_PX}px at ${WIDE.width}px; Escape closes it and a reopen keeps the draft`);
  writeFileSync(join(out, "numbers.json"), JSON.stringify(results, null, 2) + "\n");
  print(results);
  console.log(`screenshots and numbers.json: ${out}`);
  const budget = BUDGET_SCREENS * DESK.height;
  console.log(`\nheight at ${DESK.width}x${DESK.height}, budget ${budget}px${control ? " (control: every fold open, every inner tab shown)" : ""}`);
  for (const h of heights) console.log(`${h.page.padEnd(20)}${String(h.height).padStart(7)}${h.height > budget ? "  over" : ""}${h.errors.map((e) => `  ERROR ${e}`).join("")}`);
  const unmeasured = heights.filter((h) => h.errors.length || h.height == null);
  if (unmeasured.length) fail.push(`height not measured on ${unmeasured.map((h) => h.page).join(", ")}`);
  const tall = heights.filter((h) => h.height > budget);
  if (!control && tall.length) fail.push(`over ${BUDGET_SCREENS} screens on ${tall.map((h) => `${h.page} ${h.height}px`).join(", ")}`);
  const errored = results.filter((r) => r.errors.length);
  if (errored.length) fail.push(`errors on ${errored.map((r) => r.tab).join(", ")}`);
  // --wide is a look, not a phone check: only errors and the height budget fail it.
  if (wide) { for (const f of fail) console.log(`FAIL: ${f}`); if (fail.length) process.exit(1); return; }
  // A tab whose row has no lead, or whose lead runs off the screen, is what this harness exists to catch.
  const cut = control ? [] : results.filter((r) => r.leadVisible !== true || r.leadMethod !== "data-role");
  if (cut.length) fail.push(`no visible lead on ${cut.map((r) => r.tab).join(", ")}`);
  if (control) {
    const missedTall = heights.filter((h) => h.big && !(h.height > budget));
    if (missedTall.length) fail.push(`control height not reported on ${missedTall.map((h) => h.page).join(", ")}`);
    const missed = results.filter((r) => !(r.pageOverflowX > 0));
    if (missed.length) fail.push(`control overflow not reported on ${missed.map((r) => r.tab).join(", ")}`);
  }
  for (const f of fail) console.log(`FAIL: ${f}`);
  if (fail.length) process.exit(1);
  if (control) console.log("control ok: every tab reported the forced overflow, and the big project page the height");
}

main().catch((e) => { console.error(e); process.exit(1); });
