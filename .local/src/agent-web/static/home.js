"use strict";
// The Home tab, the front page: what needs you, what changed since last night, what analysis
// proposes, what runs, the spend and the health strip.
// The list, the session counts and the spend are hub_core::home (/api/home), the same join the hub TUI's Home tab
// draws; this file only lays them out. Needs you is the shared table (table.js, the view in the
// URL); a row opens its record under it, an ask or an open dialog waiting.js's answer card, so it
// is answered in place.

// Prometheus pushes nothing, so the open tab also re-reads on the board's cadence; the fleet
// state, the queue and the asks push file events and re-read on those.
const HOME_REFRESH_MS = 60e3;
// `open` holds the Needs you rows opened under the table, by needKey.
// `prop`: the proposal row opened and the id whose accept or reject is in flight.
// `night`: Since last night (/api/briefing, hub_core::briefing::night) and its read error;
// `fix`: per area, "busy", or what Queue a fix answered ({ ok, text }). `kept`: when the Home answer
// on screen was read and which parts ("home", "cards", "night") are still what this browser
// kept (`seedHome`); while it is set, Home says so and takes no clicks.
const hst = { kept: null, data: null, err: null, cards: null, cardsErr: null, chain: null, chainErr: null, open: new Set(), prop: { open: null, busy: null, err: null }, night: null, nightErr: null, fix: {}, close: {}, act: {}, want: null, gone: null, scroll: null };

// A kept part's read answered: it is no longer kept. A kept part whose read failed goes, so the
// error stands alone rather than over an answer from another visit.
function landed(part, ok) {
  const k = hst.kept;
  if (!k || !k.left.has(part)) return;
  k.left.delete(part);
  if (!ok && part === "cards") hst.cards = null;
  if (!ok && part === "night") hst.night = null;
  if (!k.left.size) hst.kept = null;
}

const refreshNight = async () => {
  try {
    const n = await apiKept("/api/briefing");
    if (n.error) { hst.nightErr = n.error; landed("night", false); return; }
    // A new window offers every fix again; the last good read stays up under a failed one.
    if (hst.night && hst.night.since !== n.since) hst.fix = {};
    hst.night = n; hst.nightErr = null; landed("night", true);
  } catch (e) { hst.nightErr = e.message; landed("night", false); }
};

// Every Home read takes a number when it starts. The Proposals fields of an answer apply only
// if no read started after it, so a slow full read cannot put an older search over a newer one.
const PROP_KEYS = ["proposals", "proposals_head", "proposals_table", "streams"];
let homeSeq = 0;

// Two tables share Home, so Needs you's view keys carry this prefix (nq, ns, nsort, ndir) in the
// URL and in /api/home; Proposals came first and keeps the plain ones, so links to it stay valid.
const NEED_PRE = "n";

// The tables are drawn by drawHome from the one Home read; these keep their views and their
// repaints around a search or dropdown in use. A search in Proposals reads only that section.
const needT = tblTab({
  tab: "home", id: "home-need", el: "home", pre: NEED_PRE, refresh: () => refreshHome(), table: () => hst.data?.table,
  head: () => needsHead(hst.data.table), body: () => needsBody(hst.data), render: () => renderHome(),
});
const propT = tblTab({
  tab: "home", id: "home-prop", el: "home", refresh: () => refreshProposals(), table: () => hst.data?.proposals_table,
  head: () => propHead(hst.data), body: () => propBody(hst.data), render: () => renderHome(),
});

// /api/home as the URL's two table views ask for it, with the open Needs you rows and the ask a
// link wants opened (`nopen`), which the server keeps on whatever page it sends.
const homePath = () => {
  const p = new URLSearchParams([NEED_PRE, ""].flatMap((pre) => [...tblParams(st.views.home, pre)]));
  const open = [...hst.open, ...(hst.want ? [`ask:${hst.want}`] : [])];
  if (open.length) p.set("nopen", open.join(","));
  const view = p.toString();
  return "/api/home" + (view ? "?" + view : "");
};

