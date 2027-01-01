"use strict";
// The Releases tab: every app, what is deployed where it matters most and its worst status, from
// /api/releases: the Apps page hub-core describes (hub_core::releases::page, the one the hub TUI
// draws too), drawn by page.js through the shared table (table.js); the server filters and sorts by
// the view in the URL. A row opens the app's page, `#releases/apps/<name>`
// (links::Kind::App), in place of the table. Its channels, history and builds, a release's page
// and a version's are described by hub-core too (releases::page::app, release and version) and
// drawn by page.js, each of their tables through its own tblTab (relPageTable), and so is the
// app's status (Gatus checks, uptime, incidents; releases::page::status); its changelog is drawn
// here. Each list's view keys carry its own prefix (REL_TABLES).
// A new snapshot pushes the `releases` event.
// The page is the layout's inner tabs (hub_core::layout, app.js INNER_TABS): Apps (the table or an
// app's page), Flow (swimlanes, hub_core::lanes) and Flags, the strip above them; each draws its own
// pageHead (ui.md rule 7). Release runs
// are Infra's Runs with the release facet: the Apps page ends in their count, linking there.
// CI runs and Tests are Infra's.

// Which folds on the tab are open (an app's other envs), so a repaint keeps them as they were.
const REL_OPEN = {};
// What the URL has open after `apps/`: an app, or an app and a version (`dodginballs/0.5.3`, a
// release's page, hub_core::release_page), or "" on the table.
const relPage = () => pageId("releases", "apps");
const relApp = () => relPage().split("/")[0];
// A `<name>/<version>` id split at its first slash: [name, version], version "" when it has none.
const splitId = (p) => { const at = p.indexOf("/"); return at < 0 ? [p, ""] : [p.slice(0, at), p.slice(at + 1)]; };
const relVer = () => splitId(relPage())[1];
// What the URL has open after `versions/`: a project and a version (`unity-core-playground/0.5.3`,
// hub_core::version_page), or "".
const relVersion = () => pageId("releases", "versions");
const relVersionOf = () => splitId(relVersion());
// Any page in place of the table: an app's, a release's or a version's.
const relDetail = () => relPage() || relVersion();
const relst = tblTab({
  tab: "releases", id: "rel", el: "releases", api: "/api/releases",
  get hint() { return viewSplit(relst.data).table?.hint || ""; },
  table: (t) => { const v = viewSplit(t.data).table; return v && viewSummary(v); },
  open: () => REL_OPEN,
  // The open page's app is read whatever the view hides; its changelog is read each time its
  // page opens (a read with no app closes it), so a reopened app shows its newest tags. The read
  // carries the app's page (hub_core::releases::page::app), its tables each under its own view.
  params: (p) => { if (relApp()) { p.set("app", relApp()); relParams(p, "channels", "history", "builds"); } },
  got: (t) => { relForm(t.data); const a = t.data?.app && t.data.asked; if (!a) relOpened = null; else if (relOpened !== a) { relOpened = a; clOpen(relcl, a); } },
  draw: (html) => relListRepaint() || paint($("releases"), relDetail() ? innerStrip("releases", relFlagged()) + innerWrap("releases", "detail", relVersion() ? versionPage() : relVer() ? releasePage() : appPage(relst.data)) : html, REL_OPEN),
  head: (t) => innerStrip("releases", relFlagged()) + innerWrap("releases", "table", releasesHead(t.data)),
  lead: () => innerStrip("releases", relFlagged()),
  body: (t) => { const m = viewSplit(t.data).table; return m ? viewRows(m) : ""; },
  // The parts under the apps: Coverage, then the Release runs count linking to Infra's Runs.
  wrap: (html) => innerWrap("releases", "table", html + viewParts(viewSplit(relst.data).rest, REL_OPEN)),
  // Flow and Flags under the apps; a detail page draws neither (draw replaces the html), and the
  // flags table's rows are the open app's there (flagsData), so they are not drawn at all.
  tail: () => (relDetail() ? "" : innerWrap("releases", "swimlanes", relFlowBlock()) + innerWrap("releases", "flags", relFlagsBlock())),
});
// The sections needing a look, the strip's counts: Releases::needs_look on the apps table.
const relFlagged = () => [relst.data?.look && "table"].filter(Boolean);

