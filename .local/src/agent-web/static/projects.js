"use strict";
// The Projects tab: one table row per lab project on the shared table (/api/projects applies
// the view, hub_core::projects, the rows the hub TUI's Projects tab draws) with its release
// window (delivered of committed rows, days to due), its pace, and its queue, in flight first. A click opens
// the project: its header, then its page (/api/projects/{name}/page, hub_core::page, read only
// then) as inner tabs (PROJECT_PAGE, `#projects/<profile>/<name>/<inner>`): Overview, a product's
// department tabs (departments.js), its Rows with every row action board.js has, Deliverables
// (scoped to it), Releases (its versions, apps and Legacy fold), Changelog (changelog.js), Stage and Activity. Its inner tabs (INNER_TABS.projects) are this list,
// Sprints, Deliverables and
// Ladder (ladder.js's tables, then Coverage, departments.js), each read only while it shows; an opened
// project's page sits under the list's. The numbers are counted, never judged: every line is hub_core's, word for
// word. The list and an opened project's rows share st.views.projects, one at
// a time, so a move between them leaves the view behind.

// page: the opened card's page by project name, {data} or {err}; folds: which of its folds are open;
// viewed: the view pst.data was read under; inner: the opened page's inner tab (PROJECT_PAGE), dept: the department chip open on Departments (PROJECT_DEPTS),
// sprint: the version whose page shows on the Sprint tab (sprints.js), "" for the list of windows.
// cl: the opened project's changelog and its picked version (changelog.js).
// The read is the tab's own (refreshProjects): with something open it reads every card.
const pst = tblTab({
  tab: "projects", id: "projects", el: "p-cards", refresh: () => refreshProjects(),
  shown: () => st.tab === "projects" && !pst.open && pTab() === "list" && !taskId(), wait: "Reading notes projects...", hint: "search, or stage:alpha profile:personal -prio:focus",
  state: { open: null, inner: "overview", dept: "", sprint: "", unlinked: true, page: {}, folds: {}, viewed: "", cl: { project: null, tag: "", data: null, err: null } },
  head: (t) => pageHead("cards", "Projects", tblCount(t.data.table), t.data.focus?.all.length ? dialogButton(P_FOCUS_DLG, "Focus a project") : "") + pFocus(t.data.focus) + errPanels(t.data.errors),
  body: () => pList(),
});

// Focus (hub_core::projects::focus_json): a line under the head says who is on focus and until
// when, with Clear on each (off focus, where an ended focus reads); the head's Focus a project opens
// the dialog that picks a project and how long (a project already on focus gets a new end; "default
// length" sends no hours, so notes' default applies). A focus always ends: notes writes its `Focus
// until:` and past it the project runs no sprints. pfocus keeps the picks across a close; pfmsg is
// the last line write's refusal.
const P_FOCUS_DLG = "p-focus";
pst.pfocus = { key: "", hours: "" }; pst.pfmsg = ""; pst.pfkey = null; pst.pff = null;
const pFocusKey = (o) => o.profile + "/" + o.name;
function pFocus(f) {
  if (!f) return "";
  pFocusDialog(f);
  return `<div class="cline">${esc(f.says)}${f.on.map((o) => ` <button class="btn sm" data-pfclear="${esc(pFocusKey(o))}" title="off focus">Clear ${esc(o.name)}</button>`).join("")}</div>` +
    (pst.pfmsg ? errPanel(pst.pfmsg) : "");
}
function pFocusFields(f) {
  const pick = pst.pfocus;
  return `<div class="kb-dlg-row"><label>Project<select data-pfpick="key"><option value="">Pick one</option>${f.all.map((o) => `<option value="${esc(pFocusKey(o))}"${pFocusKey(o) === pick.key ? " selected" : ""}>${esc(o.name)}</option>`).join("")}</select></label>` +
    `<label>For<select data-pfpick="hours"><option value="">default length</option>${f.hours.map((h) => `<option value="${h}"${String(h) === pick.hours ? " selected" : ""}>${h} hours</option>`).join("")}</select></label></div>` +
    `<div class="muted">A focus always ends; past its end the project runs no sprints. A project already on focus gets a new end.</div>`;
}
// Mount the dialog once; draw its fields again when the projects or lengths change, never while it
// is open (a change that came while it was open is drawn when it closes). A picked project that
// left the list is dropped, so Focus never posts one the select no longer shows.
function pFocusDialog(f) {
  const dlg = dialogMount(P_FOCUS_DLG, "Focus a project", "", { submit: "Focus" });
  pst.pff = f;
  if (!dlg.dataset.wired) {
    dlg.dataset.wired = "1";
    $(P_FOCUS_DLG + "-form").addEventListener("submit", (e) => { e.preventDefault(); pFocusGo(); });
    dlg.addEventListener("change", (e) => { const w = e.target.dataset?.pfpick; if (w) pst.pfocus[w] = e.target.value; });
    dlg.addEventListener("close", () => { pst.pfkey = null; pFocusDialog(pst.pff); });
  }
  if (pst.pfocus.key && !f.all.some((o) => pFocusKey(o) === pst.pfocus.key)) { pst.pfocus.key = ""; pst.pfkey = null; }
  const key = f.all.map(pFocusKey).join(",") + "|" + f.hours.join(",");
  if ((key === pst.pfkey && $(P_FOCUS_DLG + "-body").innerHTML) || dlg.open) return;
  pst.pfkey = key;
  $(P_FOCUS_DLG + "-body").innerHTML = pFocusFields(f);
}
// The keys a project write moves: the list (every card under an opened project) and Settings'
// project table, which shows the prio.
const P_WRITES = ["/api/projects", "/api/settings/projects"];
// Focus from the dialog: a refusal stays in it, a success closes it and the list reads again
// (mutate's invalidates, as every write here).
async function pFocusGo() {
  const { key, hours } = pst.pfocus;
  if (!key) { dialogSay(P_FOCUS_DLG, "Pick a project."); return; }
  const [profile, name] = key.split("/");
  if (mutating(P_FOCUS_DLG)) return;
  dialogSay(P_FOCUS_DLG, "");
  try {
    await mutate({ action: "project-focus", pending: P_FOCUS_DLG, params: { profile, target: name, prio: "focus", ...(hours ? { hours: String(hours) } : {}) }, invalidates: P_WRITES, throws: true });
  } catch (e) { dialogSay(P_FOCUS_DLG, e.message); return; }
  pst.pfmsg = "";
  dialogClose(P_FOCUS_DLG);
}
async function pFocusClear(key) {
  const [profile, name] = key.split("/");
  try { await mutate({ action: "project-focus", params: { profile, target: name, prio: "normal" }, invalidates: P_WRITES, throws: true }); pst.pfmsg = ""; } catch (e) { pst.pfmsg = e.message; }
  renderProjects();
}

// Deliverables: one row per open feature epic across every project (/api/deliverables,
// hub_core::deliverables, the rows and words the hub TUI draws), the Deliverables inner tab, and an
// opened project's Deliverables inner tab (`scope`), the element moved there (dMount). Its view
// keys are d-prefixed (dq, ds, dsort, ddir) because the list and the rows keep the plain ones. On
// the list a row opens its project's Deliverables at that epic; there it opens the epic's rows.
const D_COLS = { project: ["project"], epic: ["epic"], sys: ["sys"], step: ["step"], brief: ["brief"], plan: ["plan", "n"], done: ["done", "n"], prs: ["prs", "n"], left: ["left", "n", true] };
const dst = tblTab({
  tab: "projects", id: "p-del", el: "p-deliv", pre: "d", api: "/api/deliverables", hint: "search, or sys:ui step:landed -project:x",
  shown: () => dShown(), wait: "Reading fleet-bench epics (about 10s when cold)...",
  params: (p) => { if (pst.open) p.set("scope", pst.open); },
  got: (t) => { if (!new URLSearchParams(t.q).has("scope")) pCountSet("deliverables", t.data?.table?.total); },
  draw: (html) => paint($("p-deliv"), `<div data-tbl="d">${html}</div>`),
  // An opened project's pane is a section of its page; the inner tab is a page of its own.
  head: (t) => pst.open ? secHead("p-build", "Deliverables", tblCount(t.data.table))
    : pageHead("deliverables", "Deliverables", tblCount(t.data.table)),
  body: (t) => dBody(t.data),
});

// Deliverables shows on its inner tab, and on an opened project's.
const dShown = () => st.tab === "projects" && (pst.open ? pst.inner === "deliverables" : pTab() === "deliverables");
// It reads while it shows: a show within the stale time draws what is held (fleet-bench is slow
// cold), and a watch or queue event reads it again (marked stale while it is not shown).
const dQ = tblReads(dst, { tab: "projects-deliv", kinds: ["watch", "queue"] });

