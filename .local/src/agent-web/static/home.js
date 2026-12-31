"use strict";
// The Home tab, Work's opening page (opening.js openingHtml): the nine figures, then what needs you
// as its lead, Work's cards, then Decide, Parked, what changed since last night and what analysis
// proposes. The work chain and its stall line are Flow's rail.
// The list, the session counts and the spend are hub_core::home (/api/home), the same join the hub TUI's Home tab
// draws; this file only lays them out. Needs you is the shared table (table.js, the view in the
// URL); a row opens its record under it, an ask or an open dialog waiting.js's answer card, so it
// is answered in place.

// Prometheus pushes nothing, so the open tab also re-reads on the board's cadence; the fleet
// state, the queue and the asks push file events and re-read on those.
const HOME_REFRESH_MS = 60e3;
// `open` holds the Needs you rows opened under the table, by needKey.
// `prop`: the proposal row opened and the last accept's or read's error.
// `night`: Since last night (/api/briefing, hub_core::briefing::night) and its read error;
// `fix`: per area, what Queue a fix answered ({ ok, text }). `kept`: per read, when the
// answer on screen was read while it is still what this browser kept (query.js), and `reading`
// while the list's read runs; Home says how old it is until each read lands.
const hst = { kept: {}, reading: false, propFrom: 0, data: null, err: null, open: new Set(), prop: { open: null, err: null, readErr: null }, night: null, nightErr: null, fix: {}, close: {}, act: {}, want: null, wantFrom: 0, gone: null, scroll: null, unfold: false };

// Since last night's answer: a new window offers every fix again; the last good read stays up
// under a failed one.
function takeNight(p) {
  const n = p.data;
  if (p.err) { hst.nightErr = p.err; return; }
  if (!n) return;
  if (n.error) { hst.nightErr = n.error; return; }
  if (hst.night && hst.night.since !== n.since) hst.fix = {};
  hst.night = n; hst.nightErr = null;
}

// Two tables share Home, so Needs you's view keys carry this prefix (nq, ns, nsort, ndir) in the
// URL and in /api/home; Proposals came first and keeps the plain ones, so links to it stay valid.
const NEED_PRE = "n";
// The proposal streams are a third table: its keys carry this prefix (tq, ts, tsort, tdir, tpg).
const STREAM_PRE = "t";

// A table of Home's page (hub_core::home_view) by its id, in the newest read.
function homeTable(id) {
  for (const s of hst.data?.page || []) for (const p of s.parts) if (p.kind === "table" && p.id === id) return opened(p);
  return null;
}

// A table with the rows opened here marked picked (Kind::Sel), as the opened row reads on main.
const opened = (t) => ({ ...t, rows: t.rows.map((r) => (r.key && hst.open.has(r.key) ? { ...r, kind: "sel" } : r)) });

// What an opened row draws under it: a need its answer card (or its plain card), a proposal its
// record: why, the evidence and what accept runs.
const needOf = (k) => [...(hst.data.needs || []), ...(hst.data.decisions ?? [])].find((n) => needKey(n) === k);
function needUnder(r, cols) {
  const n = hst.open.has(r.key) && needOf(r.key);
  return n ? `<tr class="wdet"><td colspan="${cols}">${needAnswer(n) || needCard(n)}</td></tr>` : "";
}
function propUnder(r, cols) {
  const p = hst.prop.open === r.key && hst.data.proposals.find((x) => x.id === r.key);
  if (!p) return "";
  const link = /^https?:\/\//.test(p.evidence) ? `<a href="${esc(p.evidence)}" target="_blank" rel="noopener">${esc(p.evidence)}</a>` : esc(p.evidence);
  return `<tr class="wdet"><td colspan="${cols}">${kvLine("Why", esc(shownFull(p.why)))}${kvLine("Evidence", link)}` +
    `${kvLine("Accept runs", `<code>${esc(p.does)}</code>`)}${kvLine("Last accept failed", esc(shownFull(p.error)))}${kvLine("Expires", esc(p.expires))}</td></tr>`;
}
const HOME_UNDER = { "home-need": needUnder, "home-prop": propUnder };

// Each table with a search is a tblTab (page.js pageTable), made the first time a read holds it: it
// keeps its view and its repaint around a search or dropdown in use. A search in Proposals or its
// streams reads only that section.
function homeTables(d) {
  for (const s of d.page || []) for (const p of s.parts) {
    if (p.kind === "table" && p.hint) pageTable(p, "home", "home", homeTable, p.pre === NEED_PRE ? () => homeQ.read() : () => refreshProposals(), () => renderHome(), HOME_UNDER[p.id]);
  }
}

