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
// The one-menu check (web-kit CONTRACT.md, Site switcher): a host's page (assets::index_for, the ops site of the test
// list) has one nav and one button on the bar at phone and desk width; the switcher's four sites come first in the
// open menu and the sidebar, Ops marked, and the bar names the open tab. --control injects a second menu (a
// `.kb-apps` block, the dropdown this replaced) and fails unless the check reports it.
// --no-kit answers kb-shell.js with a 404 and fails unless the nav check reports no menu button.
// The cue check (web-kit .kb-scroll): every tab's boxes that hold a table, and every .kb-scroll, cut sideways
// carry the cue, at phone width and under --wide at 1280px; Infra's Runs table, made wider than its card at 1280px,
// and its inner tab strip at phone width scroll inside their box to their last column or tab. --control takes the
// shades off and fails unless the check reports it at both widths.
// The cards check: the Overview at phone width shows every card, two across, and at phone and desk width
// each card starts one gap under the card above it in its section; under --control it forces one card
// per row and cards that do not fill their row, and fails unless both are reported.
// The Home check: at phone width Needs you's head ends inside the first screen, under the opening
// figure row (opening.mjs checks the row on Home as on every site); --control pushes the head down a screen and fails unless that is reported.
// The panel check (app.css .tbl-body): at 1400x900 Flow's table, a full page of FOLD_ROWS items, scrolls its rows inside
// its panel, which stays under one screen, and its head stays at the panel's top once scrolled, and a repaint keeps its place; --control takes the
// cap off and fails unless the check reports it.
// The strip check (stripCheck): at 1400x900 and 1280px Tasks opens with its eleven state tiles on one row, none cut,
// then the filter line, with no caption over them; at 900px and on a phone, where they scroll, the amber `human` tile leads and a
// repaint brings the lit tile into view; --control wraps them on the old 104px grid and fails unless that is reported.
// The rail check (railCheck): at 420px and 360px each Flow rail entry keeps its count and name on one line; under
// --control the items shrink in one row again and it fails unless that is reported.
// The tap check (ui.md rule 14, web-kit ui.css): at phone width every visible button, select and input (not a checkbox,
// radio or range) in #main of each tab is at least TAP_PX tall; --control squashes them to 20px and fails unless every
// tab with one reports it.
// The row card check (rowCards; ui.md rule 9, web-kit .kb-rowcard): at phone width each tab's records are cards of their own,
// one border each with a gap between, no box round them, the title at most two lines, the state pill at one place in
// every card of a table, the facts on one line, no two cards reading the same and no bare number among the facts, and each list a tab names in `cards` (Home's Since last night, Infra's Space, Machines, Job kinds and CI machines, and CI runners' TAKEN BY, a list with no state, `{ sel, stateless }`) is cards, each with a title and, unless stateless, a state; a tapped card (openedCard) shows every filled column inside it, each under the last; --control takes the class off and fails unless every tab reports it.
// The caption check (captions): on every page of the height pass, at 1400px and at phone width, a line of muted text
// outside a table is one row; what needs more is reference text and lives in the README. --control narrows every such
// line and fails unless it is reported at both widths.
// The look check (looks): on the same pages and widths, a fold's arrow sits on its heading's line and a warn or bad word
// has a colour of its own. --control undoes both and fails unless each is reported.
// The selection check (picks.mjs): at phone and desk width a tick on Costs, Flow's inbox and a version's Board shows the bar with
// its count, subtotal and action, opens no row, and the action sends exactly the ticked ones.
// The filter check (filters.mjs): at phone width the first record of Log, Home and Sessions is in the first screen, the
// bar is one line and the sort, facets and window are only in the Filters sheet, which sorts, ticks and picks a window
// on Log staying open; --control draws them in the bar again and fails unless that is reported.
// The dialog check: each page head's dialog (an opened project's Rows' New row, Queue's Add to queue, Releases' Queue build) at
// phone and desk width (dialogCheck); under --control their phone layout is undone, and it fails unless that is reported.
import { spawnSync } from "node:child_process";
import { checkGallery } from "./gallery.mjs";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { availableParallelism, homedir } from "node:os";
import { extname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { FILTER_CONTROL_CSS, filterCheck } from "./filters.mjs";
import { intakeCheck } from "./intake.mjs";
import { OPENING_CONTROL_CSS, openingCheck } from "./opening.mjs";
import { picksCheck } from "./picks.mjs";
import { BIG_PROJECT, FIXTURES, NOW, RUNNER_PAGES, pageRows } from "./fixtures.mjs";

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
const TAP_PX = 44; // ui.md rule 14: a phone tap target is 44px tall.
const CONTROL_CSS = "body { min-width: 900px !important; } #main :is(button, .btn, select, input) { min-height: 0 !important; height: 20px !important; }";
const DESK = { width: 1400, height: 900 };
// At DESK's auto-fill columns a small section's cards run in one row; at 1000px they run two across
// (app.css .kgrid), the width a card sits under another, so a row that does not stretch to its
// tallest card shows as a gap.
const GRID = { width: 1000, height: 900 };
const BUDGET_SCREENS = 3; // dashboards.md rule 4: no tab past three screens at 1400x900.
const UNFOLD_CSS = "[data-pin][hidden], [data-in][hidden] { display: block !important; }";

// Each tab's first data row; a tab with several tables names the one the brief measures, and a
// tab with inner tabs (app.js INNER_TABS) opens the one holding it (`inner`, `#tab/inner`). A second
// table on a tab is its own entry (`name`), scrolled to so its screenshot shows it.
const DATA_ROW = "tr:has(> td):not(.tfilters)";
const TABS = [
  { tab: "home", row: `#home tr.click`, cards: ["#home-night"] },
  { tab: "reports", row: `#reports tr.wr` },
  { tab: "flow", row: `#flow tr[data-key]` },
  { tab: "tasks", row: `#tasks tr.jr` },
  { tab: "projects", row: `#p-cards tr.jr` },
  { tab: "projects", name: "projects-coverage", inner: "coverage", row: `#p-cov tr[data-key]` },
  { tab: "projects", name: "projects-ladder", inner: "ladder", row: `#p-lstages tr[data-key]` },
  { tab: "projects", name: "projects-requirements", inner: "ladder", row: `#p-lreqs ${DATA_ROW}` },
  { tab: "sessions", row: `#ov-sessions tr.click, #ov-sessions .srow` },
  { tab: "sessions", inner: "runners", name: "sessions-runners", row: `#ov-runners tr[data-key]` },
  { tab: "alerts", row: `#al-body ${DATA_ROW}` },
  { tab: "infra", inner: "machines", name: "infra-machines", row: `#infra-main [data-tbl="m"] ${DATA_ROW}`, cards: ["#infra-main [data-tbl=\"sp\"] table", "#infra-main [data-tbl=\"m\"] table", "#infra-main [data-tbl=\"p\"] table"] },
  { tab: "infra", inner: "runners", name: "infra-runners", row: `#infra-cm ${DATA_ROW}`, cards: [{ sel: "#infra-pool", stateless: true }, "#infra-cm"] },
  { tab: "infra", inner: "jobs", row: `#jobs tr[data-key]` },
  { tab: "infra", inner: "runs", name: "infra-runs", row: `#ci-runs tr[data-key]` },
  { tab: "infra", inner: "pipelines", name: "infra-pipelines", row: `#ci-pipelines tr[data-key]` },
  { tab: "infra", inner: "tests", name: "infra-tests", row: `#ci-tests [data-tbl="t"] tr[data-key]` },
  { tab: "infra", inner: "tests", name: "infra-flake", row: `#ci-tests [data-tbl="f"] ${DATA_ROW}` },
  { tab: "log", row: `#log-work ${DATA_ROW}` },
  { tab: "schedules", row: `#sched-body ${DATA_ROW}` },
  { tab: "costs", inner: "spend", row: `#costs-body ${DATA_ROW}` },
  { tab: "releases", row: `#releases ${DATA_ROW}` },
  { tab: "scorecard", row: `#scorecard-bottlenecks ${DATA_ROW}` },
  { tab: "scorecard", name: "scorecard-queue", row: `#scorecard-queue ${DATA_ROW}` },
  { tab: "scorecard", name: "scorecard-models", row: `#scorecard-models ${DATA_ROW}` },
  { tab: "settings", inner: "fleet", name: "settings-fleet", row: `#settings [data-in="fleet"] ${DATA_ROW}` },
  { tab: "settings", inner: "switches", name: "settings-switches", row: `#settings [data-in="switches"] ${DATA_ROW}` },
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
  ...Object.keys(RUNNER_PAGES).map((name) => ({ name: `runner/${name}`, hash: `sessions/runners/${name}`, el: "sessions", ready: "#ov-runners .kb-tiles" })),
];

const args = process.argv.slice(2);
const control = args.includes("--control");
const noKit = args.includes("--no-kit");
// --no-page-roles drops the roles hub-core gives a page table's columns and fails unless roledPage names each table.
const noPageRoles = args.includes("--no-page-roles");
const wide = args.includes("--wide");
const dark = args.includes("--dark");
const apiAt = args.indexOf("--api");
const api = apiAt >= 0 ? args[apiAt + 1].replace(/\/$/, "") : null;
if (api && !process.env.AGENT_WEB_SESSION) throw new Error("--api needs AGENT_WEB_SESSION, the __Host-agent_web cookie of that instance");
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
// other's page. The target is the workspace's (.local/src/target), which CI also uses, so no copy under SCRATCH piles up unreaped.
function dumpIndex() {
  mkdirSync(SCRATCH, { recursive: true });
  const dir = mkdtempSync(join(SCRATCH, "dump-"));
  const path = join(dir, "index.html");
  // CI names the packages its Rust gate built agent-web with (tests/rust.sh --packages), so nothing builds again.
  const packages = (process.env.GATE_PACKAGES || "-p agent-web").trim().split(/\s+/);
  const r = spawnSync("cargo", ["test", "--quiet", ...packages, "--bin", "agent-web", "assets::tests::dump_index_for_phone_harness", "--", "--ignored", "--exact"], { cwd: WEB, env: { ...process.env, AGENT_WEB_INDEX_OUT: path, CARGO_TARGET_DIR: process.env.CARGO_TARGET_DIR || join(WEB, "..", "target") }, encoding: "utf8" });
  try {
    if (r.status !== 0) throw new Error(`dumping assets::index() failed:\n${r.stdout}\n${r.stderr}`);
    return { index: readFileSync(path, "utf8"), site: readFileSync(`${path}.site`, "utf8"), csp: readFileSync(`${path}.csp`, "utf8"), roles: JSON.parse(readFileSync(`${path}.roles`, "utf8")) };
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
    if (!v.view && Array.isArray(v.cols) && v.cols.length && v.rows?.length) return roledPage(out, roles, drift);
    if (!Array.isArray(v.columns) || !v.columns[0]?.key) return out;
    const keys = v.columns.map((c) => c.key);
    const t = byColumns.get([...keys].sort().join());
    if (t) out.columns = out.columns.map((c) => ({ ...c, role: c.key === t.lead ? "lead" : c.key === t.status ? "status" : t.glance.includes(c.key) ? "glance" : "" }));
    else drift.add(driftLine(keys, roles));
    return out;
  };
  return walk(body);
}
// A page table with no view (its `cols` alone) draws as phone cards only from the roles hub-core gives its columns
// (PhoneTable::roled), so one with no lead role, or none matching a hub-core table, fails by its id.
function roledPage(t, roles, drift) {
  const keys = t.cols.map((c) => c.key);
  const m = roles.find((r) => [...r.columns].sort().join() === [...keys].sort().join());
  if (noPageRoles) t.cols = t.cols.map((c) => ({ ...c, role: "", lead: false }));
  else if (m) t.cols = t.cols.map((c) => ({ ...c, role: c.key === m.lead ? "lead" : c.key === m.status ? "status" : m.glance.includes(c.key) ? "glance" : "" }));
  if (!t.cols.some((c) => c.role === "lead" || c.lead)) drift.add(`page table ${t.id || "(no id)"} has no lead role (columns [${keys}]): list it in hub-core phone_tables() and give its cols PhoneTable::roled`);
  return t;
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
      const headers = { cookie: `__Host-agent_web=${process.env.AGENT_WEB_SESSION}` };
      return route.fulfill({ response: await route.fetch({ url: api + path + url.search, headers }) });
    }
    if (path === "/") return route.fulfill({ status: 200, contentType: TYPES[".html"], body: index, headers: { ...NOSNIFF, "content-security-policy": csp } });
    if (path.startsWith("/static/")) return route.fulfill(staticFile(path.slice("/static/".length)));
    // A fixture keyed with its query (`/api/fleet/runner?name=<runner>`) answers that read only.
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
function measure({ width, row: selector, tapPx }) {
  // A closed fold keeps its boxes in layout (content-visibility), so it is ruled out by name.
  const shown = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && !e.closest("details:not([open])"); };
  const scrollBox = (e) => {
    for (let p = e.parentElement; p; p = p.parentElement) if (["auto", "scroll"].includes(getComputedStyle(p).overflowX)) return p;
    return e.parentElement;
  };
  let widest = null;
  for (const t of document.querySelectorAll("table")) if (shown(t) && (!widest || t.scrollWidth > widest.scrollWidth)) widest = t;
  const row = [...document.querySelectorAll(selector)].find(shown) || null;
  const marked = row && row.querySelector('[data-role="lead"]');
  const lead = marked || (row && [...row.children].sort((a, b) => b.textContent.trim().length - a.textContent.trim().length)[0]);
  const box = lead && lead.getBoundingClientRect();
  // Every box holding a table, and every .kb-scroll, that is cut sideways must carry web-kit's cue:
  // .kb-scroll's two local covers over its two edge shades.
  const scrollCue = (e) => { const s = getComputedStyle(e); return (s.backgroundAttachment.match(/local/g) || []).length >= 2 && (s.backgroundImage.match(/gradient/g) || []).length >= 4; };
  const boxes = new Set([...document.querySelectorAll("table")].filter(shown).map(scrollBox));
  for (const e of document.querySelectorAll(".kb-scroll")) if (shown(e)) boxes.add(e);
  const uncued = [...boxes].filter((e) => e && ["auto", "scroll"].includes(getComputedStyle(e).overflowX) && e.scrollWidth > e.clientWidth + 1 && !scrollCue(e));
  // Each visible tap target in the page body under tapPx tall, named by its tag, class and text.
  const taps = [...document.querySelectorAll("#main :is(button, .btn, select, input:not([type=checkbox], [type=radio], [type=range], [type=hidden]))")]
    .filter((e) => shown(e) && getComputedStyle(e).visibility !== "hidden");
  const name = (e) => `${e.tagName.toLowerCase()}${[...e.classList].map((c) => "." + c).join("")} "${(e.textContent || e.getAttribute("aria-label") || "").trim().slice(0, 20)}"`;
  return {
    taps: taps.length,
    shortTaps: taps.filter((e) => e.getBoundingClientRect().height < tapPx - 0.5).map((e) => `${name(e)} ${Math.round(e.getBoundingClientRect().height)}px`),
    uncued: uncued.map((e) => `${e.tagName.toLowerCase()}.${[...e.classList].join(".")} (${e.scrollWidth - e.clientWidth}px cut)`),
    pageOverflowX: document.documentElement.scrollWidth - width,
    firstRowTop: row ? Math.round(row.getBoundingClientRect().top + window.scrollY) : null,
    tableOverflowX: widest ? widest.scrollWidth - scrollBox(widest).clientWidth : null,
    // A lead drawn zero wide (a desktop max-width: 0 left on in the phone layout) is hidden, not visible.
    leadVisible: box ? box.width > 0 && box.height > 0 && box.left >= 0 && box.right <= width : null,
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
  const result = { tab: spec.name || spec.tab, pageOverflowX: null, firstRowTop: null, tableOverflowX: null, leadVisible: null, leadMethod: null, taps: null, shortTaps: [], cards: [] };
  try {
    await page.goto(`${ORIGIN}/#${spec.tab}${spec.inner ? "/" + spec.inner : ""}`, { waitUntil: "load" });
    if (control) await page.addStyleTag({ content: CONTROL_CSS });
    await page.waitForLoadState("networkidle");
    if (spec.open) await page.evaluate((id) => { document.getElementById(id).open = true; }, spec.open);
    await page.waitForSelector(spec.row, { state: "visible", timeout: WAIT_MS });
    await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
    if (spec.name) await page.locator(spec.row).first().scrollIntoViewIfNeeded();
    const { badText, uncued, ...numbers } = await page.evaluate(measure, { width: (wide ? WIDE : VIEWPORT).width, row: spec.row, tapPx: TAP_PX });
    Object.assign(result, numbers);
    if (!wide) result.cards = await page.evaluate(rowCards, { row: spec.row, cards: spec.cards || [], strip: control });
    if (badText) seen.errors.push(`a fixture field is missing: the page shows "${badText}"`);
    for (const u of uncued) seen.errors.push(`${u} scrolls sideways with no cue (web-kit .kb-scroll)`);
  } catch (e) {
    seen.errors.push(`no row: ${e.message.split("\n")[0]}`);
  }
  await page.screenshot({ path: join(out, `${spec.name || spec.tab}.png`) }).catch((e) => seen.errors.push(`screenshot: ${e.message}`));
  if (!wide && !control && !seen.errors.length) {
    const opened = await page.evaluate(openedCard);
    if (opened) {
      result.cards.push(...opened.faults);
      await page.screenshot({ path: join(out, `opened-${spec.name || spec.tab}.png`) }).catch((e) => seen.errors.push(`screenshot: ${e.message}`));
    }
  }
  await context.close();
  seen.errors.push(...seen.drift);
  if (seen.unfixtured.size) seen.errors.push(`no fixture, answered {}: ${[...seen.unfixtured].join(", ")}`);
  return { ...result, errors: seen.errors };
}

// Runs in the page: taps the first card that opens in place (not a row that opens
// a page or reads a detail as well: Infra's runs, pipelines and suites) and says what is wrong with it opened; null when the tab has none.
function openedCard() {
  const tr = [...document.querySelectorAll("#main table.tphone > * > tr.kb-rowcard")].find((e) => e.offsetHeight && !e.matches(`${TBL_OPENS}, #ci-runs tr[data-key]`) && e.querySelector(":scope > [data-role=rest]:not([data-empty])"));
  if (!tr) return null;
  tr.querySelector(":scope > [data-role=lead]").click();
  if (!tr.classList.contains("tx")) return { faults: ["a tap does not open the card"] };
  tr.scrollIntoView({ block: "center" });
  const faults = new Set(), box = tr.getBoundingClientRect();
  const lead = tr.querySelector(":scope > [data-role=lead]");
  if ([lead, ...lead.querySelectorAll("div")].some((e) => e.scrollHeight > e.clientHeight + 1 && getComputedStyle(e).overflow !== "visible")) faults.add("opened: the title is still cut");
  const cells = [...tr.cells].filter((c) => ["glance", "rest"].includes(c.dataset.role) && !("empty" in c.dataset)).map((c) => ({ c, b: c.getBoundingClientRect() }));
  for (const { c, b } of cells) {
    const name = c.dataset.label || "a column";
    if (!b.height) faults.add(`opened: ${name} is not shown`);
    if (b.right > box.right + 1 || c.scrollWidth > c.clientWidth + 1) faults.add(`opened: ${name} runs past the card`);
  }
  const by = cells.map(({ b }) => b).sort((a, b) => a.top - b.top);
  if (by.some((b, i) => i && b.top < by[i - 1].bottom - 1)) faults.add("opened: two columns share a line");
  return { faults: [...faults] };
}

// Runs in the page: what is wrong with the record cards of the shown tables (the header comment's row card check), one
// line per fault and table. `strip` is the --control breakage: the class taken off before the look is read.
function rowCards({ row: selector, cards, strip }) {
  const shown = (e) => { const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 && !e.closest("details:not([open])"); };
  if (strip) for (const e of document.querySelectorAll(".kb-rowcard")) e.classList.remove("kb-rowcard");
  const near = (a, b) => Math.abs(a - b) <= 1;
  const out = [];
  // Each table, and each list of card buttons (the session list).
  const lists = [...document.querySelectorAll("#main table.tphone")].map((t) => [t, [...t.querySelectorAll(":scope > * > tr[data-phone=row]")]]);
  for (const list of new Set([...document.querySelectorAll("#main button.kb-rowcard")].map((b) => b.parentElement))) lists.push([list, [...list.querySelectorAll(":scope > button.kb-rowcard")]]);
  for (const [table, all] of lists.filter(([t]) => shown(t))) {
    const rows = all.filter(shown);
    const faults = new Set(), at = [], seen = new Set();
    const panel = table.closest(".panel");
    if (rows.length && panel && parseFloat(getComputedStyle(panel).borderTopWidth)) faults.add("a box is drawn round the cards");
    rows.forEach((tr, i) => {
      const box = tr.getBoundingClientRect(), css = getComputedStyle(tr);
      if (!["Top", "Left", "Right"].every((s) => parseFloat(css[`border${s}Width`]) >= 1) || !parseFloat(css.borderTopLeftRadius)) faults.add("a record has no card border");
      const next = rows[i + 1]?.getBoundingClientRect();
      if (next && next.top - box.bottom < 4) faults.add("no gap between two records");
      const cell = (role) => [...tr.querySelectorAll(`:scope > [data-role=${role}]`)].filter(shown);
      const [lead] = cell("lead"), [status] = cell("status"), facts = cell("glance");
      const lines = (e) => e.getBoundingClientRect().height / parseFloat(getComputedStyle(e).lineHeight);
      // A card names its record: its title and facts read apart from every other card's, and a number
      // among the facts says what it counts.
      const says = [lead, ...facts].filter((e) => e && !("empty" in e.dataset)).map((e) => e.textContent.trim().replace(/\s+/g, " ")).join(" | ");
      if (says && seen.has(says)) faults.add(`two records read the same: "${says.slice(0, 60)}"`);
      seen.add(says);
      for (const e of facts) if (!("named" in e.dataset) && /^[\d.,]+$/.test(e.textContent.trim())) faults.add(`the fact ${e.dataset.label} is a bare number`);
      if (!lead) faults.add("a record has no title");
      else {
        // A table whose rows can be selected has its tick box at the card's left edge, a thumb wide, and the title beside it.
        const tick = lead.querySelector(":scope > .tpick")?.getBoundingClientRect();
        if (tick && (!near(tick.left - box.left, 1) || !near(tick.width, 44))) faults.add("a tick box is not at the card's left edge, a thumb wide");
        if (!near(lead.getBoundingClientRect().left - box.left, tick ? 45 : 13)) faults.add(`a title is not at the card's left edge${tick ? ", beside its tick box" : ""}`);
        if (/nowrap|pre$/.test(getComputedStyle(lead).whiteSpace)) faults.add(`a title cannot wrap: "${lead.textContent.trim().slice(0, 40)}"`);
        if (!tr.classList.contains("tx") && lines(lead) > 2.2) faults.add(`a title takes ${lines(lead).toFixed(1)} lines: "${lead.textContent.trim().slice(0, 40)}"`);
        if (status && status.getBoundingClientRect().left < lead.getBoundingClientRect().right - 1) faults.add("the state lies over the title");
      }
      // A desktop column rule that reaches a card shows only on a long value, so the computed style is read.
      for (const e of [lead, ...facts].filter(Boolean)) {
        const look = getComputedStyle(e), name = e.dataset.label || e.dataset.role;
        if (parseFloat(look.minWidth) || (!tr.classList.contains("tx") && parseFloat(look.paddingLeft))) faults.add(`${name} keeps its desktop column's width or inset`);
        if (e !== lead && !tr.classList.contains("tx") && look.whiteSpace !== "nowrap") faults.add(`the fact ${name} can wrap`);
      }
      if (status) {
        // The pill's own edge: a pill at the left of a wide cell is not in the corner.
        const pill = status.querySelector(".chip, .cchip") || status, b = pill.getBoundingClientRect(), look = getComputedStyle(pill);
        if (look.backgroundColor === "rgba(0, 0, 0, 0)" || !parseFloat(look.borderTopLeftRadius)) faults.add(`the state "${status.textContent.trim()}" is not a pill`);
        at.push([box.right - b.right, b.top - box.top]);
      }
      // A state word (a PR's PASS, FAIL, PENDING) marked data-whole is never cut: not ellipsized, not past its fact's edge.
      for (const w of tr.querySelectorAll("[data-whole]")) {
        const fact = w.closest("[data-role=glance]") || w, wb = w.getBoundingClientRect(), fb = fact.getBoundingClientRect();
        if (wb.width && (w.scrollWidth > w.clientWidth + 1 || wb.right > fb.right + 0.5)) faults.add(`a state word is cut: "${w.textContent.trim().slice(0, 40)}" (${Math.round(w.scrollWidth)}/${Math.round(w.clientWidth)} wide, right ${Math.round(wb.right)} of ${Math.round(fb.right)})`);
      }
      if (!tr.classList.contains("tx") && facts.length) {
        const mids = facts.map((e) => { const b = e.getBoundingClientRect(); return (b.top + b.bottom) / 2; });
        if (mids.some((m) => !near(m, mids[0])) || facts.some((e) => e.getBoundingClientRect().height > 30)) faults.add("the facts take more than one line");
      }
    });
    if (at.some(([r, t]) => !near(r, at[0][0]) || !near(t, at[0][1]))) faults.add("the state is not at one place in every card");
    const name = table.rows ? [...table.rows[0].cells].map((h) => h.dataset.label ?? h.textContent.trim()).slice(0, 4).join(",") : "card buttons";
    out.push(...[...faults].map((f) => `[${name}] ${f}`));
  }
  const first = [...document.querySelectorAll(selector)].find(shown);
  if (first && !first.matches(".kb-rowcard")) out.push("the first record is not a row card");
  // A list the tab must draw as cards (`cards`: Home's Since last night, Infra's Space, Machines, Job kinds, CI
  // machines and TAKEN BY) is a stamped table whose every card has a title and, unless the list has no state column
  // (`stateless`), a state, so a return to hairline or flat rows is caught and not just left out of the lists above.
  for (const want of cards) {
    const { sel, stateless } = typeof want === "string" ? { sel: want, stateless: false } : want;
    const recs = [...document.querySelectorAll(`${sel}.tphone > * > tr[data-phone=row]`)];
    if (!recs.length) out.push(`${sel} is not drawn as row cards`);
    else if (recs.some((tr) => !tr.querySelector(":scope > [data-role=lead]") || (!stateless && !tr.querySelector(":scope > [data-role=status]")))) out.push(`${sel} has a card with no title or no state pill`);
  }
  return out;
}

// Runs in the page: each fold whose heading takes the line its arrow is on, and each warn or bad word its
// class does not colour (it looks the same with the class off: ink, or a link's own colour).
function looks() {
  const main = document.querySelector("#main"), shown = (e) => e.getClientRects().length > 0;
  const says = (e) => e.textContent.trim().replace(/\s+/g, " ").slice(0, 60);
  const arrows = [...main.querySelectorAll("summary > h2")].filter((h) => shown(h) && !getComputedStyle(h).display.startsWith("inline")
    && getComputedStyle(h.parentElement).display === "list-item" && getComputedStyle(h.parentElement).listStyleType !== "none");
  const plain = [...main.querySelectorAll(":is(span, a):is(.warn, .bad)")].filter((e) => {
    if (!shown(e) || e.parentElement.closest(".warn, .bad")) return false;
    const cls = e.className, tone = getComputedStyle(e).color;
    e.classList.remove("warn", "bad");
    const bare = getComputedStyle(e).color;
    e.className = cls;
    return tone === bare;
  });
  return [...arrows.map((h) => `lone arrow over "${says(h)}"`), ...plain.map((e) => `no colour on ${e.className} "${says(e)}"`)];
}

// Runs in the page: each caption that takes more than one row. A caption is a block #main shows whose own text is drawn
// in --muted (however it got the colour, so a new class is caught too), outside CAPTION_SKIP. Rows are counted from the
// text's own boxes, so a tall button beside it is not a second row; text a clamp hides is not drawn.
function captions(skip) {
  const main = document.querySelector("#main"), probe = main.appendChild(document.createElement("i"));
  probe.style.color = "var(--muted)";
  const muted = getComputedStyle(probe).color;
  probe.remove();
  const own = new Map();
  const walk = document.createTreeWalker(main, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    if (!n.data.trim() || n.parentElement.closest(skip)) continue;
    let e = n.parentElement;
    while (getComputedStyle(e).display.startsWith("inline") || getComputedStyle(e).display === "contents") e = e.parentElement;
    if (!own.has(e)) own.set(e, []);
    own.get(e).push(n);
  }
  const out = [];
  for (const [e, texts] of own) {
    const box = e.getBoundingClientRect();
    if (!box.width || !box.height || getComputedStyle(e).color !== muted) continue;
    const mids = texts.flatMap((n) => { const r = document.createRange(); r.selectNodeContents(n); return [...r.getClientRects()]; })
      .filter((r) => r.width && r.top < box.bottom - 1 && r.bottom > box.top + 1).map((r) => (r.top + r.bottom) / 2).sort((a, b) => a - b);
    const line = parseFloat(getComputedStyle(e).fontSize) * 0.75;
    const rows = mids.filter((m, i) => !i || m - mids[i - 1] > line).length;
    if (rows > 1) out.push(`${rows} rows: ${e.tagName.toLowerCase()}${[...e.classList].map((c) => "." + c).join("")} "${texts.map((n) => n.data).join("").trim().replace(/\s+/g, " ").slice(0, 90)}"`);
  }
  return out;
}
// Not a caption: a table's cells, a KPI tile (its label and split wrap by design: ui.md rule 8), a closed fold, a log or
// code block, a rendered document, a dialog.
const CAPTION_SKIP = "table, .kb-tile, details:not([open]) > :not(summary), pre, .md, dialog";
const LOOK_CONTROL_CSS = "summary > h2 { display: flex !important; } #main :is(.warn, .bad) { color: var(--ink) !important; }";
const CAPTION_CONTROL_CSS = "#main :is(.muted, .cline) { max-width: 4ch !important; white-space: normal !important; }";

// One page's height at a desktop size: the document's, or its tab element's when that scrolls
// inside its own box. Under --control every fold is opened and every inner tab shown first.
// A drifted fixture fails it, and so does any read the page makes with no fixture (renderTab
// likewise): a page answered {} draws short and passes the budget for the wrong reason, or throws
// in a coalesced refresh that only warns, and then draws or not by which read lands first.
async function heightOf(browser, spec, page0) {
  const { context, page, seen } = await openPage(browser, page0, DESK, false);
  const result = { page: spec.name, big: !!spec.big, height: null, captions: [], looks: [], errors: seen.errors };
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
  // Last, since it resizes the page; a page that failed above has nothing to read.
  try {
    if (control) await page.addStyleTag({ content: CAPTION_CONTROL_CSS + LOOK_CONTROL_CSS });
    for (const { width, height } of seen.errors.length ? [] : [DESK, VIEWPORT]) {
      await page.setViewportSize({ width, height });
      await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
      const long = await page.evaluate(captions, CAPTION_SKIP);
      result.captions.push(...long.map((c) => `${width}px: ${c}`));
      result.looks.push(...(await page.evaluate(looks)).map((l) => `${width}px: ${l}`));
      if (long.length && !control) await page.screenshot({ path: join(out, `caption-${spec.name.replace("/", "-")}-${width}.png`), fullPage: true });
    }
  } catch (e) {
    seen.errors.push(`captions: ${e.message.split("\n")[0]}`);
  }
  await context.close();
  seen.errors.push(...seen.drift);
  if (seen.unfixtured.size) seen.errors.push(`no fixture, answered {}: ${[...seen.unfixtured].join(", ")}`);
  return result;
}

// One row, one height (ui.md rule 9): at 1280px a data row of Home, Sessions and Releases is at most two
// lines of text, however long its cells are, so 50 rows still fit a screen. A row's cap is read from its first
// cell's computed style, so it follows the kit's spacing scale: two lines at the cell's line-height, plus its
// padding and hairline, plus ROW_ROOM_PX. `css` is the --control breakage: the clamp of a long cell taken off,
// which must be reported.
const ROW_ROOM_PX = 1;
const ROWS_CHECKED = [["home", "#home tr.click"], ["sessions", "#ov-sessions tr.click"], ["releases", `#releases ${DATA_ROW}`]];
const ROWS_CONTROL_CSS = ".c2, .c12 { display: block !important; -webkit-line-clamp: unset !important; white-space: normal !important; max-width: 14ch !important; }";
const PANEL_CONTROL_CSS = ".tbl-body > .panel.kb-scroll { max-height: none !important; overflow-y: visible !important; }";
async function panelCheck(browser, page0, css) {
  const errors = [];
  const { context, page, seen } = await openPage(browser, page0, DESK, false);
  const box = "#flow .tbl-body > .panel.kb-scroll";
  try {
    await page.goto(`${ORIGIN}/#flow/state?s=ready`, { waitUntil: "load" });
    await page.waitForSelector(`${box} table.tbl tbody tr, ${box} table.tbl tr td`, { state: "attached", timeout: WAIT_MS });
    if (css) await page.addStyleTag({ content: css });
    await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
    // The first row can draw before the rest of the read: a scroll set while the panel still fits its rows
    // clamps to 0 and stays there, which read as an unpinned head at 0px (run 50674073607). The control's
    // panel never scrolls, so it is not waited for.
    if (!css) await page.waitForFunction((box) => { const p = document.querySelector(box); return p && p.scrollHeight > p.clientHeight; }, box, { timeout: WAIT_MS }).catch(() => {});
    const v = await page.evaluate(async (box) => {
      const p0 = document.querySelector(box);
      p0.scrollTop = 1e9;
      const set = p0.scrollTop;
      // The head is read in the frame the scroll draws, not in the task that set it: read there, it once
      // measured at its unscrolled 13px on unchanged code (ar-9443). A live repaint in that frame keeps the
      // place (ui.js paint), so the panel is looked up again.
      await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
      const p = document.querySelector(box), head = p.querySelector("th[data-role]");
      const gap = head ? Math.round(head.getBoundingClientRect().top - p.getBoundingClientRect().top) : null;
      const seen = { rows: p.querySelectorAll("tr[title], tbody tr").length, client: p.clientHeight, scroll: p.scrollHeight, screen: innerHeight, gap, top: p.scrollTop, set, same: p === p0 };
      // A repaint of the body (a live refresh) keeps the reader's place in the panel (ui.js paint).
      p.scrollTop = 200;
      const body = p.parentNode;
      paint(body, body.innerHTML + "<!-- repaint -->");
      return { ...seen, kept: body.firstElementChild.scrollTop };
    }, box);
    if (v.client >= v.screen) errors.push(`Flow's table panel is ${v.client}px, taller than the ${v.screen}px screen (${v.rows} rows)`);
    if (v.scroll <= v.client) errors.push(`Flow's table panel does not scroll its ${v.rows} rows (${v.scroll}px in ${v.client}px)`);
    else if (v.gap == null || Math.abs(v.gap) > 2) errors.push(`Flow's table head is ${v.gap}px from the panel's top once scrolled to ${v.top}px, not pinned (the scroll set read ${v.set}px, ${v.same ? "same panel" : "the panel was redrawn"})`);
    if (v.scroll > v.client && v.kept !== 200) errors.push(`a repaint moved Flow's table panel from 200px to ${v.kept}px`);
  } catch (e) {
    errors.push(e.message.split("\n")[0]);
  }
  errors.push(...seen.errors);
  await context.close();
  return errors;
}

// The strip check (app.css .stiles, ui.md rule 8): Tasks has the most state tiles of any table. They sit on one
// row that fits the page at both desk widths, each label on one line, and nothing stands between the page head and them (ar-11131).
const STRIP_CONTROL_CSS = ".stiles { grid-auto-flow: row !important; grid-template-columns: repeat(auto-fill, minmax(104px, 1fr)) !important; width: auto !important; }";
const STRIP_NARROW = { width: 900, height: 800 };
async function stripCheck(browser, page0, css) {
  const errors = [];
  for (const size of [DESK, WIDE]) {
    const { context, page, seen } = await openPage(browser, page0, size, false);
    const tag = `${size.width}px`;
    try {
      await page.goto(`${ORIGIN}/#tasks`, { waitUntil: "load" });
      await page.waitForSelector("#tasks .stiles .kb-tile", { state: "attached", timeout: WAIT_MS });
      if (css) await page.addStyleTag({ content: css });
      await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
      const v = await page.evaluate(() => {
        const strip = document.querySelector("#tasks .stiles"), tiles = [...strip.children];
        const cut = tiles.filter((t) => t.scrollWidth > t.clientWidth).map((t) => t.querySelector(".tl").textContent);
        return { n: tiles.length, tops: new Set(tiles.map((t) => Math.round(t.getBoundingClientRect().top))).size, over: strip.scrollWidth - strip.clientWidth, cut, caption: document.querySelector("#tasks .qstats")?.textContent || "" };
      });
      if (v.tops !== 1) errors.push(`${tag}: Tasks' ${v.n} state tiles sit on ${v.tops} rows, not one`);
      if (v.over > 0) errors.push(`${tag}: Tasks' state tiles run ${v.over}px past their row`);
      if (v.cut.length) errors.push(`${tag}: Tasks' tiles cut their words: ${v.cut.join(", ")}`);
      if (v.caption) errors.push(`${tag}: a caption repeats a tile: "${v.caption}"`);
    } catch (e) {
      errors.push(`${tag}: ${e.message.split("\n")[0]}`);
    }
    errors.push(...seen.errors);
    await context.close();
  }
  // Where the row scrolls, a tile that needs attention leads it, and the lit tile, the only place the row count is
  // said, is brought into view by paint's stripInView though it is the last one.
  for (const [size, phone] of [[STRIP_NARROW, false], [VIEWPORT, true]]) {
    const { context, page, seen } = await openPage(browser, page0, size, phone);
    const tag = `${size.width}px`;
    try {
      await page.goto(`${ORIGIN}/#tasks`, { waitUntil: "load" });
      await page.waitForSelector("#tasks .stiles .kb-tile", { state: "attached", timeout: WAIT_MS });
      if (css) await page.addStyleTag({ content: css });
      await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
      const v = await page.evaluate(() => {
        const strip = document.querySelector("#tasks .stiles"), tiles = [...strip.children], box = strip.getBoundingClientRect();
        const left = (t) => t.getBoundingClientRect().left;
        strip.scrollLeft = 0;
        const lead = tiles.reduce((a, b) => (left(b) < left(a) ? b : a)).dataset.tone || "", over = strip.scrollWidth - strip.clientWidth;
        tiles.forEach((t) => t.classList.toggle("on", t === tiles.at(-1)));
        stripInView(document.querySelector("#tasks"));
        const lit = tiles.at(-1).getBoundingClientRect();
        return { over, lead, seen: lit.left >= box.left - 1 && lit.right <= box.right + 1 };
      });
      if (v.over <= 0) errors.push(`${tag}: Tasks' state tiles fit, so the narrow probe proves nothing`);
      if (v.lead !== "warn") errors.push(`${tag}: the amber human tile does not lead Tasks' state tiles`);
      if (!v.seen) errors.push(`${tag}: a repaint leaves the lit state tile out of view`);
    } catch (e) {
      errors.push(`${tag}: ${e.message.split("\n")[0]}`);
    }
    errors.push(...seen.errors);
    await context.close();
  }
  return errors;
}

// The rail check (app.css .rail, max-width 640px): at 420px and 360px every entry of Flow's rail is one line
// for its count and its name, side by side, and a link's state word under them (ar-8424: sublines were squeezed
// beside them, a character per line; a state's sublines are its panel's now); the page never runs sideways. --control lets the items shrink in one row again.
const RAIL_WIDTHS = [420, 360];
const RAIL_CONTROL_CSS = ".rnode { flex-wrap: nowrap !important; } .rcount, .rlabel { white-space: normal !important; flex: 1 1 0 !important; min-width: 0 !important; } .rnode > .rsub { flex: 1 1 0 !important; }";
async function railCheck(browser, page0, css) {
  const errors = [];
  for (const width of RAIL_WIDTHS) {
    const { context, page, seen } = await openPage(browser, page0, { width, height: 900 }, true);
    const tag = `${width}px`;
    try {
      await page.goto(`${ORIGIN}/#flow`, { waitUntil: "load" });
      await page.waitForSelector("#flow .rail .rnode", { state: "attached", timeout: WAIT_MS });
      if (css) await page.addStyleTag({ content: css });
      await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
      const v = await page.evaluate((w) => {
        const lines = (e) => { const r = document.createRange(); r.selectNodeContents(e); return new Set([...r.getClientRects()].map((b) => Math.round(b.top))).size; };
        // Middles, not tops: a 44px switch shares a line with a 20px count (ui.md rule 14).
        const mid = (e) => { const r = e.getBoundingClientRect(); return r.top + r.height / 2; };
        const nodes = [...document.querySelectorAll("#flow .rail .rnode")].map((n) => {
          const c = n.querySelector(".rcount"), l = n.querySelector(".rlabel");
          return { name: l.textContent.trim(), cut: [c, l].filter((e) => lines(e) > 1).map((e) => e.className), apart: [l, ...n.querySelectorAll(".rsw")].some((e) => Math.abs(mid(c) - mid(e)) > 8),
            subs: [...n.querySelectorAll(".rsub")].filter((e) => lines(e) > 2).map((e) => e.textContent.trim().slice(0, 24)) };
        });
        return { nodes, pageOverflowX: document.documentElement.scrollWidth - w };
      }, width);
      if (!v.nodes.length) errors.push(`${tag}: Flow's rail draws no entries`);
      for (const n of v.nodes) {
        if (n.cut.length) errors.push(`${tag}: "${n.name}" wraps its ${n.cut.join(" and ")} onto more than one line`);
        if (n.apart) errors.push(`${tag}: "${n.name}" has its count, name and switch on different lines`);
        if (n.subs.length) errors.push(`${tag}: "${n.name}" squeezes a subline past two lines: ${n.subs.join("; ")}`);
      }
      if (v.pageOverflowX > 0) errors.push(`${tag}: Flow's rail widens the page by ${v.pageOverflowX}px`);
    } catch (e) {
      errors.push(`${tag}: ${e.message.split("\n")[0]}`);
    }
    errors.push(...seen.errors);
    await context.close();
  }
  return errors;
}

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
      const tall = await page.evaluate(({ row, room }) => [...document.querySelectorAll(row)]
        .map((tr) => {
          const c = getComputedStyle(tr.cells[0]), px = (k) => parseFloat(c[k]);
          const max = Math.round(2 * px("lineHeight") + px("paddingTop") + px("paddingBottom") + px("borderBottomWidth") + room);
          return { px: Math.round(tr.getBoundingClientRect().height), max, what: tr.textContent.trim().replace(/\s+/g, " ").slice(0, 40) };
        })
        .filter((r) => !(r.px <= r.max)), { row, room: ROW_ROOM_PX });
      if (tall.length) errors.push(`${tab}: ${tall.length} row(s) taller than two lines (${tall[0].max}px) at 1280px, the tallest ${Math.max(...tall.map((r) => r.px))}px ("${tall[0].what}")`);
    } catch (e) {
      errors.push(`${tab}: ${e.message.split("\n")[0]}`);
    }
    await context.close();
    errors.push(...seen.errors);
  }
  return errors;
}