const dLine = (r) => `<tr class="jr" tabindex="0" data-open="${esc(r.profile + "/" + r.project)}" data-epic="${esc(r.id)}" data-sys="${esc(r.system)}">` +
  `<td>${esc(r.project)}</td><td class="wrap" title="${esc(r.id)}">${esc(shownFull(r.title))}</td><td>${pDash(r.system)}</td>` +
  `<td title="epic, brief, plan, rows, landed, verified">${pDash(r.step)}</td><td>${pDash(shownFull(r.brief_says))}</td>` +
  `<td class="n" title="plan phases ticked of all">${pDash(shownFull(r.plan_says))}</td>` +
  `<td class="n" title="${r.done} of ${r.total} rows done; the percent is by size">${esc(shownFull(r.done_says))}</td>` +
  `<td class="n" title="PRs on the epic's rows">${esc(r.prs ?? 0)}</td>` +
  `<td class="n" title="rows not done yet">${esc(r.left ?? 0)}</td></tr>`;

// The rows (or why there are none), then the coverage line and the projects with no feature epic.
function dBody(d) {
  const t = d.table, none = shownFull(d.no_epic_says);
  return (d.rows.length
    ? tblPanel(tblHead(t, D_COLS), d.rows.map(dLine))
    : `<div class="kb-card muted">${t.total ? "No deliverable matches." : "No open feature epics."}</div>`) +
    `<div class="muted qstats">${esc(shownFull(d.coverage_says))}${none ? `<div class="c1 wide" title="${esc(none)}">${esc(none)}</div>` : ""}</div>`;
}

// With something open, or a deep link on its way, the URL's view is the rows', so every card is
// read: pDeep and the opened card need theirs whatever the list was showing. An answer for what
// is no longer on screen is dropped (another inner tab of the same project is still it), and the
// move that replaced it reads again.
const pPath = () => { const q = (pProj() ? new URLSearchParams() : tblParams(st.views.projects)).toString(); return "/api/projects" + (q ? "?" + q : ""); };
function pTake(p, path) {
  const d = p.data, cardless = d !== undefined && !Array.isArray(d?.cards);
  pst.err = p.err || (cardless ? `Projects ${NOT_READ}: the answer has no cards` : null);
  // An answer read under another view is not this one's list (Back drops a filtered one).
  if (path && p.path !== path) return;
  if (d !== undefined && !cardless) { pst.data = d; pst.viewed = p.path.split("?")[1] || ""; }
}
const refreshProjects = () => {
  const path = pPath();
  queryStale(path);
  return query(path, { stale: 0, keep: true }).catch(() => null);
};
// The opened project's changelog, read while its tab shows; an answer for another project or
// version is dropped, and a failed read keeps the last good one's picker.
const pClPath = () => (st.tab === "projects" && pst.open && pst.inner === "changelog" && pst.cl.project ? clPath(pst.cl.project, pst.cl.tag) : null);
function pClTake(p, path) {
  if (!path) return;
  if (p.path === path && p.data !== undefined) pst.cl.data = p.data;
  pst.cl.err = p.err && p.errPath === path ? p.err : null;
}
// The list's and the rows' reads: the list (or every card, under an opened project), the
// shown scope's rows and the opened project's changelog. Inner tabs not on query.js read themselves (pRead).
const projQ = queryTab("projects", {
  reads: () => [pTab() === "list" && !taskId() && pPath(), bPath(), pClPath()],
  keys: ["/api/projects", "/api/board"],
  got(p, path) {
    if (p.key === "/api/projects") pTake(p, path);
    else if (p.key === "/api/releases/changelog") pClTake(p, path);
    else bTake(p);
  },
  draw() { pDeep(); renderProjects(); },
  kinds: { watch: ["/api/projects"], queue: ["/api/projects"], releases: ["/api/releases/changelog"] },
});

// The inner tab the URL has open: a bare inner id (innerRoute makes a section one); anything else
// is a project's path, on the list's. A project named like an inner tab opens as <profile>/<name>.
const P_TABS = INNER_TABS.projects.tabs.map((t) => t[0]);
const pTab = () => (P_TABS.includes(st.arg) ? st.arg : "list");
const pProj = () => (P_TABS.includes(st.arg) ? "" : st.arg);
// Each inner tab's total, its table's once read: a count, not a flag, so it is never amber.
const pCount = { sprints: null, deliverables: null, ladder: null };
function pStrip() {
  const tabs = INNER_TABS.projects.tabs.map(([id, title, secs]) =>
    [id, title + (pCount[id] == null ? "" : ` <span class="muted">${pCount[id]}</span>`), secs]);
  return stripHtml(tabs, pTab(), "itab");
}
// The strip's words as last drawn ("" while hidden): it is rebuilt only when a count changes,
// and otherwise flips its marks in place, so a focused button (ArrowRight, an SSE re-read) keeps focus.
let pStripSaid = "";
function pStripPaint() {
  const el = $("p-strip"), said = pst.open ? "" : JSON.stringify(pCount);
  if (said !== pStripSaid) {
    const at = document.activeElement, had = at && el.contains?.(at) && at.dataset?.itab;
    el.innerHTML = said ? pStrip() : "";
    pStripSaid = said;
    if (had) el.querySelector(`[data-itab="${had}"]`)?.focus?.();
  } else stripMark(el, "itab", pTab());
  stripInView(el);
}
// A read's total for inner tab `id`: a number only, and the strip redrawn when it moved.
function pCountSet(id, n) {
  if (typeof n !== "number" || pCount[id] === n) return;
  pCount[id] = n;
  pStripPaint();
}
// Each inner tab's own view (its URL query), kept while another shows, so a filter set on Sprints
// is still there after a look at Deliverables. pOn is the inner tab last drawn; pOpenQ the
// opened project's view as last drawn, which closing it drops (pClose).
const pViews = {};
let pOn = "list", pOpenQ = null;

const pKey = (c) => c.profile + "/" + c.name;
// The card `want` names, by `<profile>/<name>` or the name alone.
const pCard = (want) => pst.data && pst.data.cards.find((x) => pKey(x) === want || x.name === want);
// The page's inner ids. A word (a retired id such as `build`, or an old department tab such as
// `legal`) is an inner id and a chip, `departments/legal` (PROJECT_RETIRED): pWord splits it.
const P_INNER = PROJECT_PAGE.map((t) => t[0]);
const P_DEPT_TAB = "departments";
const pWord = (w) => { w = PROJECT_RETIRED[w] || w || ""; const at = w.indexOf("/"); return at < 0 ? [w, ""] : [w.slice(0, at), w.slice(at + 1)]; };
// A card's own department chips are its `dept_tabs` (hub_core::layout::dept_tabs: all nine for a
// game or app, engineering and ops for infra, none untyped); a card with none has no Departments tab.
const pDepts = (c) => (c && c.dept_tabs) || [];
const pChips = (c) => PROJECT_DEPTS.filter((t) => pDepts(c).includes(t[0]));
const pPage = (c) => PROJECT_PAGE.filter((t) => t[0] !== P_DEPT_TAB || pDepts(c).length);
// Card c's inner tab for word w: a retired word lands on its new id, and a tab c lacks (Departments
// on an untyped project) on Overview. Its chip: the one named when c has it, else the first.
const pInnerFor = (c, w) => { const t = pWord(w)[0]; return pPage(c).some((x) => x[0] === t) ? t : "overview"; };
const pDeptFor = (c, w) => { const d = pChips(c); return d.some((x) => x[0] === w) ? w : (d[0] || [""])[0]; };
// Projects' URL arg as the project, its inner tab, department and sprint: `<key>/<inner>` (or
// `<key>/departments/<dept>`, or `<key>/sprint/<version>`) when the tail is an inner tab and the
// whole arg is no project's name, else the arg alone on Overview.
function pSplit(arg) {
  const low = arg.toLowerCase(), m = /^(.+)\/departments\/([a-z]+)$/.exec(low), sp = /^(.+)\/sprint\/(v\d+\.\d+\.\d+)$/.exec(low);
  if (m && !pCard(arg)) return { key: arg.slice(0, m[1].length), inner: P_DEPT_TAB, dept: m[2], sprint: "" };
  if (sp && !pCard(arg)) return { key: arg.slice(0, sp[1].length), inner: "sprint", dept: "", sprint: sp[2] };
  const at = arg.lastIndexOf("/"), [tail, dept] = pWord(arg.slice(at + 1).toLowerCase());
  return at > 0 && P_INNER.includes(tail) && !pCard(arg) ? { key: arg.slice(0, at), inner: tail, dept, sprint: "" } : { key: arg, inner: "overview", dept: "", sprint: "" };
}
// The arg naming what is open: the project, and its inner tab unless that is Overview.
const pArg = () => pst.open + (pst.inner === "overview" ? "" : "/" + pst.inner + (pst.inner === P_DEPT_TAB && pst.dept ? "/" + pst.dept : "") + (pst.inner === "sprint" && pst.sprint ? "/" + pst.sprint : ""));