// A full answer's Proposals apply only if no Proposals read started after it (query.js `from`), so
// a slow full read cannot put an older search over a newer one.
function takeProposals(d, p) {
  d.proposals = p.proposals;
  d.page = (d.page || []).map((s) => (s.id === "proposals" ? p.section : s));
}

// /api/home as the URL's three table views ask for it, with the open Needs you rows and the ask a
// link wants opened (`nopen`), which the server keeps on whatever page it sends.
const homePath = () => {
  const p = new URLSearchParams([NEED_PRE, "", STREAM_PRE].flatMap((pre) => [...tblParams(st.views.home, pre)]));
  const open = [...hst.open, ...(hst.want ? [`ask:${hst.want}`] : [])];
  if (open.length) p.set("nopen", open.join(","));
  const view = p.toString();
  return "/api/home" + (view ? "?" + view : "");
};

// The list's answer (/api/home). A row that left the list closes, so a returning id never comes
// back open; only the answer to the read that asked for a link's ask (`nopen`) may say it is gone.
function takeHome(p, path) {
  hst.err = p.err;
  hst.reading = !!p.fetching;
  const d = p.data;
  if (!d) return;
  // An open row may sit in Needs you or in the Decide fold.
  const keys = new Set([...(d.needs || []), ...(d.decisions ?? [])].map(needKey));
  if (d !== hst.data) {
    if (hst.data && hst.propFrom > p.from) takeProposals(d, { proposals: hst.data.proposals, section: hst.data.page.find((s) => s.id === "proposals") });
    hst.data = d;
    for (const k of hst.open) if (!keys.has(k)) hst.open.delete(k);
  }
  const want = hst.want;
  if (want && p.path === path && !p.kept && p.from > hst.wantFrom) { const k = `ask:${want}`; if (keys.has(k)) { hst.open.add(k); hst.scroll = k; if ((d.decisions ?? []).some((n) => needKey(n) === k)) { hst.unfold = true; askst.open.decide = true; } } else hst.gone = want; hst.want = null; }
}

// Home's four reads, all at once: the list, Since last night (the slowest), the Parked fold
// (waiting.js pkd) and Work's opening (the figures and cards, opening.js). Each draws as it lands,
// and the last good answer of each stays up under a failed re-read. The browser keeps them, so Home
// opened again draws at once. The parked list is read here and nowhere else: no other tab draws it.
// The keys every Home event and tick reads again. The parked list is not one: only an asks event
// (or a resync) changes it, and each read of it runs agent-ask on the server. The opening re-reads
// on the tick, as the other sites' do; its sources' own events mark it stale (query.js QUERY_READY).
const HOME_KEYS = ["/api/home", "/api/briefing"];
const homeQ = queryTab("home", {
  reads: () => [homePath(), "/api/briefing", pkd.path(), openingPath("work")],
  got(p, path) {
    if (p.key === PARKED_API) { if (p.path === path || p.errPath === path) pkd.take(p); return; }
    if (p.key === "/api/opening") { openingTake("work", p); return; }
    // What this browser kept for another search is not this view's list.
    if (p.kept && p.path !== path) return;
    if (p.kept) hst.kept[p.key] = p.at; else delete hst.kept[p.key];
    if (p.key === "/api/home") return takeHome(p, path);
    if (p.key === "/api/briefing") takeNight(p);
  },
  draw: () => renderHome(),
  // sessions and asks too: Needs you reads who is waiting live.
  kinds: { watch: HOME_KEYS, queue: HOME_KEYS, proposals: HOME_KEYS, sessions: HOME_KEYS, asks: [...HOME_KEYS, PARKED_API] },
  every: [...HOME_KEYS, "/api/opening"],
  ms: HOME_REFRESH_MS,
});
// Every Home read again (after a write).
const refreshHome = () => homeQ.refresh();

