"use strict";
// The open session, the tab switch and the live-update stream. Shared helpers are in ui.js; the
// answer cards are waiting.js, Home is home.js, and each board tab is its own static/*.js and
// registers in TABS. Sessions' table and header are sessions.js, its fleet-state facts and the
// last day are watch.js, the shepherd's pass, due lines and rundowns are shepherd.js. An open
// session starts on its conversation; its Details page (sessions.js) is read only when asked for.
const KEYS = [["1","1"],["2","2"],["3","3"],["Enter","Enter"],["Esc","Escape"],["Up","Up"],["Down","Down"],["Tab","Tab"],["S-Tab","BTab"]];

const st = { agents: [], sel: null, view: "transcript", start: null, end: null, tab: "kblab", page: "", parked: [], views: {} };
// The board tabs (static/*.js) register here: { show(), onEvent(ev) }, and `inner(id)` for a tab whose
// inner tabs read their own data (innerGo).
const TABS = {};
// Log's sections past the day (Work, Actions, Changes): the file that owns each one's data adds {sec, show, onEvent} here and paints its own container.
const LOG_PARTS = [];
// Whether Log shows the inner tab holding section `sec`: a Log part reads only then (dashboards
// rule 10), and an event for a hidden one marks it stale for when its inner tab opens.
const logShows = (sec) => st.tab === "log" && innerShown("log", homeOf("log", sec));

// The sessions the sidebar lists, read through query.js on every page (the sidebar always shows):
// the browser keeps them, so a page opened again lists them at once, and a `sessions` event or the
// `agents` cache landing (QUERY_READY) reads them again, one read out at a time.
const AGENTS = "/api/agents";
const takeAgents = (p) => { if (Array.isArray(p?.data)) st.agents = p.data; };
takeAgents(queryPeek(AGENTS));
const agentsQ = queryTab("agents", {
  shown: () => true,
  reads: () => [AGENTS],
  got: takeAgents,
  draw() {
    refreshWaiting();
    sst.render();
    if (st.tab === "home") renderHome();
    // A session coming or going changes which queue rows have an Open button.
    if (st.tab === "flow") qst.render();
    if (st.sel) {
      const a = st.agents.find((x) => x.target === st.sel.target);
      if (a) { st.sel = a; renderHead(); }
      else if (!st.sel.paneless) { $("d-dot").className = "dot"; $("d-name").textContent = st.sel.target + " (gone)"; }
    }
  },
});
// Resolves when the read has landed (a catch-up waits on it).
const refreshAgents = () => agentsQ.refresh();

// Approve a session's open plan dialog from a Waiting card or a Queue row: the action table's
// approve-plan on the shared action bar, which asks once. The bar is keyed by the session, so every
// surface that draws it (Home, the pinned card, a Queue item) shows the same confirm, run and result.
function approveButtons(a) {
  if (!a || !(a.actions || []).includes("approve-plan")) return "";
  return actBar(`approve:${a.target}`, ["approve-plan"], { target: a.target }, refreshAgents);
}

// The accounts a move can pick (hub-core session_actions::options).
st.accounts = [];
query("/api/session-options").then((o) => { st.accounts = o?.accounts || []; if (st.sel) renderActs(); }).catch((e) => console.warn(e));

// A fold opened on a phone stays open across redraws. Only then: a wide screen has them all open.
document.addEventListener("toggle", (e) => { if (e.target.matches?.("details.pfold") && isPhone()) PFOLD[e.target.dataset.pf] = e.target.open; }, true);
if (typeof matchMedia === "function") matchMedia(PHONE_WIDTH).addEventListener("change", pfoldFit);

// The open session's actions: its rows of hub-core's action table on the shared action bar
// (actbar.js), which asks as each row's confirm says and posts /api/action/<name> with only the
// params the row declares. The server lists the rows that apply now (a parked session offers
// only unpark); a nudge needs the shepherd's state row, and the command says so when there is none.
// Move is offered only when there is another account to move to. The buttons fold on a phone; an
// armed confirm or a result is drawn outside the fold, so a redraw never folds it away, and the bar
// draws through here (opts.draw) so a press or the rows' first read redraws the whole part.
function renderActs() {
  const a = st.sel, box = $("acts");
  if (!a) { box.hidden = true; return; }
  const key = `session:${a.target}`, others = st.accounts.filter((n) => n !== a.account);
  const names = (a.actions || []).filter((n) => n !== "move" || others.length).concat(a.parked ? [] : ["shepherd-say"]);
  const bar = actBar(key, names, { target: a.target }, refreshAgents, { pick: { account: others }, draw: renderActs });
  const shown = abInner(key) !== "", row = `<div class="actrow">${bar}</div>`;
  box.hidden = !shown;
  abKeep(() => { box.innerHTML = !shown ? "" : AB.armed[key] || AB.msg[key] ? row : pfold("acts", "Actions", row); });
}

function renderHead() {
  $("v-seg").hidden = $("d-dot").hidden = false;
  $("d-dot").className = "dot " + st.sel.status;
  $("d-name").textContent = `${st.sel.name || st.sel.target}  ${st.sel.summary?.text || ""}`;
  // A parked session has no claude to type into or screen to show: only its transcript.
  const noPane = !!(st.sel.parked || st.sel.paneless);
  $("compose").hidden = noPane;
  $("v-screen").disabled = noPane;
  // A fleet worker's transcript is on that machine: its screen is what this page can read. An
  // ended session's harness may keep no conversation (load marks it `noTalk`).
  $("v-transcript").disabled = !!(st.sel.host || st.sel.noTalk);
  $("v-transcript").title = st.sel.noTalk || "";
  renderActs();
  renderPin();
}

// A waiting session's open question, pinned under its conversation and answered in place: the
// same card Home draws (waiting.js sessionCard), less its Open button.
function renderPin() {
  const el = $("ask-pin"), a = st.sel;
  const on = !!(a && a.question && st.view === "transcript");
  el.hidden = !on;
  if (!on) { el.innerHTML = ""; return; }
  const key = a.target + "|" + a.question.kind + "|" + a.question.text;
  if (el.dataset.key === key) return; // a refresh must not take a half-typed reply
  el.dataset.key = key;
  el.innerHTML = sessionCard(a, true);
}
$("ask-pin").addEventListener("click", (e) => { const c = e.target.closest(".kb-card"); if (c) answerCard(c, e); });
$("ask-pin").addEventListener("keydown", (e) => answerOnEnter(e));

