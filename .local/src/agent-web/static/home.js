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
// `prop`: the proposal row opened and the last accept's or read's error.
// `night`: Since last night (/api/briefing, hub_core::briefing::night) and its read error;
// `fix`: per area, what Queue a fix answered ({ ok, text }). `kept`: per read, when the
// answer on screen was read while it is still what this browser kept (query.js), and `reading`
// while the list's read runs; Home says how old it is until each read lands.
const hst = { kept: {}, reading: false, propFrom: 0, data: null, err: null, cards: null, cardsErr: null, chain: null, chainErr: null, open: new Set(), prop: { open: null, err: null, readErr: null }, night: null, nightErr: null, fix: {}, close: {}, act: {}, want: null, wantFrom: 0, gone: null, scroll: null, unfold: false };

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

// The Proposals fields of a full answer apply only if no Proposals read started after it (query.js
// `from`), so a slow full read cannot put an older search over a newer one.
const PROP_KEYS = ["proposals", "proposals_head", "proposals_table", "streams", "streams_table"];

// Two tables share Home, so Needs you's view keys carry this prefix (nq, ns, nsort, ndir) in the
// URL and in /api/home; Proposals came first and keeps the plain ones, so links to it stay valid.
const NEED_PRE = "n";
// The proposal streams are a third table: its keys carry this prefix (tq, ts, tsort, tdir, tpg).
const STREAM_PRE = "t";

// The tables are drawn by drawHome from the one Home read; these keep their views and their
// repaints around a search or dropdown in use. A search in Proposals reads only that section.
const needT = tblTab({
  tab: "home", id: "home-need", el: "home", pre: NEED_PRE, refresh: () => homeQ.read(), table: () => hst.data?.table,
  head: () => needsHead(hst.data.table), body: () => needsBody(hst.data), render: () => renderHome(),
});
const propT = tblTab({
  tab: "home", id: "home-prop", el: "home", refresh: () => refreshProposals(), table: () => hst.data?.proposals_table,
  head: () => propHead(hst.data), body: () => propBody(hst.data), render: () => renderHome(),
});

const strT = tblTab({
  tab: "home", id: "home-str", el: "home", pre: STREAM_PRE, refresh: () => refreshProposals(), table: () => hst.data?.streams_table,
  body: () => streamsBody(hst.data), render: () => renderHome(),
});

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
    if (hst.data && hst.propFrom > p.from) for (const k of PROP_KEYS) d[k] = hst.data[k];
    hst.data = d;
    for (const k of hst.open) if (!keys.has(k)) hst.open.delete(k);
  }
  const want = hst.want;
  if (want && p.path === path && !p.kept && p.from > hst.wantFrom) { const k = `ask:${want}`; if (keys.has(k)) { hst.open.add(k); hst.scroll = k; if ((d.decisions ?? []).some((n) => needKey(n) === k)) { hst.unfold = true; askst.open.decide = true; } } else hst.gone = want; hst.want = null; }
}

// Home's five reads, all at once: the list, the status grid (/api/home/cards, hub_core::cards,
// which reads nine tabs), Since last night (the slowest), the work chain (/api/home/chain,
// hub_core::chain) and the Parked fold (waiting.js pkd). Each draws as it lands, and the last good
// answer of each stays up under a failed re-read. The browser keeps them, so Home opened again
// draws at once. The parked list is read here and nowhere else: no other tab draws it.
const HOME_READS = { "/api/home/cards": ["cards", "cardsErr"], "/api/home/chain": ["chain", "chainErr"] };
// The keys every Home event and tick reads again. The parked list is not one: only an asks event
// (or a resync) changes it, and each read of it runs agent-ask on the server.
const HOME_KEYS = ["/api/home", "/api/home/cards", "/api/briefing", "/api/home/chain"];
const homeQ = queryTab("home", {
  reads: () => [homePath(), "/api/home/cards", "/api/briefing", "/api/home/chain", pkd.path()],
  got(p, path) {
    if (p.key === PARKED_API) { if (p.path === path || p.errPath === path) pkd.take(p); return; }
    // What this browser kept for another search is not this view's list.
    if (p.kept && p.path !== path) return;
    if (p.kept) hst.kept[p.key] = p.at; else delete hst.kept[p.key];
    if (p.key === "/api/home") return takeHome(p, path);
    if (p.key === "/api/briefing") return takeNight(p);
    const [k, ek] = HOME_READS[p.key] || [];
    if (!k) return;
    if (p.data !== undefined) hst[k] = p.data;
    hst[ek] = p.err;
  },
  draw: () => renderHome(),
  // sessions and asks too: Needs you reads who is waiting live.
  kinds: { watch: HOME_KEYS, queue: HOME_KEYS, proposals: HOME_KEYS, sessions: HOME_KEYS, asks: [...HOME_KEYS, PARKED_API] },
  every: HOME_KEYS,
  ms: HOME_REFRESH_MS,
});
// Every Home read again (after a write).
const refreshHome = () => homeQ.refresh();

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
  Object.assign(hst.data, p);
  if (st.tab === "home") renderHome();
}