// Before Home's first read lands, what this browser kept of it (ui.js `kept`) draws at once,
// marked with its age and inert until each part's read replaces it. Cards and the briefing are
// drawn from it only with the list, so nothing kept is ever on screen unmarked.
function seedHome() {
  if (hst.data) return;
  const d = kept(homePath());
  if (!d) return;
  hst.data = d.v;
  const k = { at: d.at, left: new Set(["home"]) };
  const c = kept("/api/home/cards"), n = kept("/api/briefing");
  if (c && !hst.cards) { hst.cards = c.v; k.left.add("cards"); k.at = Math.min(k.at, c.at); }
  if (n && !hst.night) { hst.night = n.v; k.left.add("night"); k.at = Math.min(k.at, n.at); }
  hst.kept = k;
}

const refreshHome = coalesce(async () => {
  const path = homePath();
  const seq = ++homeSeq;
  // Only a read that started after a page's link set `want` may say the ask is gone.
  const want = hst.want;
  // The briefing read is the slower one: Home draws without it and again when it answers.
  const night = refreshNight().then(() => { if (st.tab === "home") renderHome(); });
  const cards = refreshCards().then(() => { if (st.tab === "home") renderHome(); });
  const chain = refreshChain().then(() => { if (st.tab === "home") renderHome(); });
  try {
    const d = await apiKept(path);
    if (seq !== homeSeq && hst.data) for (const k of PROP_KEYS) d[k] = hst.data[k];
    hst.data = d; hst.err = null; landed("home", true);
    // A row that left the list closes, so a returning id never comes back open.
    const keys = new Set((d.needs || []).map(needKey));
    for (const k of hst.open) if (!keys.has(k)) hst.open.delete(k);
    if (want && hst.want === want) { const k = `ask:${want}`; if (keys.has(k)) { hst.open.add(k); hst.scroll = k; } else hst.gone = want; hst.want = null; }
  } catch (e) { hst.err = e.message; }
  if (st.tab === "home") renderHome();
  if (hst.scroll) { document.querySelector(`#home tr[data-need="${CSS.escape(hst.scroll)}"]`)?.scrollIntoView({ block: "center" }); hst.scroll = null; }
  await Promise.all([night, cards, chain]);
});

// The status grid (/api/home/cards, hub_core::cards) reads nine tabs, so it is its own read:
// Needs you draws without it, and the last good grid stays up under a failed read.
const refreshCards = async () => {
  try { hst.cards = await apiKept("/api/home/cards"); hst.cardsErr = null; landed("cards", true); } catch (e) { hst.cardsErr = e.message; landed("cards", false); }
};

// The work chain (/api/home/chain, hub_core::chain) heads Home; like the cards it is its own read, and the
// last good strip stays up under a failed one.
const refreshChain = async () => {
  try { hst.chain = await api("/api/home/chain"); hst.chainErr = null; } catch (e) { hst.chainErr = e.message; }
};

// One node of the strip: its count and word, a part of the count in brackets, and a link to the view
// the node names. An unread count reads `-` and wears the node's tone (dashboards rule: never 0).
function chainNode(n) {
  const c = toneClass(n.tone), body = `<b>${esc(n.count ?? "-")}</b> ${esc(n.label)}${n.sub ? ` <span class="csub">(${esc(n.sub)})</span>` : ""}`;
  return `<${n.to ? `a href="${esc(flowHref(n.to))}"` : "span"} class="cnode${c ? ` ${c}` : ""}" data-chain="${esc(n.key)}">${body}</${n.to ? "a" : "span"}>`;
}