function select(a) {
  if (st.sel) markSeen(st.sel.session);
  st.sel = a; st.start = null; st.end = null; newer.at = null;
  markSeen(a.session);
  showView(a.host ? "screen" : "transcript");
  $("main").classList.add("open");
  $("err").textContent = "";
  renderHead(); renderFacts();
  $("scroll").innerHTML = "";
  load();
}

// No session open: the page is the inner tabs' strip and one group each, the table (sessions.js)
// and the folds under it, the runners (fleet.js), the shepherd (shepherd.js) and the lanes (lanes.js); TABS.sessions
// reads only the one shown. It draws only the empty boards: its one caller, TABS.sessions.show,
// then calls inner(), whose render of the shown inner tab fills its board.
function overview() {
  if (st.sel) markSeen(st.sel.session);
  st.sel = null; st.start = null; st.end = null; newer.at = null;
  $("d-dot").hidden = $("v-seg").hidden = true;
  $("acts").hidden = true;
  $("compose").hidden = true;
  renderPin();
  $("main").classList.remove("open");
  $("scroll").innerHTML = `<div id="sessions">${innerStrip("sessions")}${pageHead("", "Sessions")}` +
    innerWrap("sessions", "sessions", `<div id="ov-sessions"></div>`) +
    innerWrap("sessions", "fleet", `<div id="sec-fleet" data-tbl="${RUNNERS_PRE}"><div id="ov-runners"></div></div>`) +
    innerWrap("sessions", "shepherd", `<div id="sec-shepherd"><div id="ov-shepherd"></div></div>`) +
    innerWrap("sessions", "lanes", `<div id="sec-lanes"><div id="ov-lanes"></div></div>`) + `</div>`;
  renderFacts(); renderSide();
}

$("back").onclick = () => setTab("sessions", "");

// The conversation: #scroll holds the older sentinel and #convo (convo.js draws into it).
async function load() {
  if (st.view === "page") return loadPage();
  if (st.view === "screen") return loadScreen();
  const a = st.sel, still = () => st.sel === a && st.view === "transcript";
  let page;
  // One no machine kept answers once every machine has, which takes seconds.
  if (a.paneless) $("scroll").innerHTML = readPanel(null, "Reading the conversation.");
  try { page = await query(`/api/transcript?t=${encodeURIComponent(a.target)}`, { stale: 0 }); }
  catch (e) {
    if (!still()) return;
    // An ended session nobody kept the words of is no fault: its Details are what there is to read.
    if (a.paneless && e.status === 404) { a.noTalk = e.message; renderHead(); return setView("page"); }
    $("scroll").innerHTML = errPanel(e.message, { card: true });
    return;
  }
  if (!still()) return;
  st.start = page.start; st.end = page.end; newer.at = null;
  convoReset();
  $("scroll").innerHTML = olderHtml() + `<div id="convo">${convoHtml(page.events)}</div><div id="newer-err"></div>`;
  // The newest step group is what the agent is doing now, so it starts open.
  const groups = $("convo").querySelectorAll("details.steps"), last = groups[groups.length - 1];
  if (last && last === $("convo").lastElementChild) last.open = true;
  watchOlder();
  toBottom($("scroll"));
  jumpShow(false);
}

// The top of the conversation: a sentinel that reads the page before when it scrolls into
// view, and is a button too, for a retry after a failed read.
const olderHtml = () => st.start > 0 ? '<button class="btn older" id="older">Older</button>' : "";

const olderSeen = typeof IntersectionObserver === "undefined" ? null
  : new IntersectionObserver((es) => { if (es.some((x) => x.isIntersecting)) loadOlder(); }, { root: $("scroll"), rootMargin: "600px 0px 0px 0px" });
function watchOlder() {
  if (!olderSeen) return;
  olderSeen.disconnect();
  const b = $("older");
  if (b) olderSeen.observe(b);
}

// The disabled button is the guard: one read of older events at a time.
async function loadOlder() {
  const a = st.sel, s = $("scroll"), btn = $("older");
  if (!a || !btn || st.view !== "transcript" || btn.disabled) return;
  let page;
  btn.disabled = true; btn.textContent = "Reading older";
  try { page = await query(`/api/transcript?t=${encodeURIComponent(a.target)}&before=${st.start}`, { stale: 0 }); }
  catch (err) { btn.disabled = false; btn.textContent = `Older (${err.message}), tap to retry`; return; }
  if (st.sel !== a || st.view !== "transcript") return;
  const prevH = s.scrollHeight;
  st.start = page.start;
  $("convo").insertAdjacentHTML("afterbegin", convoHtml(page.events));
  if (st.start > 0) { btn.disabled = false; btn.textContent = "Older"; } else btn.remove();
  s.scrollTop += s.scrollHeight - prevH; // keep the reader where they were
  watchOlder();
}

$("scroll").addEventListener("click", (e) => {
  if (!st.sel || st.view !== "transcript") return;
  if (e.target.id === "older") { loadOlder(); return; }
  const step = e.target.closest("[data-step]");
  if (step) convoStep(step);
});

// "Jump to latest": shown while the reader is above the bottom and something new arrived.
// It floats just above the bottom of the conversation, whatever the pin and composer take.
function jumpShow(on) {
  const j = $("jump");
  j.hidden = !on;
  if (on) j.style.bottom = `${$("detail").getBoundingClientRect().bottom - $("scroll").getBoundingClientRect().bottom + 12}px`;
}
$("jump").onclick = () => { toBottom($("scroll")); jumpShow(false); };
$("scroll").addEventListener("scroll", () => { if (!$("jump").hidden && atBottom($("scroll"))) jumpShow(false); }, { passive: true });

