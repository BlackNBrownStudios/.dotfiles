"use strict";
// The Releases tab: every app, what is deployed where it matters most and its worst status, from
// /api/releases (hub_core::releases). The table is the shared one (table.js): the server filters
// and sorts by the view in the URL. A row opens the app's page, `#releases/apps/<name>`
// (links::Kind::App), in place of the table: its status (Gatus checks, uptime, incidents), its
// channels, its releases, builds and changelog, and its flags. Every list on a page is a shared
// table too (relTable, hub_core::release_lists), its view keys under its own prefix (REL_TABLES).
// A new snapshot pushes the `releases` event.
// The page is the layout's inner tabs (hub_core::layout, app.js INNER_TABS): Apps (the table or an
// app's page), Flow (swimlanes, hub_core::lanes) and Flags, the strip above them; each draws its own
// pageHead (ui.md rule 7). Release runs
// are Infra's Runs with the release facet: the Apps footer counts them and links there.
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
  tab: "releases", id: "rel", el: "releases", api: "/api/releases", hint: "search, or stage:alpha channel:prod status:drift",
  open: () => REL_OPEN,
  // The open page's app is read whatever the view hides; its changelog is read each time its
  // page opens (a read with no app closes it), so a reopened app shows its newest tags. The read
  // carries the app's channels, history and builds, each under its own view.
  params: (p) => { if (relApp()) { p.set("app", relApp()); relParams(p, "channels", "history", "builds"); } },
  got: (t) => { relDialog(); const a = t.data?.app; if (!a) relOpened = null; else if (relOpened !== a.project) { relOpened = a.project; relClOpen(a.project); } },
  draw: (html) => relListRepaint() || paint($("releases"), relDetail() ? innerStrip("releases", relFlagged()) + innerWrap("releases", "detail", relVersion() ? versionPage() : relVer() ? releasePage() : appPage(relst.data)) : html, REL_OPEN),
  head: (t) => innerStrip("releases", relFlagged()) + innerWrap("releases", "table", releasesHead(t.data)),
  lead: () => innerStrip("releases", relFlagged()),
  body: (t) => releasesBody(t.data),
  wrap: (html) => innerWrap("releases", "table", html + relRunsLine(relst.data) + relReadLine(relst.data)),
  tail: () => innerWrap("releases", "swimlanes", relFlowBlock()) + innerWrap("releases", "flags", relFlagsBlock()),
});
// The apps table's footer: the Release runs count, served (Releases::release_runs, hub_core::builds
// release_line) and linking to Infra's Runs with the release facet, which owns the runs. A failed
// builds read comes as an unread line, never a zero.
const relRunsLine = (d) => (d?.release_runs ? countLine(d.release_runs) : "");
// The sections needing a look, the strip's counts: Releases::needs_look on the apps table.
const relFlagged = () => [relst.data?.look && "table"].filter(Boolean);

const relKey = (a) => a.project;
// A cell whose words say the fact is absent (releases::BLANKS, sent as `blanks`) is dimmed.
const relDim = (text, cls = "") => [cls, (relst.data?.blanks || []).includes(text) ? "muted" : ""].filter(Boolean).join(" ");
// The app whose page last opened, so its changelog is read once per opening.
let relOpened = null;
// The channel whose detail is open inside an opened app, `project|id`.
let relCh = null;
const chKey = (r) => `${r.project}|${r.id}`;

const REL_COLS = { project: ["app"], stage: ["stage"], live: ["deployed"], status: ["status"], checks: ["checks"], channels: ["channels"], released: ["released"], last_deploy: ["last deploy"] };

// A hub level as statePill takes it (ok, warn, bad), "" for the rest: a word with no hue is a grey pill.
const relPill = (level) => (["ok", "warn", "bad"].includes(level) ? level : "");

// One app; the name goes to its Projects card, the rest of the row to its page.
function releaseRow(a, i) {
  const project = tblLinks(relst.data?.table, i).project;
  const live = shownFull(a.live_text), released = shownFull(a.released_text), deploy = shownFull(a.last_deploy_text);
  return `<tr class="jr" data-key="${esc(relKey(a))}"><td>${tblLink(project, a.project)}</td>` +
    `<td${a.stage && relPill(a.stage_level) ? "" : ` class="muted"`} title="${esc(shownFull(a.stage_text))}">${a.stage && relPill(a.stage_level) ? statePill(a.stage, a.stage_level) : esc(a.stage || "-")}</td>` +
    `<td class="${relDim(live, "wrap")}">${esc(live)}</td><td>${statePill(shownFull(a.status_text), relPill(a.level))}</td>` +
    ((c) => `<td${c === "no check" ? ` class="muted"` : ""}>${c === "no check" ? esc(c) : statePill(c, relPill(a.checks.level))}</td>`)(shownFull(a.checks.says)) +
    `<td class="wrap${a.unread ? " warn" : ""}">${esc(shownFull(a.channels_text))}</td><td class="${relDim(released)}">${esc(released)}</td>` +
    `<td class="${relDim(deploy, levelClass(a.deploy_level))}">${esc(deploy)}</td></tr>`;
}

// The lists on an app's, a release's and a version's page, each a shared table whose view keys
// carry its prefix (agent-web releases::TABLES): the channels table reads rcq, rcs, rcsort, rcdir, rcpg.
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

// One list's rows under its served head (Row::COLUMNS order); `tr(r, cells, n)` wraps a row
// whose tr carries more than its cells (a click target, a detail or a message row under it).
function relBody(d, labels, cells, empty, tr) {
  if (!d) return "";
  const t = d.table;
  if (!d.rows.length) return `<div class="panel">${tblEmpty(t, empty, "empty")}</div>`;
  const keys = t.columns.map((c) => c.key).filter((k) => labels[k]);
  return tblPanel(tblHead(t, labels), d.rows.map((r, i) => {
    const html = keys.map((k) => cells[k](r, tblLinks(t, i))).join("");
    return tr ? tr(r, html, keys.length) : `<tr>${html}</tr>`;
  }));
}

// One list as a tblTab drawn inside the tab's page: `src()` is the read that carries it under
// `tables`, `read()` reads it again with the view, and the page draws its html() where it goes.
// `labels` may be a function, for a column a page leaves out (the app on one app's page).
function relTable(name, src, read, labels, cells, hint, empty, tr) {
  const pre = REL_TABLES[name], data = () => src()?.tables?.[name];
  const t = tblTab({
    tab: "releases", id: "rel-" + pre, el: "releases", pre, hint,
    refresh: () => read(), render: () => relst.render(), table: () => data()?.table,
    wrap: (h) => `<div data-tbl="${pre}">${h}</div>`,
    body: () => relBody(data(), typeof labels === "function" ? labels() : labels, cells, empty, tr),
  });
  t.list = data;
  t.drawn = () => !!data()?.table && !!$(`rel-${pre}-body`);
  return t;
}
// A list where its page draws it: nothing until its read is in, `none` with no bar when it has no
// rows at all, else the table.
function relList(name, none) {
  const t = REL_T[name], d = t.list();
  if (!d?.table) return "";
  return d.table.total ? t.html() : `<div class="panel muted">${esc(none)}</div>`;
}
// A list's count for its heading, "N of M" while its view hides some.
const relN = (name) => { const t = REL_T[name].list()?.table; return t ? tblCount(t) : null; };
// With focus in a list's search box or dropdown, only that list repaints around it and the others
// drawn redraw (renderInfra does the same); false when focus is elsewhere, so the page draws whole.
function relListRepaint() {
  const lists = Object.values(REL_T), busy = lists.find((t) => t.list()?.table && t.repaint());
  if (!busy) return false;
  for (const t of lists) if (t !== busy && t.drawn()) t.redraw();
  return true;
}