// The opened card's top: its name and chips, profile and prio, then the release window (a meter
// of delivered over committed rows and hub_core's cell; neither with no window, which the summary says), and hub_core's
// summary under it, a line per fact, every number named.
const pTop = (c, chips) => cardHead(c.name, chips.filter(Boolean)) +
  cardLine([esc(c.profile)].concat(c.prio ? [`prio ${esc(c.prio)}`] : [])) +
  `<div class="cline">${c.intake === "paused" ? `<span class="warn">intake paused: no new agent rows</span> <span class="muted">(reopen it in Settings, Intake)</span>` : "intake open "}` +
  (pst.pfmsg ? ` <span class="warn">${esc(pst.pfmsg)}</span>` : "") + `</div>` +
  `<div class="pprog">${c.window_share == null ? "" : `${meter(c.window_share / 100)}<span class="ppct">${esc(c.window_cell)}</span>`}</div>` +
  `<div class="psum">${pLines(c.summary)}</div>`;

const P_COLS = { project: ["project"], state: ["state"], profile: ["profile"], stage: ["stage"], version: ["version"], prio: ["prio"], intake: ["intake"], open: ["open", "n", true], net7d: ["net7d", "n"], doing: ["doing", "n"], hot: ["hot", "n"], done: ["done", "n"], "7d": ["7d", "n"], pts: ["pts", "n"], pts7d: ["pts7d", "n"], window: ["window", "n"], due: ["due", "n"], pace: ["pace/wk", "n"], run: ["run", "n"], wait: ["wait", "n"], queued: ["queued", "n"], shipped: ["shipped", "n"], oldest: ["oldest", "n"] };
const pDash = (v) => esc(v == null || v === "" ? "-" : v);

// One line of the list, its name a link; a click or Enter on it opens the project.
const pLine = (c, i, t) => `<tr class="jr" tabindex="0" data-open="${esc(pKey(c))}"><td>${tblLink(tblLinks(t, i).project, c.name)}</td><td>${statePill(c.state, c.state_level)}</td><td>${esc(c.profile)}</td>` +
  `<td>${pDash(c.stage)}</td><td>${pDash(c.version)}</td><td>${pDash(c.prio)}</td><td>${pDash(c.intake === "paused" ? "paused" : "")}</td>` +
  `<td class="n">${c.progress.open}</td><td class="n${c.growing ? " warn" : ""}">${esc(c.net7d_cell)}</td><td class="n">${c.doing}</td><td class="n${c.hot ? " warn" : ""}">${c.hot}</td>` +
  `<td class="n">${c.progress.done}</td><td class="n">${c.progress.closed_7d}</td>` +
  `<td class="n">${c.progress.done_weight}</td><td class="n">${c.progress.closed_weight_7d}</td>` +
  `<td class="n">${esc(c.window_cell)}</td><td class="n">${esc(c.due_cell)}</td>` +
  `<td class="n">${c.pace.toFixed(1)}</td><td class="n">${c.running.length}</td>` +
  `<td class="n">${c.waiting}</td><td class="n">${c.queued}</td>` +
  `<td class="n">${c.today.shipped}</td><td class="n">${pDash(c.oldest)}</td></tr>`;

// The Timeline fold: its notes, then one line per event newest first, colored by its level,
// linked to its PR, run or deploy when it has one, then how many older ones the cap left out.
const pTimeline = (t) => pLines(t.notes.map(shownFull), "muted") + t.lines.map((l) => {
  const text = /^https?:\/\//.test(l.url || "") ? `<a href="${esc(l.url)}" target="_blank" rel="noopener">${esc(shownFull(l.line))}</a>` : esc(shownFull(l.line));
  return `<div class="ptl${l.level === "ok" ? "" : ` ${esc(l.level)}`}">${text}</div>`;
}).join("") + older(t.older);

// The opened project's figures and states are tiles (ui.md rule 8), each in one of these rows.
const pTiles = (tiles) => (tiles.length ? `<div class="kb-tiles roomy">${tiles.join("")}</div>` : "");
// A releases::Badge as a state tile: its level's word in its hue, what it says under it, opening
// the page that holds the fact in full (the badge's `link`, a hub_core::links address).
const badgeTile = (label, b) => (b ? tile(label, esc(TONE_WORD[b.level] || NO_DATA), "var(--c-other)", esc(shownFull(b.says)), b.link, PILL_LEVEL[b.level]) : "");
// A version's open feature epics (projects::VersionEpics): points done of its total, its epics under.
const versionTile = (v) => tile(esc(v.version), `${v.done_weight} of ${v.total_weight}`, "var(--c-other)", `points done, ${v.epics} open ${v.epics === 1 ? "epic" : "epics"}`);
// The chain's counts (epics::Flow), one tile each in chain order.
const P_FLOW = ["ideas", "briefs", "plans", "epics", "rows", "landed", "verified"];
const flowTiles = (f) => (f ? P_FLOW.map((k) => tile(TILE_WORD[k], String(f[k]), "var(--c-other)")) : []);
// The next stage's gate: checks met of its total, its line under it, opening Stage; amber while one
// fails, green only once every check is met, grey otherwise (some unmet, or no gate: the top stage).
const nextTile = (pg) => {
  const g = pg.gate;
  return tile(TILE_WORD.next_stage, g ? `${g.met} of ${g.total}` : "-", "var(--c-other)", esc(shownFull(pg.next_says)), hrefTo("project", pst.open + "/stage"), g && g.fail ? "warn" : g && g.met === g.total ? "ok" : "");
};
// How many PRs merged today; a missing record says it was not read.
const mergedTile = (m) => tile(TILE_WORD.merged_today, m ? String(m.total) : esc(NOT_READ), "var(--c-other)");

// The project's merged PRs today by local hour: its row of the day record's grid
// (hub_core::boards::project_hours, served as page.merges_today), placed into the 24 hours as the
// Log tab's byHour places the all-project grid. Nothing merged, or no record yet, draws none.
function pMerges(m) {
  if (!m || !m.total) return "";
  const hh = (h) => String(h).padStart(2, "0");
  const cols = Array.from({ length: 24 }, (_, h) => {
    const n = m.counts[m.hours.indexOf(h)] || 0;
    return { key: "h" + h, label: h % 3 === 0 ? hh(h) : "", tip: `${hh(h)}:00 ${n} merged`, segs: [{ v: n, color: SLOTS[0] }] };
  });
  return columns(cols, { height: 60 });
}

// The opened project's header: the card, its goal, then tiles: merged today, releases, checks,
// alerts, the next stage's gate (opening Stage) and one per version, the chain's counts, today's
// merges by hour, then the inner tab strip, the count on Overview being what needs the human and
// on Stage the failing checks.
function pOpened(c) {
  let html = `<div class="kb-card qitem pcard">` + pTop(c, [c.state && statePill(c.state, c.state_level), cchip("", esc(c.stage || "no stage"))]) +
    `<div class="pgoal">${shownFull(c.goal) ? esc(shownFull(c.goal)) : `<span class="muted">no goal set</span>`}</div>`;
  const got = pst.page[c.name], pg = got && got.data;
  const states = pg ? [mergedTile(pg.merges_today), badgeTile(TILE_WORD.releases, pg.releases), badgeTile(TILE_WORD.checks, pg.checks), badgeTile(TILE_WORD.alerts, pg.alerts), nextTile(pg)] : [];
  html += pTiles(states.concat((c.versions || []).map(versionTile)).filter(Boolean));
  if (pg) {
    html += pTiles(flowTiles(pg.flow)) + pMerges(pg.merges_today);
    if (pg.read_at) html += `<div class="cline muted">page read ${esc(stamp(pg.read_at))}</div>`;
    html += pActions(c, pg);
    html += errPanels(pg.errors);
  }
  if (got && got.err) html += errPanel(got.err, { card: true });
  const counts = { departments: deptTotal(pKey(c)), ...(pg ? { overview: pg.need_count, stage: pg.gate ? pg.gate.fail : 0 } : {}) };
  return html + `</div>` + stripHtml(pPage(c), pst.inner, "ptab", [], counts);
}

