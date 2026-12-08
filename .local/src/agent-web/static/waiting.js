"use strict";
// The answer cards for what waits on you: a live session's open dialog or permission prompt
// (read from its transcript by the server) and a pending ask, the one record of a question to
// the human. Home (home.js) draws them on its Needs you rows, the Flow tab (queue.js) on an opened
// waiting item from the row that stands for it, and a session's conversation pins its dialog; each
// answers in place. Answering a session's card types the answer into its pane.

// Which folds are open, by data-k: a section (`sec:<name>`) or a card's details. `sending` holds
// the answer in flight per card key (`ask:<id>`, `ses:<target>`), so a redraw mid-send keeps the
// card locked and saying what it sent.
// escaped: by session, the dialog (dialogId) a reply's Escape closed while its text has not gone yet.
const askst = { open: {}, sending: {}, escaped: {} };

function drawAsks() {
  if (st.tab === "home") renderHome();
}
// Only the Parked fold reads asks here: the asks that wait on you are Home's Needs you rows, each
// carrying its own record (`need.ask`), so no second read of them exists to disagree with it.
async function refreshAsks() {
  await Promise.all([pkd.refresh(), refreshWaiting()]);
  drawAsks();
}

// The sidebar badge: the server's count of Needs you rows (/api/home/waiting, hub_core
// Home::waiting), the same number Home lists and Queue and Log link. Read through query.js on every
// page (the sidebar always shows), and kept, so a page opened again draws the last count at once;
// a cache it is made from landing (QUERY_READY) reads it again. A read that failed with no count
// held says NOT_READ, never 0, and nothing is drawn before the first answer.
const WAITING = "/api/home/waiting";
function takeWaiting(p) {
  if (!p) return;
  if (p.data !== undefined) st.waiting = p.data;
  else if (p.err) st.waiting = null;
}
const waitQ = queryTab("waiting", {
  shown: () => true,
  reads: () => [WAITING],
  got: takeWaiting,
  draw() {
    renderBadge();
    if (st.tab === "flow") qst.render();
    if (st.tab === "infra") renderInfra();
  },
});
// Resolves when the read has landed.
const refreshWaiting = () => waitQ.refresh();
function renderBadge() {
  const w = st.waiting;
  const badge = (n) => w === undefined ? "" : w === null ? `<span class="kb-badge" title="${NOT_READ}">?</span>` : n ? `<span class="kb-badge">${n}</span>` : "";
  for (const id of ["ask-badge", "menu-badge"]) $(id).innerHTML = badge(w?.count);
  // Sessions' tab shows its own share of that count (Waiting.sessions), not a count of /api/agents.
  $("wait-badge").innerHTML = badge(w?.sessions);
}
takeWaiting(queryPeek(WAITING));
renderBadge();

// The band a Needs you card opens with: its kind label (hub_core::home::NeedKind::label, sent on
// the row and on a session's `need`), then where and how long, as quiet text. The card's kind
// class comes from the kind (status hues stay status, dashboards rule 5).
const needBand = (label, meta) =>
  `<div class="nband"><span class="nkind">${esc(label)}</span>${meta.filter(Boolean).map((m) => `<span>${m}</span>`).join("")}</div>`;

// A live session's open dialog: what the session is, what it wants and for how long, then the
// question and its answers. Its kind and label are `a.need`. The tmux target is the title's
// tooltip and sits in Details. A plan shows whole, its buttons above it, so a long plan never
// hides how to approve it. `here` is a card drawn where an Open button already is (the session's
// own conversation), so it draws none.
// A dialog's id: its kind and a hash of its words, so a session's next dialog has another.
function dialogId(q) {
  let h = 0;
  for (const c of `${q.kind}\n${q.text}`) h = (h * 31 + c.codePointAt(0)) | 0;
  return `${q.kind}:${(h >>> 0).toString(36)}`;
}