// Each list's headers by column, in hub_core::release_lists' Row::COLUMNS order (assets.rs checks it).
const REL_CH_COLS = { channel: ["channel"], id: ["id"], live: ["deployed", "", true], pinned: ["pinned"], status: ["status"], where: ["where"] };
const REL_HIST_COLS = { tag: ["release"], at: ["released", "n", true], prev: ["prev"], reached: ["reached"], prs: ["prs"], rows: ["rows"] };
const REL_BUILD_COLS = { tag: ["tag"], workflow: ["workflow"], state: ["state"], started: ["started", "n"], ended: ["finished", "n"] };
const REL_FLAG_COLS = { app: ["app"], name: ["flag"], value: ["value", "", true], gates: ["gates"] };
const REL_CUT_COLS = { app: ["app"], tag: ["cut"], at: ["tagged", "n"], state: ["state"], runs: ["runs"], wall: ["wall", "n"], wait: ["runner wait", "n"], reached: ["reached"], prs: ["prs"] };
const REL_ROW_COLS = { id: ["row"], title: ["title"], state: ["state"], priority: ["priority"], assignee: ["assignee"], prs: ["prs"] };
const REL_APP_COLS = { app: ["app"], tag: ["cut"], state: ["state"], reached: ["reached"], fixing: ["fixing"], cuts: ["cuts", "n"] };
const REL_INC_COLS = { check: ["check"], from: ["from"], to: ["to"], fails: ["failed"] };
// A page about one app leaves its app column out.
const relOneApp = (cols) => Object.fromEntries(Object.entries(cols).filter(([k]) => k !== "app"));

// One channel of an opened app; its own detail opens under it on a click.
const REL_CH_CELLS = {
  channel: (r) => td("", esc(r.channel)),
  id: (r) => td("wrap", esc(r.id)),
  live: (r) => td(r.status === "drift" ? "bad" : "", esc(shownFull(r.live_text))),
  pinned: (r) => td("", esc(shownFull(r.pinned_text))),
  status: (r) => td("", statePill(shownFull(r.status_text), r.status_level)),
  where: (r) => td("wrap muted", shownFull(r.status_text) === NOT_READ ? `<span class="warn">${esc(shownFull(r.live.error) || shownFull(r.pinned.error))}</span>` : esc(r.where || "")),
};
function channelRow(r, cells, n) {
  const open = chKey(r) === relCh;
  const row = `<tr class="rc${open ? " sel" : ""}" data-ch="${esc(chKey(r))}">${cells}</tr>`;
  return open ? row + releaseDetail(r, n) : row;
}

// An app's page: its header with the way back to the table and to its Projects card, its status
// (appStatus), then its channels, its release history, its builds and what the picked tag
// shipped, then its flags (appFlags). An app the snapshot does not have says so.
function appPage(d) {
  const name = relApp();
  const back = `<a class="btn sm" href="${withQuery(hrefTo("section", "releases/" + ENTITY_PAGES.releases.apps), relMainView())}">All apps</a>`;
  // A read asked for another app (or none) is still the old page's: wait for this one's, or say why
  // it failed. Only this app's own read is "the last read" a failure keeps.
  if (d?.asked !== name) return `<div class="bhead"><span>Releases / ${esc(name)}</span>${back}</div>` + (relst.err ? errPanels([relst.err]) : `<div class="empty">reading...</div>`);
  const down = stalePanel(relst.err) + errPanels(d.errors);
  const a = d.app;
  if (!a) return `<div class="bhead"><span>Releases / ${esc(name)}</span>${back}</div>${down}<div class="empty">No such app: ${esc(name)}.</div>`;
  const project = d.app_links?.project ? ` <a class="btn sm" href="${esc(d.app_links.project)}">Project page</a>` : "";
  return `<div class="bhead"><span>Releases / <b>${esc(a.project)}</b> ${statePill(shownFull(a.status_text), a.level)}</span><span>${back}${project}</span></div>` +
    `${down}${appStatus()}${secHead("", "Channels", relN("channels"))}${appDetail(a)}${appFlags()}`;
}

// The app's stage and coverage, its channels in the app's order (the headline env's first), then
// its history, builds and changelog.
function appDetail(a) {
  const cover = shownFull(a.coverage_text);
  const stage = `<div class="cline"><b>Stage</b> ${a.stage ? `${statePill(a.stage, relPill(a.stage_level))} ` : ""}<span class="muted">${esc(shownFull(a.stage_text))}</span></div>` +
    (cover ? `<div class="cline"><b>Coverage</b> <span class="muted">${esc(cover)}</span></div>` : "");
  return `${stage}${relList("channels", "No channel pins this app.")}${releaseHistory(a)}${appBuilds(a)}` +
    `<div class="cline"><b>Changelog</b> ${releaseChangelog(a)}</div>`;
}

// Which tags a history lists, as the collector named the line.
const LINE_SAYS = { release: "release tags", build: "build tags (no release tag yet)" };

// The opened app's releases, newest first: when each was tagged, the one before it, the
// channels it reached, its PRs and their board rows (hub_core::release_graph). A click shows that tag's changelog below.
const REL_HIST_CELLS = {
  tag: (s) => td("", `<a href="${esc(s.href)}" title="this release as a pipeline">${esc(s.tag)}</a>`),
  at: (s) => td("n", esc(shownFull(s.at_text))),
  prev: (s) => td("muted", esc(shownFull(s.prev_text))),
  reached: (s) => td(`wrap${s.reached.length ? "" : " muted"}`, esc(shownFull(s.reached_text))),
  prs: (s) => td(`wrap${s.prs.length ? "" : " muted"}`, esc(shownFull(s.prs_text))),
  rows: (s) => td(`wrap${s.rows.length ? "" : " muted"}`, esc(shownFull(s.rows_text))),
};
function historyRow(s, cells) {
  const shown = relcl.project === relApp() ? relcl.data?.tag : null;
  return `<tr class="rh${s.tag === shown ? " sel" : ""}" data-project="${esc(relApp())}" data-tag="${esc(s.tag)}">${cells}</tr>`;
}
function releaseHistory(a) {
  const t = REL_T.history.list()?.table;
  if (!t?.total) return `<div class="cline"><b>Releases</b> <span class="muted">no tags read</span></div>`;
  return cfold(`rel-hist:${a.project}`, `<b>Releases</b> <span class="muted">${tblCount(t)} ${esc(LINE_SAYS[a.line] || "tags")}</span>`, REL_T.history.html(), REL_OPEN, true);
}