// The app whose page last opened, so its changelog is read once per opening.
let relOpened = null;

// The lists on an app's, a release's and a version's page, each a shared table whose view keys
// carry its prefix (hub_core::releases::page::TABLES): the channels table reads rcq, rcs, rcsort, rcdir, rcpg.
const REL_TABLES = { channels: "rc", history: "rh", builds: "rb", incidents: "ri", flags: "rf", cuts: "rk", rows: "rv", apps: "ra" };
// The view keys of the lists a read carries, added to its params.
function relParams(p, ...names) {
  for (const n of names) for (const [k, v] of tblParams(st.views.releases, REL_TABLES[n])) p.set(k, v);
  return p;
}
// A read's path: its own params, then the view keys of the lists it carries.
const relUrl = (path, p, ...names) => { const q = relParams(p, ...names).toString(); return path + (q ? "?" + q : ""); };
// The view with no list's keys: opening an app, or going back to the table, starts its lists plain.
function relMainView() {
  const p = new URLSearchParams(st.views.releases || "");
  for (const pre of Object.values(REL_TABLES)) for (const k of TBL_KEYS) p.delete(pre + k);
  return p.toString();
}

// With focus in a list's search box or dropdown, only that list repaints around it and the others
// drawn redraw (renderInfra does the same); false when focus is elsewhere, so the page draws whole.
function relListRepaint() {
  const pages = viewTables([...relSections(), ...flagsPage()]).map((x) => VIEW_TABS.get(x.id)).filter(Boolean);
  const busy = pages.find((t) => t.repaint());
  if (!busy) return false;
  for (const t of pages) if (t !== busy && $(`${t.id}-body`)) t.redraw();
  return true;
}


// An app's page (hub_core::releases::page::app): the way back to the table and to its Projects
// card, its word and stage, its status (appStatus), its channels, releases and builds, then the
// changelog of the picked tag and its flags (appFlags). An app the snapshot does not have says so.
function appPage(d) {
  const name = relApp();
  const back = `<a class="btn sm" href="${withQuery(hrefTo("section", "releases/" + ENTITY_PAGES.releases.apps), relMainView())}">All apps</a>`;
  // A read asked for another app (or none) is still the old page's: wait for this one's, or say why
  // it failed. Only this app's own read is "the last read" a failure keeps.
  const bar = (more) => `<div class="bhead"><span>Releases / ${esc(name)}</span><span>${back}${more}</span></div>`;
  if (d?.asked !== name) return bar("") + (relst.err ? errPanels([relst.err]) : `<div class="empty">reading...</div>`);
  const down = stalePanel(relst.err) + errPanels(d.errors);
  if (!d.app) return bar("") + `${down}<div class="empty">No such app: ${esc(name)}.</div>`;
  const project = d.app_links?.project ? ` <a class="btn sm" href="${esc(d.app_links.project)}">Project page</a>` : "";
  viewTables(d.app).forEach(relPageTable);
  const [head, ...lists] = d.app.map((x) => viewSection(x, REL_OPEN));
  return bar(project) + down + head + appStatus() + lists.join("") +
    `<div class="cline"><b>Changelog</b> ${relcl.project === name ? clHtml(relcl, relClPath()) : ""}</div>${appFlags()}`;
}

// The opened app's changelog at its picked tag ("" is its newest), read while its page shows: an
// answer read for another app or tag is not this one's (REL_READS). Drawn by changelog.js.
const relcl = { project: null, tag: "", data: null, err: null };
const relClPath = () => (relcl.project && relPage() && !relVer() && relcl.project === relApp()
  ? clPath(relcl.project, relcl.tag) : null);
// A picked tag: its changelog is read now, the last one up until it lands.
function loadChangelog(project, tag = "") {
  clOpen(relcl, project, tag);
  relTab.read();
  relst.render();
}