// The strip, then a line for the worst node that is not ok: what is wrong and its first row.
function chainHtml(c) {
  const err = hst.chainErr ? `<div class="cline warn">${esc(hst.chainErr)}${c ? ", showing the last read" : ""}</div>` : "";
  if (!c || !Array.isArray(c.nodes)) return err;
  const bad = c.nodes.filter((n) => n.tone === "warn" || n.tone === "bad").sort((a, b) => (a.tone === "bad" ? 0 : 1) - (b.tone === "bad" ? 0 : 1))[0];
  const why = bad ? `<div class="cline ${toneClass(bad.tone)}">${esc(bad.label)}: ${esc(bad.why ?? "")}${bad.rows[0] ? ` ${esc(bad.rows[0])}` : ""}</div>` : "";
  return `<div class="chain">${c.nodes.map(chainNode).join('<span class="carrow" aria-hidden="true">&gt;</span>')}</div>${why}` +
    (c.stale ? `<div class="cline muted">Chain as of ${esc(c.as_of ?? "an earlier read")}.</div>` : "") + (c.error ? `<div class="cline warn">${esc(c.error)}</div>` : "") + err;
}

// A search keystroke or a sort changes only the Proposals section, so it asks for that alone:
// /api/home also reads the queue, its stats, the board and Prometheus (about 1.6s at load 20).
// Before Home has loaded, after a failed proposals read, or if this read fails, the full read
// answers and shows the reason.
const refreshProposals = coalesce(async () => {
  if (!hst.data || hst.data.proposals_failed) return refreshHome();
  const view = tblParams(st.views.home).toString();
  const seq = ++homeSeq;
  let p;
  try { p = await api("/api/home/proposals" + (view ? "?" + view : "")); } catch (e) { console.warn("proposals read:", e); return refreshHome(); }
  if (seq !== homeSeq) return;
  Object.assign(hst.data, p);
  if (st.tab === "home") renderHome();
});

const PROP_COLS = { stream: ["stream"], project: ["project"], proposal: ["proposal"], created: ["age", "n"], verb: ["action", "n"] };

// One row, and under it when opened the record: why, the evidence and what accept runs.
function propRow(p) {
  const busy = hst.prop.busy === p.id ? " disabled" : "";
  const row = `<tr class="prop" data-prop="${esc(p.id)}"><td>${esc(p.stream)}</td><td>${esc(p.project)}</td>` +
    `<td class="wrap">${esc(shownFull(p.title))}${p.error ? ` <span class="cchip warn">accept failed</span>` : ""}</td><td class="n" title="${esc(p.created)}">${esc(ago(p.created))}</td>` +
    `<td class="n"><button class="btn sm primary" data-accept="${esc(p.id)}"${busy}>Accept</button> ` +
    `<button class="btn sm" data-reject="${esc(p.id)}"${busy}>Reject</button></td></tr>`;
  if (hst.prop.open !== p.id) return row;
  const link = /^https?:\/\//.test(p.evidence) ? `<a href="${esc(p.evidence)}" target="_blank" rel="noopener">${esc(p.evidence)}</a>` : esc(p.evidence);
  return row + `<tr class="wdet"><td colspan="5">${kvLine("Why", esc(p.why))}${kvLine("Evidence", link)}` +
    `${kvLine("Accept runs", `<code>${esc(p.does)}</code>`)}${kvLine("Last accept failed", esc(p.error || ""))}${kvLine("Expires", esc(p.expires))}</td></tr>`;
}

// The section: one line when nothing is open, else the shared table. The search box keeps
// focus across a refresh because only what is around it repaints (home-prop-*).
function propBody(h) {
  const t = h.proposals_table;
  const err = hst.prop.err ? `<div class="cline warn">${esc(hst.prop.err)}</div>` : "";
  return err + (h.proposals.length
    ? `<div class="panel scroll"><table class="tbl">${tblHead(t, PROP_COLS)}${h.proposals.map(propRow).join("")}</table></div>`
    : `<div class="panel">No proposal matches.</div>`);
}

// A failed read hues the title, so the reason at the top of the page is not the only sign.
const propHead = (h) => secHead("proposals", "Proposals", h.proposals_table.total ? tblCount(h.proposals_table) : null, h.proposals_failed ? "warn" : null);