// The opened app's build runs, newest first (hub_core::releases::AppBuild): each run the release
// graph joins to one of its tags, whether it is queued, running, failed or shipped; its run link
// sits by its tag.
const REL_BUILD_CELLS = {
  tag: (x) => td("", esc(x.tag) + (/^https:/.test(x.url || "") ? ` <a href="${esc(x.url)}" target="_blank" rel="noopener">run</a>` : "")),
  workflow: (x) => td("", esc(x.workflow)),
  state: (x) => td("", statePill(shownFull(x.state_text), x.level)),
  started: (x) => td("n", esc(shownFull(x.started_text))),
  ended: (x) => td(`n${x.live ? " muted" : ""}`, esc(shownFull(x.ended_text))),
};
function appBuilds(a) {
  const t = REL_T.builds.list()?.table;
  if (!t?.total) return `<div class="cline"><b>Builds</b> <span class="muted">no build run joined to a tag in the last 30 days</span></div>`;
  const live = (a.builds || []).filter((x) => x.live).length, n = t.total;
  return cfold(`rel-builds:${a.project}`, `<b>Builds</b> <span class="muted">${tblCount(t)} run${n === 1 ? "" : "s"}${live ? `, ${live} in progress` : ""}</span>`, REL_T.builds.html(), REL_OPEN, true);
}

function releaseSide(s, text) {
  const reason = shownFull(s.reason), err = shownFull(s.error);
  return esc(text) + ` <span class="muted">from ${esc(s.source)}${s.image ? ", image " + esc(s.image) : ""}` +
    `${s.build ? ", build " + esc(s.build) : ""}${reason ? ": " + esc(reason) : ""}</span>` +
    (err ? ` <span class="warn">${esc(err)}</span>` : "");
}

function releaseWatch(w) {
  return `<div>${esc(w.watch)} ${statePill(w.state, w.level)}${w.since ? ` <span class="muted">since ${when(w.since)}</span>` : ""}</div>`;
}

// The opened app's changelog at its picked tag ("" is its newest), read while its page shows: an
// answer read for another app or tag is not this one's (REL_READS).
const relcl = { project: null, tag: "", data: null, err: null };
const relClPath = () => (relcl.project && relPage() && !relVer() && relcl.project === relApp()
  ? `/api/releases/changelog?project=${encodeURIComponent(relcl.project)}${relcl.tag ? "&tag=" + encodeURIComponent(relcl.tag) : ""}` : null);
function relClOpen(project, tag = "") {
  if (relcl.project !== project) Object.assign(relcl, { data: null, err: null });
  Object.assign(relcl, { project, tag });
}
// A picked tag (or a history row): its changelog is read now, the last one up until it lands.
function loadChangelog(project, tag = "") {
  relClOpen(project, tag);
  relTab.read();
  relst.render();
}

// What the tag shipped, with every tag of the project to pick from, newest first.
function releaseChangelog(r) {
  const c = relcl, d = c.data, path = relClPath(), loading = !!(path && queryPeek(path)?.fetching);
  if (c.project !== r.project) return "";
  const warn = c.err ? `<span class="warn">${esc(c.err)}</span>` : "";
  if (!d) return warn || `<span class="muted">reading...</span>`;
  const opts = d.tags.map((t) => `<option${t === d.tag ? " selected" : ""}>${esc(t)}</option>`).join("");
  const says = warn || `<span class="muted">${esc(d.range)}, from ${esc(d.source)}${loading ? ", reading..." : ""}</span>`;
  const text = c.err ? "" : d.text ? `<div class="md rel-cl">${md(d.text)}</div>` : `<div class="muted">No merged PRs in ${esc(d.range)}.</div>`;
  return `<select class="rel-tag" aria-label="Changelog tag" data-project="${esc(r.project)}">${opts}</select> ${says}${text}`;
}

function releaseDeploy(d) {
  const run = /^https:/.test(d.url || "") ? ` <a href="${esc(d.url)}" target="_blank" rel="noopener">run</a>` : "";
  return `<div>${when(d.at)} ${esc(d.version)}${d.build ? ` <span class="muted">build ${esc(d.build)}</span>` : ""} ${statePill(d.state, d.state === "fail" ? "warn" : d.state === "ok" ? "ok" : "neutral")}${run}</div>`;
}

// An opened channel: both sides with their sources, its deploys, watches and deps, across the
// table's `n` columns.
function releaseDetail(r, n) {
  const derr = shownFull(r.deploys.error);
  const status = [r.drift_since ? `drift since ${when(r.drift_since)}` : "", r.probed_at ? `probed ${when(r.probed_at)}` : ""].filter(Boolean).join(", ");
  return `<tr class="rcd"><td colspan="${n}"><div class="sdet"><div class="muted">${status || esc(shownFull(r.status_text))}</div>` +
    kvLine("Pinned", releaseSide(r.pinned, shownFull(r.pinned_text))) + kvLine("Live", releaseSide(r.live, shownFull(r.live_text))) +
    kvLine("Tag", esc(r.tag || "")) + kvLine("Where", esc(r.where || "")) +
    kvLine("Prev", esc(shownFull(r.prev_text))) + kvLine("Last deploy", r.deploys.last ? esc(shownFull(r.last_deploy_text)) : "") +
    kvLine("Deploys", derr ? `<span class="warn">${esc(derr)} (${esc(r.deploys.source)})</span>` : r.deploys.history.map(releaseDeploy).join("")) +
    kvLine("Watches", r.telemetry.map(releaseWatch).join("")) + kvLine("Deps", r.deps.length ? esc(shownFull(r.deps_text)) : "") + `</div></td></tr>`;
}

// The apps, then how full each history column is (Releases::coverage) in a fold that starts shut.
function releasesBody(d) {
  const t = d.table, rows = d.rows || [];
  const coverage = shownFull(d.coverage);
  const cover = coverage ? cfold("rel-coverage", "Coverage", `<div class="cline">${esc(coverage)}</div>`, REL_OPEN) : "";
  if (rows.length) return tblPanel(tblHead(t, REL_COLS), rows.map(releaseRow)) + cover;
  return `<div class="panel">${t && t.total ? "No apps match." : "No apps."}</div>${cover}`;
}

// A snapshot older than the collector's cadence is stale (hub-core `Releases::state`).
const relStale = (d) => d.reading?.state === "stale";
// When the snapshot was taken, at the apps table's foot.
const relReadLine = (d) => (d ? readLine(d.at, d.at ? `${ago(d.at)} ago` : "no snapshot read") : "");

function releasesHead(d) {
  const t = d.table, gaps = shownFull(d.gaps);
  let html = pageHead("releases", "Apps", t && tblCount(t), dialogButton(REL_DLG, "Queue build"), gaps || relStale(d) ? "warn" : "");
  if (relBuild.done) html += `<div class="cline muted">${esc(relBuild.done)}</div>`;
  if (gaps) html += `<div class="cline warn">${esc(gaps)}</div>`;
  if (relStale(d) && d.at) html += `<div class="cline warn">Snapshot taken ${ago(d.at)} ago, older than the collector's cadence.</div>`;
  return html + errPanels(d.errors);
}