// The Queue build form the Apps page describes (hub_core::releases::build), mounted as its dialog
// on each read: a queued build is the Queue tab's job item, so those reads go stale.
const relFormOf = (d) => viewSplit(d).lead.find((p) => p.kind === "form");
const relForm = (d) => { const f = relFormOf(d); if (f) viewFormSync(f, { invalidates: ["/api/tasks/queued", "/api/flow"], render: () => relst.render() }); };

// The Apps page's head and the parts over the table (hub_core::releases::page): the section's head
// drawn as the tab's pageHead with the form's button, then its question, the summary and what
// could not be read.
function releasesHead(d) {
  const s = viewSplit(d), h = d?.page?.find((x) => x.id === "table")?.head;
  if (!h) return viewParts(s.lead, REL_OPEN);
  const form = relFormOf(d);
  let html = pageHead("releases", "Apps", h.count, form ? viewFormButton(form) : "", viewLevel(h) || "") + viewSays(h);
  if (form && viewFormDone(form)) html += `<div class="cline muted">${esc(viewFormDone(form))}</div>`;
  return html + viewParts(s.lead, REL_OPEN);
}

// The Flow inner tab, the page hub_core::releases::page::flow describes from
// /api/releases/lanes (hub_core::lanes): one project's CI and Release lanes over 24h, 7d, 30d or
// a from-to day pair (`2026-11-10..2026-11-15`, clipped to the runs ledger's 30 days). A segment
// opens its run's record or its app's page. The project and window are the ones picked ("" is
// the server's default), and from and to the days of the window the answer drew; the read is its
// own, made only while Flow shows.
const relFlow = { project: "", window: "", from: "", to: "", data: null, err: null };
const relFlowAsked = () => new URLSearchParams({ project: relFlow.project, window: relFlow.window }).toString();
const relFlowOn = () => st.tab === "releases" && !relDetail() && innerOf("releases", st.arg)[0] === "flow";
// An answer missing a list the page or its pickers draw is a failed read, never drawn: drawing it throws.
const REL_FLOW_LISTS = ["projects", "windows", "page"];
const relFlowBad = (d) => {
  const missing = REL_FLOW_LISTS.filter((k) => !Array.isArray(d?.[k]));
  return missing.length ? `${NOT_READ}: the Flow lanes, the answer has no ${missing.join(", ")}. Retry, or check the agent-web log.` : "";
};
// A project or window picked: its lanes are read now, on the other axis the answer showed, so a
// window picked stays on the project drawn.
function relFlowPick(o) {
  const d = relFlow.data;
  Object.assign(relFlow, { project: relFlow.project || d?.project || "", window: relFlow.window || d?.window || "" }, o);
  relTab.read();
}
// The day pair a window names (`2026-11-10..2026-11-12`, or one day), else two empty days.
const relFlowDays = (w) => (/^\d{4}-\d{2}-\d{2}(\.\.\d{4}-\d{2}-\d{2})?$/.test(w) ? [w.slice(0, 10), w.slice(-10)] : ["", ""]);
// The pickers (the page's `rel-flow` control): the project, the window and the day pair.
VIEW_CTL["rel-flow"] = () => {
  const d = relFlow.data;
  const pick = `<select class="rel-flow" aria-label="project">${d.projects.concat(d.projects.includes(d.project) ? [] : [d.project]).map((p) => `<option${p === d.project ? " selected" : ""}>${esc(p)}</option>`).join("")}</select>`;
  const [from, to] = relFlowDays(d.window);
  // The ledger's days are the only ones with runs: the pickers reach no further back.
  const lo = new Date(Date.now() - d.keep_days * 864e5), hi = new Date();
  const ymd = (t) => `${t.getFullYear()}-${String(t.getMonth() + 1).padStart(2, "0")}-${String(t.getDate()).padStart(2, "0")}`;
  const lim = d.keep_days ? ` min="${ymd(lo)}" max="${ymd(hi)}"` : "";
  const days = `<span class="muted">or</span> <input type="date" class="tdate" data-flow-from value="${esc(from)}"${lim} title="from day" aria-label="from day"> <span class="muted">to</span> <input type="date" class="tdate" data-flow-to value="${esc(to)}"${lim} title="to day" aria-label="to day">`;
  const wins = `<div class="seg fseg"><span class="muted">window</span>` + d.windows.map((w) => `<button class="${w === d.window ? "on" : ""}" data-flow-win="${esc(w)}">${esc(w)}</button>`).join("") + days + `</div>`;
  return `<div class="cline">${pick} ${wins}</div>`;
};
function relFlowBlock() {
  const d = relFlow.data;
  if (!d) return pageHead("", "Timeline") + readPanel(relFlow.err, "reading...");
  return stalePanel(relFlow.err) + d.page.map((x, i) => (i ? viewSection : viewLead)(x, REL_OPEN)).join("");
}
// Flags: the flags of home-config's apps on Forgejo master (/api/settings/apps), which was Settings'
// Apps until the sites split put it beside the apps' releases. A flip is a commit that Flux rolls
// out, so its row says pending until the cluster holds the value; a flag that guards auth or
// compliance asks to be confirmed first. PMP's own in-app flags are a link. Forgejo and the cluster
// are slow, so the read runs only while the Flags inner tab shows.
const REL_FLAGS_REFRESH_MS = 300e3;
// One flip commits at a time: every flip locks on `flip` while one is pending, and the clicked one spins.
const flst = { data: null, err: null, msg: {} };
const relFlagsOn = () => st.tab === "releases" && !relDetail() && innerOf("releases", st.arg)[0] === "flags";