// A search keystroke or a sort changes only the Proposals section, so it asks for that alone:
// /api/home also reads the queue, its stats, the board and Prometheus (about 1.6s at load 20).
// Before Home has loaded, after a failed proposals read, or if this read fails, the full read
// answers and shows the reason.
async function refreshProposals() {
  if (!hst.data || hst.data.proposals_failed) return refreshHome();
  const view = new URLSearchParams([...tblParams(st.views.home), ...tblParams(st.views.home, STREAM_PRE)]).toString();
  const path = "/api/home/proposals" + (view ? "?" + view : "");
  let p;
  try { p = await query(path, { stale: 0 }); } catch (e) { hst.prop.err = hst.prop.readErr = `Proposals ${NOT_READ}: ${e.message}`; return refreshHome(); }
  // A newer search or a full read started since owns the section.
  const mine = queryPeek(path), home = queryPeek("/api/home");
  if (!mine || mine.data !== p || (home && home.fetching > mine.from)) return;
  // Clears only the error this read set: an accept's stays up.
  if (hst.prop.err === hst.prop.readErr) hst.prop.err = null;
  hst.propFrom = mine.from;
  takeProposals(hst.data, p);
  if (st.tab === "home") renderHome();
}

// A proposal row's Accept and Reject (hub_core::home_view's `prop` control): one write's controls
// (mutate's pending, under `prop:<id>`): the clicked one spins, the other is off until it answers.
VIEW_CTL.prop = (c) => {
  const id = c.target, pend = (verb) => pendingAttrs(`prop:${id}:${verb}`, { lock: `prop:${id}` });
  return `<button class="btn sm primary" data-accept="${esc(id)}"${pend("accept")}>Accept</button> <button class="btn sm" data-reject="${esc(id)}"${pend("reject")}>Reject</button>`;
};

// The stream the records are searched to: a stream row opens its proposals as the records' own
// whole-value `stream:=` search, and a second click clears it.
const openStream = () => /^stream:=(\S+)$/.exec(new URLSearchParams(st.views.home || "").get("q") || "")?.[1] || "";

// Accept or reject through agent-propose. What it says on failure stays on the page.
async function propDecide(verb, id) {
  if (mutating(`prop:${id}`)) return;
  hst.prop.err = null;
  renderHome();
  // Pending until Home is read again, so the decided row never offers its buttons twice.
  try { await mutate({ action: "proposal-" + verb, params: { target: id }, pending: `prop:${id}:${verb}`, after: refreshHome, throws: true }); } catch (e) { hst.prop.err = e.message; refreshHome(); }
}

const needKey = (n) => `${n.kind}:${n.id}`;
// A sheet row's task page (hub_core::links Kind::Row), "" for a need that is no row.
const needTask = (n) => (n.kind === "sheet" && ROW_ID.test(n.id) ? hrefTo("row", n.id) : "");

// A row with no answer card: what it is (`what`, hub_core::home::Kind::what), how long it has waited,
// what it holds, and a way to it.
function needCard(n) {
  const k = n.need;
  const task = needTask(n);
  const id = n.kind === "stopped" || [shownFull(n.text), n.target, n.project].includes(n.id) ? "" : task ? tblLink(task, n.id) : esc(n.id);
  const band = needBand(n.label, [esc(n.project), esc(n.what), id, n.since ? waited(n.since) : "", esc(n.holds_line)]);
  const live = n.target && st.agents.find((a) => a.target === n.target);
  const btn = live ? `<div class="opts"><button class="btn sm" data-open="${esc(n.target)}">Open session</button></div>`
    : n.kind === "sheet" ? sheetClose(n)
    : NEED_ACTS[n.kind] ? needAction(n) : "";
  const close = n.kind === "sheet" && ROW_ID.test(n.id) ? ` data-close="${esc(n.id)}" data-closeproj="${esc(n.project)}"` : "";
  return `<div class="kb-card need k-${k}"${close} title="${esc(n.target || n.id)}">${band}<div class="ntitle">${task ? tblLink(task, shownFull(n.text)) : esc(shownFull(n.text))}</div>${btn}</div>`;
}