// The dialog check (ui.md rule 7, web-kit's dialog): an opened project's Rows head opens New row. At phone width it is a
// bottom sheet the width of the screen, nothing in it scrolls sideways, its submit button is on the
// screen and every field's text is at least 16px (under that iOS zooms on focus). At a desktop width
// it is a panel at most DLG_MAX_PX wide, centred. At both, Escape closes it and a reopen keeps the
// draft. `css` is the --control breakage: the phone block undone, which must be reported.
const DLG_MAX_PX = 560;
// Each dialog a page head opens: the page, its id, and the field that takes focus and the typed draft.
const DLGS = [
  { name: "new-row", hash: `projects/${BIG_PROJECT.profile}/${BIG_PROJECT.name}/rows`, id: "b-new", field: "#b-text" },
  { name: "flow", hash: "flow", id: "q-new", field: "#q-task" },
  { name: "build", hash: "releases", id: "rel-new", field: '[data-bf="version"]' },
];
const DLG_CONTROL_CSS = "dialog.kb-dlg { width: 560px !important; max-width: none !important; margin: auto !important; } dialog.kb-dlg input, dialog.kb-dlg select { font-size: 13px !important; }";
async function controlsCheck(browser, page0, css) {
  const errors = await dialogCheck(browser, page0, css);
  if (!css && !api) for (const check of [intakeCheck, picksCheck]) errors.push(...await check((viewport, phone) => openPage(browser, page0, viewport, phone), ORIGIN, out, (body, drift) => withRoles(body, page0.roles, drift)));
  return errors;
}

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