// One row per stream (hub_core::proposals::by_stream), so a wall of one stream is one line. A row
// opens that stream's proposals under it as the table's own whole-value `stream:=` search, and a second click
// clears it; any other search in force opens the same table.
const openStream = (h) => /^stream:=(\S+)$/.exec(h.proposals_table.q)?.[1] || "";
const streamRow = (r, open) => `<tr class="jr pstream${r.stream === open ? " sel" : ""}" data-stream="${esc(r.stream)}"><td>${esc(r.stream)}</td><td>${esc(r.project)}</td>` +
  `<td class="n">${r.newest == null ? "-" : esc(ago(r.newest))}</td><td class="n">${r.oldest == null ? "-" : esc(ago(r.oldest))}</td><td class="n">${r.count}</td></tr>`;

function propSection(h) {
  const t = h.proposals_table;
  if (!t.total) return propHead(h) + `<div class="empty">${h.proposals_failed ? `${NOT_READ}: proposals, the reason is at the top of this page.` : "Nothing proposed."}</div>`;
  const open = openStream(h);
  const streams = `<div class="panel scroll"><table class="tbl"><tr><th data-role="lead">stream</th><th data-role="glance">project</th><th class="n">newest</th><th class="n">oldest</th><th class="n">count</th></tr>${(h.streams || []).map((r) => streamRow(r, open)).join("")}</table></div>`;
  const records = t.q || t.state
    ? tblBar("home-prop", t, "search, or stream:dream project:dotfiles") + `<div id="home-prop-body">${tblPaged(t, () => propBody(h))}</div>` : "";
  return `<div id="home-prop-head">${propHead(h)}</div>` + streams + records;
}

// Accept or reject through agent-propose. What it says on failure stays on the page.
async function propDecide(verb, id) {
  hst.prop.busy = id; hst.prop.err = null;
  renderHome();
  try { await post("/api/proposals/" + verb, { id }); } catch (e) { hst.prop.err = e.message; }
  hst.prop.busy = null;
  refreshHome();
}

const needKey = (n) => `${n.kind}:${n.id}`;

// A row with no answer card: what it is (`what`, hub_core::home::Kind::what), how long it has waited,
// what it holds, and a way to it.
function needCard(n) {
  const k = n.need;
  const id = n.kind === "stopped" || [n.text, n.target, n.project].includes(n.id) ? "" : esc(n.id);
  const band = needBand(n.label, [esc(n.project), esc(n.what), id, n.since ? waited(n.since) : "", esc(n.holds_line)]);
  const live = n.target && st.agents.find((a) => a.target === n.target);
  const btn = live ? `<div class="opts"><button class="btn sm" data-open="${esc(n.target)}">Open session</button></div>`
    : n.kind === "queue" ? `<div class="opts"><button class="btn sm" data-tab="flow">Open the queue</button></div>`
    : n.kind === "sheet" ? sheetClose(n)
    : NEED_ACTS[n.kind] ? needAction(n) : "";
  const close = n.kind === "sheet" && ROW_ID.test(n.id) ? ` data-close="${esc(n.id)}" data-closeproj="${esc(n.project)}"` : "";
  return `<div class="card need k-${k}"${close} title="${esc(n.target || n.id)}">${band}<div class="ntitle">${esc(n.text)}</div>${btn}</div>`;
}

// The control a hold's or a stopped runner's card carries, the one its text names
// (hub_core::action_table): Release the hold (`hold:<resource>`), Raise today for a runner at its
// budget (`budget:<runner>`, with the dollars). The first click asks, the second runs it.
const NEED_ACTS = {
  hold: { name: "hold-release", label: "Release", ask: (t) => `Release the hold on ${t}?` },
  budget: { name: "budget-raise", label: "Raise today", ask: (t, a) => `Raise ${t}'s budget by $${a.usd} for the rest of today?`, usd: true },
};
const needTarget = (n) => n.id.replace(/^[a-z]+:/, "");
function needAction(n) {
  const d = NEED_ACTS[n.kind], key = needKey(n), a = hst.act[key] || {}, t = needTarget(n);
  const usd = d.usd ? `<input data-free data-nusd value="${esc(a.usd || "")}" placeholder="dollars" inputmode="decimal" size="6">` : "";
  const go = a.ask
    ? `<span class="q">${esc(d.ask(t, a))}</span><button class="btn sm primary" data-nyes${a.busy ? " disabled" : ""}>Yes, ${esc(d.label.toLowerCase())}</button><button class="btn sm" data-nno>Cancel</button>`
    : `<button class="btn sm" data-nask${a.busy ? " disabled" : ""}>${a.busy ? "Working..." : esc(d.label)}</button>`;
  return `<div class="opts" data-nact="${esc(key)}" data-nkind="${esc(n.kind)}" data-ntarget="${esc(t)}">${a.ask ? "" : usd}${go}</div>${errPanel(a.err)}`;
}