function sessionCard(a, here = false) {
  const q = a.question, k = a.need.kind, dlg = dialogId(q);
  // Drawn for another dialog than the one an Escape closed: that one is gone, so the flag goes too.
  if (askst.escaped[a.target] && askst.escaped[a.target] !== dlg) delete askst.escaped[a.target];
  let opts = "";
  if (q.kind === "choice") opts = q.options.map((o, i) => `<button class="btn" data-k="${i + 1}">${i + 1}. ${esc(o)}</button>`).join("");
  if (q.kind === "tool") opts = ["1", "2", "3"].map((k) => `<button class="btn" data-k="${k}">${k}</button>`).join("");
  if (q.kind === "plan") opts = approveButtons(a);
  const body = `<div class="q md${q.kind === "plan" ? " planq" : ""}">${md(q.text)}</div>`;
  const reply = `<input placeholder="${q.kind === "plan" ? "or tell it what to change" : "reply in this session"}" data-free><button class="btn" data-reply>Send</button>`;
  const p = a.phases;
  const band = needBand(a.need.label, [esc(a.project), a.wrote ? waited(a.wrote) : "", p ? `phase ${p.done}/${p.total}` : "", etaText(p), a.attached ? "you are attached" : ""]);
  const title = `<div class="ntitle" title="${esc(a.target)}">${esc(a.summary?.text || a.plan || a.short || a.target)}</div>`;
  const more = cfold(`ses:${a.target}`, "Details", facts([["target", a.target], ["session", a.session], ["account", a.account],
    ["plan", a.plan], ["next phase", p && p.next]]), askst.open);
  const open = here ? "" : `<button class="btn sm" data-open>Open session</button>`;
  const lead = q.kind === "plan" ? `<div class="opts">${opts}${open}</div>${body}<div class="opts">${reply}</div>`
    : `${body}<div class="opts">${opts}${open}${reply}</div>`;
  return `<div class="kb-card need k-${k}${sendingCls(`ses:${a.target}`)}" data-t="${esc(a.target)}" data-kind="${esc(q.kind)}" data-dlg="${esc(dlg)}">${band}${title}${lead}${more}${statusLine(`ses:${a.target}`)}</div>`;
}

// An ask's Full log, read when its fold opens (askTrace) and kept here by id, so a redraw shows
// the last read instead of reading again. The server words it (hub_core::boards::AskTrace): the
// timeline and the judge's call as label/value rows, the Langfuse link, the raw reply.
askst.trace = {};
function traceHtml(t) {
  const link = t.langfuse ? `<div class="cline"><a href="${esc(t.langfuse)}" target="_blank" rel="noopener">Langfuse trace</a></div>` : "";
  const call = t.call ? facts(t.call) + link + (t.raw ? `<pre class="araw">${esc(t.raw)}</pre>` : "") : '<div class="muted">No judge call line for this ask.</div>';
  return facts(t.timeline) + call;
}
// The toggle of an ask's Full log fold (data-k "trace:<id>"): opening it reads the trace again and
// redraws through `draw`; a read that fails shows why in the fold. A redraw re-inserts an open fold,
// which fires toggle too: `askst.seen` (this fold's last toggle, kept here because the page's own
// fold map is written by ui.js's listener before this runs) already says open then, so it reads
// nothing, or every redraw would read again.
askst.seen = {};
async function askTrace(e, draw) {
  const k = e.target.dataset && e.target.dataset.k;
  if (!k || !k.startsWith("trace:")) return;
  const was = askst.seen[k];
  askst.seen[k] = e.target.open;
  if (!e.target.open || was) return;
  const id = k.slice(6);
  try { askst.trace[id] = traceHtml(await query(`/api/asks/${encodeURIComponent(id)}/trace`)); }
  catch (err) { askst.trace[id] = errPanel(err.message); }
  draw();
}