// A flag's switch (the page's `rel-flip` control in its value cell): the value a click commits,
// whose click is its confirm. A flag that guards auth or compliance is a danger bar that asks first
// (actbar.js), keyed by the value too, so what it said leaves with the value it flipped.
VIEW_CTL["rel-flip"] = (c) => {
  const to = String(c.flip.to), label = c.flip.to ? "Turn on" : "Turn off", pending = `flip:${c.target}`;
  if (!c.flip.confirm) return ` <button class="btn" data-flip="${esc(c.target)}" data-to="${to}"${pendingAttrs(pending, { lock: "flip" })}>${label}</button>`;
  const [app, name] = c.target.split("/");
  return " " + actBar(`${pending}:${to}`, ["flag-set"], { target: c.target, value: to }, flagsRefresh, {
    label, pending, lock: "flip", danger: true, ask: `${name} guards auth or compliance. Commit ${name}=${to} to ${app}'s flags on master?` });
};
// A refused flip's words, in a row under its flag's row.
function flagUnder(r, n) {
  const key = r.cells.find((c) => c.ctl?.ctl === "rel-flip")?.ctl.target, msg = key && flst.msg[key];
  return msg ? `<tr><td colspan="${n}">${errPanel(msg)}</td></tr>` : "";
}
// Where the flags read is: an app's page reads its own, Releases > Flags every app's.
const flagsData = () => (relPage() ? afst.data : flst.data);
const flagsPage = () => flagsData()?.page || [];
// A read's flags (hub_core::releases::page::flags): where a flip commits, each flag file, the
// in-app flag screens, then every flag in one table, its bar the shared table's.
// On Releases > Flags the first section's head is the page's; on an app's page it is a section's.
function flagsBody(d, lead = viewSection) {
  viewTables(d.page).forEach((x) => pageTable(x, "releases", "releases", (id) => viewTables(flagsPage()).find((t) => t.id === id), () => relTab.read(), () => relst.render(), flagUnder));
  return d.page.map((x, i) => (i ? viewSection : lead)(x, REL_OPEN)).join("");
}
function relFlagsBlock() {
  const d = flst.data;
  if (!d) return pageHead("flags", "Flags") + readPanel(flst.err, "Reading the app flags...");
  return stalePanel(flst.err) + flagsBody(d, viewLead);
}

// After a flip, the flags (every app's, or the open app's: one key) are read again.
const flagsRefresh = () => queryStale("/api/settings/apps");