async function runNeedAction(key, kind, target) {
  const d = NEED_ACTS[kind], a = hst.act[key] ??= {};
  if (a.busy) return;
  a.busy = true; a.err = "";
  renderHome();
  try {
    await actRun(d.name, d.usd ? { target, usd: (a.usd || "").trim() } : { target }, true);
    hst.act[key] = null;
    refreshHome();
  } catch (e) { a.busy = false; a.ask = false; a.err = e.message; renderHome(); }
}

// Ask first; a budget needs a number the table will take before it asks.
function needActClick(box, t) {
  const key = box.dataset.nact, kind = box.dataset.nkind, a = hst.act[key] ??= {};
  if (a.busy) return;
  if (t.closest("[data-nyes]")) { runNeedAction(key, kind, box.dataset.ntarget); return; }
  if (t.closest("[data-nno]")) { a.ask = false; renderHome(); return; }
  if (!t.closest("[data-nask]")) return;
  if (NEED_ACTS[kind].usd && !(/^\d+(\.\d+)?$/.test((a.usd || "").trim()) && /[1-9]/.test(a.usd))) { a.err = "Give the dollars to add, such as 5 or 2.50."; renderHome(); return; }
  a.err = ""; a.ask = true; a.usd = (a.usd || "").trim();
  renderHome();
}

// A sheet row closes on its card as on the Board form (CLOSE_HOW), through the board's write. Its
// choice, text, error and in-flight state live in hst.close by row id, so a refresh redraws them
// (keepTyping keeps the focus). A row with no id (hub_core::home sends its text) is opened on the
// Projects' Board instead, since only an id finds it there again.
const ROW_ID = /^[a-z][a-z0-9]*-[0-9]+$/;
const SHEET_CLOSE = ["drop", "done"].flatMap((verb) => CLOSE_HOW[verb].map(([how, l]) => [`${verb}:${how}`, `${verb}, ${l}`]));
function sheetClose(n) {
  if (!ROW_ID.test(n.id)) return `<div class="opts"><a class="btn sm" href="${hrefTo("section", "projects/all")}">Open the board</a></div>`;
  const c = hst.close[n.id] || {};
  const how = c.how || SHEET_CLOSE[0][0];
  return `<div class="opts"><select data-closehow>${SHEET_CLOSE.map(([v, l]) => `<option value="${v}"${v === how ? " selected" : ""}>${esc(l)}</option>`).join("")}</select>` +
    `<input data-free data-closewhy value="${esc(c.why || "")}" placeholder="why, or pr:123 / a URL">` +
    `<button class="btn sm" data-closego${c.busy ? " disabled" : ""}>${c.busy ? "Closing..." : "Close"}</button></div>${errPanel(c.err)}`;
}