// The control a hold's or a stopped runner's card carries, the one its text names
// (hub_core::action_table): Release the hold (`hold:<resource>`), Raise today for a runner at its
// budget (`budget:<runner>`, with the dollars). The first click asks, the second runs it.
const NEED_ACTS = {
  hold: { name: "hold-release", label: "Release", ask: (t) => `Release the hold on ${t}?` },
  budget: { name: "budget-raise", label: "Raise today", ask: (t, a) => `Raise ${t}'s budget by $${a.usd} for the rest of today?`, usd: true },
};
const needTarget = (n) => n.id.replace(/^[a-z]+:/, "");
// A card's write, the one its Ask and its Yes run (mutate's pending).
const needPend = (key) => `need:${key}`;
function needAction(n) {
  const d = NEED_ACTS[n.kind], key = needKey(n), a = hst.act[key] || {}, t = needTarget(n), pend = pendingAttrs(needPend(key));
  const usd = d.usd ? `<input data-free data-nusd value="${esc(a.usd || "")}" placeholder="dollars" inputmode="decimal" size="6">` : "";
  const go = a.ask
    ? `<span class="q">${esc(d.ask(t, a))}</span><button class="btn sm primary" data-nyes${pend}>Yes, ${esc(d.label.toLowerCase())}</button><button class="btn sm" data-nno>Cancel</button>`
    : `<button class="btn sm" data-nask${pend}>${esc(d.label)}</button>`;
  return `<div class="opts" data-nact="${esc(key)}" data-nkind="${esc(n.kind)}" data-ntarget="${esc(t)}">${a.ask ? "" : usd}${go}</div>${errPanel(a.err)}`;
}

async function runNeedAction(key, kind, target) {
  const d = NEED_ACTS[kind], a = hst.act[key] ??= {};
  a.err = "";
  renderHome();
  try {
    await mutate({ action: d.name, params: d.usd ? { target, usd: (a.usd || "").trim() } : { target }, ask: true, pending: needPend(key), after: refreshHome, throws: true });
    hst.act[key] = null;
    renderHome();
  // A refusal keeps the confirm armed and the dollars typed, so Yes sends again.
  } catch (e) { a.err = e.message; renderHome(); }
}

// Ask first; a budget needs a number the table will take before it asks.
function needActClick(box, t) {
  const key = box.dataset.nact, kind = box.dataset.nkind, a = hst.act[key] ??= {};
  if (mutating(needPend(key))) return;
  if (t.closest("[data-nyes]")) { runNeedAction(key, kind, box.dataset.ntarget); return; }
  if (t.closest("[data-nno]")) { a.ask = false; renderHome(); return; }
  if (!t.closest("[data-nask]")) return;
  if (NEED_ACTS[kind].usd && !(/^\d+(\.\d+)?$/.test((a.usd || "").trim()) && /[1-9]/.test(a.usd))) { a.err = "Give the dollars to add, such as 5 or 2.50."; renderHome(); return; }
  a.err = ""; a.ask = true; a.usd = (a.usd || "").trim();
  renderHome();
}

// A sheet row closes on its card as on the Board form (CLOSE_HOW), through the board's write. Its
// choice, text and error live in hst.close by row id, so a refresh redraws them (keepTyping keeps
// the focus); its write, the row's read included, is mutate's pending `close:<id>`. A row with no id (hub_core::home sends its text) is opened on the
// Tasks table instead, since only an id finds it there again.
const SHEET_CLOSE = ["drop", "done"].flatMap((verb) => CLOSE_HOW[verb].map(([how, l]) => [`${verb}:${how}`, `${verb}, ${l}`]));
function sheetClose(n) {
  if (!ROW_ID.test(n.id)) return `<div class="opts"><a class="btn sm" href="${hrefTo("tab", "tasks")}">Open Tasks</a></div>`;
  const c = hst.close[n.id] || {};
  const how = c.how || SHEET_CLOSE[0][0];
  return `<div class="opts"><select data-closehow>${SHEET_CLOSE.map(([v, l]) => `<option value="${v}"${v === how ? " selected" : ""}>${esc(l)}</option>`).join("")}</select>` +
    `<input data-free data-closewhy value="${esc(c.why || "")}" placeholder="why, or pr:123 / a URL">` +
    `<button class="btn sm" data-closego${pendingAttrs(`close:${n.id}`)}>Close</button></div>${errPanel(c.err)}`;
}

// Read the row fresh off the board by its id, so a row changed since Home drew it fails the write
// instead of closing the wrong line, then close it and read Home again. The read has its own entry
// (`#row`), so it never takes the Board's view of /api/board.
async function closeSheetRow(id, project) {
  const c = hst.close[id] ??= {};
  if (mutating(`close:${id}`)) return;
  const [verb, how] = (c.how || SHEET_CLOSE[0][0]).split(":");
  const v = (c.why || "").trim();
  if (!v) { c.err = CLOSE_NEED[how]; renderHome(); return; }
  c.err = "";
  renderHome();
  const params = async () => {
    const got = await query(`/api/board?q=${encodeURIComponent(`id:=${id}`)}#row`, { stale: 0 });
    const r = (got.rows || []).find((x) => x.id === id && (x.project || "") === project && x.state !== "done");
    if (!r) throw new Error(`${id} is not open on the ${project || "its"} sheet any more. Refresh, or close it on Projects' Board.`);
    return { verb, [how]: v, ...rowTarget(r) };
  };
  try {
    await mutate({ action: "board-write", params, pending: `close:${id}`, invalidates: ["/api/board", "/api/projects"], after: refreshHome, throws: true });
    delete hst.close[id];
    hst.open.delete(`sheet:${id}`);
    renderHome();
  } catch (e) { c.err = e.message; renderHome(); }
}