// An ask's answers, one button per option with what it does (agent-ask `--options a=...`), the
// recommended one marked with its why (`--why`), then a free answer.
function askOptions(a) {
  const notes = a.notes || [];
  const rows = a.options.map((o, i) => {
    const rec = o === a.recommend;
    const note = notes[i] ? `<span class="aon">${esc(notes[i])}</span>` : "";
    const why = rec ? `<span class="aow">recommended${a.why ? ": " + esc(a.why) : ""}</span>` : "";
    return `<button class="aopt${rec ? " rec" : ""}" data-a="${esc(o)}"><span class="aok">${esc(o)}</span>${note}${why}</button>`;
  }).join("");
  // Park takes it off Needs you until its revisit date (agent-ask park, by its item's priority).
  return `<div class="aopts">${rows}</div><div class="opts"><input placeholder="or type an answer" data-free><button class="btn" data-send>Answer</button>` +
    `<button class="btn" data-park title="off Needs you until its revisit date, set by its item's priority">Park</button></div>`;
}

// One pending ask, answered through agent-ask: its first sentence as the title, how long it has
// waited, who filed it, then the rest of the question and its context, which the options lean on.
// `n` is its Needs you row (hub_core::home): the label and what the ask holds come on the row,
// the ask's whole record, judge line included, as `n.ask`.
function askCard(n) {
  const a = n.ask;
  const owner = st.agents.find((x) => a.claude_session && x.session === a.claude_session);
  const from = owner ? owner.short || owner.target : a.session;
  // What follows the question: its context, its preview images (`mkt draft`), the judge's view,
  // then the answers.
  const prev = (a.previews || []).map((p, i) => `<a href="/api/asks/${encodeURIComponent(a.id)}/preview/${i}" target="_blank" rel="noopener">` +
    `<img src="/api/asks/${encodeURIComponent(a.id)}/preview/${i}" alt="${esc(p)}" loading="lazy"></a>`).join("");
  const tail = `${a.context ? `<div class="actx md">${md(a.context)}</div>` : ""}${prev ? `<div class="aprev">${prev}</div>` : ""}` +
    `${a.judge_line ? `<div class="cline">${esc(a.judge_line)}</div>` : ""}${askOptions(a)}`;
  const kind = a.kind && a.kind !== "question" ? esc(a.kind) : "";
  const band = needBand(n.label, [esc(a.project), from ? `from ${esc(from)}` : "headless", kind, a.created ? waited(a.created) : "", esc(n.holds_line)]);
  const body = shownFull(a.title) ? a.body : "";
  const log = cfold(`trace:${a.id}`, "Full log", askst.trace[a.id] || '<div class="muted">Reading...</div>', askst.open);
  const more = cfold(`ask:${a.id}`, "Details", facts([["id", a.id], ["kind", a.kind], ["filed by", a.session], ["claude session", a.claude_session],
    ["judge", a.judge], ["rule", a.rule], ["reason", a.reason], ["answered by", a.answered_by], ["answer note", a.answer_note]]) + log, askst.open);
  return `<div class="kb-card need k-ask${sendingCls(`ask:${a.id}`)}" data-id="${esc(a.id)}">${band}<div class="ntitle">${esc(shownFull(a.title) || a.question)}</div>` +
    `${body ? `<div class="q md">${md(body)}</div>` : ""}${tail}${more}${statusLine(`ask:${a.id}`)}</div>`;
}

// The answer card a Needs you row `n` draws: its ask's, else its session's open dialog while the
// session shows one; "" for a row with nothing to answer in place. Home and Flow pick it here.
function needAnswer(n) {
  if (n.ask) return askCard(n);
  if (n.kind === "session") {
    const a = st.agents.find((x) => x.target === n.target && x.question);
    if (a) return sessionCard({ ...a, need: { kind: n.need, label: n.label } });
  }
  return "";
}