// The project's own controls, rows of the action table (hub_core::action_table, POST /api/action):
// lock the open window as a sprint of N hours (or queue one behind it), set the stage (a move up
// runs project-stage-check first), promise a target version by a day or clear it, and close the
// open version, which asks twice. Each is the `notes projects` verb the CLI runs; the card and the
// page read again after one. The drafts are per project, kept across a re-draw; the stage and the
// target follow the card's until one is picked or typed (null), and go back to it after a run.
pst.acts = {};
const pActOf = (c) => (pst.acts[pKey(c)] ||= { hours: "", queue: false, stage: null, promise: null, msg: "", bad: false });
const pStageOf = (c, a) => a.stage ?? (c.stage || "");
const pPromiseOf = (c, a) => a.promise ?? (c.on_time ? `${c.on_time.version} ${c.on_time.target_on}` : "");
function pActions(c, pg) {
  const a = pActOf(c), key = esc(pKey(c)), stage = pStageOf(c, a);
  // One write per card at a time: its controls lock on `pact:<key>`, and the clicked one spins.
  const btn = (name, label) => `<button class="btn sm" data-pact="${name}" data-pkey="${key}"${pendingAttrs(`pact:${pKey(c)}:${name}`, { lock: `pact:${pKey(c)}` })}>${label}</button>`;
  const field = (f, attrs) => `data-pa="${f}" data-pkey="${key}" ${attrs}`;
  const ladder = pg.ladder || [];
  const stages = (ladder.includes(stage) ? "" : `<option value="" selected>pick one</option>`) +
    ladder.map((v) => `<option${v === stage ? " selected" : ""}>${esc(v)}</option>`).join("");
  return `<div class="set-row">` +
    `<label class="muted">sprint <input type="number" min="1" step="1" ${field("hours", `value="${esc(a.hours)}" placeholder="hours" style="width:5em"`)}></label>` +
    `<label class="muted"><input type="checkbox" ${field("queue", a.queue ? "checked" : "")}> behind the open one</label> ${btn("sprint-lock", "Lock sprint")}` +
    (ladder.length ? ` <label class="muted">stage <select ${field("stage", "")}>${stages}</select></label> ${btn("stage", "Set stage")}` : "") +
    ` <label class="muted">target <input type="text" ${field("promise", `value="${esc(pPromiseOf(c, a))}" placeholder="v0.6.0 2026-12-20" style="width:11em"`)}></label> ${btn("target", "Promise")}` +
    (c.on_time ? ` ${btn("target-clear", "Clear target")}` : "") +
    ` ${btn("version-release", `Release ${esc(c.version || "version")}`)}</div>` +
    (a.msg ? (a.bad ? errPanel(a.msg) : `<div class="cline muted wrap">${esc(a.msg)}</div>`) : "");
}

// One project control: the row's params and its confirm, then the card and the page read again.
async function pAct(name, key) {
  const c = pCard(key);
  if (!c) return;
  if (mutating(`pact:${pKey(c)}`)) return;
  const a = pActOf(c), on = { target: c.name, profile: c.profile }, stage = pStageOf(c, a), promise = pPromiseOf(c, a).trim();
  const run = {
    "sprint-lock": () => (a.hours ? ["sprint-lock", { ...on, hours: a.hours, ...(a.queue ? { queue: "next" } : {}) },
      a.queue ? `Queue a ${a.hours}-hour sprint of ${c.name} behind the open one?` : `Lock ${c.name}'s open window as a ${a.hours}-hour sprint from now?`] : "Type the sprint's hours."),
    stage: () => (stage ? ["stage", { ...on, stage }, `Set ${c.name}'s stage to ${stage}?`] : "Pick a stage."),
    target: () => (promise ? ["target", { ...on, promise }, `Promise ${c.name} ${promise}?`] : "Type the target as vX.Y.Z YYYY-MM-DD."),
    "target-clear": () => ["target", { ...on, promise: "none" }, `Clear ${c.name}'s target?`],
    "version-release": () => ["version-release", on, [`Close ${c.name} ${c.version || "its open version"}: its closed rows freeze and the next version opens?`, `Release ${c.version || "the version"} of ${c.name} now? It is not undone from here.`]],
  }[name]();
  if (typeof run === "string") { a.msg = run; a.bad = true; renderProjects(); return; }
  a.msg = ""; a.bad = false;
  renderProjects();
  try {
    const [action, params, ask] = run;
    const r = await mutate({ action, params, ask, pending: `pact:${pKey(c)}:${name}`, invalidates: P_WRITES, throws: true });
    if (r) { a.msg = r.output || "Done."; a.stage = a.promise = null; }
  } catch (e) { a.msg = e.message; a.bad = true; }
  renderProjects();
  pReadPage(c.name);
}

// What needs the human, grouped by kind: the work's (hub_core::page::need_groups, the next stage's
// failing and human checks last), then each department's (Product::need_groups, kind `dept:<id>`,
// from the departments read). A stage group links to Stage, a department's to its tab. Verify
// links nowhere: its epics include closed ones, which Deliverables (open epics) lacks.
const pNeedGo = (kind) => kind === "stage" ? { pgo: "stage" } : kind.startsWith("dept:") ? { pgo: P_DEPT_TAB + "/" + kind.slice(5) } : null;
const pNeedGroups = (pg, key) => [...pg.need_groups, ...(deptGot[key]?.data?.need_groups || [])].map((g) => ({ ...g, go: pNeedGo(g.kind) }));
// Why Overview lacks the department needs a typed page should have, as the TUI says it; null
// when they are there or the page has no departments.
const pDeptNote = (c) => {
  if (!pDepts(c).length) return null;
  const got = deptGot[pKey(c)];
  if (!got) return "departments: reading...";
  if (got.err) return `departments not read: ${got.err}`;
  return got.data.product ? null : `departments not read: ${got.data.says || NOT_READ}`;
};
// A link that moves the page to an inner tab, `open <its title>`.
const pGoLink = (go) => { const [t, d] = pWord(go.pgo), at = (d ? PROJECT_DEPTS : PROJECT_PAGE).find((x) => x[0] === (d || t)); return `<a href="#" data-pgo="${go.pgo}">open ${esc(at ? at[1] : go.pgo)}</a>`; };

// Overview: what needs the human (each kind one shut fold of its items, with the inner tab that
// acts on it), what is in flight, and one table row per system; a system opens Deliverables
// filtered to it.
function pOverview(c, pg) {
  let html = "";
  if (pg) {
    const groups = pNeedGroups(pg, pKey(c)), n = pg.need_count, note = pDeptNote(c);
    html += secHead("p-needs", "Needs you", n);
    if (groups.length || note) html += `<div class="kb-card">` + groups.map((g) => cfold(`pg:need:${g.kind}`,
      `<b>${esc(shownFull(g.says))}</b>${g.go ? ` ${pGoLink(g.go)}` : ""}`, pLines(g.items.map(shownFull)), pst.folds)).join("") +
      (note ? `<div class="muted">${esc(note)}</div>` : "") + `</div>`;
  }
  // The running items are Queue's Running table, one full home; here the served count links to it
  // filtered to this project (hub_core::projects::flight_line), then the card's own counts.
  html += secHead("p-flight", "In flight", c.running.length) +
    `<div class="kb-card">${c.flight ? countLine(c.flight) : `<div class="cline warn">In flight: ${NOT_READ}</div>`}` + (c.counts ? `<div class="cline muted">${esc(c.counts)}</div>` : "") + `</div>`;
  if (pg) html += secHead("p-systems", "Systems", pg.systems.length) + pSysTable(pg.systems);
  return html;
}
// One row per system (P_LISTS.systems): its percent, features done of counted, open standard epics,
// open rows, criteria met and its current wave. The section's table is the list's.
const pSysTable = (systems) => (systems.length ? pListSlot("systems") : `<div class="kb-card muted">No systems.</div>`);

// Stage: the next stage's requirements not met, in hub-core's order (failing first). The
// head counts the met ones and a failing one hues it; the header's next stage line names the stage.
function pStage(pg) {
  const rows = pg.next_rows;
  const g = pg.gate;
  return secHead("p-stage", "Next stage", g ? `${g.met} of ${g.total}` : null, g && g.fail ? "warn" : null) + (rows.length
    ? `<div class="kb-card">${rows.map((r) => `<div${r.result === "FAIL" ? ` class="qlate"` : ""}><b>${esc(r.result)}</b> ${esc(shownFull(r.requirement))} <span class="muted">(${esc(r.stage)})</span></div>`).join("")}</div>`
    : "");
}