// A plain flip is the `flag-set` action row: the commit is made and the page reads again (the row
// shows pending until Flux applies it).
async function flagsFlip(key, to) {
  if (mutating("flip")) return;
  flst.msg[key] = "";
  relst.render();
  try { await actSend({ action: "flag-set", pending: `flip:${key}`, params: { target: key, value: to }, throws: true }); }
  catch (e) { flst.msg[key] = e.message; }
  flagsRefresh();
}

// An app's page lists its own flags (/api/settings/apps?app=, hub_core::app_flags::of_app): the
// flag files its channels are pinned beside, flipped as on Releases > Flags. Read when the page
// opens and at the Flags tab's cadence while it shows.
const afst = { page: "", data: null, err: null };
const appFlagsOn = () => st.tab === "releases" && !!relPage() && !relVer();

function appFlags() {
  const d = afst.data;
  if (!d) return secHead("", "Flags") + readPanel(afst.err, "Reading the app's flags...");
  return stalePanel(afst.err) + flagsBody(d);
}
// An app page's status (hub_core::app_status), above its channels. Gatus results reach the board
// through Prometheus, which has no push, so the open page re-reads on this cadence.
const APP_PAGE_REFRESH_MS = 60e3;
// The open page, by its hash (`apps/<app>`), and its last status read.
const apst = { page: "", data: null, err: null };

// A release's page, `#releases/apps/<app>/<version>` (hub_core::release_page), and a version's,
// `#releases/versions/<project>/<version>` (hub_core::version_page), each read once and described
// by hub-core (releases::page::release and version). A version may be one cut's tag, which draws that cut.
const rlst = { page: "", data: null, err: null };
const vrst = { page: "", data: null, err: null };
// The open app's, release's or version's sections.
const relSections = () => (relVersion() ? vrst.data?.page : relVer() ? rlst.data?.page : relPage() ? [...(relst.data?.app || []), ...(apst.data?.page || [])] : null) || [];
const relFind = (id) => viewTables(relSections()).find((x) => x.id === id);
// A table of an app's, release's or version's page (channels, history, builds, incidents, cuts,
// rows, apps).
const relPageTable = (x) => pageTable(x, "releases", "releases", relFind, () => relTab.read(), () => relst.render());
// The page `s` read for `want`: the server echoes what it was asked, so an answer for another page
// is never drawn, nor kept as this page's last read.
function relDescribed(s, want, title) {
  const d = s.data;
  if (!d || d.asked !== want) return `<div class="bhead"><span>Releases / ${esc(title)}</span></div>` + (s.err ? errPanels([s.err]) : `<div class="empty">reading...</div>`);
  viewTables(d.page).forEach(relPageTable);
  return stalePanel(s.err) + errPanels(d.errors) + d.page.map((x) => viewSection(x, REL_OPEN)).join("");
}
const releasePage = () => relDescribed(rlst, relVer(), `${relApp()} / ${relVer()}`);
const versionPage = () => relDescribed(vrst, relVersion(), relVersion());
// The open app's status (releases::page::status): its banner, checks and incidents, or why it is
// not read yet.
function appStatus() {
  const d = apst.data;
  if (!d) return secHead("", "Status") + readPanel(apst.err, "reading...");
  viewTables(d.page).forEach(relPageTable);
  return stalePanel(apst.err) + d.page.map((x) => viewSection(x, REL_OPEN)).join("");
}

$("releases").addEventListener("click", (e) => {
  const t = e.target;
  const flip = t.closest("[data-flip]");
  if (flip) { flagsFlip(flip.dataset.flip, flip.dataset.to); return; }
  const win = t.closest("[data-flow-win]");
  if (win) { relFlowPick({ window: win.dataset.flowWin, from: "", to: "" }); return; }
  if (t.closest("a") || t.closest("button") || t.closest("summary") || t.closest("select")) return;
  const tr = t.closest('tr[data-vk="app"]');
  if (!tr) return;
  // An in-app link: Back returns to the table as it was; the app's lists open plain.
  location.hash = withQuery(hrefTo("app", tr.dataset.vv), relMainView());
});