// Read the row fresh off the board by its id, so a row changed since Home drew it fails the write
// instead of closing the wrong line, then close it and read Home again.
async function closeSheetRow(id, project) {
  const c = hst.close[id] ??= {};
  if (c.busy) return;
  const [verb, how] = (c.how || SHEET_CLOSE[0][0]).split(":");
  const v = (c.why || "").trim();
  if (!v) { c.err = CLOSE_NEED[how]; renderHome(); return; }
  c.busy = true; c.err = ""; renderHome();
  try {
    const got = await api(`/api/board?q=${encodeURIComponent(`id:=${id}`)}`);
    const r = (got.rows || []).find((x) => x.id === id && (x.project || "") === project && x.state !== "done");
    if (!r) throw new Error(`${id} is not open on the ${project || "its"} sheet any more. Refresh, or close it on Projects' Board.`);
    await post("/api/board", { verb, [how]: v, ...rowTarget(r) });
    delete hst.close[id];
    hst.open.delete(`sheet:${id}`);
    refreshHome();
  } catch (e) { c.busy = false; c.err = e.message; renderHome(); }
}

// An ask or a session dialog the page can answer gets its answer card; the rest a plain card.
// The row says the dialog's kind and label, so the card agrees with the row it opens from.
function needHtml(n) {
  if (n.ask) return askCard(n);
  if (n.kind === "session") {
    const a = st.agents.find((x) => x.target === n.target && x.question);
    if (a) return sessionCard({ ...a, need: { kind: n.need, label: n.label } });
  }
  return needCard(n);
}

// One row of Needs you, and under it the record it opens.
function needRow(n) {
  const k = needKey(n), open = hst.open.has(k);
  const at = n.since ? ` title="${new Date(n.since * 1e3).toISOString()}"` : "";
  const row = `<tr class="jr${open ? " sel" : ""}" data-need="${esc(k)}"><td class="n">${n.rank}</td><td>${esc(n.label)}</td>` +
    `<td>${esc(n.project) || "-"}</td><td class="n"${at}>${n.since ? waited(n.since) : "-"}</td>` +
    `<td class="wrap muted">${esc(n.holds) || "-"}</td><td class="wrap">${esc(n.text)}</td></tr>`;
  return open ? `${row}<tr class="wdet"><td colspan="6">${needHtml(n)}</td></tr>` : row;
}

// The rows in the server's order (hub_core::home::needs ranks them; nothing here re-sorts), the
// rank marked as the sort when none is asked for.
const needCols = (t) => ({ rank: [t.sort ? "rank" : "rank ^", "n"], kind: ["kind"], project: ["project"], waited: ["waited", "n"], holds: ["holds"], what: ["what"] });

// The page the server sent: `SHOWN` rows, plus any open row a rerank moved off it, so a refresh
// never takes an answer being typed off the page.
function needsBody(h) {
  const t = h.table, rows = h.needs;
  if (!rows.length) return `<div class="empty">${t.total ? "No needs match." : "Nothing waits on you."}</div>`;
  return `<div class="panel scroll"><table class="tbl">${tblHead(t, needCols(t))}${rows.map(needRow).join("")}</table></div>`;
}

// A refresh that failed while cards are held says so, so the last grid never reads as current.
const staleSaid = () => `cards not refreshed: ${hst.cardsErr}`;
const cardsHtml = (cards) => (hst.cardsErr ? `<div class="cline warn">${esc(staleSaid())}</div>` : "") + `<div class="kgrid">${cards.map(cardHtml).join("")}</div>`;

const needsHead = (t) => secHead("needs", "Needs you", tblCount(t)) +
  (hst.gone ? `<div class="capline muted">Ask ${esc(hst.gone)} no longer waits on you: it was answered or withdrawn.</div>` : "");

// Since last night: the briefing's areas that are not ok, each linking to the tab that owns
// its fact, a bad one with Queue a fix; the ok ones are one line (dashboards rule 4).
function nightRow(r) {
  const f = hst.fix[r.name];
  const act = !r.fix ? "" : !f && r.fix.queued ? `<span class="muted">queued ${esc(r.fix.queued)}</span>`
    : f && f !== "busy" ? `<span class="${f.ok ? "muted" : "warn"}">${esc(f.text)}</span>`
    : `<button class="btn sm" data-fix="${esc(r.name)}"${f === "busy" ? " disabled" : ""}>Queue a fix</button>`;
  const det = r.details.length ? `<div class="cline muted">${esc(r.details.join("; "))}</div>` : "";
  return `<div class="cline"><a href="${esc(r.link)}">${esc(r.name)}</a> ${cchip(r.level, r.level)} ${esc(r.line)} ${act}</div>${det}`;
}