// Releases (hub_core::project_releases, the page read's release_tab): the versions on the line
// newest first, each linked to its version page, the apps with a line as Releases > Apps words
// them, each with its flag count linking to its app page (hub_core::app_flags::counts, pFlags),
// then one shut Legacy fold holding the versions before the line and the apps with none.
// An app's FLAGS cell from the project's counts read (`fl`): reading, not read (the reason on
// hover), or its count linking to its app page.
function pFlagCell(a, fl) {
  if (!fl || (!fl.data && !fl.err)) return `<td class="muted">reading...</td>`;
  const err = fl.err || shownFull(fl.data.error);
  if (err) return `<td class="muted" title="${esc(err)}">${NOT_READ}</td>`;
  const n = fl.data.apps.find((x) => x.app === a.app);
  return n ? `<td${n.flags ? "" : ` class="muted"`}><a href="${esc(a.href)}">${esc(shownFull(n.text))}</a></td>` : `<td class="muted">-</td>`;
}
function pReleases(pg, name) {
  const t = pg.release_tab;
  const errs = errPanels(t.errors);
  const away = t.elsewhere.map((e) => `<div class="cline"><a href="${esc(e.href)}">${esc(shownFull(e.text))}</a></div>`).join("");
  let html = secHead("p-versions", "Versions", t.versions.length) + errs + `<div class="cline muted">${esc(shownFull(t.line_text))}</div>` + away +
    (t.versions.length ? pListSlot("versions") : "") +
    secHead("p-apps", "Apps", t.apps.length) + (t.apps.length ? pListSlot("apps") : `<div class="kb-card muted">No app on a release line.</div>`);
  const legacy = (t.legacy_versions.length ? pListSlot("legacy-versions") : "") + (t.legacy_apps.length ? pListSlot("legacy-apps") : "");
  html += secHead("p-legacy", "Legacy", t.legacy_versions.length + t.legacy_apps.length) +
    (legacy ? `<div class="kb-card">${cfold("pg:legacy", `<span class="muted">${esc(shownFull(t.legacy_says))}</span>`, legacy, pst.folds)}</div>` : "");
  return html;
}

// Activity: shipped versions, the dev timeline and the agent's status note.
function pActivity(c, pg) {
  let html = "";
  if (pg) {
    html += secHead("p-shipped", "Shipped", pg.shipped.length) + (pg.shipped.length ? `<div class="kb-card">${pLines(pg.shipped.map(shownFull))}</div>` : "");
    if (pg.timeline) html += secHead("p-timeline", "Timeline", pg.timeline.lines.length + pg.timeline.older) + `<div class="kb-card">${pTimeline(pg.timeline)}</div>`;
  }
  // The headline, then the labelled lines as a key table (hub_core::projects::Status, drawn as
  // sent: the opened card shows each line's uncut words). The note's date is a fact in its card.
  const s = c.status;
  return html + secHead("p-note", "Agent note") + (s.headline || s.rows.length
    ? `<div class="kb-card">${s.headline ? `<div class="pstat">${esc(shownFull(s.headline))}</div>` : ""}${facts(s.rows.map((f) => [f.label.text, shownFull(f.value)]))}` +
      `${c.status_date ? `<div class="cline muted"><b>written</b> ${esc(c.status_date)}</div>` : ""}</div>`
    : `<div class="kb-card muted">No agent note.</div>`);
}

// The Sprint inner tab: the project's windows (one table, its open and queued chips splitting
// them), its scored past, then By area across sprints, each section a placeholder sprints.js draws
// its shared table into (sprRender); a version opens its page in their place (`pst.sprint`).
function pSprint() {
  if (pst.sprint) return `<div id="p-spg"></div>`;
  const d = sprData();
  if (!d) return readPanel(sprst.err, "Reading the sprints...");
  const across = sprAcrossTable();
  return stalePanel(sprst.err) + errPanels(d.errors) + secHead("p-sprint", "Sprint", d.table.total) + `<div id="p-sw"></div>` +
    secHead("p-sprint-past", "Past", d.past_table ? d.past_table.total : null) + `<div id="p-sh"></div>` +
    secHead("p-sprint-across", "By area across sprints", across ? across.total : null) + `<div id="p-sa"></div>`;
}

// Projects' Sprints inner tab: every project's windows, then each project's last score.
const pSprints = (d) => stalePanel(sprst.err) + pageHead("sprints", "Sprints", d.table.total) + `<div id="p-sw-all"></div>` +
  secHead("p-sprint-last", "Last score", d.last_table.total) + `<div id="p-sl"></div>`;

// Departments: one chip per department the project's type gets (the count on a chip is its
// open needs), then each chip's pane, the open chip's showing (pShow flips them in place).
function pDepartments(c) {
  const key = pKey(c), n = deptCounts(key);
  return secHead("p-departments", "Departments", deptTotal(key) || null) +
    `<div class="dchips">${stripHtml(pChips(c), pst.dept, "pdept", [], n)}</div>` +
    pChips(c).map(([id]) => `<div data-pdp="${id}"${pst.dept === id ? "" : " hidden"}>${deptPane(key, id)}</div>`).join("");
}

// Knowledge: the project's whole space in one tab (hub_core::space, the page JSON's `space`): its
// status, cadence and tracker, the lab's docs, the repo's docs and ADRs, the agent's
// plans, lessons, sessions and outcomes, the knowledge notes that name it, and its open asks and
// queue items. A part with nothing says so; a source that failed is named in `errors`.
const pDocs = (id, title, kind, docs, none) => secHead(id, title, docs.length) +
  (docs.length ? pListSlot(kind) : `<div class="kb-card muted">${esc(none)}</div>`);
// The release cadence as tiles: the days promised between cuts, the days measured, and the next
// cut's date, amber once it is due.
function pCadence(c) {
  const measured = c.measured_days != null;
  return pTiles([tile(TILE_WORD.cadence, String(c.target_days), "var(--c-other)", "days promised"),
    tile(TILE_WORD.measured, measured ? String(c.measured_days) : "-", "var(--c-other)", measured ? `days over ${c.cuts} cuts` : "none measured yet"),
    c.due_on ? tile(TILE_WORD.due, esc(c.due_on), "var(--c-other)", c.due ? "due now" : "", "", c.due ? "warn" : "") : ""].filter(Boolean));
}
function pKnowledge(pg) {
  const s = pg.space;
  if (!s) return `<div class="kb-card muted">The knowledge space could not be read; see the page's errors.</div>`;
  const t = s.tracker, urls = t.urls.map((u) => `<a href="${esc(u)}">${esc(u)}</a>`).join(" ");
  let html = secHead("p-space-head", "Status", s.status.date || null) +
    `<div class="kb-card">${s.status.headline ? `<div class="pstat">${esc(shownFull(s.status.headline))}</div>` : `<div class="muted">No status line.</div>`}` +
    `${pCadence(s.cadence)}<div class="cline"><b>tracker</b> ${esc(t.system || "none")} ${urls}</div></div>`;
  const lab = [...s.lab.core, ...s.lab.docs], r = s.repo, a = s.agent;
  html += pDocs("p-space-docs", "Lab docs", "lab", lab, "No docs in the lab folder.");
  html += r ? pDocs("p-space-repo", "Repo docs", "repo", r.docs, "No docs/ in the repo.") + pDocs("p-space-adrs", "ADRs", "adrs", r.adrs, "No ADRs.")
    : secHead("p-space-repo", "Repo") + `<div class="kb-card muted">No repo cloned here.</div>`;
  html += pDocs("p-space-plans", "Plans", "plans", a.plans, "No plans.") +
    secHead("p-space-lessons", "Lessons", a.lessons.count) + `<div class="kb-card muted">${esc(a.lessons.path || "No lessons file.")}</div>` +
    pDocs("p-space-sessions", "Sessions", "sessions", a.sessions, "No session notes.") + pDocs("p-space-outcomes", "Outcomes", "outcomes", a.outcomes, "No outcomes.");
  html += secHead("p-space-notes", "Knowledge notes", s.knowledge.length) + (s.knowledge.length
    ? pListSlot("notes")
    : `<div class="kb-card muted">No knowledge note names this project.</div>`);
  // Home's Needs you is the one list of asks: the project's open asks are a count linking there.
  const asks = withQuery(hrefTo("tab", "home"), new URLSearchParams({ nq: `kind:ask project:${s.project}` }));
  html += secHead("p-space-work", "Open asks and queue", s.asks.length + s.queue.length) +
    `<div class="kb-card">${s.asks.length ? `<a href="${esc(asks)}">${s.asks.length} open ask${s.asks.length === 1 ? "" : "s"} on Home's Needs you</a>` : `<div class="muted">No open asks.</div>`}</div>` +
    `<div class="kb-card">${s.queue.length ? s.queue.map((i) => `<div><b>${tblLink(hrefTo("row", i.slug), i.slug)}</b> <span class="muted">${esc(i.state)}</span> ${esc(shownFull(i.title))}</div>`).join("") : `<div class="muted">No live queue items.</div>`}</div>`;
  return html + errPanels(s.errors);
}