// A session card answers through the session's own pane, so the answer lands in that
// conversation. A typed reply to a dialog first closes it with Escape; the text then
// arrives as the human's next message.
async function answerSession(card, e) {
  const t = card.dataset.t;
  if (e.target.dataset.open !== undefined) {
    const a = st.agents.find((x) => x.target === t);
    if (a) openAgent(a);
    return;
  }
  const key = e.target.dataset.k;
  const text = e.target.dataset.reply !== undefined ? card.querySelector("[data-free]").value : "";
  if (!key && !text.trim()) return;
  // A key answers the dialog on screen, so no Escape is owed to an earlier one.
  if (key) { delete askst.escaped[t]; await mutate({ route: "/api/send", params: { t, key }, throws: true }); }
  else {
    // An Escape that went out already closed this dialog; a second one would interrupt the turn.
    // Another dialog (or one with no id) is closed first again.
    const dlg = card.dataset.dlg;
    if (card.dataset.kind !== "text" && !(dlg && askst.escaped[t] === dlg)) { await mutate({ route: "/api/send", params: { t, key: "Escape" }, throws: true }); askst.escaped[t] = dlg || true; }
    try { await mutate({ route: "/api/send", params: { t, text }, throws: true }); }
    catch (x) { throw askst.escaped[t] ? new Error(`The dialog was closed, but the reply did not go: ${x.message}`) : x; }
    delete askst.escaped[t];
  }
  card.querySelector("[data-free]").value = "";
}

// A card from the click to the server's reply: locked (app.css .kb-card.sending), its status line
// saying what went out, so a slow answer never reads as a dead click. A failure unlocks it and
// says why; a sent ask leaves Home's list when the badge and Home read again.
const sendingCls = (key) => (askst.sending[key] ? " sending" : "");
const statusLine = (key) => askst.sending[key]
  ? `<div class="cstat" role="status"><span class="spin"></span>Sending ${esc(askst.sending[key])}...</div>${errPanel("")}`
  : `<div class="cstat" role="status"></div>${errPanel("")}`;
// Every drawn card for `key` (a session's card can show on Home and pinned in its conversation),
// found afresh, since a redraw mid-send replaces the clicked one.
const cardKey = (c) => (c.dataset.t ? `ses:${c.dataset.t}` : `ask:${c.dataset.id}`);
const cardsFor = (key) => [...document.querySelectorAll(".kb-card[data-t], .kb-card[data-id]")].filter((c) => cardKey(c) === key);
function markSending(key, what, error = "") {
  if (what) askst.sending[key] = what; else delete askst.sending[key];
  for (const card of cardsFor(key)) {
    card.classList.toggle("sending", !!what);
    card.setAttribute("aria-busy", what ? "true" : "false");
    const s = card.querySelector(".cstat"), x = card.querySelector(".err");
    if (s) s.innerHTML = what ? `<span class="spin"></span>Sending ${esc(what)}...` : "";
    if (x) x.textContent = error;
    // Typing stays out too: a reply input is cleared once its send returns.
    for (const i of card.querySelectorAll("input")) i.readOnly = !!what;
  }
}
const quoted = (t) => `"${t.length > 40 ? `${t.slice(0, 40)}...` : t}"`;

// What a click inside a session card sends, as its status line names it; empty sends nothing.
function sessionSend(card, e) {
  if (e.target.dataset.k) return `option ${e.target.dataset.k}`;
  if (e.target.dataset.reply === undefined) return "";
  const text = card.querySelector("[data-free]").value.trim();
  return text ? quoted(text) : "";
}

// A click inside a session card or an ask card, on Home or a queue row. A card already sending
// takes no second answer.
async function answerCard(card, e) {
  const key = cardKey(card);
  if (askst.sending[key]) return;
  if (card.dataset.t) {
    const what = e.target.dataset.open !== undefined ? "" : sessionSend(card, e);
    if (what) markSending(key, what);
    try { await answerSession(card, e); if (what) markSending(key, ""); }
    catch (x) { markSending(key, "", x.message); }
    return;
  }
  if (e.target.dataset.park !== undefined) { await parkAsk(card.dataset.id, false); return; }
  const opt = e.target.closest("[data-a]");
  let answer = opt && opt.dataset.a;
  if (e.target.dataset.send !== undefined) answer = card.querySelector("[data-free]").value;
  if (!answer || !answer.trim()) return;
  const id = card.dataset.id;
  markSending(key, quoted(answer.trim()));
  try { await mutate({ route: "/api/asks/answer", params: { id, answer }, throws: true }); }
  catch (x) { markSending(key, "", x.message); return; }
  // Answered: the server has closed it, so the badge and Home read again (Home's click handler refreshes the list).
  delete askst.sending[key];
  refreshAsks();
}