// Since last night's Queue a fix (hub_core::home_view's `fix` control): what this page's queueing
// answered, else the button.
VIEW_CTL.fix = (c) => {
  const f = hst.fix[c.target];
  return f ? `<span class="${f.ok ? "muted" : "warn"}">${esc(f.text)}</span>`
    : `<button class="btn sm" data-fix="${esc(c.target)}"${pendingAttrs(`fix:${c.target}`)}>Queue a fix</button>`;
};

// Since last night as /api/briefing describes it (hub_core::home_view::night); a failed read says so
// under the last good one, never as an all-clear.
function nightSection() {
  const s = hst.night?.page?.[0];
  const err = hst.nightErr ? `<div class="cline warn">${esc(errText(hst.nightErr))}</div>` : "";
  if (!s) return secHead("night", "Since last night", null, hst.nightErr ? "warn" : null) + (err || '<div class="empty">Reading...</div>');
  return viewSection(s, askst.open) + err;
}

// Queue a fix: the area's task, worded by hub-core, through the Flow tab's own row (item-add).
async function queueFix(name) {
  const r = hst.night && hst.night.rows.find((x) => x.name === name);
  if (!r || !r.fix || mutating(`fix:${name}`)) return;
  try {
    const out = await mutate({ action: "item-add", params: { project: r.fix.project, task: r.fix.task }, pending: `fix:${name}`, invalidates: ["/api/tasks/queued", "/api/flow"], throws: true });
    hst.fix[name] = { ok: true, text: `queued ${out.output || ""}`.trim() };
  } catch (e) { hst.fix[name] = { ok: false, text: e.message }; }
  renderHome();
}

// Work's lead and tail around its cards, as hub_core::home_view describes them, drawn by page.js.
// Needs you leads, its head in the first phone screen (tests/agent-web/phone/render.mjs); a red
// Since last night follows it, before the cards (dashboards rule 4). Decide (the day's decisions:
// they wait on you, but not now) is shut until opened; Parked is waiting.js's.
function homeParts() {
  const h = hst.data;
  if (!h) return [hst.err ? errPanel(hst.err) : '<div class="empty">Reading...</div>', ""];
  homeTables(h);
  const kept = Object.values(hst.kept);
  const warn = (e) => (e ? `<div class="cline warn">${esc(e)}</div>` : "");
  const errs = (kept.length ? `<div class="cline muted">Showing Home as read ${keptAge(Math.min(...kept))}${hst.err || !hst.reading ? "" : ", reading it now"}.</div>` : "") + warn(errText(hst.err));
  const sec = (id) => (h.page || []).find((s) => s.id === id);
  const draw = (s, own = "") => (s ? viewSection(s, askst.open, own) : "");
  const gone = hst.gone ? `<div class="capline muted">Ask ${esc(hst.gone)} no longer waits on you: it was answered or withdrawn.</div>` : "";
  const d = sec("decide");
  const decide = d ? cfold("decide", `Decide <span class="muted">${esc(d.head.count)}</span>`, `<div data-need-rows>${viewRows(opened(d.parts[0]), needUnder)}</div>`, askst.open) : "";
  const night = nightSection(), red = !!hst.night && hst.night.rows.some((r) => r.level === "bad");
  const own = homeTable("home-prop") && VIEW_TABS.get("home-prop");
  return [errs + draw(sec("errors")) + gone + draw(sec("needs")) + (red ? night : ""),
    decide + parkedSection() + (red ? "" : night) + draw(sec("proposals"), own ? own.html() : "") + warn(hst.prop.err)];
}
const drawWorkHome = () => paint($("home"), openingHtml("work", ...homeParts()), askst.open);
// Session events re-render this often; keep a reply that is being typed, and a table's search
// or dropdown in use, around which only that table's rows and chips repaint.
// The table without focus repaints whole, so a search in one never leaves the other stale.
const renderHome = () => {
  const tables = [...["home-need", "home-str", "home-prop"].filter(homeTable).map((id) => VIEW_TABS.get(id)).filter(Boolean), pkd];
  const busy = tables.find((t) => t.repaint());
  if (busy) { for (const t of tables) if (t !== busy) t.redraw(); return; }
  keepTyping("#home .kb-card", drawWorkHome);
  // paint copies each fold's DOM state into the map before it swaps the html, so a fold a link
  // opened is marked open again once that paint is over.
  if (hst.unfold) { askst.open.decide = true; hst.unfold = false; }
  if (hst.scroll) { document.querySelector(`#home tr[data-key="${CSS.escape(hst.scroll)}"]`)?.scrollIntoView({ block: "center" }); hst.scroll = null; }
};