const PROP_COLS = { stream: ["stream"], project: ["project"], proposal: ["proposal"], created: ["age", "n"], verb: ["action", "n"] };

// One row, and under it when opened the record: why, the evidence and what accept runs.
// Accept and Reject are one write's controls (mutate's pending, under `prop:<id>`): the clicked one
// spins, the other is off until it answers.
function propRow(p) {
  const pend = (verb) => pendingAttrs(`prop:${p.id}:${verb}`, { lock: `prop:${p.id}` });
  const row = `<tr class="prop" data-prop="${esc(p.id)}"><td>${esc(p.stream)}</td><td>${esc(p.project)}</td>` +
    `<td class="wrap">${esc(shownFull(p.title))}${shownFull(p.error) ? ` <span class="cchip warn">accept failed</span>` : ""}</td><td class="n" title="${esc(p.created)}">${esc(ago(p.created))}</td>` +
    `<td class="n"><button class="btn sm primary" data-accept="${esc(p.id)}"${pend("accept")}>Accept</button> ` +
    `<button class="btn sm" data-reject="${esc(p.id)}"${pend("reject")}>Reject</button></td></tr>`;
  if (hst.prop.open !== p.id) return row;
  const link = /^https?:\/\//.test(p.evidence) ? `<a href="${esc(p.evidence)}" target="_blank" rel="noopener">${esc(p.evidence)}</a>` : esc(p.evidence);
  return row + `<tr class="wdet"><td colspan="5">${kvLine("Why", esc(shownFull(p.why)))}${kvLine("Evidence", link)}` +
    `${kvLine("Accept runs", `<code>${esc(p.does)}</code>`)}${kvLine("Last accept failed", esc(shownFull(p.error)))}${kvLine("Expires", esc(p.expires))}</td></tr>`;
}