// Queue build: one `mode: job` queue item that runs the `game-build` runner with no model session
// (QUEUE.md "Job items"). The runner owns its grammar (`agentctl-game-build`: `cut <version> [<sha>]`,
// `resend <tag> [<players>...]`), so the patterns and players below are its words, and its workflows own
// every check (a cut reads the green Tests (all) run of its commit). The item keeps every queue hold:
// `night`, `at:HH:MM`, and `hold:unity`, so a build never starts while urgent game work holds the pool.
const REL_BUILD_PROJECT = "unity-core-playground";
const REL_BUILD_PLAYERS = ["linux", "windows", "server", "mac"];
const REL_BUILD_VERSION = /^(\d+\.\d+\.\d+|0\.0\.0-test)$/, REL_BUILD_SHA = /^[0-9a-f]{7,40}$/, REL_BUILD_TAG = /^v\d+\.\d+\.\d+(-[a-z0-9]+)?$/;
const relBuild = { action: "cut", version: "", sha: "", tag: "", players: [], when: "now", at: "", msg: "", done: "", key: null };
const REL_DLG = "rel-new";

// The words the runner starts with, or why the form is not ready. Players ticked none means every player.
function relBuildRun(b) {
  if (b.action === "cut") {
    if (!REL_BUILD_VERSION.test(b.version)) return { err: "A version is X.Y.Z, or 0.0.0-test." };
    if (b.sha && !REL_BUILD_SHA.test(b.sha)) return { err: "A sha is a commit of main, 7 to 40 hex digits." };
    return { run: ["game-build", "cut", b.version, b.sha].filter(Boolean).join(" ") };
  }
  if (!REL_BUILD_TAG.test(b.tag)) return { err: "A tag is vX.Y.Z or vX.Y.Z-<game>1." };
  return { run: ["game-build", "resend", b.tag, ...b.players].join(" ") };
}
// The queue holds the item waits on: a build never starts under urgent game work (hold:unity).
function relBuildTags(b) {
  const when = b.when === "night" ? ["night"] : b.when === "at" ? [`at:${b.at}`] : [];
  return [...when, "hold:unity"].join(" ");
}
// The tags the page has seen on its apps' histories, newest first, for the resend field's list.
const relBuildTagList = (d) => [...new Set((d.rows || []).flatMap((a) => (a.history || []).slice(0, 6).map((h) => h.tag)))];