// The scroll cue (web-kit .kb-scroll) on Infra > Runs. At 1280px a table wider than its card (WIDE_TABLE_CSS,
// since the fixture rows fit) scrolls inside the card with its edge shaded, its last column scrolls into view,
// and the page never scrolls sideways. At phone width the inner tab strip, wider than the screen, does the same.
// measure() holds the cue test, so every tab's wide boxes are held to it too. Under --control the shades are
// taken off (CUE_CONTROL_CSS), and it fails unless that is reported.
const CUE = { tab: "infra/runs", ready: "#ci-runs tr[data-key]" };
const WIDE_TABLE_CSS = "#ci-runs table.tbl { min-width: 2400px; }";
const CUE_CONTROL_CSS = ".kb-scroll { background-image: none !important; }";
async function cueCheck(browser, page0, css) {
  const errors = [];
  for (const [name, viewport, phone, probe, what] of [["wide", WIDE, false, "#ci-runs table.tbl", "the Runs table"], ["phone", VIEWPORT, true, "#infra .istrip", "the inner tab strip"]]) {
    const { context, page, seen } = await openPage(browser, page0, viewport, phone);
    try {
      await page.goto(`${ORIGIN}/#${CUE.tab}`, { waitUntil: "load" });
      await page.waitForLoadState("networkidle");
      await page.waitForSelector(phone ? probe : CUE.ready, { state: "visible", timeout: WAIT_MS });
      const inject = (phone ? "" : WIDE_TABLE_CSS) + (css || "");
      if (inject) await page.addStyleTag({ content: inject });
      await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
      const { uncued, pageOverflowX } = await page.evaluate(measure, { width: viewport.width, row: CUE.ready });
      for (const u of uncued) errors.push(`${name}: ${u} scrolls sideways with no cue`);
      if (pageOverflowX > 0) errors.push(`${name}: the page scrolls sideways by ${pageOverflowX}px`);
      await page.locator(probe).first().scrollIntoViewIfNeeded();
      await page.screenshot({ path: join(out, `cue-${name}.png`) });
      // Scrolled to its end, the box shows the probe's last cell or tab whole.
      const c = await page.evaluate((probe) => {
        const t = document.querySelector(probe);
        let box = t;
        while (box && !["auto", "scroll"].includes(getComputedStyle(box).overflowX)) box = box.parentElement;
        if (!box || box === document.body || box === document.documentElement) return { box: null };
        const over = box.scrollWidth - box.clientWidth;
        box.scrollLeft = box.scrollWidth;
        const last = (t.matches("table") ? t.querySelector("tr > :last-child") : t.lastElementChild).getBoundingClientRect(), b = box.getBoundingClientRect();
        return { box: box.className, over, reach: last.left >= b.left - 1 && last.right <= b.right + 1 };
      }, probe);
      if (!c.box) errors.push(`${name}: ${what} is in no box that scrolls sideways`);
      else if (c.over <= 0) errors.push(`${name}: ${what} fits its box, so the probe proves nothing`);
      else if (!c.reach) errors.push(`${name}: ${what}'s last ${phone ? "tab" : "column"} does not scroll into view`);
      await page.screenshot({ path: join(out, `cue-${name}-end.png`) });
    } catch (e) {
      errors.push(`${name}: ${e.message.split("\n")[0]}`);
    }
    errors.push(...seen.errors.map((e) => `${name}: ${e}`));
    await context.close();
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

// The site switcher the one-menu check expects, in order, the open one marked; and the second menu --control injects.
const SITES = ["Overview", "Work", "Agents", "Ops"];
const SECOND_MENU = `<nav class="kb-apps" aria-label="Apps"><a href="#app-hub">Hub</a><a href="#app-notes">Notes</a></nav>`;

async function oneMenuCheck(browser, page0) {
  const errors = [];
  const expect = (ok, what) => { if (!ok) errors.push(what); };
  const shown = (page, sel) => page.locator(sel).first().isVisible().catch(() => false);
  const site = { ...page0, index: control ? page0.site.replace("</kb-shell>", `${SECOND_MENU}</kb-shell>`) : page0.site };
  for (const [name, viewport, phone] of [["phone", VIEWPORT, true], ["wide", WIDE, false]]) {
    const { context, page, seen } = await openPage(browser, site, viewport, phone);
    try {
      await page.goto(`${ORIGIN}/#infra/jobs`, { waitUntil: "load" });
      await page.waitForLoadState("networkidle");
      await page.evaluate(async () => { await document.fonts.ready; });
      // A second menu is any other nav, or any other visible button, on the bar outside the one nav.
      const bar = await page.evaluate(() => {
        const shell = document.querySelector("kb-shell"), nav = shell.querySelector(".kb-nav");
        const vis = (e) => e.getBoundingClientRect().width > 0 && e.getBoundingClientRect().height > 0;
        return {
          navs: shell.querySelectorAll("nav").length,
          extra: [...shell.querySelectorAll("button, a:not(.kb-brand)")].filter((e) => !nav.contains(e) && !e.classList.contains("kb-menu") && vis(e)).length,
        };
      });
      expect(bar.navs === 1 && bar.extra === 0, `${name}: a second menu on the bar (${bar.navs} navs, ${bar.extra} other links or buttons)`);
      if (phone) {
        expect(await shown(page, NAV.menu), `${name}: no menu button`);
        const cur = (await page.locator(NAV.cur).first().textContent().catch(() => "")) || "";
        expect(cur.trim() === "Infra", `${name}: the bar names "${cur.trim()}", not the open tab Infra`);
        await page.locator(NAV.menu).first().click();
      }
      expect(await shown(page, NAV.nav), `${name}: the nav is not shown`);
      const nav = await page.evaluate((n) => {
        const items = [...document.querySelectorAll(".kb-nav > *")].filter((e) => e.getBoundingClientRect().height > 0);
        return { first: items[0]?.className || "", links: items.slice(1, n + 1).map((e) => [e.className, e.textContent.trim(), e.getAttribute("aria-current")]) };
      }, SITES.length);
      expect(nav.first === "kb-group", `${name}: the nav does not open with a group heading`);
      const got = nav.links.map(([, t]) => t).join(",");
      expect(got === SITES.join(",") && nav.links.every(([cls]) => cls === "kb-site"), `${name}: the nav's first group is ${got}, not the sites ${SITES.join(",")}`);
      const marked = nav.links.filter(([, , c]) => c).map(([, t, c]) => `${t}=${c}`).join(",");
      expect(marked === "Ops=true", `${name}: the open site is marked ${marked || "nowhere"}, not Ops=true`);
      await page.screenshot({ path: join(out, `one-menu-${name}.png`) });
      const over = await page.evaluate((w) => document.documentElement.scrollWidth - w, viewport.width);
      expect(over <= 0, `${name}: the page scrolls sideways by ${over}px`);
    } catch (e) {
      errors.push(`${name}: ${e.message.split("\n")[0]}`);
    }
    errors.push(...seen.errors.map((e) => `${name}: ${e}`));
    await context.close();
  }
  return errors;
}

// The Overview's cards at phone width: every card shown (none inside a closed fold), two across
// (dashboards.md, Tile pattern).
// At phone and desk width each card starts one gap under the card above it in its section's column: a grid row
// stretches its cards to the tallest (app.css .kgrid). `css` is the --control breakage: one card
// per row on the phone and cards that keep their own height on the desk, each of which must be reported. A count
// line cut mid-word ("Domains w") is the old nowrap line in a narrow card, which must be reported too.
const CARDS_CONTROL_CSS = "#kblab .kgrid { grid-template-columns: 1fr !important; } " +
  "#kblab .kparts { flex-wrap: nowrap !important; max-height: none !important; width: 60px !important; } #kblab .kp { flex-shrink: 0 !important; }";
const GRID_CONTROL_CSS = "#kblab .kcard { align-self: start !important; }";
async function overviewCards(browser, page0, viewport, phone, css, shot, judge) {
  const errors = [];
  const { context, page, seen } = await openPage(browser, page0, viewport, phone);
  try {
    await page.goto(`${ORIGIN}/#kblab`, { waitUntil: "load" });
    await page.waitForLoadState("networkidle");
    await page.waitForSelector("#kblab .kcard", { state: "attached", timeout: WAIT_MS });
    if (css) await page.addStyleTag({ content: css });
    await page.evaluate(async () => { await document.fonts.ready; await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))); });
    const c = await page.evaluate(() => {
      const all = [...document.querySelectorAll("#kblab .kcard")];
      const box = (e) => e.getBoundingClientRect();
      const shown = all.filter((e) => box(e).height > 0 && !e.closest("details:not([open])")).map((e) => ({ card: e.dataset.card, grid: e.closest(".kgrid"), b: box(e) }));
      const grid = document.querySelector("#kblab .kgrid");
      const gap = grid ? parseFloat(getComputedStyle(grid).columnGap) || 0 : 0;
      const col = (x) => Math.round(x.b.left);
      // Each card's space above it: to the bottom of the nearest card above it in its column of its section.
      const gaps = shown.map((x) => {
        const above = shown.filter((o) => o.grid === x.grid && col(o) === col(x) && o.b.bottom <= x.b.top + 0.5);
        return above.length ? { card: x.card, px: Math.round(x.b.top - Math.max(...above.map((o) => o.b.bottom))) } : null;
      }).filter((g) => g && g.px > gap + 1.5);
      // A count in sight that runs past its line's right or bottom edge, or whose value is narrower than its text, is
      // cut; one that wrapped wholly under the line is out of sight, not cut.
      const cut = all.flatMap((card) => [...card.querySelectorAll(".kparts")].flatMap((line) => {
        const lb = box(line);
        return [...line.querySelectorAll(".kp")].filter((p) => {
          const pb = box(p), v = p.querySelector("b");
          return pb.height > 0 && pb.top < lb.bottom - 0.5 && (pb.right > lb.right + 0.5 || pb.bottom > lb.bottom + 0.5 || (v && v.scrollWidth > v.clientWidth));
        }).map((p) => `${card.dataset.card} "${p.textContent.trim()}"`);
      }));
      return { all: all.length, shown: shown.length, cols: new Set(shown.map(col)).size, gap, gaps, cut };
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
const cardsCheck = (browser, page0, css = null) => overviewCards(browser, page0, VIEWPORT, true, css, "overview-cards.png", (c) => [
  ...(c.shown < c.all || !c.all ? [`${c.shown} of ${c.all} cards shown`] : []),
  ...(c.shown > 1 && c.cols !== 2 ? [`${c.shown} cards in ${c.cols} column(s), not two across`] : []),
  ...(c.cut.length ? [`${c.cut.length} card count(s) cut mid-word: ${c.cut.slice(0, 4).join(", ")}`] : []),
]);
const gridCheck = (browser, page0, css = null) => overviewCards(browser, page0, GRID, false, css, "overview-cards-desk.png", (c) => (c.all ? [] : ["no cards drawn"]));

// Home at phone width: the Needs you head inside the first screen under the figure row (dashboards.md,
// Needs-you pattern; the row itself is openingCheck's). `css` is the --control breakage, which must be reported.
const HOME_CONTROL_CSS = "#sec-needs h3 { padding-top: 900px !important; }";
async function homeCheck(browser, page0, css = null) {
  const errors = [];
  const { context, page, seen } = await openPage(browser, page0, VIEWPORT, true);
  try {
    await page.goto(`${ORIGIN}/#home`, { waitUntil: "load" });
    await page.waitForLoadState("networkidle");
    await page.waitForSelector("#sec-needs h3", { state: "attached", timeout: WAIT_MS });
    if (css) await page.addStyleTag({ content: css });
    const h = await page.evaluate(() => ({ need: Math.round(document.querySelector("#sec-needs h3").getBoundingClientRect().bottom + window.scrollY) }));
    if (h.need > VIEWPORT.height) errors.push(`the Needs you head ends at ${h.need}px, not inside the first screen`);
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
  const [openingErrors, cueErrors, menuErrors, navErrors, phoneCardErrors, deskCardErrors, homeErrors, filterErrors, panelErrors, stripErrors, railErrors, rowErrors, dialogErrors, results, heights] = await Promise.all([
    noKit ? [] : slot(() => openingCheck((viewport, phone) => openPage(browser, page, viewport, phone), ORIGIN, out, control ? OPENING_CONTROL_CSS : null, [VIEWPORT, WIDE], WAIT_MS)),
    noKit ? [] : slot(() => cueCheck(browser, page, control ? CUE_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => oneMenuCheck(browser, page)),
    control || wide ? [] : slot(() => navCheck(browser, page)),
    wide || noKit ? [] : slot(() => cardsCheck(browser, page, control ? CARDS_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => gridCheck(browser, page, control ? GRID_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => homeCheck(browser, page, control ? HOME_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => filterCheck((viewport, phone) => openPage(browser, page, viewport, phone), ORIGIN, out, control ? FILTER_CONTROL_CSS : null, VIEWPORT, WAIT_MS)),
    wide || noKit ? [] : slot(() => panelCheck(browser, page, control ? PANEL_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => stripCheck(browser, page, control ? STRIP_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => railCheck(browser, page, control ? RAIL_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => rowsCheck(browser, page, control ? ROWS_CONTROL_CSS : null)),
    wide || noKit ? [] : slot(() => controlsCheck(browser, page, control ? DLG_CONTROL_CSS : null)),
    noKit ? [] : Promise.all(TABS.map((spec) => slot(() => renderTab(browser, spec, page)))),
    noKit ? [] : Promise.all(TALL.map((spec) => slot(() => heightOf(browser, spec, page)))),
  ]);
  if (!control && !noKit) await checkGallery(browser, staticFile, out);
  await browser.close();
  const cardErrors = [...phoneCardErrors, ...deskCardErrors];
  for (const e of openingErrors) console.log(`OPENING ${e}`);
  for (const e of cueErrors) console.log(`CUE ${e}`);
  for (const e of menuErrors) console.log(`MENU ${e}`);
  for (const e of navErrors) console.log(`NAV ${e}`);
  for (const e of cardErrors) console.log(`CARDS ${e}`);
  for (const e of homeErrors) console.log(`HOME ${e}`);
  for (const e of filterErrors) console.log(`FILTERS ${e}`);
  for (const e of panelErrors) console.log(`PANEL ${e}`);
  for (const e of stripErrors) console.log(`STRIP ${e}`);
  for (const e of railErrors) console.log(`RAIL ${e}`);
  for (const e of rowErrors) console.log(`ROWS ${e}`);
  for (const e of dialogErrors) console.log(`DIALOG ${e}`);
  if (control && !openingErrors.some((e) => e.includes("0 opening figures shown"))) { console.log("FAIL: --control: the opening check missed the absent figures"); process.exit(1); }
  if (control && !panelErrors.some((e) => e.includes("taller than"))) { console.log("FAIL: --control: the panel check did not report the uncapped table panel"); process.exit(1); }
  if (control && !stripErrors.some((e) => e.includes("rows, not one"))) { console.log("FAIL: --control: the strip check did not report wrapped state tiles"); process.exit(1); }
  if (control && !railErrors.some((e) => e.includes("onto more than one line"))) { console.log("FAIL: --control: the rail check did not report a count or name cut onto several lines"); process.exit(1); }
  if (control && !rowErrors.some((e) => e.includes("taller than"))) { console.log("FAIL: --control: the row-height check did not report an unclamped long cell"); process.exit(1); }
  const unreported = DLGS.filter((d) => !dialogErrors.some((e) => e.startsWith(`${d.name} phone:`) && e.includes("not the screen's")));
  if (control && unreported.length) { console.log(`FAIL: --control: the dialog check did not report ${unreported.map((d) => d.name).join(", ")} with no phone layout`); process.exit(1); }
  const cueMissed = ["wide", "phone"].filter((w) => !cueErrors.some((e) => e.startsWith(`${w}:`) && e.includes("with no cue")));
  if (control && cueMissed.length) { console.log(`FAIL: --control: the cue check did not report the shades taken off at ${cueMissed.join(" and ")} width`); process.exit(1); }
  if (control && !menuErrors.some((e) => e.includes("second menu"))) { console.log("FAIL: --control: the one-menu check did not report the injected second menu"); process.exit(1); }
  if (control && !cardErrors.some((e) => e.includes("not two across"))) { console.log("FAIL: --control: the cards check did not report one card per row"); process.exit(1); }
  if (control && !phoneCardErrors.some((e) => e.includes("cut mid-word"))) { console.log("FAIL: --control: the cards check did not report a count cut mid-word"); process.exit(1); }
  if (control && !deskCardErrors.some((e) => e.includes("under the card above it"))) { console.log("FAIL: --control: the cards check did not report the gaps under cards that keep their own height"); process.exit(1); }
  if (control && !homeErrors.some((e) => e.includes("not inside the first screen"))) { console.log("FAIL: --control: the Home check did not report a Needs you head past the first screen"); process.exit(1); }
  if (control && !filterErrors.some((e) => e.includes("not in the Filters sheet"))) { console.log("FAIL: --control: the filter check did not report the sheet's controls drawn in the bar"); process.exit(1); }
  if (noKit) {
    if (!navErrors.some((e) => e.includes("no menu button"))) { console.log("FAIL: --no-kit control: the nav check did not report the missing menu button"); process.exit(1); }
    console.log("no-kit control ok: the nav check reported the missing menu button");
    return;
  }
  const fail = [];
  if (!control && openingErrors.length) fail.push(`opening figures check, ${openingErrors.length} error(s)`);
  const rowCardErrors = results.flatMap((r) => r.cards.map((c) => `${r.tab} ${c}`));
  const uncarded = results.filter((r) => !r.cards.includes("the first record is not a row card")).map((r) => r.tab);
  if (!control) for (const e of rowCardErrors) console.log(`ROWCARD ${e}`);
  if (control && !wide && uncarded.length) fail.push(`control row cards not reported on ${uncarded.join(", ")}`);
  if (!control && rowCardErrors.length) fail.push(`row card check, ${rowCardErrors.length} error(s)`);
  else if (!control && !wide) console.log(`row cards ok: every record at ${VIEWPORT.width}px is a card, its title, state and facts in one place`);
  if (!control && cueErrors.length) fail.push(`scroll cue check, ${cueErrors.length} error(s)`);
  else if (!control) console.log(`cue ok: a table wider than its card at ${WIDE.width}px and the inner tab strip at ${VIEWPORT.width}px each scroll inside their box with the cut edge shaded, the last column or tab scrolls into view, and the page never scrolls sideways`);
  if (navErrors.length) fail.push(`nav check, ${navErrors.length} error(s)`);
  else if (!control && !wide) console.log("nav ok: phone menu opens and closes, wide sidebar shows");
  if (!control && menuErrors.length) fail.push(`one-menu check, ${menuErrors.length} error(s)`);
  else if (!control && !wide) console.log(`one menu ok: a host's bar has one nav and one button; its first group is ${SITES.join(", ")}, Ops marked, at ${VIEWPORT.width}px and ${WIDE.width}px`);
  if (!control && cardErrors.length) fail.push(`Overview cards check, ${cardErrors.length} error(s)`);
  else if (!control && !wide) console.log("cards ok: the Overview's cards show two across, no count cut mid-word, each one gap under the card above it");
  if (!control && homeErrors.length) fail.push(`Home check, ${homeErrors.length} error(s)`);
  else if (!control && !wide) console.log("home ok: the Needs you head inside the first screen, under the figure row");
  if (!control && filterErrors.length) fail.push(`filter check, ${filterErrors.length} error(s)`);
  else if (!control && !wide) console.log(`filters ok: Log, Home and Sessions start their first record inside the first screen at ${VIEWPORT.width}px under a one-line bar, and Log's Filters sheet sorts, ticks a facet and picks a window, staying open`);
  if (!control && panelErrors.length) fail.push(`table panel check, ${panelErrors.length} error(s)`);
  else if (!control && !wide) console.log(`panel ok: Flow's table pages ${pageRows("flow/state")} items and scrolls them inside its panel under one screen at ${DESK.width}x${DESK.height}, its head pinned, a repaint keeping its place`);
  if (!control && stripErrors.length) fail.push(`state tile strip check, ${stripErrors.length} error(s)`);
  else if (!control && !wide) console.log(`strip ok: Tasks' state tiles sit on one row, none cut, at ${DESK.width}px and ${WIDE.width}px, with no caption over them; where they scroll, the amber human tile leads and the lit one is in view`);
  if (!control && railErrors.length) fail.push(`rail check, ${railErrors.length} error(s)`);
  else if (!control && !wide) console.log(`rail ok: Flow's rail shows each stage's count and name on one line, its sublines under them, at ${RAIL_WIDTHS.join("px and ")}px`);
  if (!control && rowErrors.length) fail.push(`row height check, ${rowErrors.length} error(s)`);
  else if (!control && !wide) console.log(`rows ok: Home, Sessions and Releases rows stay within two lines at ${WIDE.width}px`);
  if (!control && dialogErrors.length) fail.push(`dialog check, ${dialogErrors.length} error(s)`);
  else if (!control && !wide) console.log(`dialog ok: ${DLGS.map((d) => d.name).join(", ")} each open a full-width bottom sheet at ${VIEWPORT.width}px with 16px fields and a centred panel under ${DLG_MAX_PX}px at ${WIDE.width}px; Escape closes it and a reopen keeps the draft`);
  writeFileSync(join(out, "numbers.json"), JSON.stringify(results, null, 2) + "\n");
  print(results);
  console.log(`screenshots and numbers.json: ${out}`);
  const budget = BUDGET_SCREENS * DESK.height;
  console.log(`\nheight at ${DESK.width}x${DESK.height}, budget ${budget}px${control ? " (control: every fold open, every inner tab shown)" : ""}`);
  for (const h of heights) console.log(`${h.page.padEnd(20)}${String(h.height).padStart(7)}${h.height > budget ? "  over" : ""}${h.errors.map((e) => `  ERROR ${e}`).join("")}`);
  const capErrors = heights.flatMap((h) => h.captions.map((c) => `${h.page} ${c}`));
  if (!control) for (const e of capErrors) console.log(`CAPTION ${e}`);
  const capMissed = [DESK, VIEWPORT].filter((v) => !capErrors.some((e) => e.includes(` ${v.width}px: `)));
  if (control && capMissed.length) fail.push(`control caption not reported at ${capMissed.map((v) => `${v.width}px`).join(" and ")}`);
  if (!control && capErrors.length) fail.push(`caption check, ${capErrors.length} caption(s) longer than one row`);
  else if (!control) console.log(`captions ok: every muted line outside a table on ${heights.length} pages is one row at ${DESK.width}px and ${VIEWPORT.width}px`);
  const lookErrors = heights.flatMap((h) => h.looks.map((l) => `${h.page} ${l}`));
  if (!control) for (const e of lookErrors) console.log(`LOOK ${e}`);
  const lookMissed = ["lone arrow", "no colour"].filter((k) => !lookErrors.some((e) => e.includes(`: ${k} `)));
  if (control && lookMissed.length) fail.push(`control look fault not reported: ${lookMissed.join(" and ")}`);
  if (!control && lookErrors.length) fail.push(`look check, ${lookErrors.length} fault(s)`);
  else if (!control) console.log(`looks ok: every fold's arrow is on its heading's line and every warn or bad word is coloured on ${heights.length} pages`);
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
  // A tap target is a phone rule, so --wide skips it.
  const short = wide ? [] : results.filter((r) => r.shortTaps.length);
  for (const r of short) {
    for (const t of r.shortTaps.slice(0, 5)) console.log(`TAP ${r.tab}: ${t}`);
    if (r.shortTaps.length > 5) console.log(`TAP ${r.tab}: and ${r.shortTaps.length - 5} more`);
  }
  if (!control && short.length) fail.push(`a tap under ${TAP_PX}px on ${short.map((r) => `${r.tab} (${r.shortTaps.length})`).join(", ")}`);
  else if (!control && !wide) console.log(`tap ok: every visible button, select and input in #main of ${results.length} tabs is at least ${TAP_PX}px tall at ${VIEWPORT.width}px`);
  if (control) {
    const missedTap = wide ? [] : results.filter((r) => r.taps > 0 && !r.shortTaps.length);
    if (missedTap.length) fail.push(`control short tap not reported on ${missedTap.map((r) => r.tab).join(", ")}`);
    const missedTall = heights.filter((h) => h.big && !(h.height > budget));
    if (missedTall.length) fail.push(`control height not reported on ${missedTall.map((h) => h.page).join(", ")}`);
    const missed = results.filter((r) => !(r.pageOverflowX > 0));
    if (missed.length) fail.push(`control overflow not reported on ${missed.map((r) => r.tab).join(", ")}`);
  }
  for (const f of fail) console.log(`FAIL: ${f}`);
  if (fail.length) process.exit(1);
  if (control) console.log("control ok: every tab reported the forced overflow and its squashed taps, and the big project page the height");
}

main().catch((e) => { console.error(e); process.exit(1); });