// The events after the last one drawn, appended as each read lands: query.js's read under its own
// key (`#newer`, so the whole page's and an older page's reads never take it), from `newer.at`. An
// event moves `at` to the end drawn and marks the key stale. query.js shares a read out, and a mark
// while one is out reads once more after it lands (from the end that read brought), so a storm of
// writes costs one trailing read and the last write is never missed; a read that lands unmarked
// clears `at`, so no later mark or show reads an old end. A failed read says so under the conversation until the next one lands. The
// transcript stays in memory only.
const newer = { at: null, rev: 0 };
const newerPath = () => (st.sel && st.view === "transcript" && newer.at !== null ? `/api/transcript?t=${encodeURIComponent(st.sel.target)}&after=${newer.at}#newer` : null);
const newerQ = queryTab("transcript", {
  shown: () => !!newerPath() && !!$("convo"),
  reads: () => [newerPath()],
  keep: false,
  got(p, path) {
    if (!path || p.path !== path || p.data === undefined || p.rev === newer.rev) return;
    newer.rev = p.rev;
    const page = p.data;
    if (page.start !== st.end) { load(); return; } // fell too far behind: server sent the newest page
    const stick = atBottom($("scroll"));
    st.end = page.end;
    newer.at = p.stale ? st.end : null; // marked while out: read on from the new end; else nothing left to read
    const box = $("newer-err"); if (box) box.innerHTML = ""; // a read landed: no error to show
    if (page.events.length) {
      convoAppend($("convo"), page.events);
      if (stick) toBottom($("scroll")); else jumpShow(true);
    }
  },
  draw() {
    const path = newerPath(), p = path && queryPeek(path), box = $("newer-err");
    if (box) box.innerHTML = p && p.err && p.errPath === path ? errPanel(`Newer events ${NOT_READ}: ${p.err}`) : "";
  },
});
function loadNewer() {
  if (!st.sel || st.view !== "transcript" || st.end === null || !$("convo")) return Promise.resolve();
  newer.at = st.end;
  queryStale(newerPath());
  return newerQ.read();
}

// The open session's screen, whole each read: query.js shares a read out and reads once more after
// it when a `sessions` event marked it stale meanwhile. A failed read shows above the last screen.
const screenPath = () => (st.sel && st.view === "screen" ? `/api/screen?t=${encodeURIComponent(st.sel.target)}` : null);
const screenQ = queryTab("screen", {
  shown: () => !!screenPath(),
  reads: () => [screenPath()],
  keep: false,
  draw() {
    const path = screenPath(), p = path && queryPeek(path);
    if (!p || (p.path !== path && p.errPath !== path)) return;
    const text = p.path === path && p.data !== undefined ? `<pre id="screen">${esc(String(p.data).replace(/\s+$/, ""))}</pre>` : "";
    $("scroll").innerHTML = (p.err ? errPanel(p.err, { card: true }) : "") + text;
    toBottom($("scroll"));
  },
});
const loadScreen = () => screenQ.refresh();

function showView(v) {
  st.view = v;
  jumpShow(false);
  for (const n of ["page", "transcript", "screen"]) $("v-" + n).classList.toggle("on", v === n);
}
function setView(v) {
  showView(v);
  if (st.sel) { renderFacts(); renderPin(); load(); }
}
$("v-page").onclick = () => setView("page");
$("v-transcript").onclick = () => setView("transcript");
$("v-screen").onclick = () => setView("screen");

$("keys").innerHTML = KEYS.map(([label, key]) => `<button data-k="${key}">${label}</button>`).join("");
$("keys").addEventListener("click", async (e) => {
  const k = e.target.dataset && e.target.dataset.k;
  if (!k || !st.sel) return;
  try { await mutate({ route: "/api/send", params: { t: st.sel.target, key: k }, repeat: true, throws: true }); $("err").textContent = ""; if (st.view === "screen") loadScreen(); }
  catch (err) { $("err").textContent = err.message; }
});

async function sendText() {
  const text = $("text").value;
  if (!text.trim() || !st.sel) return;
  $("send").disabled = true;
  try { await mutate({ route: "/api/send", params: { t: st.sel.target, text }, throws: true }); $("text").value = ""; $("err").textContent = ""; }
  catch (err) { $("err").textContent = err.message; }
  $("send").disabled = false;
}
$("send").onclick = sendText;
$("text").addEventListener("keydown", (e) => { if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) { e.preventDefault(); sendText(); } });