$("home").addEventListener("click", (e) => {
  if (e.target.closest("summary")) return;
  const t = e.target;
  if (t.dataset.fix) { queueFix(t.dataset.fix); return; }
  if (t.dataset.unpark) { parkAsk(t.dataset.unpark, true); return; }
  if (t.dataset.accept) { propDecide("accept", t.dataset.accept); return; }
  if (t.dataset.reject) { propDecide("reject", t.dataset.reject); return; }
  const open = e.target.dataset.open;
  if (open) {
    const a = st.agents.find((x) => x.target === open);
    if (a) openAgent(a);
    return;
  }
  if (e.target.dataset.tab) { setTab(e.target.dataset.tab); return; }
  const nact = t.closest("[data-nact]");
  if (nact) { needActClick(nact, t); return; }
  const closing = t.closest(".kb-card[data-close]");
  if (closing) {
    if (t.closest("[data-closego]")) closeSheetRow(closing.dataset.close, closing.dataset.closeproj);
    return;
  }
  const card = e.target.closest(".kb-card[data-t], .kb-card[data-id]");
  if (card) { answerCard(card, e).then(refreshHome); return; }
  // A row of Needs you or Decide opens its card, a stream row its records, a record its why.
  const row = t.closest("tr[data-key]");
  if (!row || t.closest("a, button")) return;
  const k = row.dataset.key, pre = row.closest("[data-tbl], [data-need-rows]")?.dataset.tbl;
  if (pre === STREAM_PRE) { setQuery(tblSet(st.views.home, { q: openStream() === k ? "" : `stream:=${k}`, s: "" })); refreshProposals(); return; }
  if (pre === "") hst.prop.open = hst.prop.open === k ? null : k;
  else if (!hst.open.delete(k)) hst.open.add(k);
  renderHome();
});
$("home").addEventListener("keydown", (e) => {
  const closing = e.target.closest && e.target.closest(".kb-card[data-close]");
  if (!closing) { answerOnEnter(e); return; }
  if (e.key === "Enter" && e.target.matches("[data-closewhy]")) { e.preventDefault(); closeSheetRow(closing.dataset.close, closing.dataset.closeproj); }
});
for (const ev of ["input", "change"]) $("home").addEventListener(ev, (e) => {
  const nact = e.target.closest && e.target.closest("[data-nact]");
  if (nact && e.target.matches("[data-nusd]")) { (hst.act[nact.dataset.nact] ??= {}).usd = e.target.value; return; }
  const closing = e.target.closest && e.target.closest(".kb-card[data-close]");
  if (!closing) return;
  const c = hst.close[closing.dataset.close] ??= {};
  if (e.target.matches("[data-closehow]")) c.how = e.target.value;
  if (e.target.matches("[data-closewhy]")) c.why = e.target.value;
});
$("home").addEventListener("toggle", (e) => {
  askTrace(e, renderHome);
}, true);

// A page's link, `#home/ask/<id>` (agent-notify's ask: ref): the read show() starts opens that
// ask's row on its answer card, or says it no longer waits, until Home is left.
function takeAskArg() {
  const m = /^ask\/(.+)$/.exec(st.arg || "");
  hst.gone = null;
  // The Needs you search or chip could hide it, so the link clears them.
  // Only a read started after the link may say the ask is gone: what is held reads again.
  if (m) { hst.want = m[1]; hst.wantFrom = queryClock; queryStale("/api/home"); st.arg = ""; st.views.home = tblSet(st.views.home, { q: "", s: "" }, NEED_PRE); }
}
TABS.home = {
  show() { takeAskArg(); return homeQ.show(); },
  onEvent: homeQ.onEvent,
};