const pChangelog = () => secHead("p-changelog", "Changelog", pst.cl.data?.tags.length || null) + `<div class="kb-card">${clHtml(pst.cl, pClPath())}</div>`;

// The inner tabs' own panes, each in its data-pin group, around the board's (Rows) and
// Deliverables' elements, in the strip's order: `p-pane` holds Overview,
// the Sprint tab, a product's departments (the Rows head is board.js's bHead), `p-pane2` Releases, Changelog, Stage and Activity. One that needs the page
// says it is reading or why it failed.
function pPanes(c) {
  const got = pst.page[c.name], pg = got && got.data;
  // A failed read is the header's to say, once.
  const wait = got && got.err ? "" : `<div class="muted">Reading the page...</div>`;
  const pin = (id, html) => `<div data-pin="${id}"${pst.inner === id ? "" : " hidden"}>${html}</div>`;
  return [pin("overview", pOverview(c, pg) + (pg ? "" : wait)) + (pDepts(c).length ? pin(P_DEPT_TAB, pDepartments(c)) : "") + pin("sprint", pSprint()),
  pin("releases", pg ? pReleases(pg, c.name) : wait) + pin("changelog", pChangelog()) + pin("stage", pg ? pStage(pg) : wait) + pin("activity", pActivity(c, pg) + (pg ? "" : wait)) + pin("knowledge", pg ? pKnowledge(pg) : wait)];
}

// The opened page's flag counts (/api/settings/apps/counts): Forgejo's and the cluster's reads,
// so made once per open, when its Releases tab first shows.
pst.flags = {};
// A failed read is tried again the next time the tab shows.
async function pFlags(name) {
  if (pst.flags[name] && !pst.flags[name].err) return;
  const mine = pst.flags[name] = {};
  let got;
  try { got = { data: await query(`/api/settings/apps/counts?project=${encodeURIComponent(name)}`, { stale: 0 }) }; } catch (e) { got = { err: e.message }; }
  // A reopen while this read ran has started its own.
  if (pst.flags[name] !== mine) return;
  pst.flags[name] = got;
  if (st.tab === "projects" && pst.open) { renderProjects(); pListsRender(); }
}

// Read the opened card's page, once per open and on each `project-page` ready (the server keeps
// each project's page, projects.rs). The browser keeps it, so a card opened again draws its
// last page at once while it reads; a failed read says so under the page held. An answer that the
// page is still reading (a cold read past the server's wait) keeps what is drawn until its ready.
const pIsPage = (d) => d !== undefined && !(d && d.reading);
async function pReadPage(name) {
  const path = `/api/projects/${encodeURIComponent(name)}/page`, held = queryPeek(path);
  if (!pst.page[name] && held && pIsPage(held.data)) pst.page[name] = { data: held.data };
  try {
    const d = await query(path, { stale: 0, keep: true });
    pst.page[name] = { data: pIsPage(d) ? d : pst.page[name]?.data };
  } catch (e) { pst.page[name] = { data: pst.page[name]?.data, err: e.message }; }
  // The page read is the lists' source (they answer from it): each shown one reads again.
  for (const t of Object.values(P_LIST_T)) t.have = null;
  if (st.tab === "projects" && pst.open) renderProjects();
}

// The opened page's lists on the shared table (hub_core::project_lists, docs/dashboards.md rule 7):
// each is a tblTab over /api/projects/<name>/lists/<kind> under its own view keys (P_LIST_PRE: assets.rs
// checks it against hub_core's), so a search, a facet, a sort and a page narrow the page's kept read.
// A table draws into a host element of its own (`p-l-<kind>`), which pListMount moves into the
// section's placeholder (pListSlot) after each pane paint, as dMount does Deliverables. A list the
// page has no row for draws no placeholder, and its section says so instead.
const P_LIST_PRE = {"systems":"ys","versions":"yv","legacy-versions":"yw","apps":"ya","legacy-apps":"yb","lab":"yl","repo":"yr","adrs":"yd","plans":"yp","sessions":"yx","outcomes":"yo","notes":"yn","outbound":"yu","checks":"yk","pipes":"yi"};
const pName = () => pCard(pst.open)?.name || pst.open;
const pListSlot = (kind) => `<div data-plist="${kind}"></div>`;
const P_SYS_CELLS = {
  system: (s) => `<td>${esc(s.id || "no system")}</td>`,
  done: (s) => `<td class="n">${s.percent == null ? "-" : s.percent + "%"}</td>`,
  features: (s) => `<td class="n">${s.features ? `${s.features_done} of ${s.features}` : "-"}</td>`,
  standard: (s) => `<td class="n">${s.standing || "-"}</td>`,
  open: (s) => `<td class="n">${s.open_rows || "-"}</td>`,
  criteria: (s) => `<td class="n">${s.criteria_total == null ? "-" : `${s.criteria_met} of ${s.criteria_total}`}</td>`,
  wave: (s) => `<td class="wrap">${s.wave ? esc(shownFull(s.wave.title)) + (s.wave.percent == null ? "" : ` ${s.wave.percent}%`) + (s.wave.more ? ` <span class="muted">+${s.wave.more}</span>` : "") : "-"}</td>`,
};
const P_VER = {
  hint: "search, or status:unreleased",
  labels: { version: ["version"], status: ["status"], line: ["line"], rows: ["rows"], cut: ["cut"] },
  cells: {
    version: (v) => `<td><a href="${esc(v.href)}">${esc(v.version)}</a></td>`,
    status: (v) => `<td>${statePill(v.status, v.level)}</td>`,
    line: (v) => `<td class="muted">${esc(shownFull(v.line_text))}</td>`,
    rows: (v) => `<td>${v.total ? meter(v.done / v.total) : ""}<span class="muted">${esc(shownFull(v.progress_text))}</span></td>`,
    cut: (v) => `<td class="wrap muted">${esc(shownFull(v.cut_text))}</td>`,
  },
  empty: "No version on the line.",
};
const P_APP = {
  hint: "search, or status:live",
  labels: { app: ["app"], status: ["status"], deployed: ["deployed"], released: ["released"], line: ["line"], flags: ["flags"] },
  cells: {
    app: (a) => `<td><a href="${esc(a.href)}">${esc(a.app)}</a></td>`,
    status: (a) => `<td>${statePill(shownFull(a.status_text), a.level)}</td>`,
    deployed: (a) => `<td class="wrap">${esc(shownFull(a.live_text))}</td>`,
    released: (a) => `<td class="wrap muted">${esc(shownFull(a.released_text))}</td>`,
    line: (a) => `<td class="muted">${esc(shownFull(a.line_text))}</td>`,
    flags: (a) => pFlagCell(a, pst.flags[pName()]),
  },
  empty: "No app on a release line.",
};
const P_DOC = (file, note) => ({
  hint: "search, or a word of a path or title",
  labels: { file: [file], title: ["title"], ...(note ? { why: ["names it in"] } : { modified: ["modified"] }) },
  cells: {
    file: (d) => `<td class="wrap">${esc(d.path)}</td>`,
    title: (d) => `<td class="wrap">${esc(shownFull(d.title))}</td>`,
    modified: (d) => `<td class="muted">${esc(d.modified || "")}</td>`,
    why: (d) => `<td class="muted">${esc(d.why)}</td>`,
  },
  empty: "No file matches.",
});
// Each list: `inner` the page's inner tab it shows on, `dept` when it is one department's (the open
// chip's, sent as `dept`), `labels` the columns it draws as tblHead's [text, class, named], `cells` the
// cell of each, `attrs` a row's own attributes.
const P_LISTS = {
  systems: {
    inner: "overview", hint: "search, or state:open", empty: "No system matches.",
    labels: { system: ["system"], done: ["done", "n", true], features: ["features", "n"], standard: ["standard", "n"], open: ["open rows", "n", true], criteria: ["criteria", "n"], wave: ["current wave"] },
    cells: P_SYS_CELLS,
    attrs: (s) => ` class="jr"${s.id ? ` tabindex="0" data-psys="${esc(s.id)}"` : ""}`,
  },
  versions: { inner: "releases", ...P_VER },
  "legacy-versions": { inner: "releases", ...P_VER },
  apps: { inner: "releases", ...P_APP },
  "legacy-apps": { inner: "releases", ...P_APP },
  lab: { inner: "knowledge", ...P_DOC("file") },
  repo: { inner: "knowledge", ...P_DOC("file") },
  adrs: { inner: "knowledge", ...P_DOC("file") },
  plans: { inner: "knowledge", ...P_DOC("file") },
  sessions: { inner: "knowledge", ...P_DOC("file") },
  outcomes: { inner: "knowledge", ...P_DOC("file") },
  notes: { inner: "knowledge", ...P_DOC("note", true) },
  outbound: { inner: P_DEPT_TAB, dept: true, ...D_LISTS.outbound },
  checks: { inner: P_DEPT_TAB, dept: true, ...D_LISTS.checks },
  pipes: { inner: P_DEPT_TAB, dept: true, ...D_LISTS.pipes },
};