// hub_core::layout's tabs, in its order (its `web_tabs()`), written here by agent-web's
// the_mirrored_declarations test (`AGENT_WEB_REGEN=1`), which fails when this drifts. RETIRED_TABS is layout::RETIRED: an old `#name` still lands.
const TAB_NAMES = ["kblab", "home", "daily", "reports", "projects", "tasks", "agents", "flow", "sessions", "log", "costs", "scorecard", "settings", "ops", "alerts", "infra", "releases", "schedules"];
const TAB_SITE = { "kblab": "kblab", "home": "work", "daily": "work", "reports": "work", "projects": "work", "tasks": "work", "agents": "agents", "flow": "agents", "sessions": "agents", "log": "agents", "costs": "agents", "scorecard": "agents", "settings": "agents", "ops": "ops", "alerts": "ops", "infra": "ops", "releases": "ops", "schedules": "ops" };
const RETIRED_TABS = { "waiting": "home", "asks": "home", "numbers": "home", "watch": "sessions", "shepherd": "sessions", "fleet": "sessions", "queue": "flow", "jobs": "infra", "ci": "infra", "machines": "infra", "today": "log", "history": "log", "actions": "log", "outbox": "daily", "focus": "daily", "board": "tasks", "stack": "flow" };
// layout::MOVED: a section that left its tab (`#fleet/tokens`) opens on its new tab at that section,
// and a third field is the view it opens with (`#infra/cloud` is Machines under its cloud chip).
const MOVED = {
  "projects/all": ["tasks", "table"],
  "projects/board": ["tasks", "table"],
  "today/": ["log", "day"],
  "fleet/accounts": ["costs", "burn"],
  "fleet/tokens": ["costs", "tokens"],
  "fleet/langfuse": ["costs", "langfuse"],
  "fleet/workers": ["sessions", "fleet"],
  "infra/health": ["alerts", "health"],
  "infra/red": ["alerts", "firing"],
  "infra/fixes": ["alerts", "fixes"],
  "infra/reds": ["alerts", "fixes"],
  "infra/governor": ["infra", "machines"],
  "infra/cloud": ["infra", "machines", "ms=cloud"],
  "releases/builds": ["infra", "runs"],
  "releases/tests": ["infra", "tests"],
  "releases/runs": ["infra", "runs", "bq=release:*"],
  "costs/models/sections": ["costs", "sections"],
  "costs/models": ["costs", "tokens"],
  "costs/pace": ["settings", "settings"],
  "settings/settings-intake": ["flow", "gates"],
  "settings/set-intake": ["flow", "gates"],
  "settings/intake": ["flow", "gates"],
  "settings/settings-projects": ["flow", "controls"],
  "settings/set-projects": ["flow", "controls"],
  "settings/projects": ["flow", "controls"],
  "settings/settings-dispatch": ["flow", "controls"],
  "settings/settings-classes": ["flow", "controls"],
  "settings/settings-kinds": ["flow", "controls"],
  "settings/settings-apps": ["releases", "flags"],
  "settings/settings-kpi": ["kblab", "agents"],
  "settings/bars": ["kblab", "agents"],
  "settings/watches": ["alerts", "watches"],
  "settings/settings-watches": ["alerts", "watches"],
  "home/running": ["flow", "state", "s=running"],
  "queue/table": ["flow", "state"],
  "queue/waiting": ["home", "needs"],
  "queue/review": ["flow", "state", "s=on%20a%20PR"],
  "queue/queued": ["flow", "state", "s=ready"],
  "queue/done": ["log", "work"],
  "flow/needs": ["home", "needs"],
  "flow/stuck": ["flow", "state", "s=stuck"],
  "flow/running": ["flow", "state", "s=running"],
  "flow/pr": ["flow", "state", "s=on%20a%20PR"],
  "flow/next": ["flow", "state", "s=ready"],
  "home/vitals": ["kblab", "agents"],
  "kblab/vitals": ["kblab", "agents"],
  "agents/vitals": ["kblab", "agents"],
  "agents/": ["kblab", "agents"],
  "ops/": ["kblab", "ops"],
  "settings/apps": ["releases", "flags"],
  "settings/set-apps": ["releases", "flags"],
  "daily/outbox-intake": ["flow", "inbox"],
  "log/rundowns": ["reports", "rundowns"],
  "log/intake": ["flow", "intake"],
  "log/judges": ["sessions", "fleet"],
  "log/verdicts": ["sessions", "fleet"],
  "log/ranked": ["log", "day"],
};
// hub_core::layout's inner tabs: a strip of sub-views inside one tab, each a group of its sections.
// assets.rs `inner_tabs_are_the_layout` fails when this line drifts.
const INNER_TABS = {"reports":{"tabs":[["today","Today",["reports"]],["archive","Archive",["archive"]],["rundowns","Rundowns",["rundowns"]]]},"log":{"tabs":[["work","Work",["work"]],["day","Day",["day","history"]],["actions","Actions",["actions"]],["changes","Changes",["changes"]]]},"flow":{"tabs":[["work","Work",["flow","state","inbox","candidates","gates","intake","controls"]],["stats","Stats",["stats"]]]},"sessions":{"tabs":[["sessions","Sessions",["sessions","detail"]],["runners","Runners",["fleet"]],["shepherd","Shepherd",["shepherd"]],["lanes","Lanes",["lanes"]]]},"projects":{"tabs":[["list","Projects",["cards"]],["sprints","Sprints",["sprints"]],["deliverables","Deliverables",["deliverables"]],["ladder","Ladder",["stages","requirements","coverage"]]]},"releases":{"tabs":[["apps","Apps",["table","detail"]],["flow","Timeline",["swimlanes"]],["flags","Flags",["flags"]]]},"alerts":{"tabs":[["firing","Firing",["health","firing"]],["fixes","Fixes",["fixes"]],["watches","Watches",["watches"]],["history","History",["history"]]]},"infra":{"tabs":[["machines","Machines",["machines","pools"]],["runners","CI runners",["ci","waiting","local"]],["runs","Runs",["runs"]],["pipelines","Pipelines",["pipelines"]],["tests","Tests",["tests","quarantine"]],["jobs","Jobs",["jobs"]],["providers","Providers",["providers"]]]},"costs":{"tabs":[["spend","Spend",["totals","sessions","spend","table","sections"]],["limits","Limits",["burn","consumers","cpu"]],["tokens","Tokens",["tokens","langfuse"]],["budget","Budget",["budget"]]]},"settings":{"tabs":[["fleet","Fleet",["settings"]],["switches","Switches",["switches"]]]}};
// hub_core::layout::PROJECT_PAGE: an opened project's inner tabs (`#projects/<profile>/<name>/<id>`),
// Overview first. assets.rs `project_page_is_the_layout` fails when this line drifts.
const PROJECT_PAGE = [["overview","Overview",["p-needs","p-flight","p-systems"]],["sprint","Sprint",["p-sprint","p-sprint-past","p-sprint-across"]],["rows","Board",["p-rows"]],["deliverables","Deliverables",["p-build"]],["releases","Releases",["p-versions","p-apps","p-legacy"]],["changelog","Changelog",["p-changelog"]],["stage","Stage",["p-stage"]],["activity","Activity",["p-shipped","p-timeline","p-note"]],["knowledge","Knowledge",["p-space-head","p-space-docs","p-space-repo","p-space-adrs","p-space-plans","p-space-lessons","p-space-sessions","p-space-outcomes","p-space-notes","p-space-work"]],["departments","Departments",["p-departments"]]];
// hub_core::layout::PROJECT_DEPTS and PROJECT_RETIRED: the chips of the Departments tab, and an old inner id
// (a retired department tab lands on `departments/<dept>`) on its new one.
// assets.rs `project_page_is_the_layout` fails when these lines drift.
const PROJECT_DEPTS = [["product","Product",["p-product-needs","p-product-numbers","p-product-pipes"]],["engineering","Engineering",["p-engineering-needs","p-engineering-numbers","p-engineering-pipes"]],["ops","Ops",["p-ops-needs","p-ops-numbers","p-ops-pipes"]],["design","Design",["p-design-needs","p-design-numbers","p-design-pipes"]],["analytics","Analytics",["p-analytics-needs","p-analytics-numbers","p-analytics-pipes"]],["marketing","Marketing",["p-marketing-needs","p-marketing-outbound","p-marketing-numbers","p-marketing-pipes"]],["legal","Legal",["p-legal-needs","p-legal-checks","p-legal-numbers","p-legal-pipes"]],["support","Support",["p-support-needs","p-support-numbers","p-support-pipes"]],["money","Money",["p-money-needs","p-money-numbers","p-money-pipes"]]];
const PROJECT_RETIRED = {"analytics":"departments/analytics","build":"deliverables","design":"departments/design","engineering":"departments/engineering","legal":"departments/legal","marketing":"departments/marketing","money":"departments/money","ops":"departments/ops","p-space-changelog":"changelog","past":"sprint","product":"departments/product","sprints":"sprint","support":"departments/support"};
// hub_core::links::PAGES and RETIRED_PAGES: a record's page inside an inner tab, by its
// `#tab/<word>/<id>` word (`ci` is a run page's old word), and the inner tab it opens on.
// assets.rs `entity_pages_are_the_links` fails when this line drifts.
const ENTITY_PAGES = {"sessions":{"runners":"runners","sessions":"sessions"},"infra":{"machines":"machines","pools":"machines","runs":"runs","jobs":"jobs","ci":"runs"},"releases":{"apps":"apps","versions":"apps"},"projects":{"rows":"list"}};
// hub_core::links::RETIRED_TAB_PAGES: a retired tab whose `#tab/<id>` was a record's page, as
// [tab, word] of that page now and the key prefix its table's view took there, so `#fleet/<runner>`
// is `#sessions/runners/<runner>` and `#fleet?s=failed` is `#sessions/runners?rs=failed`.
// assets.rs `retired_tab_pages_are_the_links` fails when this line drifts.
const RETIRED_TAB_PAGES = {"fleet":["sessions","runners","r"]};
// Open a session's page (hub_core::links Kind::Session, `#sessions/sessions/<id>`) from any tab.
function openSessionId(id) {
  setTab("sessions", "sessions", undefined, "sessions/" + id);
}
// The id of the `word` page the URL has open on `tab` (`#infra/machines/<host>` -> the host), or "".
const pageId = (tab, word) => (st.tab === tab && st.page.startsWith(word + "/") ? st.page.slice(word.length + 1) : "");
// The inner tab a name opens: an inner id, or a section id (an old `#costs/burn` link) for the one
// holding it; a missing or unknown name opens the first. Null when the tab has none.
function innerOf(tab, name) {
  const g = INNER_TABS[tab];
  if (!g) return null;
  const n = String(name || "").trim().toLowerCase();
  return homeOf(tab, n) || g.tabs.find((t) => t[0] === n) || g.tabs[0];
}
// The inner tab holding a section id, if any; the one lookup every caller shares.
const homeOf = (tab, section) => (INNER_TABS[tab] ? INNER_TABS[tab].tabs.find((t) => t[2].includes(section)) : undefined);
// The inner tab each tab last showed, so a tab button brings it back as it was.
const lastInner = {};
// A tab whose arg also names a record (`#projects/<profile>/<name>`, `#reports/<id or date>`,
// `#flow/<slug>`) keeps an arg that is not one of its inner tabs: projects.js draws the record's
// page under its first inner tab, reports.js opens the report or the day, queue.js the item.
const RECORD_ARGS = ["projects", "reports", "flow"];
// A record page an older link named with no word (`#sessions/<id>`, before a session's page sat
// under `sessions/` so an id named like an inner tab still opens): any other arg is its id.
const BARE_PAGES = { sessions: "sessions" };
// A route's inner tab: `#costs/tokens` keeps its arg; a section (an old link, or a moved one) becomes
// its inner tab's arg with the section left to scroll to; anything else is the first inner tab.
function innerRoute(r) {
  const g = INNER_TABS[r.tab];
  if (!g) return r;
  // A record's page (`#infra/machines/<host>`) opens its inner tab and keeps `word/id` as `page`.
  const at = (r.arg || "").indexOf("/");
  const word = at < 0 ? "" : r.arg.slice(0, at).toLowerCase();
  const pages = Object.hasOwn(ENTITY_PAGES, r.tab) ? ENTITY_PAGES[r.tab] : {};
  const inner = Object.hasOwn(pages, word) ? pages[word] : undefined;
  if (inner && r.arg.slice(at + 1)) return { ...r, arg: inner, page: word + "/" + r.arg.slice(at + 1) };
  const want = (r.section || r.arg || "").toLowerCase();
  const hit = homeOf(r.tab, want);
  if (hit) return { ...r, arg: hit[0], section: r.section || (hit[0] === want ? undefined : want) };
  if (g.tabs.some((t) => t[0] === want)) return { ...r, arg: want };
  const bare = Object.hasOwn(BARE_PAGES, r.tab) && r.arg ? BARE_PAGES[r.tab] : "";
  if (bare) return { ...r, arg: pages[bare], page: bare + "/" + r.arg };
  return { ...r, arg: RECORD_ARGS.includes(r.tab) ? r.arg : "" };
}
// The host's site (the page's `kb-site` meta, assets.rs `index_for`): `site` is its id, `origins`
// every site's origin. None when there is no site list, and every tab then shows on this host.
const SITE = (() => {
  try { return JSON.parse(document.querySelector('meta[name="kb-site"]')?.content || "null"); } catch (e) { return null; }
})();
// A write is accepted only from the origin the server builds for this host (hosts.rs `same_origin`).
// A page opened at another address (a LAN IP, an http URL, a frame under another host such as a
// Home Assistant panel) reads fine and then answers 403 to every save and action, so it says so
// at the top before the first click, with the address that works.
(() => {
  const from = SITE && SITE.origins && SITE.origins[SITE.site], el = document.getElementById("write-off");
  if (!from || !el || from === location.origin) return;
  el.innerHTML = `Saves and actions from ${esc(location.origin)} are refused. Open <a href="${esc(from + "/" + location.hash)}">${esc(from)}</a> to change anything.`;
  el.hidden = false;
})();
// The site's name as the server wrote it in <title> (assets.rs `page`), read before setTab
// prefixes the open tab's.
const SITE_NAME = (document.title || "").trim();
// The tab a bare address opens: the first of this site's tabs.
const SITE_HOME = { "kblab": "kblab", "work": "home", "agents": "agents", "ops": "ops" };
const HOME_TAB = (SITE && SITE_HOME[SITE.site]) || TAB_NAMES[0];
const tabOf = (name) => (TAB_NAMES.includes(name) ? name : RETIRED_TABS[name] || HOME_TAB);
// Another site's tab goes to the host that has it, the address as typed (that host's own router
// resolves a retired name or a moved section). Returns false when this host serves the tab, or the
// other site's origin is unknown, so a tab never has nowhere to open. A tab whose origin is this
// page's own is served here too: leaving for it would reload this page forever (ar-7550).
function leaveFor(tab, replace, hash = location.hash) {
  const to = SITE && SITE.origins && SITE.origins[TAB_SITE[tab]];
  if (!to || TAB_SITE[tab] === SITE.site || to === location.origin) return false;
  const url = to + "/" + hash;
  if (replace) location.replace(url); else location.assign(url);
  return true;
}
// The open tab's section anchors. Ids repeat across boards (Queue and Costs both have
// sec-table) and a hidden board keeps its HTML, so a lookup stays on the board that shows.
const tabAnchors = () => [...($(st.tab)?.querySelectorAll('[id^="sec-"]') || [])];
// A retired name that is now a section of its tab (`#jobs` is Infra's Jobs section) scrolls
// there once that section has drawn (hub_core::layout::section). Each board calls this after
// it paints; the first paint that has the section clears it. A section that paints later above
// it (Infra CI's runs above Tests, each from its own read) pushes it down, so until the reader
// touches the page, a paint that moved the anchor puts it back on top. Any input ends that
// hold: a reader who opened a fold or scrolled is never pulled back.
let seekHeld = null;
for (const ev of ["pointerdown", "wheel", "keydown", "touchstart"]) document.addEventListener(ev, () => { seekHeld = null; }, { capture: true, passive: true });
const anchorAt = (e) => e.getBoundingClientRect?.().top;
function seekTo(board, e) {
  seekHeld = null;
  if (!e.scrollIntoView) return;
  e.scrollIntoView({ block: "start" });
  if (board) seekHeld = { board, id: e.id, top: board.scrollTop, at: anchorAt(e) };
}
function seekSection() {
  // A section on another inner tab switches to it first, so the anchor is on screen.
  const home = st.section && homeOf(st.tab, st.section);
  if (home && home[0] !== innerOf(st.tab, st.arg)[0]) innerGo(st.tab, home[0]);
  const board = $(st.tab);
  const e = st.section && tabAnchors().find((x) => x.id === "sec-" + st.section);
  if (!e) {
    // A section still to paint is the new target: the old hold ends.
    const h = !st.section && seekHeld;
    const a = h && h.board === board && board.scrollTop === h.top && tabAnchors().find((x) => x.id === h.id);
    if (!a) seekHeld = null;
    else if (Math.abs(anchorAt(a) - h.at) > 1) seekTo(board, a);
    return;
  }
  st.section = null;
  // A section in a hidden pane of a record's page (a project's Stage) shows that pane first.
  const pin = e.closest?.("[data-pin][hidden]");
  if (pin && TABS[st.tab] && TABS[st.tab].pin) TABS[st.tab].pin(pin.dataset.pin);
  // A section inside a fold (an Alerts section, a Timeline) opens the fold it sits in.
  const fold = e.tagName === "DETAILS" ? e : e.closest?.("details");
  if (fold) fold.open = true;
  seekTo(board, e);
}
// A URL fragment is `#tab` or `#tab/arg`: the arg is the note a Daily link opens
// (`#daily/status/inbox`) or the project a `#p:` link opens (`#projects/notes-cockpit`).
// The retired `#outbox` is Daily's outbox (`#daily/outbox`); `#focus/<note>` is `#daily/<note>`.
// After a `?` is the tab's own view state, so a view can be linked (`#sessions/runners?rs=failed`).
// The link's own query, then each `key=value` of the moved name's view whose key it lacks.
function movedQuery(query, view = "") {
  const has = new URLSearchParams(query);
  const add = view.split("&").filter((kv) => kv && !has.has(kv.split("=")[0]));
  return [query, ...add].filter(Boolean).join("&");
}
function route(hash) {
  const [h, q = ""] = String(hash || "").replace(/^#/, "").split(/\?(.*)/s);
  let query = q;
  const at = h.indexOf("/");
  const name = at < 0 ? h : h.slice(0, at);
  let arg = at < 0 ? "" : h.slice(at + 1);
  try { arg = decodeURIComponent(arg); } catch (e) { /* keep it as typed */ }
  if (name === "outbox" && !arg) arg = "outbox";
  // A section that left its tab keeps the query as written: it is that section's view, not the
  // retired tab's table (`#fleet/tokens?q=x` is Costs' q). Its chip or search is added under any
  // key the link does not set (`#flow/pr?q=x` is on a PR, searched).
  // A row's page (hub_core::links Kind::Row, `#projects/rows/<id>`) is the Tasks table searched to
  // that id until task.js draws the page (plan why-cant-i-cliiick-lucky-kurzweil P2 drops this).
  const row = name === "projects" && /^rows\/./i.test(arg) ? arg.slice(5) : "";
  if (row) return { name, tab: "tasks", arg: "", query: movedQuery(query, "q=id:=" + encodeURIComponent(row)), section: "table" };
  const moved = !arg && TAB_NAMES.includes(name) ? null : MOVED[name + "/" + arg.toLowerCase()];
  if (moved) return innerRoute({ name, tab: moved[0], arg: "", query: movedQuery(query, moved[2]), section: moved[1] });
  const old = Object.hasOwn(RETIRED_TAB_PAGES, name) ? RETIRED_TAB_PAGES[name] : null;
  if (old && query) {
    // The retired tab's table keeps its view under the prefix it has on its new tab.
    const p = new URLSearchParams(query);
    for (const k of TBL_KEYS) if (p.has(k)) { p.set(old[2] + k, p.get(k)); p.delete(k); }
    query = p.toString();
  }
  if (old && arg) return innerRoute({ name, tab: old[0], arg: old[1] + "/" + arg, query });
  // A retired tab that became a section (`#ci`, layout::section) opens the inner tab holding it.
  const tab = tabOf(name);
  if (tab !== name && !arg && homeOf(tab, name)) return innerRoute({ name, tab, arg: "", query, section: name });
  // A bare `#log` link carrying Actions' view (`#log?q=actor:shepherd&hours=72`, from before the
  // strip) opens Actions: its keys are the table's plain ones and `hours`, Work's are w-prefixed.
  if (tab === "log" && !arg && query && [...TBL_KEYS, "hours"].some((k) => new URLSearchParams(query).get(k))) return innerRoute({ name, tab, arg: "actions", query });
  return innerRoute({ name, tab, arg, query });
}
// Show inner tab `id` of `tab` in place: the URL follows (no history entry, like a tab button),
// the groups' visibility and the strip's marks flip without a repaint. A tab whose inner tabs
// each read their own data (Projects) is told, through its `inner`, which one now shows.
function innerGo(tab, id) {
  const page = st.page;
  st.arg = lastInner[tab] = id;
  st.page = "";
  showUrl();
  if (st.tab === tab) tabHit(tab, id);
  // Leaving a record's page (`#infra/ci/<run>`) shows the inner tab's own sections again.
  if (page && st.tab === tab && TABS[tab]) TABS[tab].show();
  const board = $(tab);
  if (!board) return;
  board.querySelectorAll("[data-in]").forEach((e) => { e.hidden = e.dataset.in !== id; });
  stripMark(board, "itab", id);
  // A tab that reads per inner tab (Log) reads the one now shown.
  if (st.tab === tab && TABS[tab] && TABS[tab].inner) TABS[tab].inner(id);
}
// The strip: one button per inner tab, the open one marked, a count pill beside one whose
// sections need a look (`flagged`: section ids, or `counts` by inner id) and only above zero;
// `tones` by inner id makes a pill red (`bad`), amber otherwise.
const innerStrip = (tab, flagged, counts, tones) => stripHtml(INNER_TABS[tab].tabs, innerOf(tab, st.arg)[0], "itab", flagged, counts, tones);
// A strip's html: `tabs` are [id, title, sections] (an INNER_TABS or PROJECT_PAGE list), `on` the
// open id, `attr` the data- key its buttons carry (itab, or ptab on a project's page, pdept for
// its department chips). A count comes from `flagged` (section ids) or from `counts` by id, and
// shows only above zero, in the tone `tones` gives its id (warn without one), and its button's
// title says what it counts.
function stripHtml(tabs, on, attr, flagged, counts, tones) {
  return `<div class="seg fseg istrip kb-scroll" role="tablist">` + tabs.map(([id, title, secs]) => {
    const n = (counts && counts[id]) || secs.filter((s) => (flagged || []).includes(s)).length;
    const tone = (tones && tones[id]) === "bad" ? "bad" : "warn";
    return `<button role="tab" data-${attr}="${id}" class="${id === on ? "on" : ""}" aria-selected="${id === on}" tabindex="${id === on ? 0 : -1}"${n ? ` title="${n} ${n === 1 ? "needs" : "need"} a look"` : ""}>${title}${n ? ` <span class="pill ${tone}">${n}</span>` : ""}</button>`;
  }).join("") + `</div>`;
}
// Mark strip button `id` open among the `attr` buttons inside `root`, for a strip that flips in place.
function stripMark(root, attr, id) {
  root.querySelectorAll(`[data-${attr}]`).forEach((b) => {
    const on = b.dataset[attr] === id;
    b.classList.toggle("on", on);
    b.setAttribute("aria-selected", on ? "true" : "false");
    b.tabIndex = on ? 0 : -1;
  });
}
// A section's html in its inner tab's group, hidden while another inner tab is open; a tab with
// no strip leaves it as it is.
function innerWrap(tab, section, html) {
  const home = homeOf(tab, section);
  if (!home || !html) return html;
  return `<div data-in="${home[0]}"${innerShown(tab, home) ? "" : " hidden"}>${html}</div>`;
}
// Whether inner tab `home` (a homeOf entry) of `tab` is the one open.
const innerShown = (tab, home) => home[0] === innerOf(tab, st.arg)[0];
// innerWrap for an element the page keeps rather than draws (Infra's #jobs, which jobs.js paints
// on its own timer): it joins its section's group, hidden while another inner tab is open.
function innerHide(tab, section, el) {
  const home = homeOf(tab, section);
  if (!home || !el) return;
  el.dataset.in = home[0];
  el.hidden = !innerShown(tab, home);
}
// A strip's click, and the ARIA tabs keys: Left and Right move between tabs, Home and End go to
// the ends. A project page's strips (data-ptab, and data-pdept for its department chips) are the same keys; its click is projects.js's.
document.addEventListener("click", (e) => {
  const b = e.target.closest && e.target.closest("[data-itab]");
  if (b) innerGo(st.tab, b.dataset.itab);
});
document.addEventListener("keydown", (e) => {
  const b = e.target.closest && e.target.closest("[data-itab],[data-ptab],[data-pdept]");
  if (!b) return;
  const attr = b.dataset.itab ? "itab" : b.dataset.ptab ? "ptab" : "pdept";
  const all = [...b.parentNode.querySelectorAll(`[data-${attr}]`)], i = all.indexOf(b);
  const to = { ArrowRight: (i + 1) % all.length, ArrowLeft: (i + all.length - 1) % all.length, Home: 0, End: all.length - 1 }[e.key];
  if (to === undefined) return;
  e.preventDefault();
  all[to].click();
  all[to].focus();
});
// Show tab t; arg is what it opens (blank for its front), query its view state, which a tab
// button leaves as it was. A tab button replaces the URL, so tab hopping makes no history; an
// in-app link (`href="#daily/status/inbox"`) pushes one, so Back returns. page is the record an
// inner tab opens on (innerRoute's `machines/<host>`), blank for none.
function setTab(t, arg, query, page) {
  st.tab = t;
  st.page = page || "";
  // A tab button (no arg) brings back the inner tab that tab last showed.
  st.arg = arg || (arg === undefined && lastInner[t]) || "";
  // A record open on it (a session's id) brings back the inner tab holding it.
  if (INNER_TABS[t]) lastInner[t] = !st.arg || INNER_TABS[t].tabs.some((x) => x[0] === st.arg) ? st.arg : innerOf(t, st.arg)[0];
  st.views[t] = query ?? st.views[t] ?? "";
  // A button or link that opens another site's tab without a hash change goes to that host.
  if (leaveFor(t, false, urlFrag())) return;
  // The open tab carries aria-current; web-kit's <kb-shell> marks it and names it on the bar.
  for (const n of TAB_NAMES) {
    if (t === n) $("tab-" + n).setAttribute("aria-current", "page");
    else $("tab-" + n).removeAttribute("aria-current");
    if (n !== "sessions") $(n).hidden = t !== n;
  }
  // The browser tab reads "<Tab> - <Site>": the button's name as <kb-shell> reads it. A blank
  // part is left out, so an empty site title never leaves a dangling " - ".
  const b = $("tab-" + t), name = b && (b.dataset.title || b.firstChild?.textContent || "").trim();
  document.title = [name, SITE_NAME].filter(Boolean).join(" - ");
  $("detail").hidden = t !== "sessions";
  abPrune();
  drawnReset();
  if (TABS[t]) TABS[t].show();
  drawnCheck();
  showUrl();
  tabHit(t, INNER_TABS[t] ? innerOf(t, st.arg)[0] : "");
}
// Counts each tab or inner tab shown (countOpen, ui.js), not again for a view change on the one
// already open.
let lastHit = "";
function tabHit(tab, inner) {
  if (tab + "/" + inner === lastHit) return;
  lastHit = tab + "/" + inner;
  countOpen(tab, inner);
}
function urlFrag() {
  const t = st.tab, q = st.views[t];
  // A page's id is one segment whatever it holds: `#infra/machines/<id>`.
  const at = st.page ? st.page.indexOf("/") : -1;
  const segs = st.page ? [st.page.slice(0, at), st.page.slice(at + 1)] : st.arg ? st.arg.split("/") : [];
  return (segs.length ? "#" + t + "/" + segs.map(encodeURIComponent).join("/") : "#" + t) + (q ? "?" + q : "");
}
function showUrl() {
  const t = st.tab, q = st.views[t];
  try { history.replaceState(null, "", t === HOME_TAB && !st.arg && !q ? location.pathname : urlFrag()); } catch (e) { /* not fatal */ }
}
// The open tab's view state changed: the URL follows it without a history entry.
function setQuery(q) {
  st.views[st.tab] = q;
  showUrl();
}
for (const n of TAB_NAMES) $("tab-" + n).onclick = () => setTab(n);

// The live line beside the dot, the worst of: the event stream is down (since when, and a Retry),
// the page is catching up after a drop or a hidden spell, or the server could not watch some
// paths (the user's inotify limit, usually; it retries). Nothing to say hides it. `lost` is why the
// last frame was not read, said while the page catches up from it.
const conn = { open: false, down: 0, catching: false, retrying: false, off: [], html: "", lost: "" };
function showConn() {
  const off = conn.off, el = $("live-off");
  $("conn").classList.toggle("live", conn.open && !conn.down);
  $("conn").classList.toggle("off", !conn.down && off.length > 0);
  $("conn").title = conn.down ? "live updates down" : off.length ? "live updates off for " + off.join(", ") : "live updates";
  el.className = "cchip live-off" + (conn.down || (!conn.catching && off.length) ? " warn" : "");
  el.hidden = !conn.down && !conn.catching && !off.length;
  el.title = conn.down ? "" : off.join("\n");
  const html = conn.down ? `offline since ${clock(conn.down)} <button class="btn sm" id="live-retry"${conn.retrying ? " disabled>Retrying" : ">Retry"}</button>`
    : conn.catching ? (conn.lost ? `update not read (${esc(conn.lost)}), catching up` : "catching up")
    : off.length ? "live updates off, reload to refresh" : "";
  // Only a change redraws, so an event landing mid-click never swaps the Retry button out.
  if (html !== conn.html) el.innerHTML = conn.html = html;
}
function showLive(ev) {
  conn.off = ev.off || [];
  showConn();
}
// Says "catching up" until `read`, the catch-up's sessions read, lands.
function catchUp(read) {
  conn.catching = true;
  showConn();
  Promise.resolve(read).then(() => { conn.catching = false; conn.lost = ""; showConn(); });
}

// Returns the sessions read the event started, if any, which a catch-up waits on.
function dispatch(ev) {
  // A server cache landed a refresh behind the answer it gave (cache.rs): the reads made from it
  // are stale (query.js QUERY_READY), and a shown one reads again and gets the fresh answer from
  // memory (the sidebar's /api/agents too).
  if (ev.kind === "ready") {
    queryReady(ev.of);
    if (ev.of === "project-page") pPageReady();
    return null;
  }
  let read = null;
  if (ev.kind === "sessions" || ev.kind === "resync") {
    read = refreshAgents();
    // A resync reads the screen once, below with the transcript.
    if (ev.kind === "sessions" && st.view === "screen") loadScreen();
  }
  if (["asks", "resync", "queue", "watch"].includes(ev.kind)) refreshWaiting();
  if (ev.kind === "transcript") noteWrite(ev.session);
  // Back from a hidden tab with a session in view: the human is looking at it again.
  if (ev.kind === "resync" && st.sel && viewing(st.sel.session)) markSeen(st.sel.session);
  if ((ev.kind === "transcript" && st.sel && ev.session === st.sel.session) || ev.kind === "resync") {
    if (st.view === "screen") loadScreen(); else loadNewer();
  }
  for (const t of Object.values(TABS)) t.onEvent(ev);
  return read;
}

// A page in a background browser tab reads nothing: events (and timer ticks, query.js) that arrive
// while it is hidden only mark it behind, and coming back into view replays them as one resync.
// A dashboard left open all day then costs the server nothing until someone looks at it.
let behind = false;
document.addEventListener("visibilitychange", () => {
  if (document.hidden || !behind) return;
  behind = false;
  catchUp(dispatch({ kind: "resync" }));
});

// The stream: EventSource reconnects by itself after a drop, but not after the server answered an
// error (a proxy's 502), so the line's Retry opens a new one.
let es = null;
function connect() {
  if (es) es.close();
  es = new EventSource("/api/events");
  es.onopen = () => {
    const was = conn.down;
    Object.assign(conn, { open: true, down: 0, retrying: false });
    const read = refreshAgents();
    refreshWaiting();
    if (st.sel) load();
    // The action table (GET /api/action) is the server binary's own: it changes only with a new
    // one, which drops the stream, and no event names it. So a reopen after a drop reads it again.
    if (was) abRead();
    // An asks event sent while the stream was down is lost: the tabs that read asks read again.
    if (was) for (const t of Object.values(TABS)) t.onEvent({ kind: "asks" });
    if (was) catchUp(read); else showConn();
    drawnCheck();
  };
  es.onerror = () => { Object.assign(conn, { down: conn.down || Date.now(), retrying: false }); showConn(); };
  // A frame that does not parse is an event lost: the line says so and the page reads everything
  // again, as after a drop, rather than throw and miss it without a word.
  es.onmessage = (m) => {
    let ev;
    try { ev = JSON.parse(m.data); } catch (e) { ev = { lost: e.message }; }
    if (ev.kind === "live") { showLive(ev); return; }
    if (document.hidden) { behind = true; return; }
    // A frame that did not parse: say so, and read everything again in place of what it carried.
    if (ev.lost) { conn.lost = ev.lost; catchUp(dispatch({ kind: "resync" })); return; }
    dispatch(ev);
  };
}

// Back and Forward, and every in-app link, change the fragment; show what it names.
window.addEventListener("hashchange", () => {
  const r = route(location.hash);
  if (leaveFor(r.tab, false)) return;
  if (r.section) st.section = r.section;
  if (r.tab !== st.tab || r.arg !== st.arg || (r.page || "") !== st.page || r.query !== (st.views[r.tab] ?? "")) setTab(r.tab, r.arg, r.query, r.page);
});

// Every script has run by now (they sit at the end of <body>), so every tab is registered.
document.addEventListener("DOMContentLoaded", () => {
  const r = route(location.hash);
  if (leaveFor(r.tab, true)) return;
  if (RETIRED_TABS[r.name]) st.section = r.name;
  if (r.section) st.section = r.section;
  setTab(r.tab, r.arg, r.query, r.page);
  document.querySelector("form.kb-foot")?.addEventListener("submit", () => keptDrop());
  $("live-off").addEventListener("click", (e) => {
    if (e.target.id !== "live-retry") return;
    conn.retrying = true;
    showConn();
    connect();
  });
  connect();
});