// A bad area or a read error hues the title; the window's start is the last line.
function nightSection() {
  const n = hst.night;
  const head = (level) => secHead("night", "Since last night", null, level);
  if (!n) return head(hst.nightErr ? "warn" : null) + `<div class="${hst.nightErr ? "cline warn" : "empty"}">${esc(hst.nightErr || "Reading...")}</div>`;
  const errs = [hst.nightErr, ...n.errors].filter(Boolean).map((e) => `<div class="cline warn">${esc(e)}</div>`).join("");
  const ok = n.ok_line ? `<div class="cline muted">${esc(n.ok_line)}</div>` : "";
  const level = n.rows.some((r) => r.level === "bad") ? "bad" : errs || n.rows.length ? "warn" : null;
  return head(level) + errs + n.rows.map(nightRow).join("") + ok + `<div class="cline muted"><b>Since</b> ${esc(n.since_label)}</div>`;
}

// Queue a fix: the area's task, worded by hub-core, through the Flow tab's own POST.
async function queueFix(name) {
  const r = hst.night && hst.night.rows.find((x) => x.name === name);
  if (!r || !r.fix) return;
  hst.fix[name] = "busy";
  renderHome();
  try {
    const out = await post("/api/queue", { project: r.fix.project, task: r.fix.task });
    hst.fix[name] = { ok: true, text: `queued ${out.out || ""}`.trim() };
  } catch (e) { hst.fix[name] = { ok: false, text: e.message }; }
  renderHome();
}

function drawHome() {
  const el = $("home"), h = hst.data;
  el.inert = !!hst.kept;
  if (!h) { paint(el, hst.err ? errPanel(hst.err) : '<div class="empty">Reading...</div>', askst.open); return; }
  const errs = (hst.kept ? `<div class="cline muted">Showing Home as read ${keptAge(hst.kept.at)}${hst.err ? "" : ", reading it now"}.</div>` : "") +
    [hst.err, ...h.errors].filter(Boolean).map((e) => `<div class="cline warn">${esc(e)}</div>`).join("");
  // Vitals: its tally (warn while any is off or unread) and the Grafana trend, then a row per
  // question unless all are on target (dashboards rule 4).
  const v = h.vitals;
  const vitals = v ? secHead("vitals", "Vitals", null, v.all_ok ? null : "warn") +
    `<div class="cline${v.all_ok ? "" : " warn"}">${esc(v.head)}${h.grafana ? ` <a class="glink" href="${esc(h.grafana)}/d/kb-agents-overview" target="_blank" rel="noopener">graph</a>` : ""}</div>` +
    (v.all_ok ? "" : v.rows.map((r) => { const c = levelClass(r.tone);
      return `<div class="cline vital${c ? ` ${c}` : ""}"><b>${esc(r.question)}</b> ${esc(r.parts.join("; "))}</div>`; }).join("")) : "";
  const t = h.table;
  const body = tblPaged(t, () => needsBody(h));
  const bar = t.total || t.q || t.state ? tblBar("home-need", t, "search, or kind:ask project:dotfiles -kind:red") : "";
  const needs = `<div data-tbl="${NEED_PRE}"><div id="home-need-head">${needsHead(t)}</div>${bar}<div id="home-need-body">${body}</div></div>`;
  // The cards lead at every width, so a long Needs list never buries them; a phone draws them two
  // across and compact (app.css), and folds Vitals to its head line, its rows a tap away.
  const grid = hst.cards ? cardsHtml(hst.cards) : `<div class="empty">${esc(hst.cardsErr || "Reading the tabs.")}</div>`;
  const vfold = v ? pfold("home-vitals", `<span class="${v.all_ok ? "muted" : "warn"}">Vitals: ${esc(v.head)}</span>`, vitals) : "";
  // A red Since last night leads the sections after Needs you (dashboards rule 4), whose head stays
  // in the first phone screen under the cards (the Needs-you pattern, tests/agent-web/phone/render.mjs).
  const night = nightSection(), red = !!hst.night && hst.night.rows.some((r) => r.level === "bad");
  paint(el, errs + chainHtml(hst.chain) + grid + vfold + needs + (red ? night : "") + parkedSection() + (red ? "" : night) + propSection(h), askst.open);
  packCards(el);
}
// Session events re-render this often; keep a reply that is being typed, and a table's search
// or dropdown in use, around which only that table's rows and chips repaint.
// The table without focus repaints whole, so a search in one never leaves the other stale.
const HOME_TABLES = { "home-prop": propT, "home-need": needT };
const renderHome = () => {
  const busy = Object.values(HOME_TABLES).find((t) => t.repaint());
  if (busy) { for (const [id, t] of Object.entries(HOME_TABLES)) if (t !== busy && $(id + "-body")) t.redraw(); return; }
  keepTyping("#home .card", drawHome);
};