// What the list holds for: the project, and the department chip for a department's list.
const pListKey = (kind) => pst.open + (P_LISTS[kind].dept ? "|" + pst.dept : "");
// The placeholder the list draws into on this page, or null when the page does not show one.
const pListAt = (kind) => {
  if (!pst.open || pst.inner !== P_LISTS[kind].inner) return null;
  return $("p-rows").querySelector(P_LISTS[kind].dept ? `[data-pdp="${pst.dept}"] [data-plist="${kind}"]` : `[data-plist="${kind}"]`);
};
// The project and chip an answer's path was read for (the inverse of pListKey): its url names the project, its query the chip.
const pListFrom = (kind, path) => {
  const [url, q] = path.split("?"), name = decodeURIComponent(url.split("/")[3] || "");
  return name + (P_LISTS[kind].dept ? "|" + (new URLSearchParams(q).get("dept") || "") : "");
};
const pListWant = (kind) => (P_LISTS[kind].dept ? pst.open + "|" + pst.dept : pName());
const P_LIST_T = {};
const pListHosts = document.createElement("div");
pListHosts.id = "p-lists"; pListHosts.hidden = true;
$("projects").appendChild(pListHosts);
for (const kind of Object.keys(P_LISTS)) {
  const spec = P_LISTS[kind], id = "p-l-" + kind, host = document.createElement("div");
  host.id = id;
  pListHosts.appendChild(host);
  P_LIST_T[kind] = tblTab({
    tab: "projects", id, el: id, pre: P_LIST_PRE[kind], hint: spec.hint, wait: "Reading the page...",
    shown: () => !!pListAt(kind),
    api: () => `/api/projects/${encodeURIComponent(spec.dept ? pst.open : pName())}/lists/${kind}`,
    params: (p) => { if (spec.dept) p.set("dept", pst.dept); },
    // An answer for a project or chip no longer open (the key its own path names) is dropped, and the move that replaced it reads again.
    got: (t) => { if (pListFrom(kind, t.from) === pListWant(kind)) t.have = pListKey(kind); else t.data = null; },
    wrap: (html) => `<div data-tbl="${P_LIST_PRE[kind]}">${html}</div>`,
    body: (t) => pListBody(kind, t.data),
  });
}
function pListBody(kind, d) {
  const spec = P_LISTS[kind], v = d.table;
  if (!d.rows.length) return tblEmpty(v, spec.empty);
  const keys = v.columns.map((c) => c.key).filter((k) => spec.labels[k] && spec.cells[k]);
  return tblPanel(tblHead(v, spec.labels), d.rows.map((r) => `<tr${spec.attrs ? spec.attrs(r) : ""}>${keys.map((k) => spec.cells[k](r, v)).join("")}</tr>`));
}
// A pane paint replaces its html, and a host inside it with it: the hosts go back to the stash first.
function pListStash() {
  for (const kind of Object.keys(P_LISTS)) { const host = $("p-l-" + kind); if (host.parentNode !== pListHosts) pListHosts.appendChild(host); }
}
// Each host in its placeholder, or in the stash when the page shows none.
function pListMount() {
  for (const kind of Object.keys(P_LISTS)) {
    const host = $("p-l-" + kind), home = pListAt(kind) || pListHosts;
    if (host.parentNode !== home) home.appendChild(host);
  }
}
// Read the lists on screen that are not the project's and chip's now, or whose URL view moved.
function pListsRead() {
  for (const kind of Object.keys(P_LISTS)) {
    const t = P_LIST_T[kind];
    if (!pListAt(kind)) continue;
    if (!t.data) t.render();
    if (t.have !== pListKey(kind) || t.moved()) t.refresh();
  }
}
// The lists on screen drawn again: a read they draw from (the flag counts) came in.
function pListsRender() {
  for (const kind of Object.keys(P_LISTS)) if (pListAt(kind) && P_LIST_T[kind].data) P_LIST_T[kind].render();
}
// A new page: every list starts unread.
function pListsReset() {
  for (const t of Object.values(P_LIST_T)) { t.data = null; t.err = null; t.have = null; }
}

// A kept page landed on the server (app.js `dispatch`): the open page reads again from memory.
function pPageReady() {
  const c = pst.open && pCard(pst.open);
  if (c && st.tab === "projects") pReadPage(c.name);
}

// The list, then what no card claims.
function pList() {
  const d = pst.data, t = d.table;
  let html = d.cards.length
    ? tblPanel(tblHead(t, P_COLS), d.cards.map((c, i) => pLine(c, i, t)))
    : `<div class="kb-card muted">${t.total ? "No project matches." : "No projects."}</div>`;
  if (d.unlinked && d.unlinked.length) {
    html += fold("", secHead("", "Not on a card", d.unlinked.length), `<div class="kb-card">${d.unlinked.map((u) => `<div>${esc(shownFull(u))}</div>`).join("")}</div>`,
      { k: "unlinked", open: pst.unlinked });
  }
  return html;
}

// `#projects/<name>` (a `#p:<name>` link on Daily) or `#projects/<profile>/<name>`, with an
// inner tab after it or not, opens that project's page, once the cards say which project it is.
function pDeep() {
  if (!pProj()) return;
  const { key, inner, dept, sprint } = pSplit(pProj()), c = pCard(key);
  if (!c) return;
  if (pst.open !== pKey(c)) pOpen(pKey(c), inner, dept, sprint);
  else if (pst.inner !== inner || pst.sprint !== sprint || (inner === P_DEPT_TAB && dept && pst.dept !== pDeptFor(c, dept))) pInner(inner === P_DEPT_TAB ? inner + "/" + dept : inner, sprint);
}

// The opened page: the card and strip on top, then the inner tab's pane. The rows are read for
// this project, under the view already in the URL, Deliverables for it when it shows, and a
// product's departments. An inner tab this project lacks (a department on infra) is Overview.
function pOpen(key, inner, dept, sprint = "") {
  const c = pCard(key), [t, d] = pWord(inner);
  pst.open = key;
  pst.inner = pInnerFor(c, t);
  pst.sprint = pst.inner === "sprint" ? sprint : "";
  spg.data = null; spg.err = null;
  pst.dept = pDeptFor(c, dept || d);
  clOpen(pst.cl, null); // a reopen starts at the newest version
  if (c) clOpen(pst.cl, c.name);
  bst.draft.key = key;
  if (c) { delete pst.page[c.name]; delete pst.flags[c.name]; pReadPage(c.name); }
  if (pDepts(c).length) deptRead(key);
  bst.feed = null; bst.sel = null; bst.form = null; bst.msg = ""; bst.controlsKey = "";
  dst.data = null;
  pListsReset();
  paint($("p-deliv"), "");
  $("projects").scrollTop = 0;
  renderProjects();
  refreshBoard();
  if (pst.inner === "deliverables") dQ.show();
  if (pst.inner === "sprint") sprShow();
  if (pst.inner === "releases" && c) pFlags(c.name);
  if (pst.inner === "changelog") projQ.show();
}

// Show inner tab `id` of the opened page in place: the URL follows (no history entry, as a tab
// button), the panes flip without a repaint, and Deliverables reads its rows for this project.
function pInner(id, sprint = "") {
  const c = pCard(pst.open), [t, d] = pWord(id);
  pst.inner = pInnerFor(c, t);
  const moved = pst.sprint !== (pst.inner === "sprint" ? sprint : "");
  if (moved) { spg.data = null; spg.err = null; }
  pst.sprint = pst.inner === "sprint" ? sprint : "";
  if (d || !pst.dept) pst.dept = pDeptFor(c, d);
  st.arg = lastInner.projects = pArg();
  showUrl();
  pShow();
  if (moved) renderProjects();
  if (pst.inner === "deliverables") dQ.show();
  if (pst.inner === "rows") renderBoard();
  if (pst.inner === "sprint") sprShow();
  if (pst.inner === "releases" && c) pFlags(c.name);
  if (pst.inner === "changelog") projQ.show();
}
function pShow() {
  for (const e of $("p-rows").querySelectorAll("[data-pin]")) e.hidden = e.dataset.pin !== pst.inner;
  stripMark($("p-head"), "ptab", pst.inner);
  stripMark($("p-rows"), "pdept", pst.dept);
  for (const e of $("p-rows").querySelectorAll("[data-pdp]")) e.hidden = e.dataset.pdp !== pst.dept;
  pListMount();
  pListsRead();
}