// The section: one line when nothing is open, else the shared table. The search box keeps
// focus across a refresh because only what is around it repaints (home-prop-*).
function propBody(h) {
  const t = h.proposals_table;
  const err = hst.prop.err ? `<div class="cline warn">${esc(hst.prop.err)}</div>` : "";
  return err + (h.proposals.length
    ? tblPanel(tblHead(t, PROP_COLS), h.proposals.map(propRow))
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

const STREAM_COLS = { stream: ["stream"], project: ["project"], newest: ["newest", "n"], oldest: ["oldest", "n"], count: ["count", "n"] };
function streamsBody(h) {
  const t = h.streams_table, open = openStream(h);
  return h.streams.length ? tblPanel(tblHead(t, STREAM_COLS), h.streams.map((r) => streamRow(r, open)))
    : `<div class="panel">No stream matches.</div>`;
}

function propSection(h) {
  const t = h.proposals_table;
  if (!t.total) return propHead(h) + `<div class="empty">${h.proposals_failed ? `${NOT_READ}: proposals, the reason is at the top of this page.` : "Nothing proposed."}</div>`;
  const sv = h.streams_table;
  // The body is drawn before the bar, so a facet the header carries is not drawn twice (table.js tblDrawn).
  const rows = tblPaged(sv, () => streamsBody(h));
  const streams = `<div data-tbl="${STREAM_PRE}">${tblBar("home-str", sv, "search, or project:dotfiles")}<div id="home-str-body" class="tbl-body">${rows}</div></div>`;
  const records = t.q || t.state
    ? tblBar("home-prop", t, "search, or stream:dream project:dotfiles") + `<div id="home-prop-body" class="tbl-body">${tblPaged(t, () => propBody(h))}</div>` : "";
  return `<div id="home-prop-head">${propHead(h)}</div>` + streams + records;
}

// Accept or reject through agent-propose. What it says on failure stays on the page.
async function propDecide(verb, id) {
  if (mutating(`prop:${id}`)) return;
  hst.prop.err = null;
  renderHome();
  // Pending until Home is read again, so the decided row never offers its buttons twice.
  try { await mutate({ route: "/api/proposals/" + verb, params: { id }, pending: `prop:${id}:${verb}`, after: refreshHome, throws: true }); } catch (e) { hst.prop.err = e.message; refreshHome(); }
}

const needKey = (n) => `${n.kind}:${n.id}`;

// A row with no answer card: what it is (`what`, hub_core::home::Kind::what), how long it has waited,
// what it holds, and a way to it.
function needCard(n) {
  const k = n.need;
  const id = n.kind === "stopped" || [shownFull(n.text), n.target, n.project].includes(n.id) ? "" : esc(n.id);
  const band = needBand(n.label, [esc(n.project), esc(n.what), id, n.since ? waited(n.since) : "", esc(n.holds_line)]);
  const live = n.target && st.agents.find((a) => a.target === n.target);
  const btn = live ? `<div class="opts"><button class="btn sm" data-open="${esc(n.target)}">Open session</button></div>`
    : n.kind === "queue" ? `<div class="opts"><button class="btn sm" data-tab="flow">Open the queue</button></div>`
    : n.kind === "sheet" ? sheetClose(n)
    : NEED_ACTS[n.kind] ? needAction(n) : "";
  const close = n.kind === "sheet" && ROW_ID.test(n.id) ? ` data-close="${esc(n.id)}" data-closeproj="${esc(n.project)}"` : "";
  return `<div class="kb-card need k-${k}"${close} title="${esc(n.target || n.id)}">${band}<div class="ntitle">${esc(shownFull(n.text))}</div>${btn}</div>`;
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
// Projects' Board instead, since only an id finds it there again.
const ROW_ID = /^[a-z][a-z0-9]*-[0-9]+$/;
const SHEET_CLOSE = ["drop", "done"].flatMap((verb) => CLOSE_HOW[verb].map(([how, l]) => [`${verb}:${how}`, `${verb}, ${l}`]));
function sheetClose(n) {
  if (!ROW_ID.test(n.id)) return `<div class="opts"><a class="btn sm" href="${hrefTo("section", "projects/all")}">Open the board</a></div>`;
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
    await mutate({ route: "/api/board", params, pending: `close:${id}`, invalidates: ["/api/board", "/api/projects"], after: refreshHome, throws: true });
    delete hst.close[id];
    hst.open.delete(`sheet:${id}`);
    renderHome();
  } catch (e) { c.err = e.message; renderHome(); }
}

// One row of Needs you, and under it the record it opens: an ask or a session dialog the page can
// answer gets its answer card, the rest a plain card.
function needRow(n) {
  const k = needKey(n), open = hst.open.has(k);
  const at = n.since ? ` title="${new Date(n.since * 1e3).toISOString()}"` : "";
  const row = `<tr class="jr${open ? " sel" : ""}" data-need="${esc(k)}"><td class="n">${n.rank}</td><td>${esc(n.label)}</td>` +
    `<td>${esc(n.project) || "-"}</td><td class="n"${at}>${n.since ? waited(n.since) : "-"}</td>` +
    `<td class="wrap muted">${n.holds ? clamp2(esc(n.holds), n.holds) : "-"}</td><td class="wrap">${clamp2(esc(n.text.text), shownFull(n.text))}</td></tr>`;
  return open ? `${row}<tr class="wdet"><td colspan="6">${needAnswer(n) || needCard(n)}</td></tr>` : row;
}

// The rows in the server's order (hub_core::home::needs ranks them; nothing here re-sorts), the
// rank marked as the sort when none is asked for.
const needCols = (t, fixed = false) => ({ rank: [t.sort || fixed ? "rank" : "rank ^", "n"], kind: ["kind"], project: ["project"], waited: ["waited", "n"], holds: ["holds"], what: ["what"] });

// The page the server sent: `SHOWN` rows, plus any open row a rerank moved off it, so a refresh
// never takes an answer being typed off the page.
function needsBody(h) {
  const t = h.table, rows = h.needs;
  if (!rows.length) return `<div class="empty">${t.total ? "No needs match." : "Nothing waits on you."}</div>`;
  return tblPanel(tblHead(t, needCols(t)), rows.map(needRow));
}

// Home's Decide fold: the day's decisions (hub_core::home Home::decisions), asks the judge levelled
// below critical and plans waiting on approval. They wait on you but not now, so they are counted
// by the Needs you card's Decide part and never in its headline. The same rows as Needs you, whole
// and in rank order, each opening its answer
// card in place; shut until opened, and absent with none. An answer cached before the server sent
// `decisions` has none to draw.
function decideSection(h) {
  const rows = h.decisions ?? [];
  if (!rows.length) return "";
  // Needs you's own columns, under headers that do not sort: the rows are the server's rank order.
  const t = h.table;
  return cfold("decide", `Decide <span class="muted">${rows.length}</span>`, tblPanel(tblHead(t, needCols(t, true), true), rows.map(needRow)), askst.open);
}

// A refresh that failed while cards are held says so, so the last grid never reads as current.
const staleSaid = () => `cards not refreshed: ${hst.cardsErr}`;
const cardsHtml = (cards) => (hst.cardsErr ? `<div class="cline warn">${esc(staleSaid())}</div>` : "") + `<div class="kgrid">${cards.map(cardHtml).join("")}</div>`;

const needsHead = (t) => secHead("needs", "Needs you", tblCount(t)) +
  (hst.gone ? `<div class="capline muted">Ask ${esc(hst.gone)} no longer waits on you: it was answered or withdrawn.</div>` : "");

// Since last night: the briefing's areas that are not ok, each linking to the tab that owns
// its fact, a bad one with Queue a fix; the ok ones are one line (dashboards rule 4). An area's line
// and details are display::Shown notes, each cut at the cap, a detail clamped to two lines.
function nightRow(r) {
  const f = hst.fix[r.name];
  const act = !r.fix ? "" : !f && r.fix.queued ? `<span class="muted">queued ${esc(r.fix.queued)}</span>`
    : f ? `<span class="${f.ok ? "muted" : "warn"}">${esc(f.text)}</span>`
    : `<button class="btn sm" data-fix="${esc(r.name)}"${pendingAttrs(`fix:${r.name}`)}>Queue a fix</button>`;
  const det = r.details.map((d) => `<div class="cline muted">${clamp2(esc(d.text), shownFull(d))}</div>`).join("");
  return `<div class="cline"><a href="${esc(r.link)}">${esc(r.name)}</a> ${cchip(r.level, r.level)} <span title="${esc(shownFull(r.line))}">${esc(r.line.text)}</span> ${act}</div>${det}`;
}

// A bad area or a read error hues the title; the window's start is the last line.
function nightSection() {
  const n = hst.night;
  const head = (level) => secHead("night", "Since last night", null, level);
  if (!n) return head(hst.nightErr ? "warn" : null) + `<div class="${hst.nightErr ? "cline warn" : "empty"}">${esc(hst.nightErr || "Reading...")}</div>`;
  const errs = [hst.nightErr, ...n.errors].map(errText).filter(Boolean).map((e) => `<div class="cline warn">${esc(e)}</div>`).join("");
  const okLine = shownFull(n.ok_line);
  const ok = okLine ? `<div class="cline muted">${esc(okLine)}</div>` : "";
  const level = n.rows.some((r) => r.level === "bad") ? "bad" : errs || n.rows.length ? "warn" : null;
  return head(level) + errs + n.rows.map(nightRow).join("") + ok + `<div class="cline muted"><b>Since</b> ${esc(n.since_label.text)}</div>`;
}

// Queue a fix: the area's task, worded by hub-core, through the Flow tab's own POST.
async function queueFix(name) {
  const r = hst.night && hst.night.rows.find((x) => x.name === name);
  if (!r || !r.fix || mutating(`fix:${name}`)) return;
  try {
    const out = await mutate({ route: "/api/queue", params: { project: r.fix.project, task: r.fix.task }, pending: `fix:${name}`, invalidates: ["/api/tasks/queued", "/api/flow"], throws: true });
    hst.fix[name] = { ok: true, text: `queued ${out.out || ""}`.trim() };
  } catch (e) { hst.fix[name] = { ok: false, text: e.message }; }
  renderHome();
}

function drawHome() {
  const el = $("home"), h = hst.data, head = pageHead("", "Home");
  if (!h) { paint(el, head + (hst.err ? errPanel(hst.err) : '<div class="empty">Reading...</div>'), askst.open); return; }
  const kept = Object.values(hst.kept);
  const errs = (kept.length ? `<div class="cline muted">Showing Home as read ${keptAge(Math.min(...kept))}${hst.err || !hst.reading ? "" : ", reading it now"}.</div>` : "") +
    [hst.err, ...h.errors].map(errText).filter(Boolean).map((e) => `<div class="cline warn">${esc(e)}</div>`).join("");
  const t = h.table;
  const body = tblPaged(t, () => needsBody(h));
  const bar = t.total || t.q || t.state ? tblBar("home-need", t, "search, or kind:ask project:dotfiles -kind:red") : "";
  const needs = `<div data-tbl="${NEED_PRE}"><div id="home-need-head">${needsHead(t)}</div>${bar}<div id="home-need-body">${body}</div></div>`;
  // The cards lead at every width, so a long Needs list never buries them; a phone draws them two
  // across and compact (app.css).
  const grid = hst.cards ? cardsHtml(hst.cards) : `<div class="empty">${esc(hst.cardsErr || "Reading the tabs.")}</div>`;
  // A red Since last night leads the sections after Needs you (dashboards rule 4), whose head stays
  // in the first phone screen under the cards (the Needs-you pattern, tests/agent-web/phone/render.mjs).
  const night = nightSection(), red = !!hst.night && hst.night.rows.some((r) => r.level === "bad");
  paint(el, head + errs + chainHtml(hst.chain) + grid + needs + (red ? night : "") + decideSection(h) + parkedSection() + (red ? "" : night) + propSection(h), askst.open);
}
// Session events re-render this often; keep a reply that is being typed, and a table's search
// or dropdown in use, around which only that table's rows and chips repaint.
// The table without focus repaints whole, so a search in one never leaves the other stale.
const HOME_TABLES = { "home-prop": propT, "home-need": needT, "home-str": strT, "home-parked": pkd };
const renderHome = () => {
  const busy = Object.values(HOME_TABLES).find((t) => t.repaint());
  if (busy) { for (const [id, t] of Object.entries(HOME_TABLES)) if (t !== busy && $(id + "-body")) t.redraw(); return; }
  keepTyping("#home .kb-card", drawHome);
  // paint copies each fold's DOM state into the map before it swaps the html, so a fold a link
  // opened is marked open again once that paint is over.
  if (hst.unfold) { askst.open.decide = true; hst.unfold = false; }
  if (hst.scroll) { document.querySelector(`#home tr[data-need="${CSS.escape(hst.scroll)}"]`)?.scrollIntoView({ block: "center" }); hst.scroll = null; }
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
  const closing = t.closest(".kb-card[data-close]");
  if (closing) {
    if (t.closest("[data-closego]")) closeSheetRow(closing.dataset.close, closing.dataset.closeproj);
    return;
  }
  const card = e.target.closest(".kb-card[data-t], .kb-card[data-id]");
  if (card) { answerCard(card, e).then(refreshHome); return; }
  const row = e.target.closest("tr.jr[data-need]");
  if (row) {
    if (!hst.open.delete(row.dataset.need)) hst.open.add(row.dataset.need);
    renderHome();
    return;
  }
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