$("home").addEventListener("click", (e) => {
  if (e.target.closest("summary")) return;
  const t = e.target;
  if (t.dataset.fix) { queueFix(t.dataset.fix); return; }
  if (t.dataset.unpark) { parkAsk(t.dataset.unpark, true); return; }
  if (t.dataset.accept) { propDecide("accept", t.dataset.accept); return; }
  if (t.dataset.reject) { propDecide("reject", t.dataset.reject); return; }
  const srow = t.closest("tr.pstream");
  if (srow) { propT.view({ q: openStream(hst.data) === srow.dataset.stream ? "" : `stream:=${srow.dataset.stream}`, s: "" }); return; }
  const prow = t.closest("tr.prop");
  if (prow && !t.closest("a")) {
    hst.prop.open = hst.prop.open === prow.dataset.prop ? null : prow.dataset.prop;
    renderHome();
    return;
  }
  const open = e.target.dataset.open;
  if (open) {
    const a = st.agents.find((x) => x.target === open);
    if (a) openAgent(a);
    return;
  }
  if (e.target.dataset.tab) { setTab(e.target.dataset.tab); return; }
  const nact = t.closest("[data-nact]");
  if (nact) { needActClick(nact, t); return; }
  const closing = t.closest(".card[data-close]");
  if (closing) {
    if (t.closest("[data-closego]")) closeSheetRow(closing.dataset.close, closing.dataset.closeproj);
    return;
  }
  const card = e.target.closest(".card[data-t], .card[data-id]");
  if (card) { answerCard(card, e).then(refreshHome); return; }
  const row = e.target.closest("tr.jr[data-need]");
  if (row) {
    if (!hst.open.delete(row.dataset.need)) hst.open.add(row.dataset.need);
    renderHome();
    return;
  }
});
$("home").addEventListener("keydown", (e) => {
  const closing = e.target.closest && e.target.closest(".card[data-close]");
  if (!closing) { answerOnEnter(e); return; }
  if (e.key === "Enter" && e.target.matches("[data-closewhy]")) { e.preventDefault(); closeSheetRow(closing.dataset.close, closing.dataset.closeproj); }
});
for (const ev of ["input", "change"]) $("home").addEventListener(ev, (e) => {
  const nact = e.target.closest && e.target.closest("[data-nact]");
  if (nact && e.target.matches("[data-nusd]")) { (hst.act[nact.dataset.nact] ??= {}).usd = e.target.value; return; }
  const closing = e.target.closest && e.target.closest(".card[data-close]");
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
  if (m) { hst.want = m[1]; st.arg = ""; st.views.home = tblSet(st.views.home, { q: "", s: "" }, NEED_PRE); }
}
const pollHome = poll("home", refreshHome, HOME_REFRESH_MS);
TABS.home = {
  show() { takeAskArg(); seedHome(); renderHome(); pollHome(); },
  onEvent(ev) { if (st.tab === "home" && ["watch", "queue", "asks", "proposals", "resync"].includes(ev.kind)) refreshHome(); },
};