// A click moves the tab: the URL names what is open and the old view's query goes with it, and
// so do cards read under it. A deep link is the other way in, and keeps its own (pDeep).
function pGo(key, inner, query) {
  st.arg = lastInner.projects = key === null ? "" : key + (inner && inner !== "overview" ? "/" + inner : "");
  setQuery(query || "");
  if (key === null) {
    pClose();
    renderProjects(); pRead();
  } else pOpen(key, inner);
}
// Back to the inner tabs: the opened project's rows and Deliverables go, and cards read under its view,
// and so does its view: a query still the project's is cleared, as Back clears it (pGo(null));
// a link that brought its own (`#board?q=...`) keeps that.
function pClose() {
  if (pst.open && st.views.projects && st.views.projects === pOpenQ) setQuery("");
  pst.open = null; pOpenQ = null; bst.feed = null; dst.data = null;
  if (pst.viewed) pst.data = null;
}
// Read what shows: the list (or an opened project's card), the rows, Deliverables, Coverage.
function pRead() {
  projQ.show();
  if (taskId()) taskQ.show();
  if (dShown()) dQ.show();
  if (sprShown()) sprShow();
  cRead();
  lRead();
  if (pst.open) pListsRead();
}

// Deliverables is its own inner tab, and the opened page's Deliverables pane.
function dMount() {
  const d = $("p-deliv"), home = pst.open ? $("p-build") : $("p-dtop");
  if (d.parentNode !== home) home.appendChild(d);
}

// The strip, then the inner tab that shows; an opened project's page replaces all of it.
function renderProjects() {
  dMount();
  if (pst.open) bMount("p-board");
  pStripPaint();
  innerHide("projects", "cards", $("p-cards"));
  innerHide("projects", "sprints", $("p-sprints"));
  innerHide("projects", "deliverables", $("p-dtop"));
  innerHide("projects", "stages", $("p-lstages"));
  innerHide("projects", "requirements", $("p-lreqs"));
  innerHide("projects", "coverage", $("p-cov"));
  $("p-rows").hidden = !pst.open;
  // A task's page (task.js, `#projects/rows/<id>`) shows on the list inner tab in place of the list.
  $("p-task").hidden = pst.open || !taskId();
  if (!taskId() && taskShown) taskLeave();
  if (!pst.open) {
    const top = pOn = pTab();
    if (top === "list" && taskId()) { $("p-cards").hidden = true; taskRender(); return; }
    if (top === "sprints") {
      paint($("p-sprints"), sprData() ? pSprints(sprData()) : readPanel(sprst.err, "Reading the sprints..."), pst.folds);
      sprRender();
    }
    if (top === "list") pst.render(); else if (top === "deliverables") dst.render();
    else if (top === "ladder") { ladst.render(); reqst.render(); covst.render(); }
    return;
  }
  $("p-cards").hidden = true;
  pOpenQ = st.views.projects || "";
  const c = pCard(pst.open);
  // The breadcrumb: Projects goes back to the list, the name says where this is.
  pKeepField($("p-head"), () => paint($("p-head"), `<nav class="crumb" aria-label="breadcrumb"><a href="${hrefTo("tab", "projects")}" id="p-back">Projects</a>` +
    ` <span class="muted">&gt;</span> <b>${esc(c ? c.name : pst.open)}</b></nav>` + (c ? pOpened(c) : ""), pst.folds));
  const [top, rest] = c ? pPanes(c) : ["", ""];
  pListStash();
  paint($("p-pane"), top, pst.folds);
  paint($("p-pane2"), rest, pst.folds);
  pShow();
  renderBoard();
  dst.render();
  if (spgShown()) spg.render();
  sprRender();
}

// A project control's draft: kept as typed, so a redraw of the header (a poll, a run) draws it
// again, and pKeepField puts the focus and caret back in the field that had them.
function pKeepField(el, draw) {
  const f = document.activeElement, pa = f && el.contains(f) && f.dataset?.pa, at = pa && f.selectionStart;
  draw();
  if (!pa) return;
  const g = el.querySelector(`[data-pa="${pa}"]`);
  g?.focus();
  if (g && typeof at === "number" && g.type === "text") g.setSelectionRange(at, at);
}
const pActEdit = (e) => {
  const t = e.target, f = t.dataset?.pa, c = f && pCard(t.dataset.pkey);
  if (c) pActOf(c)[f] = t.type === "checkbox" ? t.checked : t.value;
};
$("projects").addEventListener("input", pActEdit);
$("projects").addEventListener("change", (e) => {
  const pick = e.target.closest?.("select.rel-tag");
  if (!pick) { pActEdit(e); return; }
  clOpen(pst.cl, pick.dataset.project, pick.value);
  projQ.show();
});
$("projects").addEventListener("click", (e) => {
  if (e.target.id === "p-back") { e.preventDefault(); pGo(null); return; }
  const act = e.target.closest("[data-pact]");
  if (act) { pAct(act.dataset.pact, act.dataset.pkey); return; }
  if (e.target.dataset.pfclear) { pFocusClear(e.target.dataset.pfclear); return; }
  const tab = e.target.closest("[data-ptab]");
  if (tab) { pInner(tab.dataset.ptab); return; }
  const chip = e.target.closest("[data-pdept]");
  if (chip) { pInner(P_DEPT_TAB + "/" + chip.dataset.pdept); return; }
  const go = e.target.closest("[data-pgo]");
  if (go) {
    e.preventDefault();
    pInner(go.dataset.pgo);
    return;
  }
  if (e.target.closest("a")) return; // a link (a project's name, a Coverage cell) navigates by itself
  // A Ladder project's row opens its Stage page, a Coverage row its product (page.js data-key).
  const row = e.target.closest("#p-lstages tr[data-key], #p-cov tr[data-key]");
  if (row) { pGo(row.dataset.key, row.closest("#p-lstages") ? "stage" : "overview", ""); return; }
  const sys = e.target.closest("[data-psys]");
  if (sys) { pSys(sys.dataset.psys); return; }
  const o = e.target.closest("[data-open]");
  if (o && !e.target.closest("#b-root")) pOpenAt(o);
});
// A system row: Deliverables, filtered to that system's epics.
function pSys(id) {
  setQuery(tblSet(st.views.projects, { q: "sys:" + id, s: "" }, "d"));
  pInner("deliverables");
}
// On the list a row's project opens, a deliverable's at Deliverables searched to its epic. On a
// project's Deliverables an epic's row opens Rows filtered to that epic's rows (tag of/<epic>).
function pOpenAt(o) {
  const epic = o.dataset.epic;
  if (pst.open && epic) {
    setQuery(tblSet(st.views.projects, { q: "tag:=of/" + epic, s: "tree" }));
    pInner("rows");
    refreshBoard();
    return;
  }
  pGo(o.dataset.open, epic ? "deliverables" : "overview", epic ? tblSet("", { q: epic }, "d") : "");
}
for (const id of ["p-deliv", "p-cards", "p-pane"]) $(id).addEventListener("keydown", (e) => {
  if (e.key !== "Enter") return;
  if (e.target.matches?.("tr[data-open]")) pOpenAt(e.target);
  else if (e.target.matches?.("tr[data-psys]")) pSys(e.target.dataset.psys);
});
$("projects").addEventListener("toggle", (e) => {
  if (e.target.dataset && e.target.dataset.k === "unlinked") pst.unlinked = e.target.open;
}, true);

TABS.projects = {
  // Back on the tab, what was open stays open and the URL names it again; a link to an inner tab
  // (`#projects/deliverables`) leaves it.
  show() {
    if (pst.open && P_TABS.includes(st.arg)) pClose();
    if (pst.open && !st.arg) st.arg = pArg();
    pRead();
  },
  // A strip click: the view stays with the inner tab it was set on, the one now showing gets its
  // own back, and only that one reads.
  inner(id) {
    if (pst.open) pClose();
    pViews[pOn] = st.views.projects || "";
    setQuery(pViews[id] || "");
    renderProjects(); pRead();
  },
  // A section on another inner tab of the opened page (a `#tab/section` link) shows that tab first.
  pin: (id) => { if (pst.open) pInner(id); },
  onEvent(ev) {
    projQ.onEvent(ev);
    taskQ.onEvent(ev);
    dQ.onEvent(ev);
    ladQ.onEvent(ev);
    if (st.tab !== "projects") return;
    if (["watch", "queue", "resync"].includes(ev.kind) && sprShown()) refreshSprints();
  },
};