$("releases").addEventListener("change", (e) => {
  const pick = e.target.closest("select.rel-tag");
  if (pick) loadChangelog(pick.dataset.project, pick.value);
  const flow = e.target.closest("select.rel-flow");
  if (flow) relFlowPick({ project: flow.value });
  // Either day picked draws from that day to the other, or that one day; both cleared is the default.
  const from = e.target.closest("[data-flow-from]"), to = e.target.closest("[data-flow-to]");
  if (from || to) {
    if (from) relFlow.from = from.value;
    if (to) relFlow.to = to.value;
    const [a, b] = [relFlow.from, relFlow.to];
    relFlowPick({ window: a || b ? `${a || b}..${b || a}` : "" });
  }
});

// The reads beside the apps table, each by its key: the path it reads now (null while what it
// draws does not show) and the state its answer fills. An answer read at another path (another
// app, tag, window or page) is not this page's: its state waits, and a failed read keeps the last
// good one up with the error beside it. `bad` turns an answer it cannot draw into a failed read.
const REL_READS = {
  "/api/releases/lanes": { path: () => (relFlowOn() ? "/api/releases/lanes?" + relFlowAsked() : null), into: () => relFlow, bad: relFlowBad,
    took: (d) => { [relFlow.from, relFlow.to] = relFlowDays(d.window); } },
  "/api/settings/apps": {
    path: () => (relFlagsOn() ? relUrl("/api/settings/apps", new URLSearchParams(), "flags") : appFlagsOn() ? relUrl("/api/settings/apps", new URLSearchParams({ app: relApp() }), "flags") : null),
    into: () => (relPage() ? afst : flst),
  },
  "/api/releases/app": { path: () => (relPage() && !relVer() ? relUrl("/api/releases/app", new URLSearchParams({ app: relApp() }), "incidents") : null), into: () => apst },
  "/api/releases/release": { path: () => (relVer() ? relUrl("/api/releases/release", new URLSearchParams({ app: relApp(), version: relVer() }), "cuts") : null), into: () => rlst },
  "/api/releases/version": {
    path: () => { const [project, version] = relVersionOf(); return version ? relUrl("/api/releases/version", new URLSearchParams({ project, version }), "rows", "apps", "cuts") : null; },
    into: () => vrst,
  },
  "/api/releases/changelog": { path: relClPath, into: () => relcl },
};
function relGot(p, path) {
  const r = REL_READS[p.key];
  if (!r || !path) return;
  const s = r.into(), mine = p.path === path && p.data !== undefined, bad = mine && r.bad ? r.bad(p.data) : "";
  if (mine && !bad) { s.data = p.data; if (r.took) r.took(p.data); }
  s.err = bad || (p.err && p.errPath === path ? p.err : null);
}
// The apps, the open page, its status and release are re-read each minute while they show (Gatus
// reaches the board through Prometheus, which pushes nothing), the flags at their own cadence.
const REL_MINUTE = ["/api/releases", "/api/releases/app", "/api/releases/release", "/api/releases/version"];
// A ledger write or a new snapshot reads the apps (their Builds and the RELEASED cell's `building`)
// and Flow's lanes again.
const REL_PUSHED = ["/api/releases", "/api/releases/lanes"];
const relTab = tblReads(relst, {
  reads: () => [relst.path(), ...Object.values(REL_READS).map((r) => r.path())],
  keys: Object.keys(REL_READS), got: relGot,
  kinds: { releases: REL_PUSHED, builds: REL_PUSHED },
  ms: APP_PAGE_REFRESH_MS,
  every: (k, e) => (k === "/api/settings/apps" ? Date.now() - e.at >= REL_FLAGS_REFRESH_MS : REL_MINUTE.includes(k)),
});
TABS.releases = {
  ...relTab,
  // A page opened since starts empty until its own read; a link from a Projects card arrives
  // with a new view in the URL, which is a new path, so it is read.
  show() {
    const page = relDetail() ? st.page : "";
    for (const s of [apst, afst, rlst, vrst]) if (page !== s.page) Object.assign(s, { page, data: null, err: null });
    return relTab.show();
  },
  // Flow and Flags read only while they show: the one now shown reads what it lacks.
  inner() { relTab.read(); },
};