// The dialog's fields, from relBuild, so a close and reopen keeps what was typed. A cut asks for its
// version and sha, a resend for its tag (the tags the page has seen offered) and players.
function relBuildFields() {
  const b = relBuild, cut = b.action === "cut";
  const sel = (f, list, cur) => `<select data-bf="${f}">${list.map(([v, t]) => `<option value="${v}"${v === cur ? " selected" : ""}>${esc(t)}</option>`).join("")}</select>`;
  const inp = (f, label, ph, more = "") => `<label>${label}<input data-bf="${f}" placeholder="${ph}" value="${esc(b[f])}" autocomplete="off"${more}></label>`;
  const field = cut
    ? `<div class="kb-dlg-row">${inp("version", "Version", "0.5.6", " autofocus")}${inp("sha", "Commit", "newest green main")}</div>`
    : inp("tag", "Tag", "v0.5.5", ' list="rel-build-tags" autofocus') +
      `<datalist id="rel-build-tags">${relBuildTagList(relst.data || {}).map((t) => `<option value="${esc(t)}">`).join("")}</datalist>` +
      `<fieldset class="kb-dlg-checks"><legend>Players</legend>${REL_BUILD_PLAYERS.map((p) => `<label><input type="checkbox" data-bplayer="${p}"${b.players.includes(p) ? " checked" : ""}> ${p}</label>`).join("")}</fieldset>`;
  const hint = cut
    ? "A cut tags the newest green Tests (all) commit of main (or the commit), then builds every player and uploads."
    : "Resend builds an existing tag again. Tick none for every player, which uploads; some players build only, with no upload.";
  return `<div class="kb-dlg-row"><label>Build${sel("action", [["cut", "Cut a version"], ["resend", "Resend a tag"]], b.action)}</label>` +
    `<label>When${sel("when", [["now", "As soon as it can"], ["night", "In the night window"], ["at", "At a time"]], b.when)}</label>` +
    (b.when === "at" ? `<label>Time<input data-bf="at" type="time" value="${esc(b.at)}"></label>` : "") + `</div>` + field +
    `<div class="muted">${esc(hint)} Held while urgent game work holds the pool. Queued builds are the Queue tab's job items (search mode:job).</div>`;
}
// Mount the dialog once; draw its fields again when the tags read change, never while it is open (a
// change that came while it was open is drawn when it closes).
function relDialog() {
  const dlg = dialogMount(REL_DLG, "Queue build", "", { submit: "Queue" });
  if (!dlg.dataset.wired) {
    dlg.dataset.wired = "1";
    $(REL_DLG + "-form").addEventListener("submit", (e) => { e.preventDefault(); relBuildQueue(); });
    dlg.addEventListener("input", relBuildInput);
    dlg.addEventListener("change", relBuildChange);
    dlg.addEventListener("close", relDialog);
  }
  const key = relBuildTagList(relst.data || {}).join(",");
  if ((key === relBuild.key && $(REL_DLG + "-body").innerHTML) || dlg.open) return;
  relBuild.key = key;
  $(REL_DLG + "-body").innerHTML = relBuildFields();
}
// The fields are kept as typed, so a close and reopen keeps them. A select that changes which fields
// show draws them again in the open dialog, with focus back on it.
function relBuildInput(e) {
  const f = e.target.dataset?.bf;
  if (f && e.target.tagName === "INPUT") { relBuild[f] = e.target.value.trim(); relBuild.done = ""; }
}
function relBuildChange(e) {
  const d = e.target.dataset || {};
  if (d.bplayer) { relBuild.players = REL_BUILD_PLAYERS.filter((p) => document.querySelector(`#${REL_DLG} [data-bplayer="${p}"]`)?.checked); return; }
  if (d.bf && e.target.tagName === "SELECT") {
    relBuild[d.bf] = e.target.value;
    relSay("");
    $(REL_DLG + "-body").innerHTML = relBuildFields();
    document.querySelector(`#${REL_DLG} [data-bf="${d.bf}"]`)?.focus();
  }
}
const relSay = (msg) => { relBuild.msg = msg; dialogSay(REL_DLG, msg); };
// Queue from the dialog: a refusal stays in it, a success closes it and says so under the head.
async function relBuildQueue() {
  const b = relBuild, r = relBuildRun(b);
  if (mutating(REL_DLG)) return;
  if (!r.run) { relSay(r.err); return; }
  if (b.when === "at" && !/^\d\d:\d\d$/.test(b.at)) { relSay("Pick the time."); return; }
  b.done = ""; relSay("");
  try {
    const out = await mutate({ action: "item-add", pending: REL_DLG, params: { project: REL_BUILD_PROJECT, mode: "job", priority: "normal", tags: relBuildTags(b), run: r.run }, invalidates: ["/api/tasks/queued", "/api/flow"], throws: true });
    b.done = `Queued: ${((out && out.output) || r.run).split(" -> ")[0]}`;
    // The item is queued: the fields start over, so a reopen cannot queue the same build twice.
    Object.assign(b, { version: "", sha: "", tag: "", players: [] });
    $(REL_DLG + "-body").innerHTML = relBuildFields();
    dialogClose(REL_DLG);
  } catch (e) {
    relSay(e.message);
  }
  relst.render();
}
// The Flow inner tab: one project's CI lanes (its runs tied to no release, one lane a workflow)
// and Release lanes (each app's tags, build runs and the channels a tag reached) over 24h, 7d, 30d
// or a from-to day pair (`2026-11-10..2026-11-15`, clipped to the runs ledger's 30 days, the read
// says when it is),
// from /api/releases/lanes (hub_core::lanes). A segment opens its run's record or its app's page.
// The project and window are the ones picked ("" is the server's default), and from and to the
// days of the window the answer drew; the read is its own, made only while Flow shows.
const relFlow = { project: "", window: "", from: "", to: "", data: null, err: null };
const REL_FLOW_COLOR = { green: "var(--idle)", red: "var(--wait)", running: "var(--accent)", queued: "var(--busy)", tag: "var(--c5)", reached: "var(--c6)" };
const relFlowColor = (k) => REL_FLOW_COLOR[k] || OTHER;
const relFlowAsked = () => new URLSearchParams({ project: relFlow.project, window: relFlow.window }).toString();
const relFlowOn = () => st.tab === "releases" && !relDetail() && innerOf("releases", st.arg)[0] === "flow";
// An answer missing a list relFlowBlock draws is a failed read, never drawn: drawing it throws.
const REL_FLOW_LISTS = ["projects", "windows", "keys", "ci", "release", "errors"];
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
const relFlowLanes = (d, lanes) => swimlanes(lanes.map((l) => ({ ...l, label: shownFull(l.label), sub: shownFull(l.sub), segs: l.segs.map((s) => ({ ...s, title: shownFull(s.title), a: s.a * 1e3, b: s.b * 1e3 })) })), d.t0 * 1e3, d.t1 * 1e3, relFlowColor);
// The day pair a window names (`2026-11-10..2026-11-12`, or one day), else two empty days.
const relFlowDays = (w) => (/^\d{4}-\d{2}-\d{2}(\.\.\d{4}-\d{2}-\d{2})?$/.test(w) ? [w.slice(0, 10), w.slice(-10)] : ["", ""]);
function relFlowBlock() {
  const d = relFlow.data;
  if (!d) return pageHead("", "Timeline") + readPanel(relFlow.err, "reading...");
  const pick = `<select class="rel-flow" aria-label="project">${d.projects.concat(d.projects.includes(d.project) ? [] : [d.project]).map((p) => `<option${p === d.project ? " selected" : ""}>${esc(p)}</option>`).join("")}</select>`;
  const [from, to] = relFlowDays(d.window);
  // The ledger's days are the only ones with runs: the pickers reach no further back.
  const lo = new Date(Date.now() - d.keep_days * 864e5), hi = new Date();
  const ymd = (t) => `${t.getFullYear()}-${String(t.getMonth() + 1).padStart(2, "0")}-${String(t.getDate()).padStart(2, "0")}`;
  const lim = d.keep_days ? ` min="${ymd(lo)}" max="${ymd(hi)}"` : "";
  const days = `<span class="muted">or</span> <input type="date" class="tdate" data-flow-from value="${esc(from)}"${lim} title="from day" aria-label="from day"> <span class="muted">to</span> <input type="date" class="tdate" data-flow-to value="${esc(to)}"${lim} title="to day" aria-label="to day">`;
  const wins = `<div class="seg fseg"><span class="muted">window</span>` + d.windows.map((w) => `<button class="${w === d.window ? "on" : ""}" data-flow-win="${esc(w)}">${esc(w)}</button>`).join("") + days + `</div>`;
  let h = pageHead("", "Timeline") + `<div class="cline">${pick} ${wins} ${legend(d.keys.map(([k, l]) => [l, relFlowColor(k)]))}</div>`;
  h += stalePanel(relFlow.err) + errPanels([d.clipped, ...d.errors]);
  const part = (title, lanes, empty) => secHead("", title, lanes.length || null) + (lanes.length ? `<div class="panel">${relFlowLanes(d, lanes)}</div>` : `<div class="panel muted">${esc(shownFull(empty))}</div>`);
  return h + part("CI", d.ci, d.ci_empty) + part("Release", d.release, d.release_empty);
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
const FLAGS_ROLLOUT = { ok: "ok", warn: "warn", muted: "" };

// One flag: its value with the switch beside it (a flag whose value is not a yes or no changes by
// a PR), and a refused flip's words in a row under it.
const flagKey = (f) => `${f.app}/${f.name}`;
const REL_FLAG_CELLS = {
  app: (f) => td("", esc(f.app)),
  name: (f) => td("", esc(f.name)),
  value: (f) => {
    const key = flagKey(f);
    const flip = f.on === null ? `<span class="muted">change it by a PR</span>`
      : `<button class="btn${f.confirm ? " danger" : ""}" data-flip="${esc(key)}" data-to="${f.on ? "false" : "true"}"${pendingAttrs(`flip:${key}`, { lock: "flip" })}>${f.on ? "Turn off" : "Turn on"}</button>`;
    return td("", `<b>${esc(f.value)}</b> ${flip}`);
  },
  gates: (f) => td("wrap", esc(shownFull(f.gates))),
};
const flagRow = (f, cells, n) => `<tr>${cells}</tr>` + (flst.msg[flagKey(f)] ? `<tr><td colspan="${n}">${errPanel(flst.msg[flagKey(f)])}</td></tr>` : "");
// Where the flags read is: an app's page reads its own, Releases > Flags every app's.
const flagsData = () => (relPage() ? afst.data : flst.data);

// One flag file: its app, whether the cluster holds what master says, the commit that last
// changed it and its path.
function flagsFile(a) {
  return `<div class="cline"><span class="sname">${esc(a.app)}</span> ${statePill(shownFull(a.rollout_text), FLAGS_ROLLOUT[a.level])} <span class="muted">${esc(shownFull(a.commit_text))}</span> ` +
    `<code>${esc(a.path)}</code> <span class="muted">${esc(shownFull(a.commit_what))}</span></div>`;
}

// A read's flags: how a flip lands, each flag file, the in-app flag screens, then every flag in
// one table. Releases > Flags draws every app's, an app's page its own.
function flagsBody(d) {
  const links = d.links.map((l) => `<div class="cline"><a href="${esc(l.url)}" target="_blank" rel="noopener">${esc(shownFull(l.label))}</a> <span class="muted">${esc(shownFull(l.note))}</span></div>`).join("");
  return `<div class="panel"><div class="muted fold">A flip commits <code>NAME=value</code> to <code>${esc(d.repo)}</code> ${esc(d.git_ref)}; Flux applies it and the app rolls. Revert the commit to undo it. <code>app-flags</code> on the command line is the same writer.</div>` +
    `${d.apps.map(flagsFile).join("")}${links}</div>${relList("flags", "No flag in these files.")}`;
}
function relFlagsBlock() {
  const d = flst.data;
  if (!d) return pageHead("flags", "Flags") + readPanel(flst.err, "Reading the app flags...");
  if (d.error) return pageHead("flags", "Flags", 0) + errPanel(shownFull(d.error), { card: true });
  return pageHead("flags", "Flags", relN("flags")) + stalePanel(flst.err) + flagsBody(d);
}

// After a flip, the flags (every app's, or the open app's: one key) are read again.
const flagsRefresh = () => queryStale("/api/settings/apps");

// A flip is the `flag-set` action row, whose confirm is the click on a plain flag and a prompt on
// a guarded one; then the commit is made and the page reads again (the row shows pending until
// Flux applies it).
async function flagsFlip(key, to) {
  const [app, name] = key.split("/");
  const it = (flagsData()?.tables?.flags?.rows || []).find((f) => f.app === app && f.name === name);
  if (!it || mutating("flip")) return;
  const ask = it.confirm ? `${name} guards auth or compliance. Commit ${name}=${to} to ${app}'s flags on master?` : true;
  flst.msg[key] = "";
  relst.render();
  try { await mutate({ action: "flag-set", ask, pending: `flip:${key}`, params: { target: key, value: to }, throws: true }); }
  catch (e) { flst.msg[key] = e.message; }
  if (relPage()) refreshAppFlags(); else flagsRefresh();
}

// An app's page lists its own flags (/api/settings/apps?app=, hub_core::app_flags::of_app): the
// flag files its channels are pinned beside, flipped as on Releases > Flags. Read when the page
// opens and at the Flags tab's cadence while it shows.
const afst = { page: "", data: null, err: null };
const appFlagsOn = () => st.tab === "releases" && !!relPage() && !relVer();
const refreshAppFlags = flagsRefresh;

function appFlags() {
  const d = afst.data, all = `<a href="${esc(hrefTo("section", "releases/flags"))}">Releases &gt; Flags</a>`;
  if (!d) return secHead("", "Flags") + readPanel(afst.err, "Reading the app's flags...");
  if (d.error) return secHead("", "Flags", 0) + errPanel(shownFull(d.error), { card: true });
  if (!d.apps.length && !d.links.length) return secHead("", "Flags", 0) + `<div class="panel muted">No flag file sits beside this app's channels in ${esc(d.repo)}. ${all} lists every app's.</div>`;
  return secHead("", "Flags", relN("flags")) + stalePanel(afst.err) + flagsBody(d);
}
// An app page's status (hub_core::app_status), above its channels: a banner, the checks Gatus runs
// on it with their uptime, 90 days and latency, and its incidents. Gatus results reach the board
// through Prometheus, which has no push, so the open page re-reads on this cadence.
const APP_PAGE_REFRESH_MS = 60e3;
// A day bar's colours by what the day saw (dayColor). A phone shows the newest 30 (app.css).
const APP_DAY_COLOR = { none: "var(--c-other)", up: "var(--idle)", dip: "var(--busy)", down: "var(--wait)" };
// The open page, by its hash (`apps/<app>`), and its last status read.
const apst = { page: "", data: null, err: null };

// A release's page, `#releases/apps/<app>/<version>` (hub_core::release_page): the cut on show as
// a pipeline (the tag, the runs it started, the runs those started, the channels), then every cut
// of the version with each workflow's result. A version may be one cut's tag, which draws that cut.
const rlst = { page: "", data: null, err: null };
// A run's or job's state (release_page::Action: green, red, running, queued, other) as its pill's level.
const runLevel = (s) => (s === "red" ? "bad" : s === "green" ? "ok" : "neutral");
// One run of a stage: its workflow (to its run page), state and time, its jobs' runner waits, then each job not green.
function relAction(a) {
  const wait = shownFull(a.wait_text), why = shownFull(a.jobs_note);
  const jobs = a.jobs.filter((j) => j.state !== "green");
  const green = a.jobs.length - jobs.length;
  const job = (j) => `<div>${esc(j.name)} ${statePill(j.state, runLevel(j.state))}${j.failing ? ` at ${esc(j.failing)}` : ""}</div>`;
  return `<div class="rjob ${esc(a.state)}"><a href="${esc(a.href)}"><b>${esc(a.workflow)}</b></a> ${statePill(a.state, runLevel(a.state))}` +
    `<div class="muted">${esc(shownFull(a.started_text))}, took ${esc(shownFull(a.took_text))}${/^https:/.test(a.url || "") ? ` <a href="${esc(a.url)}" target="_blank" rel="noopener">forge</a>` : ""}</div>` +
    (wait ? `<div class="muted">${esc(wait)}</div>` : "") + jobs.map(job).join("") + (green ? `<div class="muted">${green} job${green === 1 ? "" : "s"} green</div>` : "") +
    (why ? `<div class="muted">${esc(why)}</div>` : "") + `</div>`;
}
// One release_page::Page's pipeline (the cut on show: its cut run, tag, runs by what started them,
// channels), under a heading at `tag` (h2 on a release's page, h3 inside a version's).
function relPipeline(p, tag = "h2") {
  const box = `<div class="rcol"><div class="muted">Tag</div><div class="rjob"><b>${esc(p.tag)}</b><div class="muted">tagged ${esc(shownFull(p.at_text))}</div>` +
    `${p.sha ? `<div class="muted">${esc(p.sha.slice(0, 9))}</div>` : ""}</div></div>`;
  const col = (s) => `<div class="rcol"><div class="muted">${esc(shownFull(s.label))}</div>${s.actions.map(relAction).join("")}</div>`;
  // The cut run that made the tag is drawn before it.
  const cut = p.cut ? col(p.cut) : "";
  const stages = p.stages.map(col).join("") ||
    `<div class="rcol"><div class="muted">Runs</div><div class="rjob muted">no run of this cut in the ledger</div></div>`;
  const none = shownFull(p.channels_note);
  const chans = `<div class="rcol"><div class="muted">Channels</div>` + (none ? `<div class="rjob muted">${esc(none)}</div>` : "") +
    p.channels.map((c) => `<div class="rjob${c.reached ? " green" : ""}"><b>${esc(c.id)}</b><div class="${c.reached ? "" : "muted"}">${esc(shownFull(c.text))}</div></div>`).join("") + `</div>`;
  const note = shownFull(p.note);
  return secHead("", "Pipeline", undefined, undefined, tag) + `<div class="panel"><div class="rgraph">${cut}${box}${stages}${chans}</div>` +
    `<div class="cline"><b>PRs</b> ${esc(shownFull(p.prs_text))} <b>Rows</b> ${esc(shownFull(p.rows_text))}</div>${note ? `<div class="cline muted">${esc(note)}</div>` : ""}</div>`;
}

// The Cuts table: every cut of the version (a release's page: its app's; a version's: every
// app's), each with its workflows' results and times against the next older cut (the first
// against the previous version's cuts, named in a release page's heading), its wall and runner wait.

// The release page a cut is of, for its workflows' names and the cut on show.
const relCutPage = (c) => (relVersion() ? vrst.data?.page?.apps.find((a) => a.app === c.app)?.page : rlst.data?.page);
// A time's change against the older cut: slower is red, the rest muted, none or the same left out.
const relVs = (t = "-") => (t.startsWith("+") ? ` <span class="bad">${esc(t)}</span>` : t === "-" || t === "same" ? "" : ` <span class="muted">${esc(t)}</span>`);
// Each workflow of the cut: its result, how long it took, its tries and its change.
function relRuns(c) {
  const wf = relCutPage(c)?.workflows || [];
  return c.results.map((r, i) => {
    const t = (c.times || [])[i] || {};
    return `<div>${esc(wf[i] || "")} ${r === "-" ? `<span class="muted">-</span>` : statePill(r, runLevel(r))} <span class="n">${esc(shownFull(t.took_text) || "-")}</span>` +
      `${t.attempts > 1 ? ` <span class="muted">try ${t.attempts}</span>` : ""}${relVs(shownFull(t.vs_text) || "-")}</div>`;
  }).join("") || `<span class="muted">-</span>`;
}
const REL_CUT_CELLS = {
  app: (c) => td("", esc(c.app)),
  tag: (c) => td("", `<a href="${esc(c.href)}">${esc(c.tag)}</a>`),
  at: (c) => td("n", esc(shownFull(c.at_text))),
  state: (c) => td("", statePill(c.state, c.level)),
  runs: (c) => td("wrap", relRuns(c)),
  wall: (c) => td("n", esc(shownFull(c.wall_text) || "-") + relVs(shownFull(c.wall_vs_text) || "-")),
  wait: (c) => td("n", esc(shownFull(c.wait_text) || "-")),
  reached: (c) => td("wrap muted", esc(shownFull(c.reached_text))),
  prs: (c) => td("wrap muted", esc(shownFull(c.prs_text))),
};
const cutRow = (c, cells) => `<tr class="${c.tag === relCutPage(c)?.tag ? "sel" : ""}">${cells}</tr>`;
const relCuts = (tag = "h2", before = "") => secHead("", "Cuts" + (before ? `, the first timed against ${before}` : ""), relN("cuts"), undefined, tag) + relList("cuts", "No cut of this version.");
function releasePage() {
  const app = relApp(), ver = relVer(), d = rlst.data, p = d?.page;
  const back = p?.app_href ? `<a class="btn sm" href="${esc(p.app_href)}">${esc(app)}</a>` : "";
  const head = (inner) => `<div class="bhead"><span>Releases / ${esc(app)} / ${inner}</span>${back}</div>`;
  // The server echoes the version it was asked for, so an answer for another page is never drawn,
  // nor kept as this page's last read.
  if (!p || d.asked !== ver) return head(esc(ver)) + (rlst.err ? errPanels([rlst.err]) : `<div class="empty">reading...</div>`);
  const down = stalePanel(rlst.err) + errPanels(d.errors);
  const cut = p.cuts.find((c) => c.tag === p.tag) || {};
  const up = p.version_href ? `<div class="cline"><a href="${esc(p.version_href)}">every app's cut of ${esc(p.version)}, and its rows</a></div>` : "";
  return head(`<b>${esc(p.version)}</b> ${cut.state ? statePill(cut.state, cut.level) : ""}`) + down + up + relPipeline(p) + relCuts("h2", p.before_version);
}

// A version's page, `#releases/versions/<project>/<version>` (hub_core::version_page): the header
// (status, newest cut, window days), a bar of its rows by state, every row aimed at it with who
// works it and its PRs, each app's cut of it (linked to that app's release page), every app's cuts
// in one table, then each app's pipeline.
const vrst = { page: "", data: null, err: null };
const VER_BAR = [["done", "ok"], ["doing", "doing"], ["open", ""], ["dropped", "dropped"]];
function versionPage() {
  const [project, version] = relVersionOf(), d = vrst.data, p = d?.page;
  const head = (inner) => `<div class="bhead"><span>Releases / ${p?.project_href ? `<a href="${esc(p.project_href)}">${esc(project)}</a>` : esc(project)} / ${inner}</span></div>`;
  const down = (p ? stalePanel(vrst.err) : errPanels([vrst.err])) + errPanels([...(d?.errors || []), ...(p?.errors || [])]);
  if (!p) return head(esc(version)) + down + (vrst.err ? "" : `<div class="empty">reading...</div>`);
  const b = p.bar, total = b.done + b.doing + b.open + b.dropped;
  const bar = total ? `<div class="kbar">${VER_BAR.map(([k, c]) => (b[k] ? `<i class="${c}" style="flex:${b[k]}" title="${b[k]} ${k}"></i>` : "")).join("")}</div>` : "";
  const facts = `<div class="panel"><div class="cline"><b>Cut</b> ${esc(shownFull(p.cut_text))} <b>Opened</b> ${esc(shownFull(p.opened_text))} <b>Due</b> ${esc(shownFull(p.due_text))}</div>${bar}` +
    `<div class="cline muted">${VER_BAR.map(([k]) => `${b[k]} ${k}`).join(", ")}</div></div>`;
  const rows = secHead("", "Rows", relN("rows")) + (shownFull(p.rows_note) ? `<div class="cline muted">${esc(shownFull(p.rows_note))}</div>` : "") + relList("rows", "No row names this version.");
  const apps = secHead("", "Apps", relN("apps")) + relList("apps", "No app has a cut of it.");
  // Each app's cut as its release page draws it: the pipeline; every app's cuts are one table above.
  const pipes = p.apps.filter((a) => a.page).map((a) => secHead("", `${a.app} ${a.tag}`, undefined, a.level) + relPipeline(a.page, "h3")).join("");
  return head(`<b>${esc(p.version)}</b> ${statePill(p.status, p.level)}`) + down + facts + rows + apps + relCuts() + pipes;
}
// One row aimed at the version: its id to its record, who works it, its PRs to their pages.
const relPr = (c) => (c.url ? `<a href="${esc(c.url)}" target="_blank" rel="noopener">${esc(c.text)}</a>` : esc(c.text)) + (c.state ? ` <span class="muted">${esc(c.state)}</span>` : "");
const REL_ROW_CELLS = {
  id: (r) => td("", r.href ? `<a href="${esc(r.href)}">${esc(r.id)}</a>` : "-"),
  title: (r) => td("wrap", esc(shownFull(r.title))),
  state: (r) => td("", statePill(r.state, r.level)),
  priority: (r) => td("", esc(r.priority)),
  assignee: (r) => td("", r.assignee ? `<a href="${esc(r.assignee_href)}">${esc(r.assignee)}</a> <span class="muted">${esc(r.assignee_state)}</span>` : `<span class="muted">-</span>`),
  prs: (r) => td("wrap", r.prs.map(relPr).join(", ") || `<span class="muted">-</span>`),
};
// One app's cut of the version, to that app's release page; its cuts counted from its page.
const REL_APP_CELLS = {
  app: (a) => td("", a.href ? `<a href="${esc(a.href)}">${esc(a.app)}</a>` : esc(a.app)),
  tag: (a) => td("", esc(a.tag || "-")),
  state: (a) => td("", statePill(a.state, a.level)),
  reached: (a) => td("wrap muted", esc(shownFull(a.reached_text) || "-")),
  fixing: (a) => td("", a.fixing ? esc(a.fixing) : `<span class="muted">-</span>`),
  cuts: (a) => td("n", vrst.data?.page?.apps.find((x) => x.app === a.app)?.page?.cuts.length || 0),
};
// A day's bar colour: no results grey, no failure green, under 1% failed amber, more red.
function dayColor(d) {
  if (!d.ok && !d.fail) return APP_DAY_COLOR.none;
  if (!d.fail) return APP_DAY_COLOR.up;
  return d.fail / (d.ok + d.fail) < 0.01 ? APP_DAY_COLOR.dip : APP_DAY_COLOR.down;
}
const dayLabel = (t) => new Date(t * 1e3).toLocaleDateString([], { month: "short", day: "numeric" });
// Every bar the same height, its colour the day's word; the tip says the day and its uptime.
const dayBars = (days) => `<div class="appdays">${columns(days.map((d) => ({
  key: "d" + d.at, label: "", segs: [{ v: 1, color: dayColor(d) }],
  tip: `${dayLabel(d.at)}: ${shownFull(d.text)}${d.fail ? `, ${d.fail} failed of ${d.ok + d.fail}` : ""}`,
})), { height: 34, yfmt: () => "" })}<div class="appdx muted"><span class="appd90">${days.length} days ago</span><span class="appd30">30 days ago</span><span>today</span></div></div>`;
// The last 24 whole hours' response time, one column an hour ending with the one before this, each
// that hour's average result, keyed by its start (hub_core::app_status); an hour with none is empty.
const LATENCY_HOURS = 24;
function latencyBars(pts, now) {
  if (!pts.length) return `<div class="muted">No response times in 24 hours.</div>`;
  const last = Math.floor(now / 3600) * 3600 - 3600, hours = new Map();
  for (const [t, ms] of pts) hours.set(Math.floor(t / 3600) * 3600, ms);
  const cols = Array.from({ length: LATENCY_HOURS }, (_, i) => {
    const h = last - (LATENCY_HOURS - 1 - i) * 3600, ms = hours.get(h);
    return { key: "h" + h, label: i % 6 === 0 ? clock(h * 1e3) : "", segs: [{ v: ms || 0, color: "var(--c1)" }],
      tip: `${clock(h * 1e3)}: ${ms === undefined ? "no result" : `average ${Math.round(ms)} ms`}` };
  });
  return columns(cols, { height: 70, yfmt: (v) => `${Math.round(v)} ms` });
}
function appCheck(c, now) {
  const up = c.uptime.map(([w, v]) => `<span class="appup"><span class="muted">${esc(w)}</span> ${esc(v)}</span>`).join("");
  return `<div class="panel appchk"><div class="bhead"><span><b>${esc(c.name)}</b> <span class="muted">${esc(c.group)}</span></span>` +
    `<span class="chip sm" style="--c:${LEVEL_COLOR[c.level] || APP_DAY_COLOR.none}">${esc(pillWord(c.state))}</span></div>` +
    `<div class="cline appups">${up}<span class="appup"><span class="muted">latency</span> ${esc(shownFull(c.latency_text))}</span></div>` +
    dayBars(c.days) + `<div class="cline muted">Response time, hourly average, 24 hours</div>` + latencyBars(c.latency, now) + `</div>`;
}
const LEVEL_COLOR = { ok: "var(--idle)", warn: "var(--busy)", bad: "var(--wait)" };
// An incident of the app's checks: when it began and ended, or ongoing in red.
const REL_INC_CELLS = {
  check: (i) => td("", esc(i.check)),
  from: (i) => td("", stamp(i.from)),
  to: (i) => td(i.to ? "" : "bad", i.to ? stamp(i.to) : "ongoing"),
  fails: (i) => td("", esc(i.fails)),
};
// The open app's status section: what its Gatus checks say, each check's card, then its incidents.
function appStatus() {
  const d = apst.data;
  if (!d) return secHead("", "Status") + readPanel(apst.err, "reading...");
  const checked = d.newest ? `checked ${clock(d.newest * 1e3)} (${ago(d.newest)} ago)` : "no result yet";
  let h = secHead("", "Status") +
    `<div class="panel"><div class="appbanner"><span class="chip" style="--c:${LEVEL_COLOR[d.level]}">${esc(shownFull(d.banner))}</span> <span class="muted">${esc(checked)}</span>` +
    (d.monitor ? ` <a href="${esc(d.monitor)}" target="_blank" rel="noopener">Gatus</a>` : "") + `</div>` +
    d.context.map(pagePart).join("") + pageRow("Read", clock(d.at * 1e3)) + `</div>`;
  h += stalePanel(apst.err) + errPanels(d.errors);
  h += secHead("", "Checks", d.checks.length || null);
  if (d.checks.length && d.unchecked.length) h += `<div class="cline muted">No Gatus check yet: ${esc(d.unchecked.join(", "))}</div>`;
  h += d.checks.length ? d.checks.map((c) => appCheck(c, d.at)).join("") : `<div class="panel muted">No check reports for ${esc(d.groups.join(" or "))} yet.</div>`;
  return h + secHead("", "Incidents", relN("incidents")) + relList("incidents", "No incidents in 7 days.");
}

// Every list on the tab's pages, with the read that carries it.
const REL_T = {
  channels: relTable("channels", () => relst.data, () => relTab.read(), REL_CH_COLS, REL_CH_CELLS, "search, or channel:prod status:drift", "", channelRow),
  history: relTable("history", () => relst.data, () => relTab.read(), REL_HIST_COLS, REL_HIST_CELLS, "search, or reached:prod", "", historyRow),
  builds: relTable("builds", () => relst.data, () => relTab.read(), REL_BUILD_COLS, REL_BUILD_CELLS, "search, or workflow:build state:failed"),
  incidents: relTable("incidents", () => apst.data, () => relTab.read(), REL_INC_COLS, REL_INC_CELLS, "search, or check:home"),
  flags: relTable("flags", flagsData, () => relTab.read(), () => (relPage() ? relOneApp(REL_FLAG_COLS) : REL_FLAG_COLS), REL_FLAG_CELLS, "search, or app:site", "", flagRow),
  cuts: relTable("cuts", () => (relVersion() ? vrst.data : rlst.data), () => relTab.read(), () => (relVersion() ? REL_CUT_COLS : relOneApp(REL_CUT_COLS)), REL_CUT_CELLS, "search, or state:red", "", cutRow),
  rows: relTable("rows", () => vrst.data, () => relTab.read(), REL_ROW_COLS, REL_ROW_CELLS, "search, or state:open assignee:agent-3"),
  apps: relTable("apps", () => vrst.data, () => relTab.read(), REL_APP_COLS, REL_APP_CELLS, "search, or state:red"),
};

$("releases").addEventListener("click", (e) => {
  const t = e.target;
  const flip = t.closest("[data-flip]");
  if (flip) { flagsFlip(flip.dataset.flip, flip.dataset.to); return; }
  const win = t.closest("[data-flow-win]");
  if (win) { relFlowPick({ window: win.dataset.flowWin, from: "", to: "" }); return; }
  if (t.closest("a") || t.closest("button") || t.closest("summary") || t.closest("select") || t.closest("tr.rcd")) return;
  const rh = t.closest("tr.rh");
  if (rh) { loadChangelog(rh.dataset.project, rh.dataset.tag); return; }
  const ch = t.closest("tr.rc");
  if (ch) { relCh = relCh === ch.dataset.ch ? null : ch.dataset.ch; relst.render(); return; }
  const tr = t.closest("tr.jr");
  if (!tr) return;
  // An in-app link: Back returns to the table as it was; the app's lists open plain.
  relCh = null;
  location.hash = withQuery(hrefTo("app", tr.dataset.key), relMainView());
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