// Park an ask off Needs you, or put a parked one back; either way it moves between the lists.
async function parkAsk(id, unpark) {
  const key = `ask:${id}`;
  if (askst.sending[key]) return;
  markSending(key, unpark ? "unpark" : "park");
  askst.parkErr = "";
  // Done, the row leaves the Parked list now, on a copy (mutate into), never the answer drawn; the
  // read refreshAsks starts below says the rest.
  const gone = (d) => {
    if (!d?.rows?.some((a) => a.id === id)) return undefined;
    d.rows = d.rows.filter((a) => a.id !== id); d.table.total--; d.table.shown--;
    return d;
  };
  try { await mutate({ route: "/api/asks/park", params: { id, unpark }, into: { [PARKED_API]: gone }, throws: true }); }
  catch (x) { markSending(key, "", x.message); if (unpark) { askst.parkErr = x.message; drawAsks(); } return; }
  delete askst.sending[key];
  const p = queryPeek(pkd.path()); // the list is on no queryTab: it takes the copy here
  if (p && p.path === pkd.path()) pkd.take(p);
  drawAsks();
  refreshAsks();
  if (typeof refreshHome === "function") refreshHome();
}

// Home's Parked fold: the asks parked until a date, soonest back first, shut until opened. The
// shared table (table.js) under its own `p` view keys (pq, ps, psort, pdir, ppg), served by
// /api/asks/parked (hub_core::parked_asks). A search in it repaints only its own rows, so typing
// keeps focus; another table's search leaves it for the next draw (home.js HOME_TABLES).
const PARKED_PRE = "p", PARKED_API = "/api/asks/parked";
const PARKED_COLS = { project: ["project"], back: ["back", "n", false], question: ["question"], ask: ["ask"] };
const pkd = tblTab({
  tab: "home", id: "home-parked", el: "home", pre: PARKED_PRE, api: PARKED_API, hint: "search, or project:dotfiles",
  open: () => askst.open, wrap: (h) => `<div data-tbl="${PARKED_PRE}">${h}</div>`,
  render: () => { if (st.tab === "home" && !pkd.repaint()) renderHome(); },
  body: (t) => parkedBody(t.data),
});

// One parked ask: its project, when it comes back, the question and its id beside Unpark.
const parkedRow = (a) => `<tr><td>${esc(a.project) || "-"}</td><td class="n" title="${esc(a.parked_until)}">${stamp(a.parked_until)}</td>` +
  `<td class="wrap">${esc(shownFull(a.title) || a.question)}</td><td><span class="muted">${esc(a.id)}</span> <button class="btn sm" data-unpark="${esc(a.id)}">Unpark</button></td></tr>`;

const parkedBody = (d) => (d.rows.length ? tblPanel(tblHead(d.table, PARKED_COLS), d.rows.map(parkedRow))
  : `<div class="panel kb-scroll"><div class="empty">No parked ask matches.</div></div>`);

function parkedSection() {
  const t = pkd.data?.table;
  // Never read: the reason stands alone. Read and none parked: nothing to fold, and a failed
  // re-read still says so.
  if (!t) return pkd.err ? errPanel(`Parked asks ${NOT_READ}: ${pkd.err}`, { card: true }) : "";
  if (!t.total) return stalePanel(pkd.err);
  // An unpark that failed says why inside the fold, over the rows it kept.
  const err = askst.parkErr ? errPanel(askst.parkErr) : "";
  return cfold("parked", `Parked <span class="muted">${t.total}</span>`, err + pkd.html(), askst.open);
}

function answerOnEnter(e) {
  if (e.key !== "Enter" || !e.target.matches("[data-free]")) return;
  e.preventDefault();
  const btn = e.target.parentElement.querySelector("[data-reply], [data-send]");
  if (btn) btn.click();
}
